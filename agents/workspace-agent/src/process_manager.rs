use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::{DateTime, Utc};
use platform_security::normalize_workspace_relative_path;
use platform_types::ProcessId;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::{
    io::{AsyncBufReadExt, BufReader},
    process::Command,
    sync::Notify,
    task::JoinHandle,
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessLimits {
    pub max_concurrent_processes: usize,
    pub max_output_lines: usize,
    pub default_timeout: Duration,
    pub allowed_programs: Vec<String>,
}

impl Default for ProcessLimits {
    fn default() -> Self {
        Self {
            max_concurrent_processes: 8,
            max_output_lines: 256,
            default_timeout: Duration::from_secs(60),
            allowed_programs: vec![
                "node".to_string(),
                "npm".to_string(),
                "sh".to_string(),
                "echo".to_string(),
                "cat".to_string(),
                "sleep".to_string(),
            ],
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ProcessManagerError {
    #[error("program '{0}' is not allowlisted")]
    ProgramNotAllowed(String),
    #[error("process quota exceeded (max {max})")]
    QuotaExceeded { max: usize },
    #[error("invalid working directory: {0}")]
    InvalidWorkingDirectory(String),
    #[error("process not found: {0}")]
    NotFound(String),
    #[error("failed to spawn process: {0}")]
    SpawnFailed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessState {
    Running,
    Exited,
    TimedOut,
    Terminated,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcessOutputChunk {
    pub seq: u64,
    pub stream: &'static str,
    pub line: String,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ManagedProcessInfo {
    pub process_id: ProcessId,
    pub program: String,
    pub args: Vec<String>,
    pub state: ProcessState,
    pub exit_code: Option<i32>,
    pub dropped_output_lines: u64,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
}

struct ProcessSlot {
    info: ManagedProcessInfo,
    output: VecDeque<ProcessOutputChunk>,
    next_seq: u64,
    cancel_tx: Option<tokio::sync::oneshot::Sender<()>>,
    done_notify: Arc<Notify>,
    task_handle: Option<JoinHandle<()>>,
}

pub struct ProcessManager {
    workspace_root: PathBuf,
    limits: ProcessLimits,
    slots: Arc<Mutex<HashMap<ProcessId, ProcessSlot>>>,
}

impl ProcessManager {
    #[must_use]
    pub fn new(workspace_root: PathBuf, limits: ProcessLimits) -> Self {
        Self {
            workspace_root,
            limits,
            slots: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    #[must_use]
    pub fn active_count(&self) -> usize {
        self.slots
            .lock()
            .map(|g| {
                g.values()
                    .filter(|s| s.info.state == ProcessState::Running)
                    .count()
            })
            .unwrap_or(0)
    }

    pub fn start_process(
        &self,
        program: &str,
        args: Vec<String>,
        relative_cwd: Option<&str>,
        timeout_override: Option<Duration>,
    ) -> Result<ProcessId, ProcessManagerError> {
        if !self.limits.allowed_programs.iter().any(|p| p == program) {
            return Err(ProcessManagerError::ProgramNotAllowed(program.to_string()));
        }

        let cwd = match relative_cwd {
            None | Some(".") | Some("") => self.workspace_root.clone(),
            Some(rel) => {
                let norm = normalize_workspace_relative_path(rel)
                    .map_err(|_| ProcessManagerError::InvalidWorkingDirectory(rel.to_string()))?;
                self.workspace_root.join(norm)
            }
        };

        let process_id = ProcessId::new_v4();
        let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let done_notify = Arc::new(Notify::new());

        {
            let mut guard = self
                .slots
                .lock()
                .map_err(|_| ProcessManagerError::SpawnFailed("lock poisoned".to_string()))?;
            let running = guard
                .values()
                .filter(|s| s.info.state == ProcessState::Running)
                .count();
            if running >= self.limits.max_concurrent_processes {
                return Err(ProcessManagerError::QuotaExceeded {
                    max: self.limits.max_concurrent_processes,
                });
            }

            guard.insert(
                process_id,
                ProcessSlot {
                    info: ManagedProcessInfo {
                        process_id,
                        program: program.to_string(),
                        args: args.clone(),
                        state: ProcessState::Running,
                        exit_code: None,
                        dropped_output_lines: 0,
                        started_at: Utc::now(),
                        finished_at: None,
                    },
                    output: VecDeque::with_capacity(self.limits.max_output_lines.min(64)),
                    next_seq: 1,
                    cancel_tx: Some(cancel_tx),
                    done_notify: done_notify.clone(),
                    task_handle: None,
                },
            );
        }

        let mut cmd = Command::new(program);
        cmd.args(&args)
            .current_dir(cwd)
            .env_clear()
            .env("PATH", "/usr/local/bin:/usr/bin:/bin")
            .env("HOME", &self.workspace_root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                if let Ok(mut guard) = self.slots.lock() {
                    guard.remove(&process_id);
                }
                return Err(ProcessManagerError::SpawnFailed(e.to_string()));
            }
        };

        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let slots = self.slots.clone();
        let max_lines = self.limits.max_output_lines;
        let timeout = timeout_override.unwrap_or(self.limits.default_timeout);

        let task_handle = tokio::spawn(async move {
            let out_task = stdout.map(|s| {
                let slots_c = slots.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(s).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        push_output(&slots_c, process_id, "stdout", line, max_lines);
                    }
                })
            });
            let err_task = stderr.map(|s| {
                let slots_c = slots.clone();
                tokio::spawn(async move {
                    let mut lines = BufReader::new(s).lines();
                    while let Ok(Some(line)) = lines.next_line().await {
                        push_output(&slots_c, process_id, "stderr", line, max_lines);
                    }
                })
            });

            let (final_state, exit_code) = tokio::select! {
                res = child.wait() => {
                    match res {
                        Ok(status) => (ProcessState::Exited, status.code()),
                        Err(_) => (ProcessState::Exited, None),
                    }
                }
                _ = &mut cancel_rx => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    (ProcessState::Terminated, None)
                }
                () = tokio::time::sleep(timeout) => {
                    let _ = child.kill().await;
                    let _ = child.wait().await;
                    (ProcessState::TimedOut, None)
                }
            };

            if let Some(t) = out_task {
                let _ = t.await;
            }
            if let Some(t) = err_task {
                let _ = t.await;
            }

            if let Ok(mut guard) = slots.lock()
                && let Some(slot) = guard.get_mut(&process_id)
            {
                slot.info.state = final_state;
                slot.info.exit_code = exit_code;
                slot.info.finished_at = Some(Utc::now());
            }
            done_notify.notify_waiters();
        });

        if let Ok(mut guard) = self.slots.lock()
            && let Some(slot) = guard.get_mut(&process_id)
        {
            slot.task_handle = Some(task_handle);
        }

        Ok(process_id)
    }

    pub async fn stop_process(&self, process_id: ProcessId) -> Result<(), ProcessManagerError> {
        let (tx, handle) = {
            let mut guard = self
                .slots
                .lock()
                .map_err(|_| ProcessManagerError::NotFound(process_id.to_string()))?;
            let slot = guard
                .get_mut(&process_id)
                .ok_or_else(|| ProcessManagerError::NotFound(process_id.to_string()))?;
            (slot.cancel_tx.take(), slot.task_handle.take())
        };

        if let Some(cancel) = tx {
            let _ = cancel.send(());
        }
        if let Some(h) = handle {
            let _ = h.await;
        }
        Ok(())
    }

    pub async fn wait_process(
        &self,
        process_id: ProcessId,
    ) -> Result<ManagedProcessInfo, ProcessManagerError> {
        let notify = {
            let guard = self
                .slots
                .lock()
                .map_err(|_| ProcessManagerError::NotFound(process_id.to_string()))?;
            let slot = guard
                .get(&process_id)
                .ok_or_else(|| ProcessManagerError::NotFound(process_id.to_string()))?;
            if slot.info.state != ProcessState::Running {
                return Ok(slot.info.clone());
            }
            slot.done_notify.clone()
        };

        notify.notified().await;
        self.get_info(process_id)
    }

    pub fn get_info(
        &self,
        process_id: ProcessId,
    ) -> Result<ManagedProcessInfo, ProcessManagerError> {
        let guard = self
            .slots
            .lock()
            .map_err(|_| ProcessManagerError::NotFound(process_id.to_string()))?;
        guard
            .get(&process_id)
            .map(|s| s.info.clone())
            .ok_or_else(|| ProcessManagerError::NotFound(process_id.to_string()))
    }

    pub fn read_output_since(
        &self,
        process_id: ProcessId,
        since_seq: u64,
    ) -> Result<Vec<ProcessOutputChunk>, ProcessManagerError> {
        let guard = self
            .slots
            .lock()
            .map_err(|_| ProcessManagerError::NotFound(process_id.to_string()))?;
        let slot = guard
            .get(&process_id)
            .ok_or_else(|| ProcessManagerError::NotFound(process_id.to_string()))?;
        Ok(slot
            .output
            .iter()
            .filter(|c| c.seq > since_seq)
            .cloned()
            .collect())
    }
}

fn push_output(
    slots: &Arc<Mutex<HashMap<ProcessId, ProcessSlot>>>,
    process_id: ProcessId,
    stream: &'static str,
    line: String,
    max_lines: usize,
) {
    if let Ok(mut guard) = slots.lock()
        && let Some(slot) = guard.get_mut(&process_id)
    {
        if slot.output.len() >= max_lines {
            slot.output.pop_front();
            slot.info.dropped_output_lines += 1;
        }
        let seq = slot.next_seq;
        slot.next_seq += 1;
        slot.output.push_back(ProcessOutputChunk {
            seq,
            stream,
            line,
            timestamp: Utc::now(),
        });
    }
}

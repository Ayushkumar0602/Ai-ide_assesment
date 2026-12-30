use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use tokio::sync::Notify;
use uuid::Uuid;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum PtyError {
    #[error("pty quota exceeded (max {max})")]
    QuotaExceeded { max: usize },
    #[error("pty session not found: {0}")]
    NotFound(Uuid),
    #[error("pty operation failed: {0}")]
    OperationFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PtyOutputSlice {
    pub next_cursor: u64,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PtyShellTarget {
    /// Interactive `/bin/sh` inside an isolated `--network=none` workspace container.
    DockerContainer {
        image_tag: String,
        memory_limit: String,
        cpu_limit: String,
        pids_limit: u32,
    },
    /// Host `/bin/sh` strictly for unit tests or explicit `DOCKER_EXECUTION_ENABLED=false`.
    HostShell,
}

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    container_name: Option<String>,
    ring: Arc<Mutex<(VecDeque<u8>, u64)>>,
    notify: Arc<Notify>,
    _reader_thread: std::thread::JoinHandle<()>,
}

pub struct PtyManager {
    workspace_root: PathBuf,
    max_ptys: usize,
    ring_capacity_bytes: usize,
    shell_target: Mutex<PtyShellTarget>,
    sessions: Mutex<HashMap<Uuid, PtySession>>,
}

impl PtyManager {
    #[must_use]
    pub fn new(workspace_root: PathBuf, max_ptys: usize, ring_capacity_bytes: usize) -> Self {
        Self::new_with_target(
            workspace_root,
            max_ptys,
            ring_capacity_bytes,
            PtyShellTarget::HostShell,
        )
    }

    #[must_use]
    pub fn new_with_target(
        workspace_root: PathBuf,
        max_ptys: usize,
        ring_capacity_bytes: usize,
        shell_target: PtyShellTarget,
    ) -> Self {
        Self {
            workspace_root,
            max_ptys: max_ptys.max(1),
            ring_capacity_bytes: ring_capacity_bytes.max(1024),
            shell_target: Mutex::new(shell_target),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    pub fn set_shell_target(&self, target: PtyShellTarget) {
        if let Ok(mut guard) = self.shell_target.lock() {
            *guard = target;
        }
    }

    #[must_use]
    pub fn active_count(&self) -> usize {
        self.sessions.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn open_pty(&self, rows: u16, cols: u16) -> Result<Uuid, PtyError> {
        let target = self
            .shell_target
            .lock()
            .map_err(|_| PtyError::OperationFailed("shell target lock poisoned".to_string()))?
            .clone();

        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| PtyError::OperationFailed("lock poisoned".to_string()))?;
        if guard.len() >= self.max_ptys {
            return Err(PtyError::QuotaExceeded { max: self.max_ptys });
        }

        let id = Uuid::new_v4();
        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PtyError::OperationFailed(e.to_string()))?;

        let (cmd, container_name) = match target {
            PtyShellTarget::DockerContainer {
                image_tag,
                memory_limit,
                cpu_limit,
                pids_limit,
            } => {
                let docker_bin = resolve_docker_bin().ok_or_else(|| {
                    PtyError::OperationFailed("docker CLI not found in PATH".to_string())
                })?;
                let abs_ws = std::fs::canonicalize(&self.workspace_root)
                    .unwrap_or_else(|_| self.workspace_root.clone());
                let short_id = &id.to_string()[..12];
                let cname = format!("ws-term-{short_id}");
                let ws_label = self
                    .workspace_root
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unknown");
                let mut c = CommandBuilder::new(docker_bin);
                c.cwd(&abs_ws);
                c.args([
                    "run",
                    "-it",
                    "--rm",
                    "--init",
                    "--name",
                    &cname,
                    "--label",
                    &format!("cloud-ide.workspace={ws_label}"),
                    "--user",
                    "65532:65532",
                    "--read-only",
                    "--tmpfs",
                    "/tmp:rw,nosuid,nodev,size=256m",
                    "--network=none",
                    "--cap-drop=ALL",
                    "--security-opt=no-new-privileges",
                    "--pids-limit",
                    &pids_limit.to_string(),
                    "--memory",
                    &memory_limit,
                    "--cpus",
                    &cpu_limit,
                    "-e",
                    "HOME=/workspace",
                    "-e",
                    "PWD=/workspace",
                    "-e",
                    "NPM_CONFIG_CACHE=/tmp/.npm",
                    "-e",
                    "PIP_CACHE_DIR=/tmp/.pip",
                    "-e",
                    "PYTHONPYCACHEPREFIX=/tmp/__pycache__",
                    "-e",
                    "PYTEST_ADDOPTS=-o cache_dir=/tmp/.pytest_cache",
                    "-e",
                    "TERM=xterm-256color",
                    "-e",
                    "PATH=/opt/venv/bin:/opt/deps/node_modules/.bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin",
                    "-e",
                    "NODE_PATH=/opt/deps/node_modules",
                    "-e",
                    "MONGOMS_DOWNLOAD_DIR=/opt/mongo-cache",
                    "-e",
                    "MAVEN_OPTS=-Dmaven.repo.local=/opt/m2 -Duser.home=/tmp",
                    "-v",
                    &format!("{}:/workspace", abs_ws.display()),
                    "-w",
                    "/workspace",
                    &image_tag,
                    "/bin/sh",
                    "-lc",
                    r#"export PS1='\[\033[1;34m\]workspace\[\033[0m\]:\[\033[1;36m\]\w\[\033[0m\] \$ '; if [ -x /bin/bash ]; then exec /bin/bash --norc --noprofile -i; else export PS1='workspace:\w \$ '; exec /bin/sh -i; fi"#,
                ]);
                let _ = std::fs::create_dir_all("/tmp/cloud-ide-docker");
                c.env_clear();
                c.env("HOME", "/tmp");
                c.env("DOCKER_CONFIG", "/tmp/cloud-ide-docker");
                if let Some(p) = std::env::var_os("PATH") {
                    c.env("PATH", p);
                }
                c.env("TERM", "xterm-256color");
                (c, Some(cname))
            }
            PtyShellTarget::HostShell => {
                let mut c = if std::path::Path::new("/bin/bash").is_file() {
                    let mut b = CommandBuilder::new("/bin/bash");
                    b.args(["--norc", "--noprofile", "-i"]);
                    b
                } else {
                    let mut s = CommandBuilder::new("/bin/sh");
                    s.arg("-i");
                    s
                };
                c.cwd(&self.workspace_root);
                c.env_clear();
                c.env("TERM", "xterm-256color");
                c.env("PATH", safe_runtime_path());
                c.env("HOME", &self.workspace_root);
                c.env("PS1", "workspace:\\w \\$ ");
                (c, None)
            }
        };

        let child = pair
            .slave
            .spawn_command(cmd)
            .map_err(|e| PtyError::OperationFailed(e.to_string()))?;
        drop(pair.slave);

        let mut reader = pair
            .master
            .try_clone_reader()
            .map_err(|e| PtyError::OperationFailed(e.to_string()))?;
        let writer = pair
            .master
            .take_writer()
            .map_err(|e| PtyError::OperationFailed(e.to_string()))?;

        let ring = Arc::new(Mutex::new((VecDeque::new(), 0u64)));
        let ring_clone = ring.clone();
        let notify = Arc::new(Notify::new());
        let notify_clone = notify.clone();
        let cap = self.ring_capacity_bytes;

        let reader_thread = std::thread::spawn(move || {
            let mut buf = [0u8; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Ok(mut rg) = ring_clone.lock() {
                    let (ref mut dq, ref mut total_seq) = *rg;
                    for &byte in &buf[..n] {
                        if dq.len() >= cap {
                            dq.pop_front();
                        }
                        dq.push_back(byte);
                        *total_seq = total_seq.saturating_add(1);
                    }
                }
                notify_clone.notify_waiters();
            }
            notify_clone.notify_waiters();
        });

        guard.insert(
            id,
            PtySession {
                master: pair.master,
                writer,
                child,
                container_name,
                ring,
                notify,
                _reader_thread: reader_thread,
            },
        );
        Ok(id)
    }

    #[must_use]
    pub fn output_notify(&self, pty_id: Uuid) -> Option<Arc<Notify>> {
        self.sessions
            .lock()
            .ok()
            .and_then(|g| g.get(&pty_id).map(|s| s.notify.clone()))
    }

    pub fn write_input(&self, pty_id: Uuid, bytes: &[u8]) -> Result<(), PtyError> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| PtyError::OperationFailed("lock poisoned".to_string()))?;
        let session = guard.get_mut(&pty_id).ok_or(PtyError::NotFound(pty_id))?;
        session
            .writer
            .write_all(bytes)
            .map_err(|e| PtyError::OperationFailed(e.to_string()))?;
        session
            .writer
            .flush()
            .map_err(|e| PtyError::OperationFailed(e.to_string()))?;
        Ok(())
    }

    pub fn resize(&self, pty_id: Uuid, rows: u16, cols: u16) -> Result<(), PtyError> {
        let guard = self
            .sessions
            .lock()
            .map_err(|_| PtyError::OperationFailed("lock poisoned".to_string()))?;
        let session = guard.get(&pty_id).ok_or(PtyError::NotFound(pty_id))?;
        session
            .master
            .resize(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PtyError::OperationFailed(e.to_string()))?;
        Ok(())
    }

    /// Reads PTY output starting from a byte cursor (supports reconnect/stream resume).
    pub fn read_since(&self, pty_id: Uuid, cursor: u64) -> Result<PtyOutputSlice, PtyError> {
        let guard = self
            .sessions
            .lock()
            .map_err(|_| PtyError::OperationFailed("lock poisoned".to_string()))?;
        let session = guard.get(&pty_id).ok_or(PtyError::NotFound(pty_id))?;
        let rg = session
            .ring
            .lock()
            .map_err(|_| PtyError::OperationFailed("ring lock poisoned".to_string()))?;
        let (ref dq, total_seq) = *rg;
        let earliest_seq = total_seq.saturating_sub(dq.len() as u64);
        let effective_cursor = cursor.max(earliest_seq);
        let skip = usize::try_from(effective_cursor.saturating_sub(earliest_seq)).unwrap_or(0);
        let data: Vec<u8> = dq.iter().skip(skip).copied().collect();
        Ok(PtyOutputSlice {
            next_cursor: total_seq,
            data,
        })
    }

    pub fn close_pty(&self, pty_id: Uuid) -> Result<(), PtyError> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| PtyError::OperationFailed("lock poisoned".to_string()))?;
        let mut session = guard.remove(&pty_id).ok_or(PtyError::NotFound(pty_id))?;
        let _ = session.child.kill();
        let _ = session.child.wait();
        if let Some(cname) = session.container_name.take()
            && let Some(docker_bin) = resolve_docker_bin()
        {
            std::thread::spawn(move || {
                let _ = std::process::Command::new(docker_bin)
                    .args(["rm", "-f", &cname])
                    .output();
            });
        }
        Ok(())
    }
}

fn resolve_docker_bin() -> Option<PathBuf> {
    if let Some(parent_path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&parent_path) {
            let cand = dir.join("docker");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    for fixed in [
        "/opt/homebrew/bin/docker",
        "/usr/local/bin/docker",
        "/Applications/Docker.app/Contents/Resources/bin/docker",
        "/usr/bin/docker",
    ] {
        let p = PathBuf::from(fixed);
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

fn safe_runtime_path() -> String {
    let mut dirs = Vec::new();
    if let Some(parent_path) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&parent_path) {
            if dir.join("node").is_file() || dir.join("npm").is_file() {
                dirs.push(dir.to_string_lossy().into_owned());
            }
        }
    }
    for std_dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
        if !dirs.iter().any(|d| d == std_dir) {
            dirs.push(std_dir.to_string());
        }
    }
    dirs.join(":")
}

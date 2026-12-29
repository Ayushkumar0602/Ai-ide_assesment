use std::{
    collections::{HashMap, VecDeque},
    io::{Read, Write},
    path::PathBuf,
    sync::{Arc, Mutex},
};

use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};
use serde::{Deserialize, Serialize};
use thiserror::Error;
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

struct PtySession {
    master: Box<dyn MasterPty + Send>,
    writer: Box<dyn Write + Send>,
    child: Box<dyn portable_pty::Child + Send + Sync>,
    ring: Arc<Mutex<(VecDeque<u8>, u64)>>,
    _reader_thread: std::thread::JoinHandle<()>,
}

pub struct PtyManager {
    workspace_root: PathBuf,
    max_ptys: usize,
    ring_capacity_bytes: usize,
    sessions: Mutex<HashMap<Uuid, PtySession>>,
}

impl PtyManager {
    #[must_use]
    pub fn new(workspace_root: PathBuf, max_ptys: usize, ring_capacity_bytes: usize) -> Self {
        Self {
            workspace_root,
            max_ptys: max_ptys.max(1),
            ring_capacity_bytes: ring_capacity_bytes.max(1024),
            sessions: Mutex::new(HashMap::new()),
        }
    }

    #[must_use]
    pub fn active_count(&self) -> usize {
        self.sessions.lock().map(|g| g.len()).unwrap_or(0)
    }

    pub fn open_pty(&self, rows: u16, cols: u16) -> Result<Uuid, PtyError> {
        let mut guard = self
            .sessions
            .lock()
            .map_err(|_| PtyError::OperationFailed("lock poisoned".to_string()))?;
        if guard.len() >= self.max_ptys {
            return Err(PtyError::QuotaExceeded { max: self.max_ptys });
        }

        let pty_system = native_pty_system();
        let pair = pty_system
            .openpty(PtySize {
                rows: rows.max(1),
                cols: cols.max(1),
                pixel_width: 0,
                pixel_height: 0,
            })
            .map_err(|e| PtyError::OperationFailed(e.to_string()))?;

        let mut cmd = CommandBuilder::new("/bin/sh");
        cmd.cwd(&self.workspace_root);
        cmd.env_clear();
        cmd.env("TERM", "xterm-256color");
        cmd.env("PATH", safe_runtime_path());
        cmd.env("HOME", &self.workspace_root);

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
            }
        });

        let id = Uuid::new_v4();
        guard.insert(
            id,
            PtySession {
                master: pair.master,
                writer,
                child,
                ring,
                _reader_thread: reader_thread,
            },
        );
        Ok(id)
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
        Ok(())
    }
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

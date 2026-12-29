use std::{
    collections::{HashMap, VecDeque},
    fs::{self, OpenOptions},
    io::Write,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

use platform_security::normalize_workspace_relative_path;
use platform_types::Sha256Digest;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use thiserror::Error;
use uuid::Uuid;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum FileSyncError {
    #[error("unsafe path or symlink escape rejected: {0}")]
    UnsafePath(String),
    #[error("file not found: {0}")]
    NotFound(String),
    #[error("version conflict on '{path}': expected rev {expected}, current rev {current}")]
    VersionConflict {
        path: String,
        expected: u64,
        current: u64,
    },
    #[error("file size {size} exceeds max {max} bytes")]
    FileTooLarge { size: usize, max: usize },
    #[error("sha256 checksum mismatch")]
    ChecksumMismatch,
    #[error("out-of-order op_seq {seq}; expected > {last_acked} (or already acked)")]
    OutOfOrderSequence { seq: u64, last_acked: u64 },
    #[error("workspace is frozen for finalization at high-water mark {0}")]
    Frozen(u64),
    #[error("invalid upload session: {0}")]
    InvalidUpload(String),
    #[error("io error: {0}")]
    Io(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub relative_path: String,
    pub is_dir: bool,
    pub size_bytes: u64,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReadResult {
    pub relative_path: String,
    pub bytes: Vec<u8>,
    pub revision: u64,
    pub sha256: Sha256Digest,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WatchEventKind {
    Created,
    Modified,
    Renamed,
    Deleted,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WatchEvent {
    pub op_seq: u64,
    pub relative_path: String,
    pub kind: WatchEventKind,
    pub revision: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum FileSyncOperation {
    Create {
        relative_path: String,
        op_seq: u64,
        bytes: Vec<u8>,
        sha256: Sha256Digest,
    },
    Update {
        relative_path: String,
        op_seq: u64,
        expected_revision: u64,
        bytes: Vec<u8>,
        sha256: Sha256Digest,
    },
    Rename {
        from_path: String,
        to_path: String,
        op_seq: u64,
        expected_revision: u64,
    },
    Delete {
        relative_path: String,
        op_seq: u64,
        expected_revision: u64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSyncOutcome {
    pub op_seq: u64,
    pub revision: u64,
    pub high_water_seq: u64,
    pub deduplicated: bool,
}

#[derive(Debug, Clone)]
pub struct ChunkedUploadState {
    pub upload_id: Uuid,
    pub relative_path: String,
    pub expected_revision: Option<u64>,
    pub expected_sha256: Sha256Digest,
    pub buffer: Vec<u8>,
    pub next_chunk_index: u32,
}

struct SyncInternal {
    revisions: HashMap<String, u64>,
    acked_ops: HashMap<u64, FileSyncOutcome>,
    watch_queue: VecDeque<WatchEvent>,
    uploads: HashMap<Uuid, ChunkedUploadState>,
}

pub struct FileSyncStore {
    root_canonical: PathBuf,
    max_file_bytes: usize,
    watch_capacity: usize,
    high_water_seq: AtomicU64,
    frozen: AtomicBool,
    state: Mutex<SyncInternal>,
}

impl FileSyncStore {
    pub fn new(
        root: PathBuf,
        max_file_bytes: usize,
        watch_capacity: usize,
    ) -> Result<Self, FileSyncError> {
        fs::create_dir_all(&root).map_err(|e| FileSyncError::Io(e.to_string()))?;
        let root_canonical =
            fs::canonicalize(&root).map_err(|e| FileSyncError::Io(e.to_string()))?;
        Ok(Self {
            root_canonical,
            max_file_bytes,
            watch_capacity: watch_capacity.max(1),
            high_water_seq: AtomicU64::new(0),
            frozen: AtomicBool::new(false),
            state: Mutex::new(SyncInternal {
                revisions: HashMap::new(),
                acked_ops: HashMap::new(),
                watch_queue: VecDeque::new(),
                uploads: HashMap::new(),
            }),
        })
    }

    #[must_use]
    pub fn high_water_seq(&self) -> u64 {
        self.high_water_seq.load(Ordering::SeqCst)
    }

    pub fn freeze(&self) -> Result<u64, FileSyncError> {
        self.frozen.store(true, Ordering::SeqCst);
        Ok(self.high_water_seq())
    }

    fn validate_path_contained(&self, raw: &str) -> Result<(String, PathBuf), FileSyncError> {
        let rel = normalize_workspace_relative_path(raw)
            .map_err(|_| FileSyncError::UnsafePath(raw.to_string()))?;

        // Check every existing ancestor and target for symlinks escaping workspace root.
        let mut cursor = self.root_canonical.clone();
        for comp in rel.components() {
            if let Component::Normal(seg) = comp {
                cursor.push(seg);
                if let Ok(meta) = fs::symlink_metadata(&cursor) {
                    if meta.file_type().is_symlink() {
                        let resolved = fs::canonicalize(&cursor)
                            .map_err(|_| FileSyncError::UnsafePath(raw.to_string()))?;
                        if !resolved.starts_with(&self.root_canonical) {
                            return Err(FileSyncError::UnsafePath(raw.to_string()));
                        }
                    }
                    // Reject sockets, FIFOs, block/char devices
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::FileTypeExt;
                        let ft = meta.file_type();
                        if ft.is_socket()
                            || ft.is_fifo()
                            || ft.is_block_device()
                            || ft.is_char_device()
                        {
                            return Err(FileSyncError::UnsafePath(
                                "special files (sockets/devices/pipes) are disallowed".to_string(),
                            ));
                        }
                    }
                }
            }
        }

        let clean_str = rel.to_string_lossy().replace('\\', "/");
        Ok((clean_str, self.root_canonical.join(rel)))
    }

    pub fn apply(&self, op: FileSyncOperation) -> Result<FileSyncOutcome, FileSyncError> {
        if self.frozen.load(Ordering::SeqCst) {
            return Err(FileSyncError::Frozen(self.high_water_seq()));
        }

        let op_seq = match &op {
            FileSyncOperation::Create { op_seq, .. }
            | FileSyncOperation::Update { op_seq, .. }
            | FileSyncOperation::Rename { op_seq, .. }
            | FileSyncOperation::Delete { op_seq, .. } => *op_seq,
        };

        let mut guard = self
            .state
            .lock()
            .map_err(|_| FileSyncError::Io("state lock poisoned".to_string()))?;

        // Idempotent replay of already acknowledged op_seq
        if let Some(prev) = guard.acked_ops.get(&op_seq) {
            return Ok(FileSyncOutcome {
                deduplicated: true,
                ..prev.clone()
            });
        }

        let current_hwm = self.high_water_seq.load(Ordering::SeqCst);
        if op_seq <= current_hwm {
            return Err(FileSyncError::OutOfOrderSequence {
                seq: op_seq,
                last_acked: current_hwm,
            });
        }

        let outcome = match op {
            FileSyncOperation::Create {
                relative_path,
                op_seq,
                bytes,
                sha256,
            } => {
                let (key, full_path) = self.validate_path_contained(&relative_path)?;
                Self::verify_payload(&bytes, &sha256, self.max_file_bytes)?;
                if guard.revisions.contains_key(&key) || full_path.exists() {
                    let cur = *guard.revisions.get(&key).unwrap_or(&1);
                    return Err(FileSyncError::VersionConflict {
                        path: key,
                        expected: 0,
                        current: cur,
                    });
                }
                self.atomic_write(&full_path, &bytes)?;
                guard.revisions.insert(key.clone(), 1);
                self.push_watch(&mut guard, op_seq, key, WatchEventKind::Created, 1);
                FileSyncOutcome {
                    op_seq,
                    revision: 1,
                    high_water_seq: op_seq,
                    deduplicated: false,
                }
            }
            FileSyncOperation::Update {
                relative_path,
                op_seq,
                expected_revision,
                bytes,
                sha256,
            } => {
                let (key, full_path) = self.validate_path_contained(&relative_path)?;
                Self::verify_payload(&bytes, &sha256, self.max_file_bytes)?;
                let current_rev = *guard
                    .revisions
                    .get(&key)
                    .ok_or_else(|| FileSyncError::NotFound(key.clone()))?;
                if current_rev != expected_revision {
                    return Err(FileSyncError::VersionConflict {
                        path: key,
                        expected: expected_revision,
                        current: current_rev,
                    });
                }
                self.atomic_write(&full_path, &bytes)?;
                let next_rev = current_rev + 1;
                guard.revisions.insert(key.clone(), next_rev);
                self.push_watch(&mut guard, op_seq, key, WatchEventKind::Modified, next_rev);
                FileSyncOutcome {
                    op_seq,
                    revision: next_rev,
                    high_water_seq: op_seq,
                    deduplicated: false,
                }
            }
            FileSyncOperation::Rename {
                from_path,
                to_path,
                op_seq,
                expected_revision,
            } => {
                let (from_key, from_full) = self.validate_path_contained(&from_path)?;
                let (to_key, to_full) = self.validate_path_contained(&to_path)?;
                let current_rev = *guard
                    .revisions
                    .get(&from_key)
                    .ok_or_else(|| FileSyncError::NotFound(from_key.clone()))?;
                if current_rev != expected_revision {
                    return Err(FileSyncError::VersionConflict {
                        path: from_key,
                        expected: expected_revision,
                        current: current_rev,
                    });
                }
                if let Some(parent) = to_full.parent() {
                    fs::create_dir_all(parent).map_err(|e| FileSyncError::Io(e.to_string()))?;
                }
                fs::rename(&from_full, &to_full).map_err(|e| FileSyncError::Io(e.to_string()))?;
                guard.revisions.remove(&from_key);
                let next_rev = current_rev + 1;
                guard.revisions.insert(to_key.clone(), next_rev);
                self.push_watch(
                    &mut guard,
                    op_seq,
                    to_key,
                    WatchEventKind::Renamed,
                    next_rev,
                );
                FileSyncOutcome {
                    op_seq,
                    revision: next_rev,
                    high_water_seq: op_seq,
                    deduplicated: false,
                }
            }
            FileSyncOperation::Delete {
                relative_path,
                op_seq,
                expected_revision,
            } => {
                let (key, full_path) = self.validate_path_contained(&relative_path)?;
                let current_rev = *guard
                    .revisions
                    .get(&key)
                    .ok_or_else(|| FileSyncError::NotFound(key.clone()))?;
                if current_rev != expected_revision {
                    return Err(FileSyncError::VersionConflict {
                        path: key,
                        expected: expected_revision,
                        current: current_rev,
                    });
                }
                if full_path.exists() {
                    fs::remove_file(&full_path).map_err(|e| FileSyncError::Io(e.to_string()))?;
                }
                guard.revisions.remove(&key);
                self.push_watch(
                    &mut guard,
                    op_seq,
                    key,
                    WatchEventKind::Deleted,
                    current_rev,
                );
                FileSyncOutcome {
                    op_seq,
                    revision: current_rev,
                    high_water_seq: op_seq,
                    deduplicated: false,
                }
            }
        };

        self.high_water_seq.store(op_seq, Ordering::SeqCst);
        guard.acked_ops.insert(op_seq, outcome.clone());
        Ok(outcome)
    }

    pub fn begin_chunked_upload(
        &self,
        relative_path: String,
        expected_revision: Option<u64>,
        expected_sha256: Sha256Digest,
    ) -> Result<Uuid, FileSyncError> {
        if self.frozen.load(Ordering::SeqCst) {
            return Err(FileSyncError::Frozen(self.high_water_seq()));
        }
        let (clean_key, _) = self.validate_path_contained(&relative_path)?;
        let upload_id = Uuid::new_v4();
        let mut guard = self
            .state
            .lock()
            .map_err(|_| FileSyncError::Io("state lock poisoned".to_string()))?;
        guard.uploads.insert(
            upload_id,
            ChunkedUploadState {
                upload_id,
                relative_path: clean_key,
                expected_revision,
                expected_sha256,
                buffer: Vec::new(),
                next_chunk_index: 0,
            },
        );
        Ok(upload_id)
    }

    pub fn append_upload_chunk(
        &self,
        upload_id: Uuid,
        chunk_index: u32,
        chunk: &[u8],
    ) -> Result<(), FileSyncError> {
        if self.frozen.load(Ordering::SeqCst) {
            return Err(FileSyncError::Frozen(self.high_water_seq()));
        }
        let mut guard = self
            .state
            .lock()
            .map_err(|_| FileSyncError::Io("state lock poisoned".to_string()))?;
        let state = guard
            .uploads
            .get_mut(&upload_id)
            .ok_or_else(|| FileSyncError::InvalidUpload(upload_id.to_string()))?;
        if chunk_index < state.next_chunk_index {
            // Idempotent retry of already received chunk
            return Ok(());
        }
        if chunk_index != state.next_chunk_index {
            return Err(FileSyncError::InvalidUpload(format!(
                "expected chunk {}, got {}",
                state.next_chunk_index, chunk_index
            )));
        }
        let new_len = state.buffer.len().saturating_add(chunk.len());
        if new_len > self.max_file_bytes {
            return Err(FileSyncError::FileTooLarge {
                size: new_len,
                max: self.max_file_bytes,
            });
        }
        state.buffer.extend_from_slice(chunk);
        state.next_chunk_index += 1;
        Ok(())
    }

    pub fn commit_chunked_upload(
        &self,
        upload_id: Uuid,
        op_seq: u64,
    ) -> Result<FileSyncOutcome, FileSyncError> {
        let upload = {
            let mut guard = self
                .state
                .lock()
                .map_err(|_| FileSyncError::Io("state lock poisoned".to_string()))?;
            guard
                .uploads
                .remove(&upload_id)
                .ok_or_else(|| FileSyncError::InvalidUpload(upload_id.to_string()))?
        };
        let op = match upload.expected_revision {
            Some(rev) => FileSyncOperation::Update {
                relative_path: upload.relative_path,
                op_seq,
                expected_revision: rev,
                bytes: upload.buffer,
                sha256: upload.expected_sha256,
            },
            None => FileSyncOperation::Create {
                relative_path: upload.relative_path,
                op_seq,
                bytes: upload.buffer,
                sha256: upload.expected_sha256,
            },
        };
        self.apply(op)
    }

    pub fn read(&self, raw_path: &str) -> Result<FileReadResult, FileSyncError> {
        let (key, full_path) = self.validate_path_contained(raw_path)?;
        let bytes = fs::read(&full_path).map_err(|_| FileSyncError::NotFound(key.clone()))?;
        let rev = self
            .state
            .lock()
            .map_err(|_| FileSyncError::Io("lock poisoned".to_string()))?
            .revisions
            .get(&key)
            .copied()
            .unwrap_or(1);
        Ok(FileReadResult {
            relative_path: key,
            sha256: sha256_digest(&bytes),
            bytes,
            revision: rev,
        })
    }

    pub fn list_all_sorted(&self) -> Result<Vec<FileEntry>, FileSyncError> {
        let guard = self
            .state
            .lock()
            .map_err(|_| FileSyncError::Io("lock poisoned".to_string()))?;
        let mut out = Vec::new();
        for (path, rev) in &guard.revisions {
            let full = self.root_canonical.join(path);
            let size = fs::metadata(&full).map(|m| m.len()).unwrap_or(0);
            out.push(FileEntry {
                relative_path: path.clone(),
                is_dir: false,
                size_bytes: size,
                revision: *rev,
            });
        }
        out.sort_by(|a, b| a.relative_path.cmp(&b.relative_path));
        Ok(out)
    }

    pub fn drain_watch_events_since(
        &self,
        since_seq: u64,
    ) -> Result<Vec<WatchEvent>, FileSyncError> {
        let guard = self
            .state
            .lock()
            .map_err(|_| FileSyncError::Io("lock poisoned".to_string()))?;
        Ok(guard
            .watch_queue
            .iter()
            .filter(|e| e.op_seq > since_seq)
            .cloned()
            .collect())
    }

    fn verify_payload(
        bytes: &[u8],
        expected: &Sha256Digest,
        max_bytes: usize,
    ) -> Result<(), FileSyncError> {
        if bytes.len() > max_bytes {
            return Err(FileSyncError::FileTooLarge {
                size: bytes.len(),
                max: max_bytes,
            });
        }
        if &sha256_digest(bytes) != expected {
            return Err(FileSyncError::ChecksumMismatch);
        }
        Ok(())
    }

    fn atomic_write(&self, target: &Path, bytes: &[u8]) -> Result<(), FileSyncError> {
        let parent = target
            .parent()
            .ok_or_else(|| FileSyncError::Io("missing parent directory".to_string()))?;
        fs::create_dir_all(parent).map_err(|e| FileSyncError::Io(e.to_string()))?;

        let tmp_path = parent.join(format!(".tmp-{}", Uuid::new_v4()));
        {
            let mut file = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&tmp_path)
                .map_err(|e| FileSyncError::Io(e.to_string()))?;
            file.write_all(bytes)
                .map_err(|e| FileSyncError::Io(e.to_string()))?;
            file.sync_all()
                .map_err(|e| FileSyncError::Io(e.to_string()))?;
        }
        fs::rename(&tmp_path, target).map_err(|e| FileSyncError::Io(e.to_string()))?;
        Ok(())
    }

    pub fn sync_from_disk(&self) -> Result<(), FileSyncError> {
        let mut discovered = Vec::new();
        Self::walk_disk_files(&self.root_canonical, &self.root_canonical, &mut discovered)
            .map_err(|e| FileSyncError::Io(e.to_string()))?;

        let mut guard = self
            .state
            .lock()
            .map_err(|_| FileSyncError::Io("lock poisoned".to_string()))?;
        let discovered_set: std::collections::HashSet<String> = discovered.into_iter().collect();
        guard.revisions.retain(|k, _| discovered_set.contains(k));
        for rel in discovered_set {
            guard.revisions.entry(rel).or_insert(1);
        }
        Ok(())
    }

    fn walk_disk_files(base: &Path, dir: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if name_str == "node_modules"
                || name_str == ".git"
                || name_str.starts_with(".tmp-")
                || name_str == ".DS_Store"
                || name_str == ".ws_meta.json"
                || is_binary_runtime_artifact(&name_str)
            {
                continue;
            }
            if entry.file_type()?.is_symlink() {
                continue;
            }
            if path.is_dir() {
                Self::walk_disk_files(base, &path, out)?;
            } else if let Ok(rel) = path.strip_prefix(base) {
                out.push(rel.to_string_lossy().replace('\\', "/"));
            }
        }
        Ok(())
    }

    fn push_watch(
        &self,
        guard: &mut SyncInternal,
        op_seq: u64,
        relative_path: String,
        kind: WatchEventKind,
        revision: u64,
    ) {
        // Coalesce pending events for the same path when queue already holds an older update.
        if let Some(existing) = guard
            .watch_queue
            .iter_mut()
            .rev()
            .find(|e| e.relative_path == relative_path)
        {
            existing.op_seq = op_seq;
            existing.kind = kind;
            existing.revision = revision;
            return;
        }
        if guard.watch_queue.len() >= self.watch_capacity {
            guard.watch_queue.pop_front();
        }
        guard.watch_queue.push_back(WatchEvent {
            op_seq,
            relative_path,
            kind,
            revision,
        });
    }
}

#[must_use]
pub fn sha256_digest(bytes: &[u8]) -> Sha256Digest {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let sum = hasher.finalize();
    let hex: String = sum.iter().map(|b| format!("{b:02x}")).collect();
    Sha256Digest::parse(format!("sha256:{hex}")).unwrap_or_else(|_| unreachable!())
}

fn is_binary_runtime_artifact(name: &str) -> bool {
    name.ends_with(".sqlite")
        || name.ends_with(".sqlite-wal")
        || name.ends_with(".sqlite-shm")
        || name.ends_with(".sqlite-journal")
        || name.ends_with(".db")
        || name.ends_with(".db-wal")
        || name.ends_with(".db-shm")
        || name.ends_with(".db-journal")
}

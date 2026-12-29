use std::{
    collections::BTreeMap,
    io::{Cursor, Read},
    path::PathBuf,
};

use platform_security::normalize_workspace_relative_path;
use platform_types::Sha256Digest;
use sha2::{Digest, Sha256};
use thiserror::Error;
use zip::ZipArchive;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArchiveLimits {
    pub max_files: usize,
    pub max_single_file_bytes: u64,
    pub max_total_uncompressed_bytes: u64,
    pub max_compression_ratio: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_files: 5_000,
            max_single_file_bytes: 10 * 1024 * 1024,
            max_total_uncompressed_bytes: 128 * 1024 * 1024,
            max_compression_ratio: 50,
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum UnpackError {
    #[error("malformed archive: {0}")]
    MalformedArchive(String),
    #[error("unsafe path in archive: {0}")]
    UnsafePath(String),
    #[error("symlink not permitted in repository archive: {0}")]
    SymlinkRejected(String),
    #[error("file count limit exceeded (max {max})")]
    TooManyFiles { max: usize },
    #[error("file '{path}' exceeds max size ({max} bytes)")]
    FileTooLarge { path: String, max: u64 },
    #[error("archive exceeds total uncompressed size limit ({max} bytes)")]
    TotalSizeExceeded { max: u64 },
    #[error("suspected decompression bomb (ratio > {max_ratio}x)")]
    DecompressionBomb { max_ratio: u64 },
    #[error("archive digest mismatch: expected {expected}, actual {actual}")]
    DigestMismatch { expected: String, actual: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnpackedFile {
    pub relative_path: PathBuf,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnpackedRepo {
    pub archive_digest: Sha256Digest,
    pub files: BTreeMap<PathBuf, Vec<u8>>,
}

pub struct SafeUnpacker;

impl SafeUnpacker {
    pub fn unpack_zip(
        archive_bytes: &[u8],
        expected_digest: Option<&Sha256Digest>,
        limits: ArchiveLimits,
    ) -> Result<UnpackedRepo, UnpackError> {
        let actual_digest = compute_sha256_digest(archive_bytes);
        if let Some(expected) = expected_digest
            && expected != &actual_digest
        {
            return Err(UnpackError::DigestMismatch {
                expected: expected.to_string(),
                actual: actual_digest.to_string(),
            });
        }

        let reader = Cursor::new(archive_bytes);
        let mut archive =
            ZipArchive::new(reader).map_err(|e| UnpackError::MalformedArchive(e.to_string()))?;

        if archive.len() > limits.max_files {
            return Err(UnpackError::TooManyFiles {
                max: limits.max_files,
            });
        }

        let mut files = BTreeMap::new();
        let mut total_uncompressed: u64 = 0;

        for idx in 0..archive.len() {
            let mut entry = archive
                .by_index(idx)
                .map_err(|e| UnpackError::MalformedArchive(e.to_string()))?;

            if entry.is_symlink() {
                return Err(UnpackError::SymlinkRejected(entry.name().to_string()));
            }
            if entry.is_dir() {
                // Still validate directory name against traversal
                let raw_dir = entry.name().trim_end_matches('/');
                if !raw_dir.is_empty() {
                    normalize_workspace_relative_path(raw_dir)
                        .map_err(|_| UnpackError::UnsafePath(entry.name().to_string()))?;
                }
                continue;
            }

            // Also check Unix mode bits for symlink (0o120000) in case ZIP creator encoded it there
            if let Some(mode) = entry.unix_mode()
                && (mode & 0o170000) == 0o120000
            {
                return Err(UnpackError::SymlinkRejected(entry.name().to_string()));
            }

            let rel_path = normalize_workspace_relative_path(entry.name())
                .map_err(|_| UnpackError::UnsafePath(entry.name().to_string()))?;

            if entry.size() > limits.max_single_file_bytes {
                return Err(UnpackError::FileTooLarge {
                    path: entry.name().to_string(),
                    max: limits.max_single_file_bytes,
                });
            }

            let compressed = entry.compressed_size().max(1);
            if entry.size() / compressed > limits.max_compression_ratio && entry.size() > 4096 {
                return Err(UnpackError::DecompressionBomb {
                    max_ratio: limits.max_compression_ratio,
                });
            }

            // Read bounded bytes regardless of untrusted ZIP header `entry.size()`
            let cap = usize::try_from(limits.max_single_file_bytes).unwrap_or(usize::MAX);
            let mut buf = Vec::new();
            let mut limited = (&mut entry).take(limits.max_single_file_bytes + 1);
            limited
                .read_to_end(&mut buf)
                .map_err(|e| UnpackError::MalformedArchive(e.to_string()))?;
            if buf.len() > cap {
                return Err(UnpackError::FileTooLarge {
                    path: rel_path.display().to_string(),
                    max: limits.max_single_file_bytes,
                });
            }

            let read_len = u64::try_from(buf.len()).unwrap_or(u64::MAX);
            if read_len / compressed > limits.max_compression_ratio && read_len > 4096 {
                return Err(UnpackError::DecompressionBomb {
                    max_ratio: limits.max_compression_ratio,
                });
            }

            total_uncompressed =
                total_uncompressed
                    .checked_add(read_len)
                    .ok_or(UnpackError::TotalSizeExceeded {
                        max: limits.max_total_uncompressed_bytes,
                    })?;
            if total_uncompressed > limits.max_total_uncompressed_bytes {
                return Err(UnpackError::TotalSizeExceeded {
                    max: limits.max_total_uncompressed_bytes,
                });
            }

            files.insert(rel_path, buf);
        }

        Ok(UnpackedRepo {
            archive_digest: actual_digest,
            files,
        })
    }
}

#[must_use]
pub fn compute_sha256_digest(bytes: &[u8]) -> Sha256Digest {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    let sum = hasher.finalize();
    let hex: String = sum.iter().map(|b| format!("{b:02x}")).collect();
    // Safe invariant: SHA-256 produces 64 lowercase hex digits.
    Sha256Digest::parse(format!("sha256:{hex}")).unwrap_or_else(|_| {
        // Unreachable fallback satisfying no-unwrap policy.
        Sha256Digest::parse(format!("sha256:{}", "0".repeat(64))).unwrap_or_else(|_| unreachable!())
    })
}

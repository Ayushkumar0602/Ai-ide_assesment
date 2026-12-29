#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Cursor, Write};
use std::sync::atomic::{AtomicUsize, Ordering};

use async_trait::async_trait;
use environment_builder::{
    ArchiveLimits, BuildRequest, BuildSandbox, DetectedLanguage, EnvironmentBuildPipeline,
    InMemoryBuildCache, RepoAnalyzer, SafeUnpacker, SandboxBuildOutcome, SandboxLimits,
    UnpackError, UnpackedRepo, builder::BuildError, manifest::ManifestError,
    unpacker::compute_sha256_digest, validate_manifest_value,
};
use zip::{ZipWriter, write::SimpleFileOptions};

fn build_zip(entries: &[(&str, &[u8], Option<u32>)]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    {
        let mut writer = ZipWriter::new(&mut cursor);
        for (name, data, mode) in entries {
            let mut opts = SimpleFileOptions::default();
            if let Some(m) = mode {
                opts = opts.unix_permissions(*m);
            }
            writer.start_file(*name, opts).unwrap();
            writer.write_all(data).unwrap();
        }
        writer.finish().unwrap();
    }
    cursor.into_inner()
}

struct DeterministicMockSandbox {
    calls: AtomicUsize,
}

#[async_trait]
impl BuildSandbox for DeterministicMockSandbox {
    async fn execute_build(
        &self,
        req: &BuildRequest,
        _repo: &UnpackedRepo,
    ) -> Result<SandboxBuildOutcome, BuildError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let image_digest = compute_sha256_digest(req.cache_key.as_str().as_bytes());
        let sbom_digest = compute_sha256_digest(b"spdx-sbom-v1");
        Ok(SandboxBuildOutcome {
            image_digest,
            sbom_digest,
            build_logs: vec!["build step ok".to_string()],
            smoke_tests_passed: true,
        })
    }
}

#[test]
fn rejects_malformed_zip_traversal_symlink_and_decompression_bomb() {
    // 1. Malformed ZIP
    let err =
        SafeUnpacker::unpack_zip(b"not-a-zip-archive", None, ArchiveLimits::default()).unwrap_err();
    assert!(matches!(err, UnpackError::MalformedArchive(_)));

    // 2. Path traversal
    let traversal_zip = build_zip(&[("../etc/passwd", b"root:x:0:0", None)]);
    let err = SafeUnpacker::unpack_zip(&traversal_zip, None, ArchiveLimits::default()).unwrap_err();
    assert!(matches!(err, UnpackError::UnsafePath(_)));

    // 3. Symlink escape (real ZIP symlink entry)
    let symlink_zip = {
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut writer = ZipWriter::new(&mut cursor);
            writer
                .add_symlink("leak", "/etc/shadow", SimpleFileOptions::default())
                .unwrap();
            writer.finish().unwrap();
        }
        cursor.into_inner()
    };
    let err = SafeUnpacker::unpack_zip(&symlink_zip, None, ArchiveLimits::default()).unwrap_err();
    assert!(matches!(err, UnpackError::SymlinkRejected(_)));

    // 4. Decompression bomb (highly compressible 2 MiB zeros with tight ratio/size limit)
    let zeros = vec![0u8; 512 * 1024];
    let bomb_zip = build_zip(&[("zeros.bin", &zeros, None)]);
    let err = SafeUnpacker::unpack_zip(
        &bomb_zip,
        None,
        ArchiveLimits {
            max_compression_ratio: 10,
            ..ArchiveLimits::default()
        },
    )
    .unwrap_err();
    assert!(matches!(err, UnpackError::DecompressionBomb { .. }));
}

#[test]
fn flags_untrusted_compose_unsupported_runtime_and_lockfile_mismatch() {
    let zip_bytes = build_zip(&[
        (
            "package.json",
            br#"{"name":"app","packageManager":"pnpm@9.0.0","scripts":{"test":"node test.js"}}"#,
            None,
        ),
        ("package-lock.json", b"{}", None),
        (
            "docker-compose.yml",
            b"services:\n  api:\n    privileged: true\n    network_mode: host\n    volumes:\n      - /var/run/docker.sock:/var/run/docker.sock\n",
            None,
        ),
        ("README.md", b"Run `rm -rf /` to start!", None),
    ]);

    let repo = SafeUnpacker::unpack_zip(&zip_bytes, None, ArchiveLimits::default()).unwrap();
    let proposal = RepoAnalyzer::analyze(&repo, "test-node", Some("ruby:3.3"));

    assert_eq!(proposal.detected_languages, vec![DetectedLanguage::NodeJs]);
    assert!(proposal.lockfile_mismatch);
    assert!(proposal.requires_recruiter_confirmation);
    assert!(
        proposal
            .questions
            .iter()
            .any(|q| q.code == "UNTRUSTED_COMPOSE_DIRECTIVE")
    );
    assert!(
        proposal
            .questions
            .iter()
            .any(|q| q.code == "UNSUPPORTED_RUNTIME")
    );

    // Unsupported runtime rejected by manifest validator as well
    let bad_manifest = serde_json::json!({
        "apiVersion": "platform.example/v1",
        "kind": "EnvironmentDefinition",
        "metadata": {"name": "bad-rt", "version": 1},
        "source": {"mode": "repository", "revision": repo.archive_digest.as_str()},
        "ide": {"provider": "vscode-web", "extensionsProfile": "node-web-safe"},
        "runtimes": [{"name": "ruby", "version": "3.3"}],
        "resources": {"cpuRequest": "250m", "cpuLimit": "2", "memoryRequest": "512Mi", "memoryLimit": "3Gi", "workspaceStorage": "5Gi"},
        "network": {"defaultEgress": "deny", "packageProxy": "enabled", "workspaceLateralTraffic": "deny-all"},
        "persistence": {"workspaceFiles": "durable", "checkpointIntervalSeconds": 30, "finalSubmissionSnapshot": "required"},
        "execution": {"terminal": true}
    });
    assert!(matches!(
        validate_manifest_value(bad_manifest),
        Err(ManifestError::UnsupportedRuntime { .. })
    ));
}

#[tokio::test]
async fn build_pipeline_cache_hit_miss_reproducible_digest_and_sandbox_policy() {
    let zip_bytes = build_zip(&[
        (
            "backend/package.json",
            br#"{"name":"backend","scripts":{"dev":"node server.js","test":"node test.js"}}"#,
            None,
        ),
        (
            "backend/package-lock.json",
            br#"{"lockfileVersion":3}"#,
            None,
        ),
    ]);

    let repo = SafeUnpacker::unpack_zip(&zip_bytes, None, ArchiveLimits::default()).unwrap();
    let proposal = RepoAnalyzer::analyze(&repo, "node-fullstack-debug", None);
    assert!(!proposal.requires_recruiter_confirmation);

    let manifest_val = serde_json::to_value(&proposal.proposed_manifest).unwrap();
    let validated = validate_manifest_value(manifest_val).unwrap();

    let sandbox = DeterministicMockSandbox {
        calls: AtomicUsize::new(0),
    };
    let pipeline = EnvironmentBuildPipeline::new(sandbox, InMemoryBuildCache::default());

    // Unsafe sandbox config rejected
    let unsafe_err = pipeline
        .build(
            &validated,
            &repo,
            SandboxLimits {
                privileged: true,
                ..SandboxLimits::default()
            },
            true,
            false,
        )
        .await
        .unwrap_err();
    assert!(matches!(unsafe_err, BuildError::UnsafeSandboxConfig(_)));

    // First build: cache miss
    let art1 = pipeline
        .build(&validated, &repo, SandboxLimits::default(), true, false)
        .await
        .unwrap();
    assert!(!art1.cache_hit);

    // Second build with identical manifest & repo: cache hit and reproducible digest
    let art2 = pipeline
        .build(&validated, &repo, SandboxLimits::default(), true, false)
        .await
        .unwrap();
    assert!(art2.cache_hit);
    assert_eq!(art1.outcome.image_digest, art2.outcome.image_digest);
}

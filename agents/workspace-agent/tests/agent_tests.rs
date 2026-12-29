#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{fs, time::Duration};

use chrono::Utc;
use platform_security::{ActorRole, AuthContext};
use platform_types::{CandidateId, IdempotencyKey, OrganizationId, RuntimeId, WorkspaceId};
use workspace_agent::{
    AgentError, FileSyncError, FileSyncOperation, ProcessLimits, ProcessManagerError, ProcessState,
    PtyError, RegisteredPort, WorkspaceAgent,
    file_sync::sha256_digest,
    lsp_dap::{ApprovedToolProfile, LanguageToolKind, LspDapError, LspDapManager},
};

fn make_agent(
    dir: &std::path::Path,
    limits: ProcessLimits,
) -> (WorkspaceAgent, OrganizationId, CandidateId) {
    let org = OrganizationId::new_v4();
    let cand = CandidateId::new_v4();
    let ws = WorkspaceId::new_v4();
    let rt = RuntimeId::new_v4();
    let agent = WorkspaceAgent::new(ws, org, cand, rt, dir.to_path_buf(), limits).unwrap();
    (agent, org, cand)
}

fn temp_dir(name: &str) -> std::path::PathBuf {
    let path =
        std::env::temp_dir().join(format!("ws-agent-test-{}-{}", name, uuid::Uuid::new_v4()));
    fs::create_dir_all(&path).unwrap();
    path
}

#[test]
fn file_sync_path_traversal_symlink_conflict_chunked_and_finalize_freeze() {
    let root = temp_dir("filesync");
    let outside = temp_dir("outside");
    let outside_secret = outside.join("secret.txt");
    fs::write(&outside_secret, b"top-secret").unwrap();

    let (agent, org, cand_a) = make_agent(&root, ProcessLimits::default());

    // Cross-candidate authorization rejected
    let cand_b = CandidateId::new_v4();
    let auth_b = AuthContext {
        actor_id: cand_b.as_uuid(),
        organization_id: org,
        role: ActorRole::Candidate,
        candidate_id: Some(cand_b),
        bound_workspace_id: None,
    };
    assert!(matches!(
        agent.authorize(&auth_b),
        Err(AgentError::Security(_))
    ));

    let auth_a = AuthContext {
        actor_id: cand_a.as_uuid(),
        organization_id: org,
        role: ActorRole::Candidate,
        candidate_id: Some(cand_a),
        bound_workspace_id: Some(agent.workspace_id),
    };
    assert!(agent.authorize(&auth_a).is_ok());

    // 1. Path traversal rejected
    let bytes = b"console.log(1);".to_vec();
    let err = agent
        .files
        .apply(FileSyncOperation::Create {
            relative_path: "../escape.js".to_string(),
            op_seq: 1,
            bytes: bytes.clone(),
            sha256: sha256_digest(&bytes),
        })
        .unwrap_err();
    assert!(matches!(err, FileSyncError::UnsafePath(_)));

    // 2. Symlink escape rejected
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside_secret, root.join("symlink_leak.txt")).unwrap();
        let err = agent.files.read("symlink_leak.txt").unwrap_err();
        assert!(matches!(err, FileSyncError::UnsafePath(_)));
    }

    // 3. Create + duplicate idempotent op_seq + out-of-order op_seq + conflict
    let o1 = agent
        .files
        .apply(FileSyncOperation::Create {
            relative_path: "src/index.js".to_string(),
            op_seq: 1,
            bytes: bytes.clone(),
            sha256: sha256_digest(&bytes),
        })
        .unwrap();
    assert_eq!(o1.revision, 1);
    assert!(!o1.deduplicated);

    let o1_dup = agent
        .files
        .apply(FileSyncOperation::Create {
            relative_path: "src/index.js".to_string(),
            op_seq: 1,
            bytes: bytes.clone(),
            sha256: sha256_digest(&bytes),
        })
        .unwrap();
    assert!(o1_dup.deduplicated);

    // Update with op_seq=2
    let updated_bytes = b"console.log(2);".to_vec();
    let o2 = agent
        .files
        .apply(FileSyncOperation::Update {
            relative_path: "src/index.js".to_string(),
            op_seq: 2,
            expected_revision: 1,
            bytes: updated_bytes.clone(),
            sha256: sha256_digest(&updated_bytes),
        })
        .unwrap();
    assert_eq!(o2.revision, 2);

    // Stale expected_revision conflict
    let conflict = agent
        .files
        .apply(FileSyncOperation::Update {
            relative_path: "src/index.js".to_string(),
            op_seq: 3,
            expected_revision: 1,
            bytes: updated_bytes.clone(),
            sha256: sha256_digest(&updated_bytes),
        })
        .unwrap_err();
    assert!(matches!(
        conflict,
        FileSyncError::VersionConflict {
            expected: 1,
            current: 2,
            ..
        }
    ));

    // Coalesced watch events
    let events = agent.files.drain_watch_events_since(0).unwrap();
    assert_eq!(events.len(), 1);
    assert_eq!(events[0].revision, 2);

    // 4. Chunked resumable upload
    let big_payload = vec![b'x'; 8192];
    let upload_id = agent
        .files
        .begin_chunked_upload(
            "assets/data.bin".to_string(),
            None,
            sha256_digest(&big_payload),
        )
        .unwrap();
    agent
        .files
        .append_upload_chunk(upload_id, 0, &big_payload[..4096])
        .unwrap();
    // Duplicate chunk 0 retry is idempotent
    agent
        .files
        .append_upload_chunk(upload_id, 0, &big_payload[..4096])
        .unwrap();
    agent
        .files
        .append_upload_chunk(upload_id, 1, &big_payload[4096..])
        .unwrap();
    let o3 = agent.files.commit_chunked_upload(upload_id, 3).unwrap();
    assert_eq!(o3.revision, 1);

    // 5. Finalization freeze barrier rejects subsequent mutations
    let ckpt = agent
        .freeze_and_checkpoint(IdempotencyKey::parse("ckpt-final-001").unwrap())
        .unwrap();
    assert_eq!(ckpt.high_water_seq, 3);
    assert_eq!(ckpt.file_count, 2);

    let frozen_err = agent
        .files
        .apply(FileSyncOperation::Delete {
            relative_path: "src/index.js".to_string(),
            op_seq: 4,
            expected_revision: 2,
        })
        .unwrap_err();
    assert!(matches!(frozen_err, FileSyncError::Frozen(3)));

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&outside);
}

#[tokio::test]
async fn process_manager_enforces_allowlist_quotas_bounded_output_and_cancellation() {
    let root = temp_dir("proc");
    let limits = ProcessLimits {
        max_concurrent_processes: 2,
        max_output_lines: 10,
        default_timeout: Duration::from_secs(5),
        allowed_programs: vec!["sh".to_string(), "sleep".to_string()],
    };
    let (agent, _, _) = make_agent(&root, limits);

    // Unallowlisted program rejected
    assert!(matches!(
        agent.processes.start_process("rm", vec![], None, None),
        Err(ProcessManagerError::ProgramNotAllowed(_))
    ));

    // Quota limits concurrent processes to 2
    let p1 = agent
        .processes
        .start_process("sleep", vec!["10".to_string()], None, None)
        .unwrap();
    let p2 = agent
        .processes
        .start_process("sleep", vec!["10".to_string()], None, None)
        .unwrap();
    assert!(matches!(
        agent
            .processes
            .start_process("sleep", vec!["10".to_string()], None, None),
        Err(ProcessManagerError::QuotaExceeded { max: 2 })
    ));

    agent.processes.stop_process(p1).await.unwrap();
    agent.processes.stop_process(p2).await.unwrap();
    assert_eq!(
        agent.processes.get_info(p1).unwrap().state,
        ProcessState::Terminated
    );

    // High-volume output bounded to max_output_lines (10)
    let p3 = agent
        .processes
        .start_process(
            "sh",
            vec![
                "-c".to_string(),
                "i=0; while [ $i -lt 50 ]; do echo line_$i; i=$((i+1)); done".to_string(),
            ],
            None,
            None,
        )
        .unwrap();
    let info = agent.processes.wait_process(p3).await.unwrap();
    assert_eq!(info.state, ProcessState::Exited);
    assert_eq!(info.exit_code, Some(0));
    assert_eq!(info.dropped_output_lines, 40);
    let kept = agent.processes.read_output_since(p3, 0).unwrap();
    assert_eq!(kept.len(), 10);

    // Port registry blocks privileged ports
    assert!(
        agent
            .ports
            .register(RegisteredPort {
                workspace_id: agent.workspace_id,
                service_name: "priv".to_string(),
                internal_port: 80,
                preview_enabled: true,
                healthy: true,
            })
            .is_err()
    );
    agent
        .ports
        .register(RegisteredPort {
            workspace_id: agent.workspace_id,
            service_name: "frontend".to_string(),
            internal_port: 5173,
            preview_enabled: true,
            healthy: true,
        })
        .unwrap();
    assert!(agent.ports.get(5173).is_some());

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn pty_interactive_session_resize_and_stream_resume() {
    let root = temp_dir("pty");
    let (agent, _, _) = make_agent(&root, ProcessLimits::default());

    let pty_id = agent.ptys.open_pty(24, 80).unwrap();
    agent.ptys.resize(pty_id, 40, 120).unwrap();
    agent
        .ptys
        .write_input(pty_id, b"echo PTY_OK_TOKEN\n")
        .unwrap();

    let mut collected = String::new();
    let mut cursor = 0u64;
    for _ in 0..20 {
        tokio::time::sleep(Duration::from_millis(50)).await;
        let slice = agent.ptys.read_since(pty_id, cursor).unwrap();
        cursor = slice.next_cursor;
        collected.push_str(&String::from_utf8_lossy(&slice.data));
        if collected.contains("PTY_OK_TOKEN") {
            break;
        }
    }
    assert!(collected.contains("PTY_OK_TOKEN"));

    // Heartbeat reflects active PTY
    assert_eq!(agent.heartbeat(Utc::now()).active_ptys, 1);

    agent.ptys.close_pty(pty_id).unwrap();
    assert!(matches!(
        agent.ptys.read_since(pty_id, 0),
        Err(PtyError::NotFound(_))
    ));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn lsp_dap_manager_enforces_allowlist_quota_and_idle_eviction() {
    let ws = WorkspaceId::new_v4();
    let mgr = LspDapManager::new(
        ws,
        1,
        vec![ApprovedToolProfile {
            tool_name: "ts-lsp".to_string(),
            kind: LanguageToolKind::Lsp,
            binary: "typescript-language-server".to_string(),
            idle_ttl_seconds: 60,
        }],
    );
    let t0 = Utc::now();
    assert!(matches!(
        mgr.ensure_started(ws, "unapproved-ext", t0),
        Err(LspDapError::UnapprovedTool(_))
    ));
    assert!(matches!(
        mgr.ensure_started(WorkspaceId::new_v4(), "ts-lsp", t0),
        Err(LspDapError::WorkspaceMismatch)
    ));
    let sess = mgr.ensure_started(ws, "ts-lsp", t0).unwrap();
    assert_eq!(sess.workspace_id, ws);
    let evicted = mgr.evict_idle(t0 + chrono::Duration::seconds(61));
    assert_eq!(evicted, vec!["ts-lsp".to_string()]);
}

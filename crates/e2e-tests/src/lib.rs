#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

//! End-to-end vertical slice verification and local micro-benchmark suite.

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        fs,
        io::{Cursor, Write},
        sync::{Arc, Mutex},
        time::{Duration, Instant},
    };

    use ai_gateway::{
        AiAssistRequest, AiGatewayService, AssessmentAiPolicy, ContextSnippet, LlmProvider,
        SanitizedPrompt,
    };
    use async_trait::async_trait;
    use axum::{Router, body::Body, routing::get};
    use chrono::{Duration as ChronoDuration, Utc};
    use control_plane_application::{
        ControlPlaneService, CreateAssessmentCmd, CreateAssessmentVersionCmd, StartSessionCmd,
        SystemClock, TransitionVersionCmd, UuidV7Generator,
    };
    use control_plane_domain::{
        Assessment, AssessmentLifecycleState, AssessmentVersion, CandidateSession, DomainError,
        WorkspaceLifecycleState, WorkspaceMetadata,
    };
    use control_plane_ports::{
        AssessmentRepository, IdempotentResult, PortError, SessionRepository,
        WorkspaceMetadataRepository,
    };
    use database_provider::{
        DatabaseEngine, DatabaseError, DatabaseProvider, DatabaseProvisionRequest, DatabaseShard,
        IsolationClass, RegionalDatabaseProvider,
    };
    use edge_gateway::{GatewayState, PreviewRoute, PreviewRouteRegistry, build_preview_router};
    use environment_builder::{
        ArchiveLimits, BuildRequest, BuildSandbox, EnvironmentBuildPipeline, InMemoryBuildCache,
        RepoAnalyzer, SafeUnpacker, SandboxBuildOutcome, SandboxLimits, UnpackedRepo,
        builder::BuildError, unpacker::compute_sha256_digest, validate_manifest_value,
    };
    use grading_worker::{
        EvaluationRun, EvaluationState, HiddenGraderSandbox, SubmissionAndGradingService,
        SubmissionRecord,
    };
    use ide_provider_api::{
        ClipboardPolicy, IdeKind, IdeProvider, IdeProvisionSpec, IdeSecurityProfile, WebIdeAdapter,
    };
    use platform_security::{ActorRole, AuthContext};
    use platform_telemetry::PlatformMetrics;
    use platform_types::{
        AssessmentId, AssessmentVersionId, CandidateId, CellId, IdempotencyKey, OrganizationId,
        SessionId, Sha256Digest, StateVersion, WorkspaceId,
    };
    use tokio::{net::TcpListener, sync::Mutex as TokioMutex};
    use tower::ServiceExt;
    use uuid::Uuid;
    use workspace_agent::{
        FileSyncOperation, ProcessLimits, RegisteredPort, WorkspaceAgent, file_sync::sha256_digest,
    };
    use workspace_controller::{
        CreateWorkspaceSpec, HostInventory, HostSlot, KubernetesExecutionProvider,
        NetworkPolicySpec, ResourceQuotaSpec, WorkspaceController, WorkspaceStore,
        ports::WorkspaceRecord,
    };
    use zip::{ZipWriter, write::SimpleFileOptions};

    #[derive(Default)]
    struct E2eControlStore {
        assessments: Mutex<HashMap<(OrganizationId, AssessmentId), Assessment>>,
        versions: Mutex<HashMap<AssessmentVersionId, AssessmentVersion>>,
        sessions: Mutex<HashMap<SessionId, CandidateSession>>,
        session_idem:
            Mutex<HashMap<(OrganizationId, AssessmentVersionId, CandidateId, String), SessionId>>,
        workspaces: Mutex<HashMap<WorkspaceId, WorkspaceMetadata>>,
        workspace_idem: Mutex<HashMap<(OrganizationId, SessionId, String), WorkspaceId>>,
        orch_records: Mutex<HashMap<WorkspaceId, WorkspaceRecord>>,
        orch_idem: Mutex<HashMap<(OrganizationId, SessionId, String), WorkspaceId>>,
    }

    #[async_trait]
    impl AssessmentRepository for E2eControlStore {
        async fn create_assessment(&self, a: &Assessment) -> Result<(), PortError> {
            self.assessments
                .lock()
                .unwrap()
                .insert((a.organization_id, a.assessment_id), a.clone());
            Ok(())
        }
        async fn get_assessment(
            &self,
            org: OrganizationId,
            id: AssessmentId,
        ) -> Result<Option<Assessment>, PortError> {
            Ok(self.assessments.lock().unwrap().get(&(org, id)).cloned())
        }
        async fn list_assessments(
            &self,
            org: OrganizationId,
        ) -> Result<Vec<Assessment>, PortError> {
            Ok(self
                .assessments
                .lock()
                .unwrap()
                .values()
                .filter(|a| a.organization_id == org)
                .cloned()
                .collect())
        }
        async fn create_version(
            &self,
            a: &Assessment,
            exp: StateVersion,
            v: &AssessmentVersion,
        ) -> Result<(), PortError> {
            let mut map = self.assessments.lock().unwrap();
            let cur = map.get_mut(&(a.organization_id, a.assessment_id)).unwrap();
            if cur.version != exp {
                return Err(DomainError::ConcurrencyConflict {
                    expected: exp.value(),
                    actual: cur.version.value(),
                }
                .into());
            }
            *cur = a.clone();
            self.versions
                .lock()
                .unwrap()
                .insert(v.assessment_version_id, v.clone());
            Ok(())
        }
        async fn get_version(
            &self,
            org: OrganizationId,
            id: AssessmentId,
            num: u32,
        ) -> Result<Option<AssessmentVersion>, PortError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .values()
                .find(|v| {
                    v.organization_id == org && v.assessment_id == id && v.version_number == num
                })
                .cloned())
        }
        async fn get_version_by_id(
            &self,
            org: OrganizationId,
            vid: AssessmentVersionId,
        ) -> Result<Option<AssessmentVersion>, PortError> {
            Ok(self
                .versions
                .lock()
                .unwrap()
                .get(&vid)
                .filter(|v| v.organization_id == org)
                .cloned())
        }
        async fn save_version(
            &self,
            v: &AssessmentVersion,
            exp: StateVersion,
        ) -> Result<(), PortError> {
            let mut map = self.versions.lock().unwrap();
            let cur = map.get_mut(&v.assessment_version_id).unwrap();
            if cur.state_version != exp {
                return Err(DomainError::ConcurrencyConflict {
                    expected: exp.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = v.clone();
            Ok(())
        }
    }

    #[async_trait]
    impl SessionRepository for E2eControlStore {
        async fn create_or_get_idempotent(
            &self,
            s: &CandidateSession,
            key: &IdempotencyKey,
        ) -> Result<IdempotentResult<CandidateSession>, PortError> {
            let mut idem = self.session_idem.lock().unwrap();
            let k = (
                s.organization_id,
                s.assessment_version_id,
                s.candidate_id,
                key.as_str().to_string(),
            );
            if let Some(id) = idem.get(&k) {
                return Ok(IdempotentResult::Existing(
                    self.sessions.lock().unwrap().get(id).cloned().unwrap(),
                ));
            }
            idem.insert(k, s.session_id);
            self.sessions
                .lock()
                .unwrap()
                .insert(s.session_id, s.clone());
            Ok(IdempotentResult::Created(s.clone()))
        }
        async fn get_session(
            &self,
            org: OrganizationId,
            id: SessionId,
        ) -> Result<Option<CandidateSession>, PortError> {
            Ok(self
                .sessions
                .lock()
                .unwrap()
                .get(&id)
                .filter(|s| s.organization_id == org)
                .cloned())
        }
        async fn find_by_candidate_version(
            &self,
            _org: OrganizationId,
            _vid: AssessmentVersionId,
            _cand: CandidateId,
        ) -> Result<Option<CandidateSession>, PortError> {
            Ok(None)
        }
        async fn save_session(
            &self,
            s: &CandidateSession,
            exp: StateVersion,
        ) -> Result<(), PortError> {
            let mut map = self.sessions.lock().unwrap();
            let cur = map.get_mut(&s.session_id).unwrap();
            if cur.state_version != exp {
                return Err(DomainError::ConcurrencyConflict {
                    expected: exp.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = s.clone();
            Ok(())
        }
    }

    #[async_trait]
    impl WorkspaceMetadataRepository for E2eControlStore {
        async fn create_or_get_idempotent(
            &self,
            w: &WorkspaceMetadata,
            key: &IdempotencyKey,
        ) -> Result<IdempotentResult<WorkspaceMetadata>, PortError> {
            let mut idem = self.workspace_idem.lock().unwrap();
            let k = (w.organization_id, w.session_id, key.as_str().to_string());
            if let Some(id) = idem.get(&k) {
                return Ok(IdempotentResult::Existing(
                    self.workspaces.lock().unwrap().get(id).cloned().unwrap(),
                ));
            }
            idem.insert(k, w.workspace_id);
            self.workspaces
                .lock()
                .unwrap()
                .insert(w.workspace_id, w.clone());
            Ok(IdempotentResult::Created(w.clone()))
        }
        async fn get_workspace(
            &self,
            org: OrganizationId,
            id: WorkspaceId,
        ) -> Result<Option<WorkspaceMetadata>, PortError> {
            Ok(self
                .workspaces
                .lock()
                .unwrap()
                .get(&id)
                .filter(|w| w.organization_id == org)
                .cloned())
        }
        async fn save_workspace(
            &self,
            w: &WorkspaceMetadata,
            exp: StateVersion,
        ) -> Result<(), PortError> {
            let mut map = self.workspaces.lock().unwrap();
            let cur = map.get_mut(&w.workspace_id).unwrap();
            if cur.state_version != exp {
                return Err(DomainError::ConcurrencyConflict {
                    expected: exp.value(),
                    actual: cur.state_version.value(),
                }
                .into());
            }
            *cur = w.clone();
            Ok(())
        }
    }

    #[async_trait]
    impl WorkspaceStore for E2eControlStore {
        async fn insert_if_absent(
            &self,
            record: &WorkspaceRecord,
        ) -> Result<(WorkspaceRecord, bool), String> {
            let mut idem = self.orch_idem.lock().unwrap();
            let key = (
                record.organization_id,
                record.session_id,
                record.idempotency_key.as_str().to_string(),
            );
            if let Some(id) = idem.get(&key) {
                return Ok((
                    self.orch_records.lock().unwrap().get(id).cloned().unwrap(),
                    false,
                ));
            }
            idem.insert(key, record.workspace_id);
            self.orch_records
                .lock()
                .unwrap()
                .insert(record.workspace_id, record.clone());
            Ok((record.clone(), true))
        }
        async fn get(&self, id: WorkspaceId) -> Result<Option<WorkspaceRecord>, String> {
            Ok(self.orch_records.lock().unwrap().get(&id).cloned())
        }
        async fn update_optimistic(
            &self,
            record: &WorkspaceRecord,
            expected: StateVersion,
        ) -> Result<(), String> {
            let mut map = self.orch_records.lock().unwrap();
            let cur = map.get_mut(&record.workspace_id).unwrap();
            if cur.state_version != expected {
                return Err("conflict".to_string());
            }
            *cur = record.clone();
            Ok(())
        }
        async fn list_all(&self) -> Result<Vec<WorkspaceRecord>, String> {
            Ok(self
                .orch_records
                .lock()
                .unwrap()
                .values()
                .cloned()
                .collect())
        }
    }

    struct E2eBuildSandbox;
    #[async_trait]
    impl BuildSandbox for E2eBuildSandbox {
        async fn execute_build(
            &self,
            req: &BuildRequest,
            _repo: &UnpackedRepo,
        ) -> Result<SandboxBuildOutcome, BuildError> {
            Ok(SandboxBuildOutcome {
                image_digest: compute_sha256_digest(req.cache_key.as_str().as_bytes()),
                sbom_digest: compute_sha256_digest(b"e2e-sbom"),
                build_logs: vec!["npm ci ok".to_string()],
                smoke_tests_passed: true,
            })
        }
    }

    struct E2eLlm;
    #[async_trait]
    impl LlmProvider for E2eLlm {
        async fn complete(
            &self,
            prompt: &SanitizedPrompt,
        ) -> Result<(String, String, u32, u32), String> {
            assert!(prompt.available_tools.is_empty());
            Ok((
                "read-only-v1".to_string(),
                "Inspect /health handler".to_string(),
                80,
                20,
            ))
        }
    }

    struct E2eGrader;
    #[async_trait]
    impl HiddenGraderSandbox for E2eGrader {
        async fn run_hidden_tests(
            &self,
            sub: &SubmissionRecord,
            _suite: &Sha256Digest,
            _timeout: Duration,
        ) -> Result<EvaluationRun, String> {
            Ok(EvaluationRun {
                submission_id: sub.submission_id,
                state: EvaluationState::Completed,
                exit_code: Some(0),
                passed_tests: 5,
                total_tests: 5,
                duration_ms: 15,
                grader_version: "node-grader-v1".to_string(),
                candidate_visible_summary: "All hidden assertions passed".to_string(),
            })
        }
    }

    #[tokio::test]
    async fn full_vertical_slice_end_to_end_and_multi_tenant_isolation() {
        let metrics = PlatformMetrics::default();
        let now = Utc::now();

        // 1. Recruiter uploads Node.js repository ZIP -> unpack, analyze, validate, build image
        let mut cursor = Cursor::new(Vec::new());
        {
            let mut zw = ZipWriter::new(&mut cursor);
            zw.start_file("backend/package.json", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(
                br#"{"name":"api","scripts":{"dev":"node index.js","test":"node test.js"}}"#,
            )
            .unwrap();
            zw.start_file("backend/package-lock.json", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(br#"{"lockfileVersion":3}"#).unwrap();
            zw.finish().unwrap();
        }
        let repo =
            SafeUnpacker::unpack_zip(&cursor.into_inner(), None, ArchiveLimits::default()).unwrap();
        let proposal = RepoAnalyzer::analyze(&repo, "node-debug-e2e", None);
        let validated_manifest =
            validate_manifest_value(serde_json::to_value(&proposal.proposed_manifest).unwrap())
                .unwrap();
        let build_pipeline =
            EnvironmentBuildPipeline::new(E2eBuildSandbox, InMemoryBuildCache::default());
        let build_artifact = build_pipeline
            .build(
                &validated_manifest,
                &repo,
                SandboxLimits::default(),
                true,
                false,
            )
            .await
            .unwrap();

        // 2. Control Plane: create assessment, version, publish immutably
        let store = Arc::new(E2eControlStore::default());
        let cell_id = CellId::parse("local-cell-01").unwrap();
        let cp = ControlPlaneService::new(
            store.clone(),
            store.clone(),
            store.clone(),
            Arc::new(SystemClock),
            Arc::new(UuidV7Generator),
            cell_id.clone(),
        );

        let org_id = OrganizationId::new_v4();
        let recruiter = AuthContext {
            actor_id: Uuid::new_v4(),
            organization_id: org_id,
            role: ActorRole::Recruiter,
            candidate_id: None,
            bound_workspace_id: None,
        };
        let assessment = cp
            .create_assessment(
                &recruiter,
                CreateAssessmentCmd {
                    organization_id: org_id,
                    title: "E2E Node Debugging".to_string(),
                    duration_minutes: 60,
                },
            )
            .await
            .unwrap();
        let mut ver = cp
            .create_assessment_version(
                &recruiter,
                CreateAssessmentVersionCmd {
                    organization_id: org_id,
                    assessment_id: assessment.assessment_id,
                    repository_digest: repo.archive_digest.clone(),
                    environment_definition: serde_json::to_value(&validated_manifest).unwrap(),
                    expected_assessment_version: Some(assessment.version),
                },
            )
            .await
            .unwrap();
        for (st, img) in [
            (AssessmentLifecycleState::Analyzing, None),
            (AssessmentLifecycleState::Building, None),
            (AssessmentLifecycleState::Validating, None),
            (
                AssessmentLifecycleState::Ready,
                Some(build_artifact.outcome.image_digest.clone()),
            ),
            (AssessmentLifecycleState::Published, None),
        ] {
            ver = cp
                .transition_assessment_version(
                    &recruiter,
                    TransitionVersionCmd {
                        organization_id: org_id,
                        assessment_id: assessment.assessment_id,
                        version_number: ver.version_number,
                        next_state: st,
                        expected_state_version: ver.state_version,
                        environment_image_digest: img,
                    },
                )
                .await
                .unwrap();
        }

        // 3. Candidate A starts session & provisions workspace via WorkspaceController + IdeProvider
        let cand_a = CandidateId::new_v4();
        let cand_b = CandidateId::new_v4();
        let auth_a = AuthContext {
            actor_id: cand_a.as_uuid(),
            organization_id: org_id,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_a),
            bound_workspace_id: None,
        };
        let auth_b = AuthContext {
            actor_id: cand_b.as_uuid(),
            organization_id: org_id,
            role: ActorRole::Candidate,
            candidate_id: Some(cand_b),
            bound_workspace_id: None,
        };

        let sess_a = match cp
            .start_session(
                &auth_a,
                StartSessionCmd {
                    organization_id: org_id,
                    assessment_id: assessment.assessment_id,
                    assessment_version_id: ver.assessment_version_id,
                    candidate_id: cand_a,
                    selected_runtime_profile: None,
                    idempotency_key: IdempotencyKey::parse("e2e-sess-a-01").unwrap(),
                },
            )
            .await
            .unwrap()
        {
            IdempotentResult::Created(s) | IdempotentResult::Existing(s) => s,
        };

        let mut inv = HostInventory::default();
        inv.upsert_host(HostSlot {
            host_id: "host-a".to_string(),
            cell_id: cell_id.clone(),
            healthy: true,
            draining: false,
            total_cpu_millicores: 8000,
            allocated_cpu_millicores: 0,
            total_memory_bytes: 16 * 1024 * 1024 * 1024,
            allocated_memory_bytes: 0,
            total_storage_bytes: 100 * 1024 * 1024 * 1024,
            allocated_storage_bytes: 0,
            max_workspaces: 10,
            active_workspaces: 0,
        });
        let controller = WorkspaceController::new(
            store.clone(),
            Arc::new(KubernetesExecutionProvider::new(
                "ws",
                Some("gvisor".to_string()),
            )),
            Arc::new(TokioMutex::new(inv)),
            Duration::from_secs(5),
            ChronoDuration::seconds(30),
        );

        let t_ws = Instant::now();
        let ws_record = controller
            .create_and_start(
                CreateWorkspaceSpec {
                    organization_id: org_id,
                    assessment_id: assessment.assessment_id,
                    assessment_version_id: ver.assessment_version_id,
                    candidate_id: cand_a,
                    session_id: sess_a.session_id,
                    cell_id: cell_id.clone(),
                    idempotency_key: IdempotencyKey::parse("e2e-ws-a-01").unwrap(),
                    environment_image_digest: build_artifact.outcome.image_digest.clone(),
                    ide_provider: "vscode-web".to_string(),
                    extensions_profile: "node-web-safe".to_string(),
                    resources: ResourceQuotaSpec {
                        cpu_millicores_request: 250,
                        cpu_millicores_limit: 2000,
                        memory_bytes_request: 512 * 1024 * 1024,
                        memory_bytes_limit: 3 * 1024 * 1024 * 1024,
                        storage_bytes_limit: 5 * 1024 * 1024 * 1024,
                        max_pids: 512,
                    },
                    network_policy: NetworkPolicySpec {
                        default_deny_egress: true,
                        package_proxy_enabled: true,
                        allowed_preview_ports: vec![5173],
                        allowed_egress_hosts: Vec::new(),
                    },
                },
                now,
            )
            .await
            .unwrap();
        metrics.observe_latency_ms(
            "workspace_create_ms",
            u64::try_from(t_ws.elapsed().as_millis()).unwrap_or(0),
        );
        assert_eq!(ws_record.state, WorkspaceLifecycleState::Active);

        let ide = WebIdeAdapter::new(
            IdeKind::OpenVscodeServer,
            "https://gateway.platform.example",
        );
        let ide_cfg = ide
            .provision(&IdeProvisionSpec {
                workspace_id: ws_record.workspace_id,
                runtime_id: ws_record.active_runtime_id.unwrap(),
                internal_host: "10.0.0.10".to_string(),
                internal_port: 3000,
                security_profile: IdeSecurityProfile {
                    extensions_profile: "node-web-safe".to_string(),
                    allow_candidate_extensions: false,
                    disable_telemetry: true,
                    disable_settings_sync: true,
                    clipboard_policy: ClipboardPolicy::Allowed,
                    allow_file_download: false,
                },
            })
            .await
            .unwrap();
        assert!(
            ide_cfg
                .gateway_route
                .contains(&ws_record.workspace_id.to_string())
        );

        // 4. WorkspaceAgent: file edits + real process + preview port + DB binding + AI read-only
        let ws_dir = std::env::temp_dir().join(format!("e2e-ws-{}", Uuid::new_v4()));
        fs::create_dir_all(&ws_dir).unwrap();
        let agent = WorkspaceAgent::new(
            ws_record.workspace_id,
            org_id,
            cand_a,
            ws_record.active_runtime_id.unwrap(),
            ws_dir.clone(),
            ProcessLimits::default(),
        )
        .unwrap();

        let code = b"export const fixed = true;\n".to_vec();
        let t_sync = Instant::now();
        agent
            .files
            .apply(FileSyncOperation::Create {
                relative_path: "backend/index.js".to_string(),
                op_seq: 1,
                bytes: code.clone(),
                sha256: sha256_digest(&code),
            })
            .unwrap();
        metrics.observe_latency_ms(
            "file_sync_ack_ms",
            u64::try_from(t_sync.elapsed().as_millis()).unwrap_or(0),
        );

        let proc_id = agent
            .processes
            .start_process("echo", vec!["BACKEND_READY".to_string()], None, None)
            .unwrap();
        let proc_info = agent.processes.wait_process(proc_id).await.unwrap();
        assert_eq!(proc_info.exit_code, Some(0));

        // Live preview server + EdgeGateway isolation check
        let app_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let app_port = app_listener.local_addr().unwrap().port();
        let app_task = tokio::spawn(async move {
            let _ = axum::serve(
                app_listener,
                Router::new().route("/health", get(|| async { "ok" })),
            )
            .await;
        });

        agent
            .ports
            .register(RegisteredPort {
                workspace_id: ws_record.workspace_id,
                service_name: "backend".to_string(),
                internal_port: app_port,
                preview_enabled: true,
                healthy: true,
            })
            .unwrap();

        let preview_reg = PreviewRouteRegistry::new("preview.platform.example", true);
        preview_reg
            .register_route(PreviewRoute {
                preview_token: "e2e-preview-a".to_string(),
                organization_id: org_id,
                candidate_id: cand_a,
                workspace_id: ws_record.workspace_id,
                service_name: "backend".to_string(),
                upstream_host: "127.0.0.1".parse().unwrap(),
                internal_port: app_port,
                healthy: true,
                expires_at: now + ChronoDuration::minutes(30),
            })
            .unwrap();
        let gw = build_preview_router(
            GatewayState::new(preview_reg, "https://portal.platform.example").unwrap(),
        );

        let codec = platform_security::SignedTokenCodec::from_env();
        let auth_a_hdr = codec.issue(&auth_a);
        let auth_b_hdr = codec.issue(&auth_b);

        let pv_ok = gw
            .clone()
            .oneshot(
                axum::http::Request::builder()
                    .uri("/preview/e2e-preview-a/health")
                    .header("x-gateway-auth", &auth_a_hdr)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pv_ok.status(), axum::http::StatusCode::OK);

        // Candidate B isolated from Candidate A's preview, agent, and database
        let pv_cross = gw
            .oneshot(
                axum::http::Request::builder()
                    .uri("/preview/e2e-preview-a/health")
                    .header("x-gateway-auth", &auth_b_hdr)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(pv_cross.status(), axum::http::StatusCode::FORBIDDEN);
        assert!(agent.authorize(&auth_b).is_err());

        // Optional DB binding + isolation
        let db_prov = RegionalDatabaseProvider::new(vec![DatabaseShard {
            shard_id: "pg-01".to_string(),
            engine: DatabaseEngine::Postgres,
            healthy: true,
            max_bindings: 10,
            active_bindings: 0,
        }]);
        let binding = db_prov
            .provision(&DatabaseProvisionRequest {
                organization_id: org_id,
                candidate_id: cand_a,
                workspace_id: ws_record.workspace_id,
                engine: DatabaseEngine::Postgres,
                version: "16".to_string(),
                isolation_class: IsolationClass::SharedShard,
                max_connections: 4,
                statement_timeout_ms: 5000,
            })
            .await
            .unwrap();
        assert!(matches!(
            db_prov
                .acquire_connection(&auth_b, binding.binding_id)
                .await,
            Err(DatabaseError::Security(_))
        ));

        // Read-only AI excludes hidden tests
        let ai_gw = AiGatewayService::new(E2eLlm);
        let ai_res = ai_gw
            .assist(
                &auth_a,
                &AssessmentAiPolicy::default(),
                AiAssistRequest {
                    organization_id: org_id,
                    candidate_id: cand_a,
                    workspace_id: ws_record.workspace_id,
                    question: "Explain health check".to_string(),
                    problem_summary: "Fix backend".to_string(),
                    context_files: vec![
                        ContextSnippet {
                            relative_path: "backend/index.js".to_string(),
                            content: "export const fixed = true;".to_string(),
                        },
                        ContextSnippet {
                            relative_path: ".hidden-tests/secret.js".to_string(),
                            content: "SECRET_HIDDEN_ASSERT".to_string(),
                        },
                    ],
                    allowed_test_logs: vec!["ok".to_string()],
                    conversation_history: Vec::new(),
                },
                now,
            )
            .await
            .unwrap();
        assert_eq!(
            ai_res.excluded_hidden_paths,
            vec![".hidden-tests/secret.js"]
        );

        // 5. Browser disconnect -> reconnect preserves workspace & files
        controller
            .disconnect_workspace(ws_record.workspace_id, now)
            .await
            .unwrap();
        let recon = controller
            .reconnect_workspace(ws_record.workspace_id, now)
            .await
            .unwrap();
        assert_eq!(recon.workspace_id, ws_record.workspace_id);
        assert_eq!(recon.state, WorkspaceLifecycleState::Active);

        // 6. Finalize submission -> freeze, revoke DB credentials, evaluate hidden tests
        let grader_svc = SubmissionAndGradingService::new(E2eGrader);
        let (sub, created) = grader_svc
            .finalize_submission(
                &auth_a,
                &agent,
                sess_a.session_id,
                ver.assessment_version_id,
                repo.archive_digest.clone(),
                IdempotencyKey::parse("e2e-submit-01").unwrap(),
                now,
            )
            .await
            .unwrap();
        assert!(created);
        assert!(agent.is_frozen());
        assert_eq!(
            db_prov
                .revoke_and_cleanup(ws_record.workspace_id)
                .await
                .unwrap(),
            1
        );
        controller
            .finalize_and_terminate(
                ws_record.workspace_id,
                IdempotencyKey::parse("e2e-term-01").unwrap(),
                now,
            )
            .await
            .unwrap();

        let eval = grader_svc
            .evaluate_submission(
                sub.submission_id,
                &Sha256Digest::parse(format!("sha256:{}", "1".repeat(64))).unwrap(),
                Duration::from_secs(5),
            )
            .await
            .unwrap();
        assert_eq!(eval.state, EvaluationState::Completed);
        assert_eq!(eval.passed_tests, 5);

        app_task.abort();
        let _ = fs::remove_dir_all(&ws_dir);
        assert!(metrics.percentile_ms("workspace_create_ms", 95).is_some());
        assert!(metrics.percentile_ms("file_sync_ack_ms", 95).is_some());
    }
}

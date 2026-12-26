//! L0 protocol contract for CC-AGENT-RS (`Host <-> Relay <-> Client`).
//!
//! Compiles on both native targets and `wasm32-unknown-unknown` with zero `cmake` dependencies.

pub mod domain;
pub mod envelope;
pub mod error;
pub mod frame;
pub mod relay;

pub use domain::{
    AgentsMdSyncProposalDto, ApprovalResolution, AssetState, AuthorizedClientSummary,
    BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID, BurnInCutoverReport, BurnInMetricRow, ChangedFileSummary,
    ClientForm, ConnectionHostEvent,
    ConnectionPhase, ContextMention, CronJobPayload, CronJobSummary, CronMissedPolicy,
    CronRunRecord, CronSchedulePreview, CronTriggerKind, DEFAULT_QUOTA_WARNING_PCT,
    DiffCommentItem, DiffSide,
    DiffSyntaxSpan, DiffViewport, DisposalPolicy, DistillationRunStatus, DistillationRunSummaryDto,
    DistillationTriggerKind, DriftConflictDetail, EffectiveSettings,
    EffortLevel, EquivalenceGroup, ExecutorTriple, ExternalPreviewEntry, ExternalSessionPreview,
    ExternalSessionSummary, ExternalTakeoverInfo, FeatureMicroSpecCardDto,
    FoundationBridgeSummaryDto, GeneratedDeviceIdentity,
    GoalAcceptanceCriterion, GoalContractDto, GoalControlAction, GoalRunStatus, GoalStateSnapshot,
    GoldenScenarioSignoff,
    HarnessChannelDescriptor, HarnessKind, HarnessModelDescriptor, HarnessRoutingPriorDto,
    HostCapabilities,
    HostConnectionSnapshot, HostDoctorReport, HostSettingsPatch, HostSummary, HostToolAuthState,
    HostToolKind, HostToolProbeItem, LEARNING_DEFAULT_CRON_EXPR,
    LEARNING_DISTILLATION_HANDOFF_TURNS, LEARNING_DISTILLATION_IDLE_SECS,
    LEARNING_DISTILLATION_MAX_FALLBACKS, LEARNING_DISTILLATION_MIN_WEIGHT,
    LEARNING_PROMOTION_MIN_PROJECTS, LEARNING_SEMANTIC_MERGE_THRESHOLD,
    LEARNING_TURN1_MAX_EXPRESSION_SLOTS, LEARNING_TURN1_MAX_GUARDRAIL_SLOTS,
    LEARNING_TURN1_MAX_PERSONA_SLOTS, LEARNING_TURN1_MAX_PREAMBLE_CHARS,
    LEARNING_TURN1_MAX_TOTAL_SLOTS, LearningCategory, LearningEpisodeDto, LearningEpisodeSignal,
    LearningEpisodeStatus, LearningItemDto, LearningItemUpsertInput, LearningMountTier,
    LearningRevisionDto, LearningRevisionOp, LearningScope, MgmRoutingSuggestionDto,
    NativeTrayBadgeState, OPTIMIZER_ARCH_CONSOLIDATION_THRESHOLD, OPTIMIZER_DEFAULT_CRON_EXPR,
    OPTIMIZER_DEFAULT_FAILURE_COOLDOWN_HOURS, OPTIMIZER_DEFAULT_HEALTHY_COOLDOWN_HOURS,
    OPTIMIZER_DIFF_SNAPSHOT_MAX_BYTES, OPTIMIZER_FINDING_JACCARD_THRESHOLD,
    OPTIMIZER_MAX_FAILURE_COOLDOWN_HOURS, OPTIMIZER_MAX_NET_PROD_LOC_CONSOLIDATION,
    OPTIMIZER_MAX_NET_PROD_LOC_NORMAL, OPTIMIZER_MAX_PRODUCTION_FILES, OPTIMIZER_MAX_TREE_LEVEL,
    OPTIMIZER_MIN_FAILURE_COOLDOWN_HOURS, OPTIMIZER_POISON_PILL_ATTEMPTS,
    OPTIMIZER_RUN_HARD_TIMEOUT_MS, OPTIMIZER_RUN_SOFT_TIMEOUT_MS,
    OPTIMIZER_STAGE_HARD_TIMEOUT_MS, OPTIMIZER_STAGE_SILENCE_MS, OPTIMIZER_STAGE_SOFT_TIMEOUT_MS,
    OfflineMailboxEntry, OfflineQueueItem, OfflineSkipReason, OfflineSkippedNotice,
    FourGateEvaluationDto, OptimizationConsoleSnapshotDto, OptimizationDiffResultDto,
    OptimizationDiffTier, OptimizationFindingDto, OptimizationFindingSeverity,
    OptimizationFindingSource, OptimizationFindingStatus, OptimizationRole,
    OptimizationRoleOverrideDto, OptimizationRoleReceiptDto, OptimizationRoleStatus,
    OptimizationRunDisposition, OptimizationRunDto, OptimizationSurfaceKind, PairingChallenge,
    PairingHandshakeRequest, PairingHostEvent, SingleGateCheckDto, StartOptimizationRunInput,
    PairingOfferV2, PairingRevokedNotice, PendingApprovalSummary, PermissionLevel, PinnedDraft,
    PlanDagSnapshot, PlanDecisionStatus, PlanStepNode, PlanStepStatus, ProactiveGuardrailTrigger,
    ProjectFeatureNodeDto, ProjectOptimizationConfigDto, ProjectPathPreflight,
    ProjectSummary, QuotaHealth, QuotaSnapshotDto, QuotaUsageSnapshot, RemoteBaselineState,
    RiskLevel,
    RoleSessionRuntimeSummary, RoleSlot, RoleSlotBinding, RollbackStrategy, RouteTier,
    SafeSwitchbackState, ScheduleSelectionDto, SearchHit, SecurityCheckItem, SecurityCheckStatus,
    SecurityPostureReport, SelfEvolutionConfigDto, SelfEvolutionSnapshotDto,
    SessionLearningAttributionDto,
    SessionTrustRule, SlashCommandItem, SteerMode,
    SubtaskDispatchSummary, SupervisorEscalationDto, SupervisorEscalationSeverity,
    SupervisorNoteEntry, SupervisorStatusSnapshot, SupervisorTrigger, SyntaxTokenKind,
    TaskAssetSummary, TaskDetail, TaskStatus, TaskTeamTopologySnapshot, TeamTemplateDto,
    ToolCategory, Turn1MemoryBundleDto, TurnCheckpointSummary, TurnErrorCategory,
    UnifiedInboxItem, UnifiedInboxKind,
    V1ImportCandidateStatus, V1ProjectImportCandidate, V1ProjectImportPreview,
    WorkMode, WorkspaceFileMatch, WorktreeGcCandidate, builtin_equivalence_groups,
    builtin_project_fallback_chain, builtin_team_templates, compute_bayesian_learning_utility,
    default_goal_completion_promise,
    default_quota_warning_pct, is_archivable_terminal_status, is_muted_until_active,
    urgency_rank_for_inbox_kind,
};
pub use envelope::{ClientCommand, ClientCommandEnvelope, DomainEvent, EventEnvelope};
pub use error::{AppError, ErrorCode, RecoveryAction};
pub use frame::{
    AEAD_NONCE_LEN, AEAD_TAG_LEN, ASSET_CHUNK_BYTES, AssetChunkAssembler, AssetChunkFrame,
    COMPRESS_THRESHOLD_BYTES, FLAG_SEALED_OFFLINE, FLAG_ZSTD_COMPRESSED, FrameCodec,
    MAX_ASSET_BYTES, MAX_DECOMPRESSED_PAYLOAD_LEN, MAX_FRAME_CIPHERTEXT_LEN, ProtocolError,
    PtyControlFrame, ROUTING_HEADER_LEN, RoutingHeader, RtcSignalFrame, StreamKind, WIRE_MAGIC,
    WIRE_PROTOCOL_MAJOR, WIRE_PROTOCOL_MINOR, WireFrame, chunk_asset_bytes,
};
pub use relay::{
    RELAY_MAILBOX_QUOTA_BYTES, RELAY_MAILBOX_TTL_MS, RelayPacket, RelayPulledItem,
    VAPID_COALESCE_WINDOW_MS,
};

#[cfg(test)]
mod tests {
    use super::*;
    use serde::{Deserialize, Serialize};
    use ts_rs::TS;
    use uuid::Uuid;

    #[test]
    fn wire_constants_match_v2_freeze() {
        assert_eq!(WIRE_MAGIC, *b"CC");
        assert_eq!(WIRE_PROTOCOL_MAJOR, 2);
        assert_eq!(WIRE_PROTOCOL_MINOR, 0);
        assert_eq!(ROUTING_HEADER_LEN, 36);
        assert_eq!(MAX_FRAME_CIPHERTEXT_LEN, 4 * 1024 * 1024);
    }

    #[test]
    fn vec_02_wire_compat_native_zstd_to_ruzstd_and_schema_evolution() {
        // 1. Construct a realistic > 4 KiB event batch and encode via Native zstd(3) + named MessagePack
        let long_text = "正在执行 S-02 线缆帧与纯 Rust ruzstd 压缩互通校验 · ".repeat(240);
        let original = EventEnvelope {
            host_id: "host-mac-studio".into(),
            event_seq: 9001,
            project_id: Some("proj-1".into()),
            task_id: Some("task-alpha".into()),
            session_id: Some("sess-1".into()),
            ts_ms: 1_760_000_000_123,
            causality_cmd_id: Some(Uuid::now_v7()),
            event: DomainEvent::MessageCompleted {
                full_text: long_text,
                tps: 68.4,
            },
        };

        let (payload, compressed) = FrameCodec::encode_named(&original).expect("encode payload");
        assert!(compressed, "payload > 4 KiB must use zstd(3) on native");

        // Decode exclusively via pure-Rust ruzstd (identical to wasm32 path)
        let decoded: EventEnvelope =
            FrameCodec::decode_named(&payload, compressed).expect("ruzstd decode");
        assert_eq!(decoded, original);

        // 2. Round-trip 36B routing header & binary wire frame
        let header = RoutingHeader::new(
            FLAG_ZSTD_COMPRESSED,
            StreamKind::Event,
            [0xAB; 16],
            9001,
            payload.len() as u32,
        )
        .expect("valid header");
        let frame = WireFrame {
            header,
            nonce: [7u8; AEAD_NONCE_LEN],
            ciphertext: payload,
        };
        let wire = frame.encode_wire().expect("encode wire");
        assert_eq!(wire[0..2], *b"CC");
        assert_eq!(wire[2], 2);
        assert_eq!(wire[4] & FLAG_ZSTD_COMPRESSED, FLAG_ZSTD_COMPRESSED);
        assert_eq!(wire[5], StreamKind::Event as u8);

        let parsed = WireFrame::decode_wire(&wire).expect("decode wire");
        assert_eq!(parsed, frame);

        // 3. Forward/backward schema evolution with named rmp-serde + #[serde(default)]
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        struct OldMinor {
            host_id: String,
            seq: u64,
        }
        #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
        struct NewMinor {
            host_id: String,
            seq: u64,
            #[serde(default)]
            extra_capability: Option<String>,
        }

        let newer = NewMinor {
            host_id: "host-1".into(),
            seq: 42,
            extra_capability: Some("str0m_lan".into()),
        };
        let (bytes, flag) = FrameCodec::encode_named(&newer).expect("encode newer");
        let downgraded: OldMinor = FrameCodec::decode_named(&bytes, flag).expect("decode older");
        assert_eq!(
            downgraded,
            OldMinor {
                host_id: "host-1".into(),
                seq: 42
            }
        );

        let (old_bytes, old_flag) = FrameCodec::encode_named(&downgraded).expect("encode old");
        let upgraded: NewMinor =
            FrameCodec::decode_named(&old_bytes, old_flag).expect("decode newer");
        assert_eq!(upgraded.extra_capability, None);
    }

    #[test]
    fn wire_rejects_bad_magic_major_mismatch_and_oversize_without_panicking() {
        let mut bad_magic = vec![0u8; 64];
        bad_magic[0..2].copy_from_slice(b"XX");
        assert!(matches!(
            WireFrame::decode_wire(&bad_magic),
            Err(ProtocolError::InvalidFrame(_))
        ));

        let mut bad_major = vec![0u8; 64];
        bad_major[0..2].copy_from_slice(b"CC");
        bad_major[2] = 3;
        let err = WireFrame::decode_wire(&bad_major).unwrap_err();
        assert_eq!(
            err,
            ProtocolError::MajorMismatch {
                expected: 2,
                actual: 3
            }
        );
        assert_eq!(
            err.to_app_error(Some("host-1".into())).code,
            ErrorCode::ProtocolMajorMismatch
        );

        assert!(matches!(
            RoutingHeader::new(0, StreamKind::Rpc, [0u8; 16], 1, MAX_FRAME_CIPHERTEXT_LEN + 1),
            Err(ProtocolError::FrameTooLarge { .. })
        ));
    }

    #[test]
    fn asset_chunking_enforces_10mib_cap_and_blake3_reassembly() {
        let sample: Vec<u8> = (0..(ASSET_CHUNK_BYTES * 2 + 1234))
            .map(|i| (i % 251) as u8)
            .collect();
        let chunks = chunk_asset_bytes("tx-1", "task-1", "image/png", &sample).expect("chunk");
        assert_eq!(chunks.len(), 3);

        let mut assembler = AssetChunkAssembler::from_first_chunk(&chunks[0]).expect("assembler");
        let mut last_pct = 0;
        for chunk in chunks {
            last_pct = assembler.push_chunk(chunk).expect("push chunk");
        }
        assert_eq!(last_pct, 100);
        assert!(assembler.is_complete());
        let restored = assembler.finish().expect("finish");
        assert_eq!(restored, sample);

        let oversized = vec![0u8; MAX_ASSET_BYTES + 1];
        assert!(matches!(
            chunk_asset_bytes("tx-big", "task-1", "image/png", &oversized),
            Err(ProtocolError::AssetTooLarge { .. })
        ));
    }

    #[test]
    fn export_bindings_barrel_index() {
        let cfg = ts_rs::Config::from_env();
        let export_dir = cfg.out_dir().to_path_buf();
        std::fs::create_dir_all(&export_dir).expect("create ts export dir");

        // Trigger export of all root bindings so running this single test keeps dir complete.
        AgentsMdSyncProposalDto::export_all(&cfg).expect("export AgentsMdSyncProposalDto");
        AppError::export_all(&cfg).expect("export AppError");
        AssetChunkFrame::export_all(&cfg).expect("export AssetChunkFrame");
        AuthorizedClientSummary::export_all(&cfg).expect("export AuthorizedClientSummary");
        BurnInCutoverReport::export_all(&cfg).expect("export BurnInCutoverReport");
        BurnInMetricRow::export_all(&cfg).expect("export BurnInMetricRow");
        ChangedFileSummary::export_all(&cfg).expect("export ChangedFileSummary");
        ClientCommandEnvelope::export_all(&cfg).expect("export ClientCommandEnvelope");
        ConnectionHostEvent::export_all(&cfg).expect("export ConnectionHostEvent");
        CronJobPayload::export_all(&cfg).expect("export CronJobPayload");
        CronJobSummary::export_all(&cfg).expect("export CronJobSummary");
        CronMissedPolicy::export_all(&cfg).expect("export CronMissedPolicy");
        CronRunRecord::export_all(&cfg).expect("export CronRunRecord");
        CronSchedulePreview::export_all(&cfg).expect("export CronSchedulePreview");
        CronTriggerKind::export_all(&cfg).expect("export CronTriggerKind");
        DiffCommentItem::export_all(&cfg).expect("export DiffCommentItem");
        DiffSyntaxSpan::export_all(&cfg).expect("export DiffSyntaxSpan");
        DiffViewport::export_all(&cfg).expect("export DiffViewport");
        DistillationRunStatus::export_all(&cfg).expect("export DistillationRunStatus");
        DistillationRunSummaryDto::export_all(&cfg).expect("export DistillationRunSummaryDto");
        DistillationTriggerKind::export_all(&cfg).expect("export DistillationTriggerKind");
        DriftConflictDetail::export_all(&cfg).expect("export DriftConflictDetail");
        EffectiveSettings::export_all(&cfg).expect("export EffectiveSettings");
        EquivalenceGroup::export_all(&cfg).expect("export EquivalenceGroup");
        EventEnvelope::export_all(&cfg).expect("export EventEnvelope");
        ExternalPreviewEntry::export_all(&cfg).expect("export ExternalPreviewEntry");
        ExternalSessionPreview::export_all(&cfg).expect("export ExternalSessionPreview");
        ExternalSessionSummary::export_all(&cfg).expect("export ExternalSessionSummary");
        ExternalTakeoverInfo::export_all(&cfg).expect("export ExternalTakeoverInfo");
        GeneratedDeviceIdentity::export_all(&cfg).expect("export GeneratedDeviceIdentity");
        GoalAcceptanceCriterion::export_all(&cfg).expect("export GoalAcceptanceCriterion");
        GoalContractDto::export_all(&cfg).expect("export GoalContractDto");
        GoalControlAction::export_all(&cfg).expect("export GoalControlAction");
        GoalRunStatus::export_all(&cfg).expect("export GoalRunStatus");
        GoalStateSnapshot::export_all(&cfg).expect("export GoalStateSnapshot");
        GoldenScenarioSignoff::export_all(&cfg).expect("export GoldenScenarioSignoff");
        HarnessChannelDescriptor::export_all(&cfg).expect("export HarnessChannelDescriptor");
        HarnessModelDescriptor::export_all(&cfg).expect("export HarnessModelDescriptor");
        HarnessRoutingPriorDto::export_all(&cfg).expect("export HarnessRoutingPriorDto");
        HostCapabilities::export_all(&cfg).expect("export HostCapabilities");
        HostConnectionSnapshot::export_all(&cfg).expect("export HostConnectionSnapshot");
        HostDoctorReport::export_all(&cfg).expect("export HostDoctorReport");
        HostSettingsPatch::export_all(&cfg).expect("export HostSettingsPatch");
        HostSummary::export_all(&cfg).expect("export HostSummary");
        HostToolAuthState::export_all(&cfg).expect("export HostToolAuthState");
        HostToolKind::export_all(&cfg).expect("export HostToolKind");
        HostToolProbeItem::export_all(&cfg).expect("export HostToolProbeItem");
        LearningCategory::export_all(&cfg).expect("export LearningCategory");
        LearningEpisodeDto::export_all(&cfg).expect("export LearningEpisodeDto");
        LearningEpisodeSignal::export_all(&cfg).expect("export LearningEpisodeSignal");
        LearningEpisodeStatus::export_all(&cfg).expect("export LearningEpisodeStatus");
        LearningItemDto::export_all(&cfg).expect("export LearningItemDto");
        LearningItemUpsertInput::export_all(&cfg).expect("export LearningItemUpsertInput");
        LearningMountTier::export_all(&cfg).expect("export LearningMountTier");
        LearningRevisionDto::export_all(&cfg).expect("export LearningRevisionDto");
        LearningRevisionOp::export_all(&cfg).expect("export LearningRevisionOp");
        LearningScope::export_all(&cfg).expect("export LearningScope");
        MgmRoutingSuggestionDto::export_all(&cfg).expect("export MgmRoutingSuggestionDto");
        NativeTrayBadgeState::export_all(&cfg).expect("export NativeTrayBadgeState");
        OfflineMailboxEntry::export_all(&cfg).expect("export OfflineMailboxEntry");
        OfflineQueueItem::export_all(&cfg).expect("export OfflineQueueItem");
        OfflineSkippedNotice::export_all(&cfg).expect("export OfflineSkippedNotice");
        PairingChallenge::export_all(&cfg).expect("export PairingChallenge");
        PairingHandshakeRequest::export_all(&cfg).expect("export PairingHandshakeRequest");
        PairingHostEvent::export_all(&cfg).expect("export PairingHostEvent");
        PairingOfferV2::export_all(&cfg).expect("export PairingOfferV2");
        PairingRevokedNotice::export_all(&cfg).expect("export PairingRevokedNotice");
        PendingApprovalSummary::export_all(&cfg).expect("export PendingApprovalSummary");
        PinnedDraft::export_all(&cfg).expect("export PinnedDraft");
        PlanDagSnapshot::export_all(&cfg).expect("export PlanDagSnapshot");
        PlanDecisionStatus::export_all(&cfg).expect("export PlanDecisionStatus");
        PlanStepNode::export_all(&cfg).expect("export PlanStepNode");
        PlanStepStatus::export_all(&cfg).expect("export PlanStepStatus");
        ProjectPathPreflight::export_all(&cfg).expect("export ProjectPathPreflight");
        ProjectSummary::export_all(&cfg).expect("export ProjectSummary");
        PtyControlFrame::export_all(&cfg).expect("export PtyControlFrame");
        RtcSignalFrame::export_all(&cfg).expect("export RtcSignalFrame");
        QuotaSnapshotDto::export_all(&cfg).expect("export QuotaSnapshotDto");
        QuotaUsageSnapshot::export_all(&cfg).expect("export QuotaUsageSnapshot");
        RoleSessionRuntimeSummary::export_all(&cfg).expect("export RoleSessionRuntimeSummary");
        RoleSlotBinding::export_all(&cfg).expect("export RoleSlotBinding");
        RouteTier::export_all(&cfg).expect("export RouteTier");
        SafeSwitchbackState::export_all(&cfg).expect("export SafeSwitchbackState");
        SearchHit::export_all(&cfg).expect("export SearchHit");
        SecurityCheckItem::export_all(&cfg).expect("export SecurityCheckItem");
        SecurityCheckStatus::export_all(&cfg).expect("export SecurityCheckStatus");
        SecurityPostureReport::export_all(&cfg).expect("export SecurityPostureReport");
        SessionTrustRule::export_all(&cfg).expect("export SessionTrustRule");
        SlashCommandItem::export_all(&cfg).expect("export SlashCommandItem");
        StreamKind::export_all(&cfg).expect("export StreamKind");
        SubtaskDispatchSummary::export_all(&cfg).expect("export SubtaskDispatchSummary");
        SupervisorEscalationDto::export_all(&cfg).expect("export SupervisorEscalationDto");
        SupervisorEscalationSeverity::export_all(&cfg)
            .expect("export SupervisorEscalationSeverity");
        SupervisorNoteEntry::export_all(&cfg).expect("export SupervisorNoteEntry");
        SupervisorStatusSnapshot::export_all(&cfg).expect("export SupervisorStatusSnapshot");
        SyntaxTokenKind::export_all(&cfg).expect("export SyntaxTokenKind");
        TaskAssetSummary::export_all(&cfg).expect("export TaskAssetSummary");
        TaskDetail::export_all(&cfg).expect("export TaskDetail");
        TaskTeamTopologySnapshot::export_all(&cfg).expect("export TaskTeamTopologySnapshot");
        TeamTemplateDto::export_all(&cfg).expect("export TeamTemplateDto");
        TurnCheckpointSummary::export_all(&cfg).expect("export TurnCheckpointSummary");
        Turn1MemoryBundleDto::export_all(&cfg).expect("export Turn1MemoryBundleDto");
        ProactiveGuardrailTrigger::export_all(&cfg).expect("export ProactiveGuardrailTrigger");
        SelfEvolutionConfigDto::export_all(&cfg).expect("export SelfEvolutionConfigDto");
        SelfEvolutionSnapshotDto::export_all(&cfg).expect("export SelfEvolutionSnapshotDto");
        SessionLearningAttributionDto::export_all(&cfg)
            .expect("export SessionLearningAttributionDto");
        UnifiedInboxItem::export_all(&cfg).expect("export UnifiedInboxItem");
        UnifiedInboxKind::export_all(&cfg).expect("export UnifiedInboxKind");
        V1ImportCandidateStatus::export_all(&cfg).expect("export V1ImportCandidateStatus");
        V1ProjectImportCandidate::export_all(&cfg).expect("export V1ProjectImportCandidate");
        V1ProjectImportPreview::export_all(&cfg).expect("export V1ProjectImportPreview");
        WorkspaceFileMatch::export_all(&cfg).expect("export WorkspaceFileMatch");
        WorktreeGcCandidate::export_all(&cfg).expect("export WorktreeGcCandidate");
        OptimizationSurfaceKind::export_all(&cfg).expect("export OptimizationSurfaceKind");
        RemoteBaselineState::export_all(&cfg).expect("export RemoteBaselineState");
        OptimizationFindingStatus::export_all(&cfg).expect("export OptimizationFindingStatus");
        OptimizationFindingSeverity::export_all(&cfg).expect("export OptimizationFindingSeverity");
        OptimizationFindingSource::export_all(&cfg).expect("export OptimizationFindingSource");
        OptimizationRunDisposition::export_all(&cfg).expect("export OptimizationRunDisposition");
        OptimizationRole::export_all(&cfg).expect("export OptimizationRole");
        FeatureMicroSpecCardDto::export_all(&cfg).expect("export FeatureMicroSpecCardDto");
        ProjectFeatureNodeDto::export_all(&cfg).expect("export ProjectFeatureNodeDto");
        OptimizationRoleOverrideDto::export_all(&cfg).expect("export OptimizationRoleOverrideDto");
        ProjectOptimizationConfigDto::export_all(&cfg)
            .expect("export ProjectOptimizationConfigDto");
        OptimizationFindingDto::export_all(&cfg).expect("export OptimizationFindingDto");
        FoundationBridgeSummaryDto::export_all(&cfg).expect("export FoundationBridgeSummaryDto");
        ScheduleSelectionDto::export_all(&cfg).expect("export ScheduleSelectionDto");
        OptimizationRoleStatus::export_all(&cfg).expect("export OptimizationRoleStatus");
        OptimizationDiffTier::export_all(&cfg).expect("export OptimizationDiffTier");
        OptimizationRoleReceiptDto::export_all(&cfg).expect("export OptimizationRoleReceiptDto");
        SingleGateCheckDto::export_all(&cfg).expect("export SingleGateCheckDto");
        FourGateEvaluationDto::export_all(&cfg).expect("export FourGateEvaluationDto");
        StartOptimizationRunInput::export_all(&cfg).expect("export StartOptimizationRunInput");
        OptimizationRunDto::export_all(&cfg).expect("export OptimizationRunDto");
        OptimizationDiffResultDto::export_all(&cfg).expect("export OptimizationDiffResultDto");
        OptimizationConsoleSnapshotDto::export_all(&cfg)
            .expect("export OptimizationConsoleSnapshotDto");

        // Dynamically discover every generated `.ts` declaration so barrel index never drifts.
        let mut names: Vec<String> = std::fs::read_dir(&export_dir)
            .expect("read ts export dir")
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                if path.extension()?.to_str()? != "ts" {
                    return None;
                }
                let stem = path.file_stem()?.to_str()?;
                if stem == "index" {
                    return None;
                }
                Some(stem.to_owned())
            })
            .collect();
        names.sort();
        names.dedup();
        assert!(names.len() >= 45, "expected >= 45 generated bindings");

        let mut barrel = String::from(
            "// Auto-generated by `cargo test -p cc-protocol export_bindings`. Do not edit manually.\n",
        );
        for name in names {
            barrel.push_str(&format!("export type {{ {name} }} from './{name}';\n"));
        }
        std::fs::write(export_dir.join("index.ts"), barrel).expect("write generated index.ts");
    }

    #[test]
    fn host_settings_patch_distinguishes_omitted_null_clear_and_set_values() {
        let omitted: HostSettingsPatch = serde_json::from_str("{}").expect("parse empty patch");
        assert_eq!(omitted.relay_url, None);
        assert_eq!(omitted.dnd_start_hhmm, None);

        let cleared: HostSettingsPatch = serde_json::from_str(
            r#"{"relayUrl":null,"dndStartHhmm":null,"dndEndHhmm":null,"managedCloneRoot":"/Users/gordon/repos"}"#,
        )
        .expect("parse clear patch");
        assert_eq!(cleared.relay_url, Some(None));
        assert_eq!(cleared.dnd_start_hhmm, Some(None));
        assert_eq!(cleared.dnd_end_hhmm, Some(None));
        assert_eq!(cleared.dnd_timezone, None);
        assert_eq!(
            cleared.managed_clone_root.as_deref(),
            Some("/Users/gordon/repos")
        );

        let updated: HostSettingsPatch = serde_json::from_str(
            r#"{"relayUrl":"wss://relay.example.com/ws/e2ee","dndStartHhmm":"23:00","dndEndHhmm":"08:00","dndTimezone":"Asia/Shanghai"}"#,
        )
        .expect("parse set patch");
        assert_eq!(
            updated.relay_url,
            Some(Some("wss://relay.example.com/ws/e2ee".to_owned()))
        );
        assert_eq!(updated.dnd_start_hhmm, Some(Some("23:00".to_owned())));
        assert_eq!(updated.dnd_end_hhmm, Some(Some("08:00".to_owned())));
        assert_eq!(
            updated.dnd_timezone,
            Some(Some("Asia/Shanghai".to_owned()))
        );

        // Round-trip over named MessagePack wire codec
        let (bytes, compressed) = FrameCodec::encode_named(&updated).expect("rmp encode");
        let decoded: HostSettingsPatch =
            FrameCodec::decode_named(&bytes, compressed).expect("rmp decode");
        assert_eq!(decoded, updated);
    }

    #[test]
    fn project_commands_and_events_roundtrip_json_and_named_msgpack() {
        let omitted: ClientCommand = serde_json::from_str(
            r#"{"type":"update_project_settings","project_id":"proj-1","max_concurrent":4}"#,
        )
        .expect("parse omitted deploy_command");
        assert_eq!(
            omitted,
            ClientCommand::UpdateProjectSettings {
                project_id: "proj-1".into(),
                default_branch: None,
                safe_commands: None,
                deploy_command: None,
                max_concurrent: Some(4),
                fallback_chain: None,
            }
        );

        let cleared: ClientCommand = serde_json::from_str(
            r#"{"type":"update_project_settings","project_id":"proj-1","deploy_command":null}"#,
        )
        .expect("parse null deploy_command");
        assert_eq!(
            cleared,
            ClientCommand::UpdateProjectSettings {
                project_id: "proj-1".into(),
                default_branch: None,
                safe_commands: None,
                deploy_command: Some(None),
                max_concurrent: None,
                fallback_chain: None,
            }
        );

        let updated = ClientCommand::UpdateProjectSettings {
            project_id: "proj-1".into(),
            default_branch: Some("develop".into()),
            safe_commands: Some(vec!["cargo test".into(), "pnpm lint".into()]),
            deploy_command: Some(Some("pnpm deploy".into())),
            max_concurrent: Some(6),
            fallback_chain: Some(builtin_project_fallback_chain()),
        };
        for cmd in [omitted, cleared, updated] {
            let (bytes, comp) = FrameCodec::encode_named(&cmd).expect("rmp encode cmd");
            let decoded: ClientCommand = FrameCodec::decode_named(&bytes, comp).expect("rmp cmd");
            assert_eq!(decoded, cmd);
        }

        let summary = ProjectSummary {
            project_id: "proj-01".into(),
            name: "cc-agent-rs".into(),
            repo_path: "/Users/gordon/githome/cc-agent-rs".into(),
            github_repo: Some("GOD-OF-PPT/cc-agent-rs".into()),
            default_branch: "main".into(),
            safe_commands: vec!["cargo test".into()],
            deploy_command: Some("pnpm build".into()),
            max_concurrent: 4,
            fallback_chain: builtin_project_fallback_chain(),
            created_at_ms: 1_760_000_000_000,
        };
        for ev in [
            DomainEvent::ProjectRegistered {
                project: summary.clone(),
            },
            DomainEvent::ProjectUpdated { project: summary },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&ev).expect("rmp encode ev");
            let decoded: DomainEvent = FrameCodec::decode_named(&bytes, comp).expect("rmp ev");
            assert_eq!(decoded, ev);
        }
    }

    #[test]
    fn task_commands_and_events_roundtrip_json_and_named_msgpack() {
        let create_cmd = ClientCommand::CreateTask {
            project_id: "proj-01".into(),
            title: "修复 Worktree 互斥锁".into(),
            work_mode: WorkMode::Worktree,
            base_branch: Some("main".into()),
            triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".into(),
                effort: EffortLevel::High,
            },
            channel_id: Some("default".into()),
            permission_level: Some(PermissionLevel::Supervised),
            team_template_id: None,
        };
        let cancel_cmd = ClientCommand::CancelTask {
            task_id: "task-01".into(),
        };
        for cmd in [create_cmd, cancel_cmd] {
            let json = serde_json::to_string(&cmd).expect("json cmd");
            let from_json: ClientCommand = serde_json::from_str(&json).expect("parse cmd");
            assert_eq!(from_json, cmd);
            let (bytes, comp) = FrameCodec::encode_named(&cmd).expect("rmp cmd");
            let from_rmp: ClientCommand = FrameCodec::decode_named(&bytes, comp).expect("dec cmd");
            assert_eq!(from_rmp, cmd);
        }

        let detail = TaskDetail {
            host_id: "host-mac-01".into(),
            task_id: "task-01".into(),
            project_id: "proj-01".into(),
            title: "修复 Worktree 互斥锁".into(),
            work_mode: WorkMode::Worktree,
            status: TaskStatus::Queued,
            last_turn_seq: 0,
            permission_level: PermissionLevel::Supervised,
            default_triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".into(),
                effort: EffortLevel::High,
            },
            channel_id: Some("default".into()),
            disposal_policy: DisposalPolicy::CreatePr,
            branch_name: Some("cc/fix-mutex-a1b2c3".into()),
            base_branch: Some("main".into()),
            worktree_path: Some("/Users/gordon/.cc-agent-rs/worktrees/proj-01/task-01".into()),
            pending_approval_count: 0,
            session_trust_rules: Vec::new(),
            checkpoints: None,
            safe_switchback: None,
            external_takeover: None,
            goal_state: None,
            active_plan: None,
            team_topology: None,
            muted_until_ms: None,
            archived_at_ms: None,
            created_at_ms: 1_760_000_000_000,
            updated_at_ms: 1_760_000_000_000,
        };
        for ev in [
            DomainEvent::TaskCreated { task: detail },
            DomainEvent::TaskStatusChanged {
                status: TaskStatus::Cancelled,
                reason: Some("用户取消任务".into()),
            },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&ev).expect("rmp ev");
            let decoded: DomainEvent = FrameCodec::decode_named(&bytes, comp).expect("dec ev");
            assert_eq!(decoded, ev);
        }
    }

    #[test]
    fn approval_and_session_trust_events_roundtrip_and_preserve_backward_compat() {
        let rule = SessionTrustRule {
            rule_id: "rule-01".into(),
            kind: "shell_prefix".into(),
            pattern: "cargo nextest".into(),
            created_at_ms: 1_760_000_000_500,
        };
        let events = [
            DomainEvent::ApprovalResolved {
                approval_id: "appr-01".into(),
                decision: ApprovalResolution::AllowSession,
                decided_by: "Gordon 的 iPhone".into(),
                updated_input_json: Some(r#"{"command":"cargo nextest run"}"#.into()),
            },
            DomainEvent::ApprovalHibernated {
                approval_id: "appr-01".into(),
            },
            DomainEvent::SessionTrustUpdated {
                rules: vec![rule.clone()],
            },
        ];
        for ev in events {
            let json = serde_json::to_string(&ev).expect("json ev");
            let from_json: DomainEvent = serde_json::from_str(&json).expect("parse ev");
            assert_eq!(from_json, ev);
            let (bytes, comp) = FrameCodec::encode_named(&ev).expect("rmp ev");
            let from_rmp: DomainEvent = FrameCodec::decode_named(&bytes, comp).expect("dec ev");
            assert_eq!(from_rmp, ev);
        }

        // Backward-compat: older ApprovalResolved without updated_input_json decodes cleanly.
        let legacy_resolved: DomainEvent = serde_json::from_str(
            r#"{"kind":"approval_resolved","approval_id":"appr-legacy","decision":"allow_once","decided_by":"Mac"}"#,
        )
        .expect("decode legacy approval_resolved");
        assert_eq!(
            legacy_resolved,
            DomainEvent::ApprovalResolved {
                approval_id: "appr-legacy".into(),
                decision: ApprovalResolution::AllowOnce,
                decided_by: "Mac".into(),
                updated_input_json: None,
            }
        );

        let err_invalid = AppError::from_code(ErrorCode::InvalidApprovalInputJson, None, None);
        assert_eq!(err_invalid.recovery.label, "还原原参数");
        let err_race = AppError::from_code(ErrorCode::ApprovalAlreadyResolved, None, None);
        assert_eq!(err_race.recovery.label, "同步最新状态");
    }

    #[test]
    fn diff_viewport_comments_and_external_ide_error_roundtrip_and_compat() {
        let changed = ChangedFileSummary {
            rel_path: "crates/cc-engine/src/workspace_inspector.rs".into(),
            status: "M".into(),
            additions: 128,
            deletions: 34,
            is_binary: false,
            collapsed_by_default: false,
            blake3_hex: "a".repeat(64),
        };
        let comment = DiffCommentItem {
            comment_id: "cmt-01".into(),
            task_id: "task-01".into(),
            rel_path: changed.rel_path.clone(),
            line_no: 42,
            side: DiffSide::New,
            body: "请补充路径穿越防线单测".into(),
            status: "draft".into(),
            created_at_ms: 1_760_000_000_999,
        };
        let spans = vec![vec![
            DiffSyntaxSpan {
                text: "pub fn ".into(),
                token: SyntaxTokenKind::Keyword,
            },
            DiffSyntaxSpan {
                text: "inspect".into(),
                token: SyntaxTokenKind::Function,
            },
        ]];
        let vp = DiffViewport {
            rel_path: changed.rel_path.clone(),
            start_line: 0,
            total_lines: 10_000,
            lines: vec!["+pub fn inspect() {}".into()],
            old_line_numbers: vec![None],
            new_line_numbers: vec![Some(42)],
            is_binary: false,
            collapsed_by_default: false,
            highlighted_tokens_json: Some(serde_json::to_string(&spans).expect("spans json")),
        };
        let (vp_bytes, vp_comp) = FrameCodec::encode_named(&vp).expect("encode vp");
        let vp_dec: DiffViewport = FrameCodec::decode_named(&vp_bytes, vp_comp).expect("decode vp");
        assert_eq!(vp_dec, vp);

        // Legacy DiffViewport without S-14 optional fields decodes with clean defaults
        let legacy_vp: DiffViewport = serde_json::from_str(
            r#"{"relPath":"src/lib.rs","startLine":0,"totalLines":1,"lines":["+x"]}"#,
        )
        .expect("decode legacy DiffViewport");
        assert!(legacy_vp.highlighted_tokens_json.is_none());
        assert!(legacy_vp.old_line_numbers.is_empty());

        for cmd in [
            ClientCommand::UpdateDiffComment {
                task_id: "task-01".into(),
                comment_id: "cmt-01".into(),
                body: "更新后的批注内容".into(),
            },
            ClientCommand::DeleteDiffComment {
                task_id: "task-01".into(),
                comment_id: "cmt-01".into(),
            },
            ClientCommand::SubmitDiffCommentsBatch {
                task_id: "task-01".into(),
                comment_ids: vec!["cmt-01".into()],
            },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&cmd).expect("rmp cmd");
            let dec: ClientCommand = FrameCodec::decode_named(&bytes, comp).expect("dec cmd");
            assert_eq!(dec, cmd);
        }

        for ev in [
            DomainEvent::WorkspaceDiffUpdated {
                changed_files: vec![changed],
            },
            DomainEvent::DiffCommentsUpdated {
                comments: vec![comment],
            },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&ev).expect("rmp ev");
            let dec: DomainEvent = FrameCodec::decode_named(&bytes, comp).expect("dec ev");
            assert_eq!(dec, ev);
        }

        let ide_err = AppError::from_code(ErrorCode::ExternalIdeNotFound, None, None);
        assert_eq!(ide_err.recovery.kind, "open_ide_settings");
        assert_eq!(ide_err.recovery.label, "前往设置更换 IDE");
    }

    #[test]
    fn pty_control_frame_and_spawn_failed_error_roundtrip_and_compat() {
        let spawn_err = AppError::from_code(
            ErrorCode::PtySpawnFailed,
            Some("MacBook-Pro".into()),
            None,
        );
        assert_eq!(
            spawn_err.summary,
            "工作区终端启动失败，请确认任务目录存在或重试"
        );
        assert_eq!(spawn_err.recovery.kind, "restart_pty");
        assert_eq!(spawn_err.recovery.label, "重启终端");

        let frames = [
            PtyControlFrame::Open {
                task_id: "task-15".into(),
                cols: 120,
                rows: 32,
                client_id: Some("desktop-1".into()),
            },
            PtyControlFrame::Input {
                task_id: Some("task-15".into()),
                bytes: b"pnpm dev\r".to_vec(),
            },
            PtyControlFrame::Resize {
                task_id: Some("task-15".into()),
                cols: 100,
                rows: 28,
            },
            PtyControlFrame::SetPaused {
                task_id: Some("task-15".into()),
                paused: true,
            },
            PtyControlFrame::Close {
                task_id: Some("task-15".into()),
            },
            PtyControlFrame::Output {
                task_id: "task-15".into(),
                bytes: b"Local: http://localhost:5173/\r\n".to_vec(),
                dropped_bytes: 16_384,
                shared_client_count: 2,
                is_replay: true,
            },
            PtyControlFrame::Exited {
                task_id: "task-15".into(),
                exit_code: Some(130),
            },
            PtyControlFrame::SpawnFailed {
                task_id: "task-15".into(),
                error: spawn_err,
            },
        ];

        for frame in frames {
            let json = serde_json::to_string(&frame).expect("json pty frame");
            let from_json: PtyControlFrame =
                serde_json::from_str(&json).expect("decode json pty frame");
            assert_eq!(from_json, frame);

            let (bytes, compressed) = FrameCodec::encode_named(&frame).expect("rmp pty frame");
            let header = RoutingHeader::new(
                if compressed { FLAG_ZSTD_COMPRESSED } else { 0 },
                StreamKind::Pty,
                [0x15; 16],
                7,
                bytes.len() as u32,
            )
            .expect("pty routing header");
            let wire = WireFrame {
                header,
                nonce: [3u8; AEAD_NONCE_LEN],
                ciphertext: bytes,
            }
            .encode_wire()
            .expect("encode pty wire");
            let decoded_wire = WireFrame::decode_wire(&wire).expect("decode pty wire");
            assert_eq!(decoded_wire.header.stream_kind, StreamKind::Pty);
            let from_rmp: PtyControlFrame = FrameCodec::decode_named(
                &decoded_wire.ciphertext,
                decoded_wire.header.is_compressed(),
            )
            .expect("decode rmp pty frame");
            assert_eq!(from_rmp, frame);
        }

        // Backward-compat: older PtyControlFrame without optional fields decodes with clean defaults.
        let minimal_output: PtyControlFrame =
            serde_json::from_str(r#"{"kind":"output","task_id":"task-15","bytes":[65,66]}"#)
                .expect("decode minimal pty output");
        assert_eq!(
            minimal_output,
            PtyControlFrame::Output {
                task_id: "task-15".into(),
                bytes: vec![65, 66],
                dropped_bytes: 0,
                shared_client_count: 0,
                is_replay: false,
            }
        );
    }

    #[test]
    fn s17_agy_protocol_extensions_roundtrip_json_msgpack_and_backward_compat() {
        let model = HarnessModelDescriptor {
            harness: HarnessKind::Agy,
            canonical_id: "claude-opus-4-6".into(),
            display_name: "Claude Opus 4.6 (AGY)".into(),
            aliases: vec!["opus".into(), "opus-4-6".into()],
            supported_efforts: vec![EffortLevel::Medium, EffortLevel::High, EffortLevel::Max],
            supports_images: true,
        };
        let channel = HarnessChannelDescriptor {
            harness: HarnessKind::Droid,
            channel_id: "sub-b".into(),
            display_name: "订阅通道 B (sub-b)".into(),
            is_default: false,
        };
        let report = HostDoctorReport {
            host_id: "host-mac-01".into(),
            service_active: true,
            tools_json: "[]".into(),
            checked_at_ms: 1_760_000_000_000,
            discovered_models: vec![model.clone()],
            channels: vec![channel.clone()],
        };
        let resume_cmd = ClientCommand::ResumeSuspendedTurn {
            task_id: "task-agy-17".into(),
        };
        let steer_wait = DomainEvent::TurnSteered {
            turn_seq: 2,
            mode: SteerMode::SoftPreempt,
            text: "请改用 tokio::select!".into(),
            waiting_tool_call_id: Some("call-shell-9".into()),
        };
        let doctor_ev = DomainEvent::HostDoctorUpdated {
            tools_json: "[]".into(),
            service_active: true,
            discovered_models: vec![model],
            channels: vec![channel],
        };
        let switched_ev = DomainEvent::ExecutorSwitched {
            from_session_id: "sess-1".into(),
            to_session_id: "sess-1".into(),
            to: ExecutorTriple {
                harness: HarnessKind::Droid,
                model_id: "claude-opus-5-5".into(),
                effort: EffortLevel::High,
            },
            channel_id: Some("sub-b".into()),
            lineage_count: 0,
        };

        let (r_bytes, r_comp) = FrameCodec::encode_named(&report).expect("encode report");
        assert_eq!(
            FrameCodec::decode_named::<HostDoctorReport>(&r_bytes, r_comp).expect("decode report"),
            report
        );
        let (c_bytes, c_comp) = FrameCodec::encode_named(&resume_cmd).expect("encode cmd");
        assert_eq!(
            FrameCodec::decode_named::<ClientCommand>(&c_bytes, c_comp).expect("decode cmd"),
            resume_cmd
        );
        for ev in [steer_wait, doctor_ev, switched_ev] {
            let json = serde_json::to_string(&ev).expect("json ev");
            assert_eq!(serde_json::from_str::<DomainEvent>(&json).expect("parse ev"), ev);
            let (e_bytes, e_comp) = FrameCodec::encode_named(&ev).expect("encode ev");
            assert_eq!(
                FrameCodec::decode_named::<DomainEvent>(&e_bytes, e_comp).expect("decode ev"),
                ev
            );
        }

        // Backward-compat: older wire payloads omitting `#[serde(default)]` S-17/S-19 fields still decode cleanly.
        let legacy_report: HostDoctorReport = serde_json::from_str(
            r#"{"hostId":"h1","serviceActive":true,"toolsJson":"[]","checkedAtMs":100}"#,
        )
        .expect("decode legacy report");
        assert!(legacy_report.discovered_models.is_empty());
        assert!(legacy_report.channels.is_empty());

        let legacy_steer: DomainEvent = serde_json::from_str(
            r#"{"kind":"turn_steered","turn_seq":1,"mode":"native_live","text":"hi"}"#,
        )
        .expect("decode legacy turn_steered");
        assert_eq!(
            legacy_steer,
            DomainEvent::TurnSteered {
                turn_seq: 1,
                mode: SteerMode::NativeLive,
                text: "hi".into(),
                waiting_tool_call_id: None,
            }
        );
    }

    #[test]
    fn s20_equivalence_group_quota_dto_and_backward_compat_defaults() {
        // 1. Legacy EffectiveSettings JSON without S-20 fields MUST default quota_warning_pct to 80
        //    (never 0!) and hydrate the built-in `opus-5.5` EquivalenceGroup.
        let legacy_settings: EffectiveSettings = serde_json::from_str(
            r#"{
                "hostId": "host-mac-01",
                "defaultTriple": {"harness": "claude", "modelId": "claude-sonnet-4-6", "effort": "high"},
                "permissionLevel": "supervised",
                "disposalPolicy": "create_pr",
                "relayUrl": null,
                "managedCloneRoot": "~/.cc-agent-rs/repos",
                "dndStartHhmm": null,
                "dndEndHhmm": null,
                "dndTimezone": null
            }"#,
        )
        .expect("decode legacy EffectiveSettings");
        assert_eq!(legacy_settings.quota_warning_pct, 80);
        assert_eq!(legacy_settings.equivalence_groups, builtin_equivalence_groups());
        assert_eq!(legacy_settings.equivalence_groups[0].id, "opus-5.5");
        assert!(legacy_settings.equivalence_groups[0].builtin);
        assert_eq!(legacy_settings.equivalence_groups[0].members.len(), 3);

        // 2. HostSettingsPatch omits untouched S-20 fields so legacy S-07 patches never clobber them
        let legacy_patch: HostSettingsPatch =
            serde_json::from_str(r#"{"permissionLevel":"full_auto"}"#).expect("legacy patch");
        assert!(legacy_patch.equivalence_groups.is_none());
        assert!(legacy_patch.quota_warning_pct.is_none());
        let serialized_legacy_patch = serde_json::to_string(&legacy_patch).expect("ser patch");
        assert!(!serialized_legacy_patch.contains("equivalenceGroups"));
        assert!(!serialized_legacy_patch.contains("quotaWarningPct"));

        // 3. Round-trip QuotaSnapshotDto & EquivalenceGroup across JSON and named MessagePack
        let dto = QuotaSnapshotDto {
            harness: HarnessKind::Droid,
            channel_id: "sub-b".into(),
            usage_pct: 84.5,
            health: QuotaHealth::Warning,
            resets_at_ms: Some(1_760_003_600_000),
            updated_at_ms: 1_760_000_000_000,
        };
        let (q_bytes, q_comp) = FrameCodec::encode_named(&dto).expect("rmp encode quota dto");
        assert_eq!(
            FrameCodec::decode_named::<QuotaSnapshotDto>(&q_bytes, q_comp)
                .expect("rmp decode quota dto"),
            dto
        );

        let legacy_project: ProjectSummary = serde_json::from_str(
            r#"{
                "projectId": "p1",
                "name": "demo",
                "repoPath": "/tmp/demo",
                "defaultBranch": "main",
                "maxConcurrent": 3,
                "createdAtMs": 100
            }"#,
        )
        .expect("decode legacy ProjectSummary");
        assert!(legacy_project.fallback_chain.is_empty());
    }

    #[test]
    fn s21_handoff_and_safe_switchback_protocol_roundtrip() {
        let err = AppError::from_code(
            ErrorCode::HandoffArtifactFailed,
            Some("host-mac".into()),
            Some(HarnessKind::Claude),
        );
        assert_eq!(err.code, ErrorCode::HandoffArtifactFailed);
        assert_eq!(
            serde_json::to_string(&err.code).expect("ser code"),
            "\"HANDOFF_ARTIFACT_FAILED\""
        );
        assert_eq!(
            err.summary,
            "跨执行器交接包生成失败，已安全保持原执行器会话不变"
        );
        assert_eq!(err.recovery.label, "重试切换");

        let sb = SafeSwitchbackState {
            preferred_triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-opus-5-5".into(),
                effort: EffortLevel::High,
            },
            preferred_channel_id: Some("default".into()),
            pending_safe_point: true,
        };
        let events = [
            DomainEvent::HandoffPrepared {
                from: sb.preferred_triple.clone(),
                authoritative_verbatim: true,
                artifact_path: ".agents/task/handoff-1.md".into(),
                preview_markdown: Some("# Verbatim Handoff".into()),
            },
            DomainEvent::SafeSwitchbackUpdated {
                state: Some(sb.clone()),
            },
            DomainEvent::SafeSwitchbackUpdated { state: None },
        ];
        for ev in events {
            let (bytes, comp) = FrameCodec::encode_named(&ev).expect("rmp encode");
            let decoded: DomainEvent = FrameCodec::decode_named(&bytes, comp).expect("rmp decode");
            assert_eq!(decoded, ev);
        }

        // Legacy HandoffPrepared JSON without preview_markdown defaults cleanly to None
        let legacy_handoff: DomainEvent = serde_json::from_str(
            r#"{"kind":"handoff_prepared","from":{"harness":"claude","modelId":"claude-opus-5-5","effort":"high"},"authoritative_verbatim":true,"artifact_path":".agents/task/handoff-1.md"}"#,
        )
        .expect("decode legacy handoff");
        assert!(matches!(
            legacy_handoff,
            DomainEvent::HandoffPrepared {
                preview_markdown: None,
                ..
            }
        ));

        // CancelSafeSwitchback command roundtrip
        let cancel_cmd = ClientCommand::CancelSafeSwitchback {
            task_id: "task-21".into(),
        };
        let (cmd_bytes, cmd_comp) = FrameCodec::encode_named(&cancel_cmd).expect("encode cmd");
        let decoded_cmd: ClientCommand =
            FrameCodec::decode_named(&cmd_bytes, cmd_comp).expect("decode cmd");
        assert_eq!(decoded_cmd, cancel_cmd);
    }

    #[test]
    fn s22_external_session_takeover_protocol_roundtrip_and_compat() {
        let err = AppError::from_code(
            ErrorCode::ExternalSessionLocked,
            Some("host-mac".into()),
            Some(HarnessKind::Codex),
        );
        assert_eq!(err.code, ErrorCode::ExternalSessionLocked);
        assert_eq!(
            err.summary,
            "原终端仍在使用该会话，已切换为只读预览以防冲突"
        );
        assert_eq!(err.recovery.label, "刷新锁状态");

        let summary = ExternalSessionSummary {
            external_id: "codex-ext-001".into(),
            harness: HarnessKind::Codex,
            repo_path: "/Users/gordon/workspace/cc-agent-rs".into(),
            branch_name: Some("feat/auth-refresh".into()),
            title: "修复刷新 Token 竞态".into(),
            message_count: 18,
            byte_len: 12_480,
            updated_at_ms: 1_760_000_000_000,
            locked_by_external: false,
            taken_over_task_id: None,
        };
        let entry = ExternalPreviewEntry {
            role: "user".into(),
            text: "请检查 JWT refresh 边界".into(),
            ts_ms: Some(1_760_000_000_000),
        };
        let preview = ExternalSessionPreview {
            summary: summary.clone(),
            entries: vec![entry.clone()],
            truncated: false,
            resume_command: "codex resume codex-ext-001".into(),
        };
        let (p_bytes, p_comp) = FrameCodec::encode_named(&preview).expect("encode preview");
        let p_dec: ExternalSessionPreview =
            FrameCodec::decode_named(&p_bytes, p_comp).expect("decode preview");
        assert_eq!(p_dec, preview);

        let sync_ev = DomainEvent::ExternalSessionSynced {
            external_id: "codex-ext-001".into(),
            harness: HarnessKind::Codex,
            locked_by_external: false,
            delta_items: 1,
            released: false,
            resume_command: Some("codex resume codex-ext-001".into()),
            appended_entries: vec![entry],
        };
        let (e_bytes, e_comp) = FrameCodec::encode_named(&sync_ev).expect("encode sync ev");
        assert_eq!(
            FrameCodec::decode_named::<DomainEvent>(&e_bytes, e_comp).expect("decode sync ev"),
            sync_ev
        );

        // Legacy ExternalSessionSynced JSON without released/resume_command/appended_entries defaults cleanly
        let legacy_sync: DomainEvent = serde_json::from_str(
            r#"{"kind":"external_session_synced","external_id":"c1","harness":"claude","locked_by_external":false,"delta_items":2}"#,
        )
        .expect("decode legacy external_session_synced");
        assert!(matches!(
            legacy_sync,
            DomainEvent::ExternalSessionSynced {
                released: false,
                resume_command: None,
                ref appended_entries,
                ..
            } if appended_entries.is_empty()
        ));

        let delta_cmd = ClientCommand::SyncExternalSessionDelta {
            task_id: "task-22".into(),
        };
        let (c_bytes, c_comp) = FrameCodec::encode_named(&delta_cmd).expect("encode cmd");
        assert_eq!(
            FrameCodec::decode_named::<ClientCommand>(&c_bytes, c_comp).expect("decode cmd"),
            delta_cmd
        );
    }

    #[test]
    fn s23_goal_mode_protocol_roundtrip_and_compat() {
        let invalid_err = AppError::from_code(
            ErrorCode::InvalidGoalContract,
            Some("host-mac".into()),
            None,
        );
        assert_eq!(
            serde_json::to_string(&invalid_err.code).expect("ser invalid code"),
            "\"INVALID_GOAL_CONTRACT\""
        );
        assert_eq!(invalid_err.recovery.label, "定位错误字段");

        let ratchet_err = AppError::from_code(
            ErrorCode::GoalRatchetViolation,
            Some("host-mac".into()),
            Some(HarnessKind::Claude),
        );
        assert_eq!(
            serde_json::to_string(&ratchet_err.code).expect("ser ratchet code"),
            "\"GOAL_RATCHET_VIOLATION\""
        );
        assert_eq!(ratchet_err.recovery.label, "查看锁定清单");

        let snap = GoalStateSnapshot {
            contract: GoalContractDto {
                objective: "完成夜间离线 Goal 2.0 闭环".into(),
                acceptance_criteria: vec![GoalAcceptanceCriterion {
                    id: "ac-1".into(),
                    title: "cargo test 全绿".into(),
                    passes: true,
                    evidence: "exit 0".into(),
                    locked: true,
                }],
                verify_command: Some("cargo test --workspace".into()),
                max_iterations: 10,
                auto_rotate_context: true,
                context_rotate_percent: 75,
                completion_promise: default_goal_completion_promise(),
            },
            status: GoalRunStatus::ArmedRunning,
            current_iteration: 2,
            context_usage_pct: 78.5,
            last_verify_exit_code: Some(0),
            last_verify_output_excerpt: Some("test result: ok".into()),
            consecutive_stalled_turns: 0,
            status_reason: None,
        };
        let ev = DomainEvent::GoalIterated {
            iteration: 2,
            verify_exit_code: Some(0),
            locked_ac_count: 1,
            total_ac_count: 1,
            rotated: true,
            verify_output_excerpt: Some("test result: ok".into()),
            goal_state: Some(Box::new(snap)),
            circuit_broken: false,
        };
        let (bytes, comp) = FrameCodec::encode_named(&ev).expect("encode GoalIterated");
        let dec: DomainEvent = FrameCodec::decode_named(&bytes, comp).expect("decode GoalIterated");
        assert_eq!(dec, ev);

        // Legacy GoalIterated JSON without S-23 additive fields defaults cleanly
        let legacy: DomainEvent = serde_json::from_str(
            r#"{"kind":"goal_iterated","iteration":1,"verify_exit_code":null,"locked_ac_count":0,"total_ac_count":2,"rotated":false}"#,
        )
        .expect("decode legacy goal_iterated");
        assert!(matches!(
            legacy,
            DomainEvent::GoalIterated {
                verify_output_excerpt: None,
                goal_state: None,
                circuit_broken: false,
                ..
            }
        ));
    }

    #[test]
    fn s24_plan_dag_protocol_roundtrip_and_compat() {
        let invalid_dag = AppError::from_code(
            ErrorCode::InvalidPlanDag,
            Some("host-mac".into()),
            Some(HarnessKind::Claude),
        );
        assert_eq!(
            serde_json::to_string(&invalid_dag.code).expect("ser invalid dag"),
            "\"INVALID_PLAN_DAG\""
        );
        assert_eq!(invalid_dag.recovery.label, "同步最新状态");

        let already_decided = AppError::from_code(
            ErrorCode::PlanAlreadyDecided,
            Some("host-mac".into()),
            None,
        );
        assert_eq!(
            serde_json::to_string(&already_decided.code).expect("ser already decided"),
            "\"PLAN_ALREADY_DECIDED\""
        );
        assert_eq!(already_decided.recovery.label, "同步最新状态");

        let steps = vec![
            PlanStepNode {
                step_no: 1,
                title: "梳理接口边界".into(),
                role: RoleSlot::Orchestrator,
                goal: "确认协议与存储数据结构".into(),
                depends_on: vec![],
                design_artifact_id: None,
                status: PlanStepStatus::Pending,
            },
            PlanStepNode {
                step_no: 2,
                title: "产出视觉规范稿".into(),
                role: RoleSlot::Designer,
                goal: "生成明暗双端视觉参考".into(),
                depends_on: vec![1],
                design_artifact_id: Some("art-hero-blake3-01".into()),
                status: PlanStepStatus::Pending,
            },
        ];
        let steps_json = serde_json::to_string(&steps).expect("ser steps");
        let snap = PlanDagSnapshot {
            plan_id: "plan-s24-01".into(),
            task_id: "task-01".into(),
            summary: Some("4 步 DAG 执行计划".into()),
            steps,
            status: PlanDecisionStatus::PendingApproval,
            feedback: None,
            decided_by: None,
            created_at_ms: 1_760_000_000_000,
            decided_at_ms: None,
        };
        let submitted = DomainEvent::PlanSubmitted {
            plan_id: snap.plan_id.clone(),
            steps_json,
            summary: snap.summary.clone(),
            plan: Some(Box::new(snap)),
        };
        let (bytes, comp) = FrameCodec::encode_named(&submitted).expect("encode PlanSubmitted");
        let decoded: DomainEvent =
            FrameCodec::decode_named(&bytes, comp).expect("decode PlanSubmitted");
        assert_eq!(decoded, submitted);

        let decided = DomainEvent::PlanDecided {
            plan_id: "plan-s24-01".into(),
            approved: false,
            feedback: Some("请补充回归测试步骤".into()),
            decided_by: Some("iPhone 16 Pro".into()),
        };
        let (d_bytes, d_comp) = FrameCodec::encode_named(&decided).expect("encode PlanDecided");
        let d_dec: DomainEvent =
            FrameCodec::decode_named(&d_bytes, d_comp).expect("decode PlanDecided");
        assert_eq!(d_dec, decided);

        // Legacy PlanSubmitted & PlanDecided payloads without S-24 additive fields deserialize cleanly
        let legacy_sub: DomainEvent = serde_json::from_str(
            r#"{"kind":"plan_submitted","plan_id":"p-old","steps_json":"[]"}"#,
        )
        .expect("decode legacy plan_submitted");
        assert!(matches!(
            legacy_sub,
            DomainEvent::PlanSubmitted {
                summary: None,
                plan: None,
                ..
            }
        ));
        let legacy_dec: DomainEvent = serde_json::from_str(
            r#"{"kind":"plan_decided","plan_id":"p-old","approved":true}"#,
        )
        .expect("decode legacy plan_decided");
        assert!(matches!(
            legacy_dec,
            DomainEvent::PlanDecided {
                feedback: None,
                decided_by: None,
                ..
            }
        ));
    }

    #[test]
    fn s25_team_dispatch_protocol_roundtrip_and_compat() {
        let invalid_tpl = AppError::from_code(
            ErrorCode::InvalidTeamTemplate,
            Some("host-mac".into()),
            None,
        );
        assert_eq!(
            serde_json::to_string(&invalid_tpl.code).expect("ser invalid template"),
            "\"INVALID_TEAM_TEMPLATE\""
        );
        assert_eq!(invalid_tpl.recovery.label, "定位错误字段");

        let builtin_err = AppError::from_code(
            ErrorCode::BuiltinTemplateImmutable,
            Some("host-mac".into()),
            None,
        );
        assert_eq!(
            serde_json::to_string(&builtin_err.code).expect("ser builtin err"),
            "\"BUILTIN_TEMPLATE_IMMUTABLE\""
        );
        assert_eq!(builtin_err.recovery.label, "复制为新模板");

        let baseline_err = AppError::from_code(
            ErrorCode::AgentsMdBaselineConflict,
            Some("host-mac".into()),
            None,
        );
        assert_eq!(
            serde_json::to_string(&baseline_err.code).expect("ser conflict err"),
            "\"AGENTS_MD_BASELINE_CONFLICT\""
        );
        assert_eq!(baseline_err.recovery.label, "同步最新状态");

        let templates = builtin_team_templates();
        assert_eq!(templates.len(), 1);
        assert!(templates[0].is_builtin);
        assert_eq!(templates[0].bindings.len(), 5);
        for binding in &templates[0].bindings {
            if matches!(binding.role, RoleSlot::Reviewer | RoleSlot::Supervisor) {
                assert_eq!(binding.permission_level, PermissionLevel::ReadOnly);
            }
        }

        let proposal = AgentsMdSyncProposalDto {
            proposal_id: "prop-agents-01".into(),
            task_id: "task-s25".into(),
            proposed_by: RoleSlot::Orchestrator,
            rationale: "沉淀 Reviewer 强制只读与单 Worktree 1写N读约定".into(),
            baseline_blake3: "absent".into(),
            unified_diff: "--- a/AGENTS.md\n+++ b/AGENTS.md\n@@ -0,0 +1,2 @@\n+# Rules\n+- ReadOnly Reviewer\n".into(),
            proposed_content: "# Rules\n- ReadOnly Reviewer\n".into(),
            status: PlanDecisionStatus::PendingApproval,
            decided_by: None,
            created_at_ms: 1_760_000_000_000,
        };
        let topology = TaskTeamTopologySnapshot {
            template_id: templates[0].template_id.clone(),
            template_name: templates[0].name.clone(),
            roles: vec![RoleSessionRuntimeSummary {
                role: RoleSlot::Orchestrator,
                resolved_triple: templates[0].bindings[0].primary_triple.clone(),
                permission_level: PermissionLevel::Supervised,
                active_process: false,
                waiting_write_lease: false,
                context_usage_pct: 12.5,
                updated_at_ms: 1_760_000_000_000,
            }],
            subtasks: vec![SubtaskDispatchSummary {
                subtask_id: "sub-01".into(),
                step_no: Some(2),
                role: RoleSlot::Implementer,
                resolved_triple: templates[0].bindings[2].primary_triple.clone(),
                lease_kind: "exclusive_writer".into(),
                status: PlanStepStatus::Running,
                rework_count: 1,
                summary: Some("已实现租约串行排队".into()),
                updated_at_ms: 1_760_000_000_000,
            }],
            agents_md_proposals: vec![proposal.clone()],
            supervisor: None,
        };

        for ev in [
            DomainEvent::TeamTemplatesUpdated {
                templates: templates.clone(),
            },
            DomainEvent::TeamTopologyUpdated {
                topology: Box::new(topology),
            },
            DomainEvent::AgentsMdSyncProposed {
                proposal: Box::new(proposal),
            },
            DomainEvent::AgentsMdSyncDecided {
                proposal_id: "prop-agents-01".into(),
                approved: true,
                decided_by: Some("MacBook-Pro-M4".into()),
            },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&ev).expect("encode s25 ev");
            let dec: DomainEvent = FrameCodec::decode_named(&bytes, comp).expect("decode s25 ev");
            assert_eq!(dec, ev);
        }

        for cmd in [
            ClientCommand::UpsertTeamTemplate {
                template: templates[0].clone(),
            },
            ClientCommand::DeleteTeamTemplate {
                template_id: "tpl-custom-1".into(),
            },
            ClientCommand::DecideAgentsMdSync {
                task_id: "task-s25".into(),
                proposal_id: "prop-agents-01".into(),
                approved: true,
            },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&cmd).expect("encode s25 cmd");
            let dec: ClientCommand = FrameCodec::decode_named(&bytes, comp).expect("decode s25 cmd");
            assert_eq!(dec, cmd);
        }

        let skip_reason: OfflineSkipReason =
            serde_json::from_str("\"agents_md_sync_already_decided\"").expect("decode skip reason");
        assert_eq!(skip_reason, OfflineSkipReason::AgentsMdSyncAlreadyDecided);
    }

    #[test]
    fn s26_stateless_supervisor_protocol_roundtrip_and_compat() {
        let esc = SupervisorEscalationDto {
            escalation_id: "esc-s26-001".into(),
            task_id: "task-s26".into(),
            raised_by: Some(RoleSlot::Supervisor),
            trigger: SupervisorTrigger::Stall20m,
            severity: SupervisorEscalationSeverity::Critical,
            summary: "检测到构建持续卡在依赖锁，建议暂停并切换执行器".into(),
            suggested_action: Some("暂停构建并清理 Cargo 锁文件后重试".into()),
            acknowledged: false,
            created_at_ms: 1_760_000_120_000,
        };
        let note = SupervisorNoteEntry {
            note_id: "sn-001".into(),
            trigger: SupervisorTrigger::Periodic15m,
            summary: "15m 增量巡检正常，子任务持续推进".into(),
            escalated: false,
            created_at_ms: 1_760_000_060_000,
        };
        let status = SupervisorStatusSnapshot {
            active_flight: false,
            zero_resident_process: true,
            last_inspected_event_seq: 142,
            last_wakeup_at_ms: Some(1_760_000_060_000),
            next_periodic_check_at_ms: Some(1_760_002_760_000),
            stall_deadline_at_ms: Some(1_760_001_260_000),
            shared_quota_throttled: true,
            coalesced_pending_triggers: 0,
            active_escalation: Some(esc.clone()),
            recent_notes: vec![note],
        };
        let topo = TaskTeamTopologySnapshot {
            template_id: BUILTIN_FLAGSHIP_TEAM_TEMPLATE_ID.into(),
            template_name: "旗舰 5 角色团队".into(),
            roles: vec![],
            subtasks: vec![],
            agents_md_proposals: vec![],
            supervisor: Some(status),
        };

        for ev in [
            DomainEvent::TeamTopologyUpdated {
                topology: Box::new(topo),
            },
            DomainEvent::SupervisorNoted {
                trigger: SupervisorTrigger::Stall20m,
                note: esc.summary.clone(),
                escalated: true,
                escalation: Some(esc.clone()),
            },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&ev).expect("encode s26 ev");
            let dec: DomainEvent = FrameCodec::decode_named(&bytes, comp).expect("decode s26 ev");
            assert_eq!(dec, ev);
        }

        // Backward compat: legacy SupervisorNoted JSON without `escalation` decodes cleanly
        let legacy_noted: DomainEvent = serde_json::from_str(
            r#"{"kind":"supervisor_noted","trigger":"event","note":"ok","escalated":false}"#,
        )
        .expect("decode legacy supervisor_noted");
        assert!(matches!(
            legacy_noted,
            DomainEvent::SupervisorNoted {
                escalation: None,
                ..
            }
        ));

        for cmd in [
            ClientCommand::TriggerSupervisorNow {
                task_id: "task-s26".into(),
            },
            ClientCommand::ResolveSupervisorEscalation {
                task_id: "task-s26".into(),
                escalation_id: "esc-s26-001".into(),
                steer_prompt: Some("按建议切换执行器".into()),
                pause_task: false,
            },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&cmd).expect("encode s26 cmd");
            let dec: ClientCommand = FrameCodec::decode_named(&bytes, comp).expect("decode s26 cmd");
            assert_eq!(dec, cmd);
        }

        let skip_reason: OfflineSkipReason =
            serde_json::from_str("\"escalation_already_resolved\"").expect("decode skip reason");
        assert_eq!(skip_reason, OfflineSkipReason::EscalationAlreadyResolved);
    }

    #[test]
    fn s27_design_pipeline_protocol_roundtrip_and_compat() {
        let asset = TaskAssetSummary {
            task_id: "task-s27".into(),
            blake3_hex: "a".repeat(64),
            kind: "design_mockup".into(),
            mime: "image/png".into(),
            rel_path: format!(".agents/task/assets/{}.png", "a".repeat(64)),
            byte_len: 12_345,
            width: 1440,
            height: 900,
            role: RoleSlot::Designer,
            state: AssetState::Pending,
            prompt: Some("极简线性工坊风移动端仪表盘设计稿".into()),
            created_at_ms: 1_760_000_222_000,
        };
        let (a_bytes, a_comp) = FrameCodec::encode_named(&asset).expect("encode asset summary");
        let a_dec: TaskAssetSummary =
            FrameCodec::decode_named(&a_bytes, a_comp).expect("decode asset summary");
        assert_eq!(a_dec, asset);

        let ev = DomainEvent::AssetProduced {
            blake3_hex: asset.blake3_hex.clone(),
            mime: asset.mime.clone(),
            width: asset.width,
            height: asset.height,
            role: asset.role.clone(),
            state: AssetState::Adopted,
            rel_path: Some(asset.rel_path.clone()),
            byte_len: asset.byte_len,
            prompt: asset.prompt.clone(),
        };
        let (ev_bytes, ev_comp) = FrameCodec::encode_named(&ev).expect("encode asset event");
        let ev_dec: DomainEvent =
            FrameCodec::decode_named(&ev_bytes, ev_comp).expect("decode asset event");
        assert_eq!(ev_dec, ev);
        assert!(ev.searchable_text().is_some_and(|s| s.contains("仪表盘")));

        // Backward compat: legacy AssetProduced payload without rel_path / byte_len / prompt decodes cleanly
        let legacy_ev: DomainEvent = serde_json::from_str(
            r#"{"kind":"asset_produced","blake3_hex":"deadbeef","mime":"image/png","width":800,"height":600,"role":"designer","state":"pending"}"#,
        )
        .expect("decode legacy asset_produced");
        assert!(matches!(
            legacy_ev,
            DomainEvent::AssetProduced {
                rel_path: None,
                byte_len: 0,
                prompt: None,
                ..
            }
        ));

        for cmd in [
            ClientCommand::GenerateDesignAsset {
                task_id: "task-s27".into(),
                prompt: "生成带暗色极简卡片布局的控制台设计稿".into(),
                reference_blake3: Some("b".repeat(64)),
            },
            ClientCommand::RegisterDesignMockup {
                task_id: "task-s27".into(),
                blake3_hex: "c".repeat(64),
                title: Some("本地参考设计稿 v1".into()),
            },
            ClientCommand::AdoptAsset {
                task_id: "task-s27".into(),
                blake3_hex: "a".repeat(64),
                adopt: true,
            },
        ] {
            let (bytes, comp) = FrameCodec::encode_named(&cmd).expect("encode s27 cmd");
            let dec: ClientCommand = FrameCodec::decode_named(&bytes, comp).expect("decode s27 cmd");
            assert_eq!(dec, cmd);
        }
    }

    #[test]
    fn s28_local_cron_protocol_round_trip_and_backward_compat() {
        let run = CronRunRecord {
            run_id: "run-001".into(),
            cron_id: "cron-daily-check".into(),
            task_id: "task-cron-1".into(),
            trigger_kind: CronTriggerKind::MissedCoalesced,
            coalesced_missed_count: 24,
            fired_at_ms: 1_760_086_400_000,
        };
        let job = CronJobSummary {
            cron_id: "cron-daily-check".into(),
            project_id: "proj-1".into(),
            schedule_expr: Some("0 9 * * 1-5".into()),
            run_at_ms: None,
            missed_policy: CronMissedPolicy::Queue,
            max_runs: Some(30),
            run_count: 4,
            enabled: true,
            payload: CronJobPayload {
                title: "每日工作日巡检".into(),
                prompt: "运行测试并汇总状态".into(),
                work_mode: WorkMode::Worktree,
                triple: Some(ExecutorTriple {
                    harness: HarnessKind::Claude,
                    model_id: "claude-sonnet-4-6".into(),
                    effort: EffortLevel::High,
                }),
                permission_level: Some(PermissionLevel::Supervised),
                team_template_id: None,
                grace_window_ms: None,
                recent_runs: vec![run.clone()],
            },
            last_fired_at_ms: Some(1_760_086_400_000),
            next_fire_at_ms: Some(1_760_172_800_000),
        };
        let (job_bytes, job_comp) = FrameCodec::encode_named(&job).expect("encode cron job");
        let job_dec: CronJobSummary =
            FrameCodec::decode_named(&job_bytes, job_comp).expect("decode cron job");
        assert_eq!(job_dec, job);

        let preview = CronSchedulePreview {
            valid: true,
            error_reason: None,
            next_fire_times_ms: vec![1_760_172_800_000, 1_760_259_200_000, 1_760_345_600_000],
        };
        let (p_bytes, p_comp) = FrameCodec::encode_named(&preview).expect("encode preview");
        let p_dec: CronSchedulePreview =
            FrameCodec::decode_named(&p_bytes, p_comp).expect("decode preview");
        assert_eq!(p_dec, preview);

        let ev_updated = DomainEvent::CronJobsUpdated {
            jobs: vec![job.clone()],
        };
        assert_eq!(ev_updated.kind_name(), "cron_jobs_updated");
        assert!(ev_updated.searchable_text().is_some_and(|s| s.contains("0 9 * * 1-5")));
        let (u_bytes, u_comp) = FrameCodec::encode_named(&ev_updated).expect("encode updated");
        let u_dec: DomainEvent =
            FrameCodec::decode_named(&u_bytes, u_comp).expect("decode updated");
        assert_eq!(u_dec, ev_updated);

        let ev_fired = DomainEvent::CronJobFired {
            cron_id: job.cron_id.clone(),
            run,
        };
        assert_eq!(ev_fired.kind_name(), "cron_job_fired");
        assert!(ev_fired.searchable_text().is_some_and(|s| s.contains("task-cron-1")));
        let (f_bytes, f_comp) = FrameCodec::encode_named(&ev_fired).expect("encode fired");
        let f_dec: DomainEvent =
            FrameCodec::decode_named(&f_bytes, f_comp).expect("decode fired");
        assert_eq!(f_dec, ev_fired);

        // Backward compat: omitted optional defaults decode cleanly
        let legacy_job: CronJobSummary = serde_json::from_str(
            r#"{"cronId":"cron-legacy","projectId":"proj-1","enabled":true,"payload":{"title":"T","prompt":"P","workMode":"worktree"}}"#,
        )
        .expect("decode minimal CronJobSummary");
        assert_eq!(legacy_job.missed_policy, CronMissedPolicy::Queue);
        assert_eq!(legacy_job.run_count, 0);
        assert!(legacy_job.payload.recent_runs.is_empty());

        for cmd in [
            ClientCommand::UpsertCronJob {
                job_json: serde_json::to_string(&job).expect("json"),
            },
            ClientCommand::SetCronJobEnabled {
                cron_id: job.cron_id.clone(),
                enabled: false,
            },
            ClientCommand::DeleteCronJob {
                cron_id: job.cron_id.clone(),
            },
            ClientCommand::TriggerCronNow {
                cron_id: job.cron_id.clone(),
            },
        ] {
            let (c_bytes, c_comp) = FrameCodec::encode_named(&cmd).expect("encode s28 cmd");
            let c_dec: ClientCommand =
                FrameCodec::decode_named(&c_bytes, c_comp).expect("decode s28 cmd");
            assert_eq!(c_dec, cmd);
        }

        let skip_reason: OfflineSkipReason =
            serde_json::from_str(r#""cron_job_not_found""#).expect("decode skip reason");
        assert_eq!(skip_reason, OfflineSkipReason::CronJobNotFound);

        let err_invalid = AppError::from_code(ErrorCode::InvalidCronSchedule, None, None);
        assert_eq!(err_invalid.code, ErrorCode::InvalidCronSchedule);
        let err_missing = AppError::from_code(ErrorCode::CronJobNotFound, None, None);
        assert_eq!(err_missing.code, ErrorCode::CronJobNotFound);
    }

    #[test]
    fn s29_multi_host_inbox_and_task_mute_protocol_roundtrip_and_compat() {
        assert_eq!(
            urgency_rank_for_inbox_kind(UnifiedInboxKind::SupervisorEscalation),
            0
        );
        assert_eq!(urgency_rank_for_inbox_kind(UnifiedInboxKind::Approval), 1);
        assert_eq!(urgency_rank_for_inbox_kind(UnifiedInboxKind::Plan), 2);
        assert_eq!(
            urgency_rank_for_inbox_kind(UnifiedInboxKind::AgentsMdSync),
            3
        );
        assert_eq!(
            urgency_rank_for_inbox_kind(UnifiedInboxKind::DesignAsset),
            4
        );

        assert!(!is_muted_until_active(None, 1_000));
        assert!(is_muted_until_active(Some(-1), 1_000));
        assert!(is_muted_until_active(Some(2_000), 1_000));
        assert!(!is_muted_until_active(Some(1_000), 1_000));
        assert!(!is_muted_until_active(Some(500), 1_000));

        let approval = PendingApprovalSummary {
            approval_id: "appr-win11-01".into(),
            task_id: "task-win11-01".into(),
            session_id: "sess-win11-01".into(),
            risk: RiskLevel::Medium,
            tool_name: "Bash".into(),
            input_json: r#"{"command":"cargo test --workspace"}"#.into(),
            supports_updated_input: true,
            session_trust_prefix: Some("cargo test".into()),
            hibernated: false,
            created_at_ms: 1_760_000_123_000,
        };
        let (ap_bytes, ap_comp) = FrameCodec::encode_named(&approval).expect("encode approval");
        let ap_dec: PendingApprovalSummary =
            FrameCodec::decode_named(&ap_bytes, ap_comp).expect("decode approval");
        assert_eq!(ap_dec, approval);

        let inbox_item = UnifiedInboxItem {
            item_id: "host-win11:approval:appr-win11-01".into(),
            host_id: "host-win11".into(),
            host_alias: "Win11-Workstation".into(),
            project_id: "proj-win11".into(),
            task_id: "task-win11-01".into(),
            task_title: "并发测试修复".into(),
            kind: UnifiedInboxKind::Approval,
            urgency_rank: urgency_rank_for_inbox_kind(UnifiedInboxKind::Approval),
            summary: "Bash · cargo test --workspace".into(),
            muted: false,
            created_at_ms: 1_760_000_123_000,
            approval_id: Some("appr-win11-01".into()),
            plan_id: None,
            proposal_id: None,
            asset_blake3_hex: None,
            escalation_id: None,
        };
        let (in_bytes, in_comp) = FrameCodec::encode_named(&inbox_item).expect("encode inbox item");
        let in_dec: UnifiedInboxItem =
            FrameCodec::decode_named(&in_bytes, in_comp).expect("decode inbox item");
        assert_eq!(in_dec, inbox_item);

        // Backward compat: minimal UnifiedInboxItem JSON without optional IDs decodes cleanly
        let legacy_inbox: UnifiedInboxItem = serde_json::from_str(
            r#"{"itemId":"h1:plan:p1","hostId":"h1","hostAlias":"Mac","projectId":"pr1","taskId":"t1","taskTitle":"T","kind":"plan","urgencyRank":2,"summary":"4步计划","muted":true,"createdAtMs":100}"#,
        )
        .expect("decode minimal UnifiedInboxItem");
        assert_eq!(legacy_inbox.kind, UnifiedInboxKind::Plan);
        assert!(legacy_inbox.muted);
        assert!(legacy_inbox.approval_id.is_none());

        for cmd in [
            ClientCommand::SetTaskMute {
                task_id: "task-win11-01".into(),
                muted_until_ms: Some(1_760_003_723_000),
            },
            ClientCommand::SetTaskMute {
                task_id: "task-win11-01".into(),
                muted_until_ms: Some(-1),
            },
            ClientCommand::SetTaskMute {
                task_id: "task-win11-01".into(),
                muted_until_ms: None,
            },
        ] {
            let (c_bytes, c_comp) = FrameCodec::encode_named(&cmd).expect("encode mute cmd");
            let c_dec: ClientCommand =
                FrameCodec::decode_named(&c_bytes, c_comp).expect("decode mute cmd");
            assert_eq!(c_dec, cmd);
        }

        for ev in [
            DomainEvent::TaskMuteUpdated {
                muted_until_ms: Some(-1),
            },
            DomainEvent::TaskMuteUpdated {
                muted_until_ms: None,
            },
        ] {
            assert_eq!(ev.kind_name(), "task_mute_updated");
            assert!(ev.searchable_text().is_none());
            let (e_bytes, e_comp) = FrameCodec::encode_named(&ev).expect("encode mute ev");
            let e_dec: DomainEvent =
                FrameCodec::decode_named(&e_bytes, e_comp).expect("decode mute ev");
            assert_eq!(e_dec, ev);
        }

        let legacy_mute: DomainEvent = serde_json::from_str(r#"{"kind":"task_mute_updated"}"#)
            .expect("decode legacy task_mute_updated");
        assert_eq!(
            legacy_mute,
            DomainEvent::TaskMuteUpdated {
                muted_until_ms: None
            }
        );
    }

    #[test]
    fn s30_archive_and_worktree_gc_protocol_roundtrip_and_compat() {
        assert!(is_archivable_terminal_status(TaskStatus::Completed));
        assert!(is_archivable_terminal_status(TaskStatus::Failed));
        assert!(is_archivable_terminal_status(TaskStatus::Cancelled));
        assert!(!is_archivable_terminal_status(TaskStatus::Running));
        assert!(!is_archivable_terminal_status(TaskStatus::AwaitingApproval));

        let err_not_term = AppError::from_code(
            ErrorCode::TaskNotTerminalForArchive,
            Some("host-mac".into()),
            None,
        );
        assert_eq!(err_not_term.code, ErrorCode::TaskNotTerminalForArchive);
        assert!(err_not_term.summary.contains("任务尚未完结"));

        let err_dirty = AppError::from_code(
            ErrorCode::WorktreeDirtyProtected,
            Some("host-win".into()),
            None,
        );
        assert_eq!(err_dirty.code, ErrorCode::WorktreeDirtyProtected);
        assert!(err_dirty.summary.contains("未合并或未推送改动"));

        let cand = WorktreeGcCandidate {
            task_id: "task-s30-01".into(),
            branch_name: "cc/s30-gc-test".into(),
            worktree_path: "/tmp/wt/task-s30-01".into(),
            dirty_protected: true,
            approx_bytes: 128_000_000,
            task_title: Some("脏目录保护验证".into()),
            dirty_reason: Some("存在未提交的工作区文件改动".into()),
            archived: true,
            asset_bytes: 14_000_000,
        };
        let (c_bytes, c_comp) = FrameCodec::encode_named(&cand).expect("encode candidate");
        let c_dec: WorktreeGcCandidate =
            FrameCodec::decode_named(&c_bytes, c_comp).expect("decode candidate");
        assert_eq!(c_dec, cand);

        // Legacy v2.0 minimal WorktreeGcCandidate JSON without S-30 optional fields still decodes cleanly
        let legacy_cand: WorktreeGcCandidate = serde_json::from_str(
            r#"{"taskId":"t1","branchName":"cc/t1","worktreePath":"/tmp/t1","dirtyProtected":false,"approxBytes":4096}"#,
        )
        .expect("decode legacy candidate");
        assert_eq!(legacy_cand.task_title, None);
        assert_eq!(legacy_cand.dirty_reason, None);
        assert!(!legacy_cand.archived);
        assert_eq!(legacy_cand.asset_bytes, 0);

        for ev in [
            DomainEvent::TaskArchived {
                archived: true,
                archived_at_ms: Some(1_760_000_500_000),
            },
            DomainEvent::TaskArchived {
                archived: false,
                archived_at_ms: None,
            },
            DomainEvent::WorktreeGcExecuted {
                cleaned_task_ids: vec!["t-clean-1".into(), "t-clean-2".into()],
                skipped_dirty_task_ids: vec!["t-dirty-1".into()],
                freed_bytes: 312_400_000,
            },
        ] {
            let (e_bytes, e_comp) = FrameCodec::encode_named(&ev).expect("encode s30 ev");
            let e_dec: DomainEvent = FrameCodec::decode_named(&e_bytes, e_comp).expect("decode ev");
            assert_eq!(e_dec, ev);
        }

        let skip_reason_json =
            serde_json::to_string(&OfflineSkipReason::TaskNotTerminal).expect("ser skip");
        assert_eq!(skip_reason_json, "\"task_not_terminal\"");
    }

    #[test]
    fn s31_search_hit_compat_and_native_tray_badge_state_roundtrip() {
        let legacy_hit: SearchHit = serde_json::from_str(
            r#"{"hostId":"host-mac","eventSeq":42,"projectId":"p1","taskId":"t1","kind":"message_completed","tsMs":1760000100000,"snippet":"孙进程回收"}"#,
        )
        .expect("decode legacy SearchHit");
        assert_eq!(legacy_hit.task_title, None);
        assert_eq!(legacy_hit.host_alias, None);

        let enriched_hit = SearchHit {
            host_id: "host-win11".into(),
            event_seq: 901,
            project_id: Some("proj-win".into()),
            task_id: Some("task-win".into()),
            kind: "tool_called".into(),
            ts_ms: 1_760_000_200_000,
            snippet: "…ProcessTreeGuard::kill_tree 孙进程回收完成…".into(),
            task_title: Some("Win11 句柄隔离验证".into()),
            host_alias: Some("Win11-Workstation".into()),
        };
        let (h_bytes, h_comp) = FrameCodec::encode_named(&enriched_hit).expect("encode hit");
        let h_dec: SearchHit = FrameCodec::decode_named(&h_bytes, h_comp).expect("decode hit");
        assert_eq!(h_dec, enriched_hit);

        let tray = NativeTrayBadgeState {
            pending_count: 3,
            urgent_escalation_count: 1,
            online_host_count: 2,
            total_host_count: 2,
            tooltip: "CC-AGENT · 待处理 3 项（含 1 项监督升级） · 2/2 台在线".into(),
        };
        let (t_bytes, t_comp) = FrameCodec::encode_named(&tray).expect("encode tray");
        let t_dec: NativeTrayBadgeState =
            FrameCodec::decode_named(&t_bytes, t_comp).expect("decode tray");
        assert_eq!(t_dec, tray);
    }

    #[test]
    fn s32_rtc_signal_frame_snapshot_compat_and_webauthn_errors() {
        // 1. Legacy v2.0 HostConnectionSnapshot JSON without S-32 optional fields decodes cleanly
        let legacy_snap: HostConnectionSnapshot = serde_json::from_str(
            r#"{
                "hostId":"host-mac",
                "hostAlias":"MacBook-Pro-M4",
                "phase":"ready",
                "routeTier":"tier3_relay_wss",
                "rttUs":42000,
                "clientProtocolMajor":2,
                "clientProtocolMinor":0,
                "capabilities":{
                    "protocolMajor":2,
                    "protocolMinor":0,
                    "supportsTurnRollback":true,
                    "supportsRemoteClone":true,
                    "supportsRmcpTeam":true,
                    "supportsStr0mLan":true
                },
                "relayReachable":true,
                "offlineQueuedCount":0,
                "offlineUsedBytes":0,
                "offlineQuotaBytes":8388608,
                "lastEventSeq":120,
                "statusError":null
            }"#,
        )
        .expect("decode legacy HostConnectionSnapshot");
        assert_eq!(legacy_snap.lan_transport_kind, None);
        assert_eq!(legacy_snap.relay_bytes_offloaded, 0);

        // 2. Enriched S-32 HostConnectionSnapshot round-trips cleanly
        let mut s32_snap = legacy_snap.clone();
        s32_snap.route_tier = RouteTier::Tier1LanQuic;
        s32_snap.lan_transport_kind = Some("str0m_webrtc".into());
        s32_snap.relay_bytes_offloaded = 1_048_576;
        let (s_bytes, s_comp) = FrameCodec::encode_named(&s32_snap).expect("encode snap");
        let s_dec: HostConnectionSnapshot =
            FrameCodec::decode_named(&s_bytes, s_comp).expect("decode snap");
        assert_eq!(s_dec, s32_snap);

        // 3. RtcSignalFrame variants bound to StreamKind::Rtc (5) round-trip via named MessagePack
        assert_eq!(StreamKind::Rtc as u8, 5);
        for frame in [
            RtcSignalFrame::WebRtcLanOffer {
                sdp: "v=0\r\no=- 1 2 IN IP4 127.0.0.1\r\n".into(),
                nonce_hex: "0102030405060708".into(),
            },
            RtcSignalFrame::WebRtcLanAnswer {
                sdp: "v=0\r\no=- 2 2 IN IP4 127.0.0.1\r\n".into(),
                accepted: true,
            },
            RtcSignalFrame::LanPing {
                sent_at_us: 1_234_567,
            },
            RtcSignalFrame::LanPong {
                sent_at_us: 1_234_567,
            },
        ] {
            let (f_bytes, f_comp) = FrameCodec::encode_named(&frame).expect("encode rtc signal");
            let f_dec: RtcSignalFrame =
                FrameCodec::decode_named(&f_bytes, f_comp).expect("decode rtc signal");
            assert_eq!(f_dec, frame);
        }

        // 4. WebAuthn structured AppError mappings (`S-32` §五)
        let unsup = AppError::from_code(ErrorCode::WebauthnUnsupported, None, None);
        assert_eq!(unsup.code, ErrorCode::WebauthnUnsupported);
        assert!(unsup.summary.contains("Face ID"));
        assert_eq!(unsup.recovery.label, "关闭此提示");

        let failed = AppError::from_code(ErrorCode::WebauthnVerificationFailed, None, None);
        assert_eq!(failed.code, ErrorCode::WebauthnVerificationFailed);
        assert!(failed.summary.contains("生物识别验证未通过"));
        assert_eq!(failed.recovery.label, "重试生物识别解锁");
    }

    #[test]
    fn s33_security_posture_and_chmod_error_roundtrip() {
        let report = SecurityPostureReport {
            host_id: "host-mac-studio".into(),
            checked_at_ms: 1_760_000_999_000,
            passed_count: 5,
            total_count: 6,
            data_dir_path: "/Users/gordon/.cc-agent-rs".into(),
            data_dir_permissions_tight: false,
            active_device_count: 2,
            revoked_device_count: 1,
            checks: vec![
                SecurityCheckItem {
                    id: "layer0_command_guard".into(),
                    title: "第 0 层高危命令护栏".into(),
                    status: SecurityCheckStatus::Pass,
                    detail: "30+ 规则强制生效，不可关闭".into(),
                    remediation_cmd: None,
                },
                SecurityCheckItem {
                    id: "data_dir_permissions".into(),
                    title: "本地数据目录与密钥文件权限".into(),
                    status: SecurityCheckStatus::Warn,
                    detail: "目录权限过宽 (0755)，建议收紧为 0700/0600".into(),
                    remediation_cmd: Some(
                        "chmod 700 \"/Users/gordon/.cc-agent-rs\" && chmod 600 \"/Users/gordon/.cc-agent-rs\"/*".into(),
                    ),
                },
            ],
        };

        let cmd = ClientCommand::TightenDataDirPermissions;
        let (c_bytes, c_comp) = FrameCodec::encode_named(&cmd).expect("encode tighten cmd");
        let c_dec: ClientCommand = FrameCodec::decode_named(&c_bytes, c_comp).expect("decode cmd");
        assert_eq!(c_dec, cmd);

        let ev = DomainEvent::SecurityPostureUpdated {
            report: Box::new(report.clone()),
        };
        assert_eq!(ev.kind_name(), "security_posture_updated");
        assert_eq!(ev.searchable_text(), None);
        let (e_bytes, e_comp) = FrameCodec::encode_named(&ev).expect("encode posture ev");
        let e_dec: DomainEvent = FrameCodec::decode_named(&e_bytes, e_comp).expect("decode ev");
        assert_eq!(e_dec, ev);

        let chmod_err =
            AppError::from_code(ErrorCode::DataDirChmodFailed, Some("host-mac".into()), None);
        assert_eq!(chmod_err.code, ErrorCode::DataDirChmodFailed);
        assert_eq!(
            chmod_err.summary,
            "无法自动收紧本地数据目录权限，请在宿主机手动调整"
        );
        assert_eq!(chmod_err.recovery.kind, "copy_remediation_command");
        assert_eq!(chmod_err.recovery.label, "复制修正命令");
    }

    #[test]
    fn s34_v1_import_and_cutover_protocol_roundtrip() {
        let preview = V1ProjectImportPreview {
            host_id: "host-mac-studio".into(),
            manifest_path: "/Users/gordon/.cc-agent/projects.json".into(),
            read_only_verified: true,
            candidates: vec![
                V1ProjectImportCandidate {
                    name: "cc-agent-rs".into(),
                    repo_path: "/Users/gordon/githome/cc-agent-rs".into(),
                    default_branch: "main".into(),
                    safe_commands: vec!["cargo test".into()],
                    stripped_unsafe_commands: vec!["rm -rf /".into()],
                    status: V1ImportCandidateStatus::Importable,
                    note: Some("已自动剔除 1 条高危命令".into()),
                },
                V1ProjectImportCandidate {
                    name: "missing-repo".into(),
                    repo_path: "/Users/gordon/does-not-exist".into(),
                    default_branch: "main".into(),
                    safe_commands: vec![],
                    stripped_unsafe_commands: vec![],
                    status: V1ImportCandidateStatus::MissingOrInvalidRepo,
                    note: None,
                },
            ],
        };
        let (p_bytes, p_comp) = FrameCodec::encode_named(&preview).expect("encode preview");
        let p_dec: V1ProjectImportPreview =
            FrameCodec::decode_named(&p_bytes, p_comp).expect("decode preview");
        assert_eq!(p_dec, preview);

        let report = BurnInCutoverReport {
            host_id: "host-mac-studio".into(),
            generated_at_ms: 1_760_600_000_000,
            burnin_days_elapsed: 7,
            isolation_verified: true,
            metrics: vec![BurnInMetricRow {
                id: "vps_peak_rss_mb".into(),
                label: "VPS 中继峰值常驻内存".into(),
                observed_value: "18.4 MB".into(),
                target_threshold: "< 30 MB".into(),
                passed: true,
            }],
            golden_scenarios: vec![GoldenScenarioSignoff {
                id: "GAS-01".into(),
                title: "停 VPS 本地 Goal 2.0 闭环".into(),
                passed: true,
                evidence: "cargo test s23_goal_ratchet_verify_hud PASS".into(),
            }],
            ready_for_cutover: true,
            signed_off_at_ms: Some(1_760_600_001_000),
            signed_off_note: Some("v2 零停机切流签署".into()),
        };
        let (r_bytes, r_comp) = FrameCodec::encode_named(&report).expect("encode report");
        let r_dec: BurnInCutoverReport =
            FrameCodec::decode_named(&r_bytes, r_comp).expect("decode report");
        assert_eq!(r_dec, report);

        for cmd in [
            ClientCommand::ImportV1Projects {
                manifest_path: "/tmp/projects.json".into(),
                selected_repo_paths: vec!["/Users/gordon/githome/cc-agent-rs".into()],
            },
            ClientCommand::RecordCutoverSignOff {
                checklist_digest_blake3: "ab".repeat(32),
                note: Some("GA cutover".into()),
            },
        ] {
            let (cb, cc) = FrameCodec::encode_named(&cmd).expect("encode cmd");
            let cd: ClientCommand = FrameCodec::decode_named(&cb, cc).expect("decode cmd");
            assert_eq!(cd, cmd);
        }

        let ev_imp = DomainEvent::V1ProjectsImported {
            imported_count: 3,
            skipped_count: 1,
        };
        assert_eq!(ev_imp.kind_name(), "v1_projects_imported");
        assert_eq!(ev_imp.searchable_text(), None);

        let ev_co = DomainEvent::CutoverSignOffUpdated {
            signed_off_at_ms: 1_760_600_001_000,
            checklist_digest_blake3: "cd".repeat(32),
            note: Some("signed".into()),
        };
        assert_eq!(ev_co.kind_name(), "cutover_sign_off_updated");
        assert_eq!(ev_co.searchable_text(), None);
        let (eb, ec) = FrameCodec::encode_named(&ev_co).expect("encode cutover ev");
        let ed: DomainEvent = FrameCodec::decode_named(&eb, ec).expect("decode cutover ev");
        assert_eq!(ed, ev_co);

        let err_nf = AppError::from_code(ErrorCode::V1ManifestNotFound, None, None);
        assert_eq!(err_nf.summary, "未找到指定的只读 v1 清单文件，请核对路径后重试");
        assert_eq!(err_nf.recovery.label, "修改路径");

        let err_inv = AppError::from_code(ErrorCode::V1ManifestInvalid, None, None);
        assert_eq!(err_inv.summary, "v1 项目清单 JSON 格式无效，请检查文件内容后重试");
        assert_eq!(err_inv.recovery.label, "修改路径");

        let err_inc = AppError::from_code(ErrorCode::CutoverGatesIncomplete, None, None);
        assert_eq!(err_inc.summary, "尚有必选验收门禁未通过，暂不可签署正式切流");
        assert_eq!(err_inc.recovery.label, "查看未通过项");
    }

    #[test]
    fn s38_error_code_compact_serde_and_memory_protocol_roundtrip() {
        // 1. Every ErrorCode variant round-trips identically through JSON and named MessagePack.
        for &(code, wire_name) in ErrorCode::all_variants() {
            assert_eq!(code.as_str(), wire_name);
            assert_eq!(ErrorCode::parse_str(wire_name), Some(code));
            let json = serde_json::to_string(&code).expect("json encode");
            assert_eq!(json, format!("\"{wire_name}\""));
            let dec_json: ErrorCode = serde_json::from_str(&json).expect("json decode");
            assert_eq!(dec_json, code);

            let (rmp_bytes, comp) = FrameCodec::encode_named(&code).expect("rmp encode");
            let dec_rmp: ErrorCode = FrameCodec::decode_named(&rmp_bytes, comp).expect("rmp decode");
            assert_eq!(dec_rmp, code);
        }
        assert_eq!(ErrorCode::parse_str("NOT_A_REAL_CODE"), None);

        let err_wl = AppError::from_code(ErrorCode::LearningPathOutsideWhitelist, None, None);
        assert_eq!(err_wl.code, ErrorCode::LearningPathOutsideWhitelist);
        assert_eq!(
            err_wl.summary,
            "目标路径越出受控学习目录白名单，已安全拦截写入"
        );
        assert_eq!(err_wl.recovery.label, "查看允许路径");

        // 2. Signal weights & Bayesian utility match FD-8 §8.1 / §8.3 exactly.
        assert_eq!(LearningEpisodeSignal::TurnRollback.weight(), 5);
        assert_eq!(LearningEpisodeSignal::InterruptRedirect.weight(), 5);
        assert_eq!(LearningEpisodeSignal::MidTurnSteer.weight(), 4);
        assert_eq!(LearningEpisodeSignal::PlanRejected.weight(), 4);
        assert_eq!(LearningEpisodeSignal::ApprovalDeniedWithNote.weight(), 4);
        assert_eq!(LearningEpisodeSignal::DiffBatchRework.weight(), 4);
        assert_eq!(LearningEpisodeSignal::GoldenOneShot.weight(), 3);
        assert_eq!(LearningEpisodeSignal::ManualExecutorOverride.weight(), 2);
        assert_eq!(LearningEpisodeSignal::UserCorrection.weight(), 2);
        assert!((compute_bayesian_learning_utility(0, 0) - 0.6).abs() < 1e-9);
        assert!((compute_bayesian_learning_utility(7, 0) - (10.0 / 12.0)).abs() < 1e-9);

        // 3. Round-trip S-38 ClientCommand & DomainEvent variants.
        let item = LearningItemDto {
            item_id: "mem-1".into(),
            scope: LearningScope::Global,
            project_id: None,
            category: LearningCategory::ExpressionDefect,
            slug: "clarify-short-zh-reply".into(),
            title: "短句意图转译".into(),
            content: "用户输入数字 1 表示确认首选推荐方案。".into(),
            trigger_globs: vec!["apps/client/**".into()],
            mount_tier: LearningMountTier::CoreTurn1,
            positive_count: 3,
            negative_count: 0,
            bayesian_utility: compute_bayesian_learning_utility(3, 0),
            current_revision: 1,
            source_project_ids: vec!["proj-a".into(), "proj-b".into()],
            updated_at_ms: 1_760_700_000_000,
        };
        for cmd in [
            ClientCommand::UpsertLearningItem {
                input: Box::new(LearningItemUpsertInput {
                    item_id: None,
                    scope: LearningScope::Global,
                    project_id: None,
                    category: LearningCategory::ExpressionDefect,
                    slug: "clarify-short-zh-reply".into(),
                    title: "短句意图转译".into(),
                    content: "用户输入数字 1 表示确认首选推荐方案。".into(),
                    trigger_globs: vec![],
                    mount_tier: Some(LearningMountTier::CoreTurn1),
                    reason: Some("initial".into()),
                    source_project_id: Some("proj-a".into()),
                }),
            },
            ClientCommand::RollbackLearningRevision {
                item_id: "mem-1".into(),
                target_revision_no: 1,
                reason: Some("undo bad edit".into()),
            },
            ClientCommand::DeleteLearningItem {
                item_id: "mem-1".into(),
            },
            ClientCommand::SyncGlobalMemoryBundle {
                items: vec![item.clone()],
            },
        ] {
            let (cb, cc) = FrameCodec::encode_named(&cmd).expect("encode s38 cmd");
            let cd: ClientCommand = FrameCodec::decode_named(&cb, cc).expect("decode s38 cmd");
            assert_eq!(cd, cmd);
        }

        let ev = DomainEvent::LearningItemUpserted {
            item: Box::new(item),
            op: LearningRevisionOp::Create,
        };
        assert_eq!(ev.kind_name(), "learning_item_upserted");
        assert!(ev.searchable_text().unwrap().contains("短句意图转译"));
        let (eb, ec) = FrameCodec::encode_named(&ev).expect("encode s38 ev");
        let ed: DomainEvent = FrameCodec::decode_named(&eb, ec).expect("decode s38 ev");
        assert_eq!(ed, ev);

        // 4. S-39 DistillationAllModelsExhausted & distillation protocol round-trip.
        let err_ex = AppError::from_code(ErrorCode::DistillationAllModelsExhausted, None, None);
        assert_eq!(err_ex.code, ErrorCode::DistillationAllModelsExhausted);
        assert_eq!(
            err_ex.summary,
            "自进化洗炼主备模型额度均已耗尽，待处理物料已无损保留"
        );
        assert_eq!(err_ex.recovery.label, "配置轮转备选链");

        let s39_cmds = [
            ClientCommand::UpdateSelfEvolutionConfig {
                config: Box::new(SelfEvolutionConfigDto::default()),
            },
            ClientCommand::TriggerMemoryDistillation {
                project_id: Some("proj-1".into()),
            },
        ];
        for cmd in s39_cmds {
            let (cb, cc) = FrameCodec::encode_named(&cmd).expect("encode s39 cmd");
            let cd: ClientCommand = FrameCodec::decode_named(&cb, cc).expect("decode s39 cmd");
            assert_eq!(cd, cmd);
        }

        let summary = DistillationRunSummaryDto {
            run_id: "dist-1".into(),
            trigger: DistillationTriggerKind::ManualImmediate,
            status: DistillationRunStatus::Completed,
            selected_triple: Some(ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4-6".into(),
                effort: EffortLevel::Medium,
            }),
            tier_used: 2,
            carrier_task_id: Some("task-carrier".into()),
            carrier_turn_count: 8,
            rotated_handoff: true,
            processed_episodes: 4,
            upserted_items: 2,
            pending_episodes_remaining: 0,
            stage_label: "已完成 4 条物料洗炼".into(),
            error_code: None,
            started_at_ms: 1_760_700_000_000,
            completed_at_ms: Some(1_760_700_002_000),
        };
        let ev_done = DomainEvent::MemoryDistillationCompleted {
            summary: Box::new(summary),
        };
        assert_eq!(ev_done.kind_name(), "memory_distillation_completed");
        let (db, dc) = FrameCodec::encode_named(&ev_done).expect("encode s39 ev");
        let dd: DomainEvent = FrameCodec::decode_named(&db, dc).expect("decode s39 ev");
        assert_eq!(dd, ev_done);

        // 5. S-40 OptimizerNodeInCooldown & System 2 Feature Tree / Findings protocol round-trip.
        let err_cd = AppError::from_code(ErrorCode::OptimizerNodeInCooldown, None, None);
        assert_eq!(err_cd.code, ErrorCode::OptimizerNodeInCooldown);
        assert_eq!(
            err_cd.summary,
            "该功能切片当前处于退避冷却期，避免重复空转消耗额度"
        );
        assert_eq!(err_cd.recovery.label, "切换冷区切片");

        let opt_cfg = ProjectOptimizationConfigDto::default_for_project("proj-s40");
        for cmd in [
            ClientCommand::InitOptimizationFeatureTree {
                project_id: "proj-s40".into(),
            },
            ClientCommand::UpdateOptimizationConfig {
                config: Box::new(opt_cfg.clone()),
            },
            ClientCommand::SubmitOptimizationFeedback {
                project_id: "proj-s40".into(),
                node_key: Some("l3-stream-pump".into()),
                file_path: Some("crates/cc-engine/src/stream_pump.rs".into()),
                severity: Some(OptimizationFindingSeverity::High),
                body: "调度器需支持两级失败退避".into(),
            },
        ] {
            let (cb, cc) = FrameCodec::encode_named(&cmd).expect("encode s40 cmd");
            let cd: ClientCommand = FrameCodec::decode_named(&cb, cc).expect("decode s40 cmd");
            assert_eq!(cd, cmd);
        }

        let finding = OptimizationFindingDto {
            finding_id: "find-1".into(),
            project_id: "proj-s40".into(),
            node_key: "l3-stream-pump".into(),
            file_path: "crates/cc-engine/src/stream_pump.rs".into(),
            fingerprint: "fp-1".into(),
            severity: OptimizationFindingSeverity::High,
            source: OptimizationFindingSource::UserFeedback,
            title: "调度器需支持两级失败退避".into(),
            evidence: "连续失败未进入退避期".into(),
            status: OptimizationFindingStatus::Open,
            claimed_by_run_id: None,
            attempt_count: 0,
            created_at_ms: 1_760_700_000_000,
            updated_at_ms: 1_760_700_000_000,
        };
        let ev_find = DomainEvent::OptimizationFindingUpserted {
            finding: Box::new(finding),
            deduplicated: false,
        };
        assert_eq!(ev_find.kind_name(), "optimization_finding_upserted");
        assert!(ev_find.searchable_text().unwrap().contains("两级失败退避"));
        let (fb, fc) = FrameCodec::encode_named(&ev_find).expect("encode s40 ev");
        let fd: DomainEvent = FrameCodec::decode_named(&fb, fc).expect("decode s40 ev");
        assert_eq!(fd, ev_find);
    }
}

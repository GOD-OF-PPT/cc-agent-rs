//! Vertical integration tests for `S-07`: Host Doctor prober, `HostSettingsPatch`
//! validation & partial merge, SQLite WAL `host_settings` persistence, idempotent
//! `cmd_dedup_log`, and broadcast `DomainEvent::{HostDoctorUpdated, HostSettingsUpdated}`.

use cc_adapters::{DoctorProbeConfig, HostDoctorProber};
use cc_db::{HostStore, SqliteHostStore};
use cc_engine::{HostSettingsController, SettingsCommandOutcome};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, DisposalPolicy, DomainEvent, EffortLevel, ErrorCode,
    ExecutorTriple, HarnessKind, HostToolAuthState, HostToolKind, HostToolProbeItem,
    PermissionLevel,
};
use std::sync::Arc;
use std::time::Duration;
use uuid::Uuid;

fn make_cmd(host_id: &str, client_pubkey: &str, command: ClientCommand) -> ClientCommandEnvelope {
    ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_pubkey.to_owned(),
        issued_at_ms: 1_760_000_000_000,
        command,
        ed25519_sig_hex: None,
    }
}

#[cfg(unix)]
#[tokio::test]
async fn s07_doctor_probe_persists_broadcasts_and_deduplicates_idempotently() {
    use std::os::unix::fs::PermissionsExt;

    let tmp = std::env::temp_dir().join(format!(
        "cc_s07_engine_test_{}_{}",
        std::process::id(),
        Uuid::now_v7()
    ));
    let bin_dir = tmp.join("bin");
    let home_dir = tmp.join("home");
    std::fs::create_dir_all(&bin_dir).expect("bin dir");
    std::fs::create_dir_all(home_dir.join(".claude")).expect("claude home");
    // Non-secret auth marker for Claude
    std::fs::write(home_dir.join(".claude/.credentials.json"), "{}").expect("marker");

    let write_bin = |name: &str, body: &str| {
        let path = bin_dir.join(name);
        std::fs::write(&path, body).expect("write bin");
        let mut perms = std::fs::metadata(&path).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&path, perms).expect("chmod");
        let _ = std::process::Command::new(&path).arg("--warmup").output();
    };

    write_bin(
        "git",
        "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\necho 'git version 2.49.0'\n",
    );
    write_bin(
        "claude",
        "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\necho '2.1.40 (Claude Code)'\n",
    );
    write_bin(
        "gh",
        "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\nif [ \"$1\" = \"--version\" ]; then echo 'gh version 2.67.0'; exit 0; fi\nexit 1\n",
    );
    write_bin(
        "droid",
        "#!/bin/sh\nif [ \"$1\" = \"--warmup\" ]; then exit 0; fi\nexec sleep 5\n",
    );

    let store = Arc::new(
        SqliteHostStore::open_file(tmp.join("host.db"), "host-mac-s07").expect("open host db"),
    );
    let prober = HostDoctorProber::new(
        DoctorProbeConfig::isolated(vec![bin_dir], home_dir)
            .with_per_tool_timeout(Duration::from_millis(400))
            .with_overall_timeout(Duration::from_secs(5))
            .with_service_probe(|| true),
    );
    let controller = HostSettingsController::new("host-mac-s07", Arc::clone(&store), prober);
    let mut rx = controller.subscribe();

    // 1. Before any probe, cached report returns checked_at_ms == 0 (Empty state)
    let initial = controller.get_host_doctor().await.expect("initial doctor");
    assert_eq!(initial.checked_at_ms, 0);
    assert_eq!(initial.tools_json, "[]");

    // 2. RunHostDoctor executes concurrent probe, persists to host_settings, and broadcasts event
    let cmd = make_cmd("host-mac-s07", "client-a", ClientCommand::RunHostDoctor);
    let outcome = controller
        .handle_command(cmd.clone(), 1_760_000_010_000)
        .await
        .expect("run doctor");
    let (report, seq) = match outcome {
        SettingsCommandOutcome::DoctorUpdated { report, event_seq } => (report, event_seq),
        other => panic!("expected DoctorUpdated, got {other:?}"),
    };
    assert!(report.service_active);
    assert_eq!(report.checked_at_ms, 1_760_000_010_000);
    let items: Vec<HostToolProbeItem> =
        serde_json::from_str(&report.tools_json).expect("tools json");
    assert_eq!(items.len(), 6);
    assert_eq!(
        items
            .iter()
            .find(|i| i.tool == HostToolKind::Claude)
            .unwrap()
            .auth_state,
        HostToolAuthState::Ready
    );
    assert_eq!(
        items
            .iter()
            .find(|i| i.tool == HostToolKind::Gh)
            .unwrap()
            .auth_state,
        HostToolAuthState::AuthRequired
    );
    assert_eq!(
        items
            .iter()
            .find(|i| i.tool == HostToolKind::Droid)
            .unwrap()
            .auth_state,
        HostToolAuthState::Unknown
    );

    let ev = rx.recv().await.expect("broadcast event");
    assert_eq!(ev.event_seq, seq);
    assert!(matches!(
        ev.event,
        DomainEvent::HostDoctorUpdated {
            service_active: true,
            ..
        }
    ));

    // 3. Replaying the same client_cmd_id is idempotently deduplicated
    let dup = controller
        .handle_command(cmd, 1_760_000_020_000)
        .await
        .expect("dup doctor");
    assert_eq!(
        dup,
        SettingsCommandOutcome::DuplicateIgnored { result_seq: seq }
    );

    // 4. Cached read returns persisted report immediately across restarts
    let cached = controller.get_host_doctor().await.expect("cached doctor");
    assert_eq!(cached.checked_at_ms, 1_760_000_010_000);
    assert_eq!(cached.tools_json, report.tools_json);

    drop(controller);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}

#[tokio::test]
async fn s07_settings_patch_validates_partial_merges_and_rejects_invalid_inputs() {
    let tmp = std::env::temp_dir().join(format!(
        "cc_s07_settings_test_{}_{}",
        std::process::id(),
        Uuid::now_v7()
    ));
    std::fs::create_dir_all(&tmp).expect("tmp dir");
    let store = Arc::new(
        SqliteHostStore::open_file(tmp.join("host.db"), "host-mac-s07").expect("open host db"),
    );
    let prober = HostDoctorProber::new(DoctorProbeConfig::isolated(vec![], tmp.clone()));
    let controller = HostSettingsController::new("host-mac-s07", Arc::clone(&store), prober);
    let mut rx = controller.subscribe();

    // 1. Invalid Relay URL scheme rejected with structured ErrorCode::InvalidHostSettings
    let bad_url = make_cmd(
        "host-mac-s07",
        "client-a",
        ClientCommand::UpdateHostSettings {
            patch_json: r#"{"relayUrl":"http://insecure.example.com/ws"}"#.to_owned(),
        },
    );
    let err = controller
        .handle_command(bad_url, 1_760_000_000_100)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidHostSettings);
    assert_eq!(err.recovery.kind, "focus_invalid_field");

    // 2. Unpaired DND start without end rejected
    let bad_dnd = make_cmd(
        "host-mac-s07",
        "client-a",
        ClientCommand::UpdateHostSettings {
            patch_json: r#"{"dndStartHhmm":"23:00"}"#.to_owned(),
        },
    );
    let err = controller
        .handle_command(bad_dnd, 1_760_000_000_200)
        .await
        .unwrap_err();
    assert_eq!(err.code, ErrorCode::InvalidHostSettings);

    // 3. Valid patch from device A sets Relay URL, clone root, triple, and overnight DND
    let patch_a = make_cmd(
        "host-mac-s07",
        "client-a",
        ClientCommand::UpdateHostSettings {
            patch_json: serde_json::json!({
                "relayUrl": "wss://relay.cc-agent.dev/ws/e2ee",
                "managedCloneRoot": "/Users/gordon/repos",
                "defaultTriple": {
                    "harness": "claude",
                    "modelId": "claude-opus-4-6",
                    "effort": "xhigh"
                },
                "permissionLevel": "supervised",
                "disposalPolicy": "merge_and_push",
                "dndStartHhmm": "23:00",
                "dndEndHhmm": "08:00",
                "dndTimezone": "Asia/Shanghai"
            })
            .to_string(),
        },
    );
    let res_a = controller
        .handle_command(patch_a, 1_760_000_000_300)
        .await
        .expect("patch a");
    let seq_a = match res_a {
        SettingsCommandOutcome::SettingsUpdated {
            settings,
            event_seq,
        } => {
            assert_eq!(
                settings.relay_url.as_deref(),
                Some("wss://relay.cc-agent.dev/ws/e2ee")
            );
            assert_eq!(settings.managed_clone_root, "/Users/gordon/repos");
            assert_eq!(
                settings.default_triple,
                ExecutorTriple {
                    harness: HarnessKind::Claude,
                    model_id: "claude-opus-4-6".to_owned(),
                    effort: EffortLevel::Xhigh,
                }
            );
            assert_eq!(settings.disposal_policy, DisposalPolicy::MergeAndPush);
            assert_eq!(settings.dnd_start_hhmm.as_deref(), Some("23:00"));
            assert_eq!(settings.dnd_end_hhmm.as_deref(), Some("08:00"));
            event_seq
        }
        other => panic!("expected SettingsUpdated, got {other:?}"),
    };
    let ev_a = rx.recv().await.expect("broadcast settings A");
    assert_eq!(ev_a.event_seq, seq_a);
    assert!(matches!(ev_a.event, DomainEvent::HostSettingsUpdated { .. }));

    // 4. Concurrent partial patch from device B updates ONLY permission_level and clears relayUrl,
    //    preserving device A's managed_clone_root and DND window!
    let patch_b = make_cmd(
        "host-mac-s07",
        "client-b",
        ClientCommand::UpdateHostSettings {
            patch_json: r#"{"relayUrl":null,"permissionLevel":"full_auto"}"#.to_owned(),
        },
    );
    let res_b = controller
        .handle_command(patch_b, 1_760_000_000_400)
        .await
        .expect("patch b");
    match res_b {
        SettingsCommandOutcome::SettingsUpdated { settings, .. } => {
            assert_eq!(settings.relay_url, None);
            assert_eq!(settings.permission_level, PermissionLevel::FullAuto);
            assert_eq!(settings.managed_clone_root, "/Users/gordon/repos");
            assert_eq!(settings.dnd_start_hhmm.as_deref(), Some("23:00"));
            assert_eq!(settings.dnd_end_hhmm.as_deref(), Some("08:00"));
        }
        other => panic!("expected SettingsUpdated, got {other:?}"),
    }

    // 5. Re-read from SQLite WAL confirms persistence
    let persisted = store.get_effective_settings().await.expect("get settings");
    assert_eq!(persisted.relay_url, None);
    assert_eq!(persisted.permission_level, PermissionLevel::FullAuto);
    assert_eq!(persisted.managed_clone_root, "/Users/gordon/repos");

    // 6. Concurrent disjoint patches via tokio::join! MUST both survive without lost-update race (`HV-02`/`I-01`)
    let concurrent_a = make_cmd(
        "host-mac-s07",
        "client-desktop",
        ClientCommand::UpdateHostSettings {
            patch_json: r#"{"relayUrl":"wss://concurrent-desktop.example.com/ws"}"#.to_owned(),
        },
    );
    let concurrent_b = make_cmd(
        "host-mac-s07",
        "client-ios",
        ClientCommand::UpdateHostSettings {
            patch_json: r#"{"disposalPolicy":"keep_worktree"}"#.to_owned(),
        },
    );
    let (res_ca, res_cb) = tokio::join!(
        controller.handle_command(concurrent_a, 1_760_000_000_500),
        controller.handle_command(concurrent_b, 1_760_000_000_501),
    );
    res_ca.expect("concurrent patch A succeeds");
    res_cb.expect("concurrent patch B succeeds");
    let after_concurrent = store
        .get_effective_settings()
        .await
        .expect("read after concurrent merge");
    assert_eq!(
        after_concurrent.relay_url.as_deref(),
        Some("wss://concurrent-desktop.example.com/ws")
    );
    assert_eq!(
        after_concurrent.disposal_policy,
        DisposalPolicy::KeepWorktree
    );

    // 7. Embedded secrets in relayUrl / modelId MUST be scrubbed before SQLite WAL persistence & broadcast (`HV-01`)
    let secret_patch = make_cmd(
        "host-mac-s07",
        "client-desktop",
        ClientCommand::UpdateHostSettings {
            patch_json: serde_json::json!({
                "relayUrl": "wss://relay.example.com/ws?token=sk-ant-api03-FakeSecretValue999999999999",
                "defaultTriple": {
                    "harness": "claude",
                    "modelId": "claude-sonnet sk-ant-api03-FakeModelSecret888888",
                    "effort": "high"
                }
            })
            .to_string(),
        },
    );
    let secret_res = controller
        .handle_command(secret_patch, 1_760_000_000_600)
        .await
        .expect("redacted patch succeeds");
    match secret_res {
        SettingsCommandOutcome::SettingsUpdated { settings, .. } => {
            let serialized = serde_json::to_string(&settings).expect("serialize");
            assert!(!serialized.contains("FakeSecretValue999999999999"));
            assert!(!serialized.contains("FakeModelSecret888888"));
        }
        other => panic!("expected SettingsUpdated, got {other:?}"),
    }
    let persisted_clean = store.get_effective_settings().await.expect("read clean");
    let persisted_json = serde_json::to_string(&persisted_clean).expect("serialize clean");
    assert!(!persisted_json.contains("FakeSecretValue999999999999"));
    assert!(!persisted_json.contains("FakeModelSecret888888"));

    // 8. S-10 §二 row 7: UpdateHostSettings MUST reject any attempt to disable or whitelist Layer-0 rules
    for forbidden_patch in [
        r#"{"disableSafetyGuard":true}"#,
        r#"{"safetyGuardEnabled":false}"#,
        r#"{"layer0Exemptions":["shutdown -h now"]}"#,
        r#"{"layer0Exemptions":"shutdown"}"#,
        r#"{"safeCommands":["cargo test","rm -rf /"]}"#,
        r#"{"safe_commands":["pwsh -ec UwB0AG8AcAAtAEMAbwBtAHAAdQB0AGUAcgAgAC0ARgBvAHIAYwBlAA=="]}"#,
    ] {
        let cmd = make_cmd(
            "host-mac-s07",
            "client-desktop",
            ClientCommand::UpdateHostSettings {
                patch_json: forbidden_patch.to_owned(),
            },
        );
        let err = controller
            .handle_command(cmd, 1_760_000_000_700)
            .await
            .unwrap_err();
        assert_eq!(
            err.code,
            ErrorCode::CommandBlockedByHostGuard,
            "expected Layer-0 block for patch: {forbidden_patch}"
        );
        assert_eq!(err.summary, "第 0 层系统安全护栏不可关闭或加入白名单");
    }

    drop(controller);
    drop(store);
    let _ = std::fs::remove_dir_all(&tmp);
}

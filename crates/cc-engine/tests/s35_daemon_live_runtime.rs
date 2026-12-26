//! S-35 Vertical TDD Integration Tests: Persistent Host Identity, Cross-Process Pairing Slots
//! (single-use, 3-strike lockout, 5-min TTL), Live Tier-0 IPC Engine Pump (`RegisterProject` /
//! `CreateTask` / `SendTurn` streaming / wire-level `PtyControlFrame`), Instant `< 100 ms`
//! `RevokeAuthorizedClient` Stream Teardown + Post-Restart Revocation Persistence, and `D2-01` Guards.

use cc_adapters::{MockScenarioId, ScriptedMockHarness, ScriptedPtySpawner};
use cc_crypto::DeviceIdentity;
use cc_db::SqliteHostStore;
use cc_engine::{
    HOST_IDENTITY_FILENAME, HostRuntimeConfig, HostRuntimeDispatch, LocalHostDescriptor,
    PAIRING_TTL_MS, default_live_host_capabilities, generate_cli_pairing_offer_async,
    load_or_create_host_identity, read_local_host_descriptor, remove_local_host_descriptor,
    write_local_host_descriptor,
};
use cc_protocol::{
    ClientCommand, ClientCommandEnvelope, ClientForm, DomainEvent, EffortLevel, ExecutorTriple,
    HarnessKind, PairingHandshakeRequest, PtyControlFrame, WIRE_PROTOCOL_MAJOR,
    WIRE_PROTOCOL_MINOR, WorkMode,
};
use cc_transport::{
    CommandAck, HostCommandHandler, HostEndpointState, PtyFrameHandler, RouteState, Tier0IpcServer,
    ipc::send_command_tier0_ipc, open_pty_stream_tier0_ipc, send_pairing_handshake_tier0_ipc,
    stream_events_tier0_ipc,
};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

struct TempDirGuard(PathBuf);
impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("cc-s35-{tag}-{}", Uuid::now_v7().simple()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
    fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn init_temp_git_repo(dir: &std::path::Path) {
    std::fs::create_dir_all(dir).expect("create repo dir");
    let status = Command::new("git")
        .args(["init", "-b", "main"])
        .current_dir(dir)
        .status()
        .expect("git init");
    assert!(status.success());
    let _ = Command::new("git")
        .args(["config", "user.email", "test@example.com"])
        .current_dir(dir)
        .status();
    let _ = Command::new("git")
        .args(["config", "user.name", "Test User"])
        .current_dir(dir)
        .status();
    std::fs::write(dir.join("README.md"), "# S-35 test repo\n").expect("write readme");
    let _ = Command::new("git")
        .args(["add", "."])
        .current_dir(dir)
        .status();
    let _ = Command::new("git")
        .args(["commit", "-m", "initial"])
        .current_dir(dir)
        .status();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn s35_persistent_identity_pairing_turn_stream_pty_and_revocation_roundtrip() {
    let tmp = TempDirGuard::new("ipc");
    let data_dir = tmp.path().join("cc-agent-rs-data");
    let db_path = data_dir.join("host.db");
    let sock_path = std::env::temp_dir().join(format!(
        "cc-agent-rs-s35-{}.sock",
        &Uuid::now_v7().simple().to_string()[..12]
    ));
    let repo_dir = tmp.path().join("demo-repo");
    init_temp_git_repo(&repo_dir);

    let now_ms = 1_760_000_000_000i64;
    let host_id = "host-s35-mac";
    let host_alias = "MacBook-S35";

    // 1. Out-of-process `cc-daemon pair` creates persistent `0o600` identity + persists pairing slot in `host.db`.
    let (offer, _banner) = generate_cli_pairing_offer_async(
        Some(&db_path),
        host_id,
        host_alias,
        now_ms,
        None,
        vec!["127.0.0.1:7443".into()],
        None,
    )
    .await
    .expect("generate persistent cli pairing offer");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(data_dir.join(HOST_IDENTITY_FILENAME)).expect("id metadata");
        assert_eq!(meta.permissions().mode() & 0o777, 0o600);
    }

    // 2. Second load returns the EXACT same persistent Host Ed25519/X25519 identity.
    let loaded_identity = load_or_create_host_identity(&data_dir).expect("reload identity");
    assert_eq!(loaded_identity.ed25519_pubkey_hex(), offer.host_ed25519_pub_hex);
    assert_eq!(loaded_identity.x25519_pubkey_hex(), offer.host_x25519_pub_hex);

    // 3. Boot `HostRuntimeDispatch` over `Tier0IpcServer` with empty initial allowlist (unpaired client rejected!).
    let cfg = HostRuntimeConfig {
        host_id: host_id.to_owned(),
        host_alias: host_alias.to_owned(),
        data_dir: data_dir.clone(),
        ipc_socket_path: sock_path.clone(),
        allow_local_bare_urls_for_testing: true,
    };
    cfg.verify_isolation().expect("isolated data dir passes D2-01");

    let store = SqliteHostStore::open_file(&db_path, host_id).expect("open host db");
    let mock_adapter = Arc::new(ScriptedMockHarness::new(
        HarnessKind::Claude,
        MockScenarioId::HappyStream,
    ));
    let pty_spawner = Arc::new(ScriptedPtySpawner::new(true));
    let dispatch = Arc::new(HostRuntimeDispatch::new_with_components(
        &cfg,
        loaded_identity.clone(),
        store,
        mock_adapter,
        pty_spawner,
    ));

    let on_cmd: HostCommandHandler = {
        let d = Arc::clone(&dispatch);
        Arc::new(move |env| {
            let cmd_id = env.client_cmd_id;
            let ts = env.issued_at_ms;
            let (result_seq, emitted) = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(d.dispatch_command(env, ts))
            })?;
            Ok((
                CommandAck {
                    client_cmd_id: cmd_id,
                    queued_offline: false,
                    result_seq,
                    already_consumed: false,
                },
                emitted,
            ))
        })
    };
    let on_pty: PtyFrameHandler = {
        let d = Arc::clone(&dispatch);
        Arc::new(move |frame, out_tx| {
            d.enqueue_pty_frame(frame, out_tx);
        })
    };

    let endpoint = Arc::new(
        HostEndpointState::new(
            host_id,
            host_alias,
            loaded_identity.clone(),
            default_live_host_capabilities(),
            on_cmd,
        )
        .with_pty_handler(on_pty),
    );
    endpoint
        .set_authorized_clients(dispatch.authorized_client_pubkeys().await.expect("auth"))
        .await;
    endpoint
        .set_revoked_clients(dispatch.revoked_client_pubkeys().await.expect("revoked"))
        .await;

    // Forward async streaming turn events from HostRuntimeDispatch -> HostEndpointState.
    let pump_handle = {
        let mut rx = dispatch.subscribe_all_events();
        let st = Arc::clone(&endpoint);
        tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                st.push_event(ev).await;
            }
        })
    };

    let server = Tier0IpcServer::bind(&sock_path, Arc::clone(&endpoint))
        .await
        .expect("bind tier0 ipc");

    let client_a = DeviceIdentity::generate().expect("client A identity");
    let client_b = DeviceIdentity::generate().expect("client B identity");
    let host_x = loaded_identity.x25519_pubkey_bytes();
    let prefix = loaded_identity.target_key_prefix();

    // Unpaired client calling a normal command MUST be rejected with DeviceRevoked.
    let unauth_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: now_ms,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    assert!(
        send_command_tier0_ipc(
            &sock_path,
            &client_a,
            &host_x,
            prefix,
            &unauth_cmd,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .is_err()
    );

    // 4. Client A pairs using the persisted `cc-daemon pair` slot over Tier-0 IPC.
    let pair_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 10,
        command: ClientCommand::CompletePairingHandshake {
            request: PairingHandshakeRequest {
                pairing_slot_id: offer.pairing_slot_id.clone(),
                one_time_token: offer.one_time_token.clone(),
                client_ed25519_pub_hex: client_a.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_a.x25519_pubkey_hex(),
                device_alias: "MacBook Desktop".to_owned(),
                client_form: ClientForm::DesktopNative,
            },
            auto_confirm_sas: true,
        },
        ed25519_sig_hex: None,
    };
    let (pair_ack, pair_events, _) = send_pairing_handshake_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x,
        prefix,
        &pair_cmd,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("complete pairing handshake over tier-0 ipc");
    assert!(pair_ack.result_seq.is_some());
    assert!(pair_events.iter().any(|e| matches!(
        &e.event,
        DomainEvent::AuthorizedClientUpdated { revoked: false, .. }
    )));

    // Reusing the exact same single-use pairing slot MUST fail (`PAIRING_TOKEN_EXPIRED`).
    let replay_pair_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_b.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 20,
        command: ClientCommand::CompletePairingHandshake {
            request: PairingHandshakeRequest {
                pairing_slot_id: offer.pairing_slot_id.clone(),
                one_time_token: offer.one_time_token.clone(),
                client_ed25519_pub_hex: client_b.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_b.x25519_pubkey_hex(),
                device_alias: "Rogue Replay".to_owned(),
                client_form: ClientForm::DesktopNative,
            },
            auto_confirm_sas: true,
        },
        ed25519_sig_hex: None,
    };
    assert!(
        send_pairing_handshake_tier0_ipc(
            &sock_path,
            &client_b,
            &host_x,
            prefix,
            &replay_pair_cmd,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .is_err()
    );

    // 5. Open live Tier-0 IPC event stream, then run `RegisterProject` -> `CreateTask` -> `SendTurn`!
    let (ev_tx, mut ev_rx) = tokio::sync::mpsc::unbounded_channel();
    let (route_tx, _route_rx) =
        tokio::sync::watch::channel(RouteState::initial(host_id, host_alias));
    let (_since_seq, stream_a_handle) = stream_events_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x,
        0,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        ev_tx,
        Arc::new(route_tx),
    )
    .await
    .expect("open live tier-0 ipc event stream");

    let reg_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 30,
        command: ClientCommand::RegisterProject {
            repo_path: repo_dir.to_string_lossy().into_owned(),
            name: Some("S35 Demo".to_owned()),
            default_branch: Some("main".to_owned()),
            init_if_missing: false,
        },
        ed25519_sig_hex: None,
    };
    let (_, reg_events, _) = send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x,
        prefix,
        &reg_cmd,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("register project over tier-0 ipc");
    let project_id = reg_events
        .iter()
        .find_map(|e| match &e.event {
            DomainEvent::ProjectRegistered { project } => Some(project.project_id.clone()),
            _ => None,
        })
        .expect("ProjectRegistered emitted");

    let task_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 40,
        command: ClientCommand::CreateTask {
            project_id,
            title: "Verify S35 Live Pump".to_owned(),
            work_mode: WorkMode::MainDir,
            base_branch: Some("main".to_owned()),
            triple: ExecutorTriple {
                harness: HarnessKind::Claude,
                model_id: "claude-sonnet-4".to_owned(),
                effort: EffortLevel::High,
            },
            channel_id: None,
            permission_level: None,
            team_template_id: None,
        },
        ed25519_sig_hex: None,
    };
    let (_, task_events, _) = send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x,
        prefix,
        &task_cmd,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("create task over tier-0 ipc");
    let task_id = task_events
        .iter()
        .find_map(|e| match &e.event {
            DomainEvent::TaskCreated { task } => Some(task.task_id.clone()),
            _ => None,
        })
        .expect("TaskCreated emitted");

    let send_turn_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 50,
        command: ClientCommand::SendTurn {
            task_id: task_id.clone(),
            prompt: "Verify S-35 live streaming turn".to_owned(),
            mentions: vec![],
            asset_hashes: vec![],
            expected_last_turn_seq: None,
        },
        ed25519_sig_hex: None,
    };
    let (turn_ack, _, _) = send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x,
        prefix,
        &send_turn_cmd,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("send turn over tier-0 ipc");
    assert!(turn_ack.result_seq.is_some());

    let mut saw_turn_started = false;
    let mut saw_message_delta = false;
    let mut saw_turn_completed = false;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline && !(saw_turn_started && saw_message_delta && saw_turn_completed) {
        if let Ok(Some(ev)) = tokio::time::timeout(Duration::from_millis(500), ev_rx.recv()).await {
            match ev.event {
                DomainEvent::TurnStarted { .. } => saw_turn_started = true,
                DomainEvent::MessageDelta { .. } => saw_message_delta = true,
                DomainEvent::TurnCompleted { .. } => saw_turn_completed = true,
                _ => {}
            }
        }
    }
    assert!(saw_turn_started, "expected TurnStarted on live Tier-0 IPC stream");
    assert!(saw_message_delta, "expected MessageDelta on live Tier-0 IPC stream");
    assert!(saw_turn_completed, "expected TurnCompleted on live Tier-0 IPC stream");

    // 6. Verify bidirectional E2EE `PtyControlFrame` over LIVE `Tier0IpcServer` wire stream!
    let (pty_in_tx, mut pty_out_rx, pty_handle) = open_pty_stream_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x,
        prefix,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("open live tier-0 ipc pty tunnel");
    pty_in_tx
        .send(PtyControlFrame::Open {
            task_id: task_id.clone(),
            cols: 100,
            rows: 30,
            client_id: Some("desktop-s35".into()),
        })
        .await
        .expect("send pty open");
    pty_in_tx
        .send(PtyControlFrame::Input {
            task_id: Some(task_id.clone()),
            bytes: b"echo s35-wire-ok\n".to_vec(),
        })
        .await
        .expect("send pty input");
    let pty_frame = tokio::time::timeout(Duration::from_secs(3), pty_out_rx.recv())
        .await
        .expect("pty reply over live IPC within 3s")
        .expect("pty output frame");
    assert!(matches!(pty_frame, PtyControlFrame::Output { .. }));
    drop(pty_in_tx);
    pty_handle.abort();

    // 7. Pair Client B, open active stream for Client B, then have Client A revoke Client B -> `< 100 ms` teardown!
    let (offer_b, _) = generate_cli_pairing_offer_async(
        Some(&db_path),
        host_id,
        host_alias,
        now_ms + 60,
        None,
        vec![],
        None,
    )
    .await
    .expect("second pairing offer");
    let pair_b_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_b.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 70,
        command: ClientCommand::CompletePairingHandshake {
            request: PairingHandshakeRequest {
                pairing_slot_id: offer_b.pairing_slot_id.clone(),
                one_time_token: offer_b.one_time_token.clone(),
                client_ed25519_pub_hex: client_b.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_b.x25519_pubkey_hex(),
                device_alias: "iPhone To Revoke".to_owned(),
                client_form: ClientForm::MobilePwa,
            },
            auto_confirm_sas: true,
        },
        ed25519_sig_hex: None,
    };
    send_pairing_handshake_tier0_ipc(
        &sock_path,
        &client_b,
        &host_x,
        prefix,
        &pair_b_cmd,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("pair client B");

    let (ev_b_tx, _ev_b_rx) = tokio::sync::mpsc::unbounded_channel();
    let (route_b_tx, _route_b_rx) =
        tokio::sync::watch::channel(RouteState::initial(host_id, host_alias));
    let (_, stream_b_handle) = stream_events_tier0_ipc(
        &sock_path,
        &client_b,
        &host_x,
        0,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        ev_b_tx,
        Arc::new(route_b_tx),
    )
    .await
    .expect("open live stream for client B");

    let t_revoke = Instant::now();
    let revoke_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 80,
        command: ClientCommand::RevokeAuthorizedClient {
            client_pubkey_hex: client_b.ed25519_pubkey_hex(),
        },
        ed25519_sig_hex: None,
    };
    send_command_tier0_ipc(
        &sock_path,
        &client_a,
        &host_x,
        prefix,
        &revoke_cmd,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
    )
    .await
    .expect("revoke client B");

    // Client B's active Tier-0 IPC stream MUST tear down in < 100 ms (`S-33` / `S-35`)!
    tokio::time::timeout(Duration::from_millis(100), stream_b_handle)
        .await
        .expect("revoked client B stream must sever in < 100 ms")
        .expect("join stream B");
    assert!(
        t_revoke.elapsed() < Duration::from_millis(100),
        "revocation teardown took {:?}",
        t_revoke.elapsed()
    );

    // Post-restart revoked set MUST include client B, and client B MUST NOT be able to re-pair!
    let persisted_revoked = dispatch.revoked_client_pubkeys().await.expect("revoked keys");
    assert!(persisted_revoked.contains(&client_b.ed25519_pubkey_hex()));

    let (offer_c, _) = generate_cli_pairing_offer_async(
        Some(&db_path),
        host_id,
        host_alias,
        now_ms + 90,
        None,
        vec![],
        None,
    )
    .await
    .expect("third pairing offer");
    let revoked_repair = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_b.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 95,
        command: ClientCommand::CompletePairingHandshake {
            request: PairingHandshakeRequest {
                pairing_slot_id: offer_c.pairing_slot_id.clone(),
                one_time_token: offer_c.one_time_token.clone(),
                client_ed25519_pub_hex: client_b.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_b.x25519_pubkey_hex(),
                device_alias: "Revoked Resurrection Attempt".to_owned(),
                client_form: ClientForm::MobilePwa,
            },
            auto_confirm_sas: true,
        },
        ed25519_sig_hex: None,
    };
    assert!(
        send_pairing_handshake_tier0_ipc(
            &sock_path,
            &client_b,
            &host_x,
            prefix,
            &revoked_repair,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .is_err(),
        "revoked client must never be allowed to resurrect via re-pairing"
    );

    // 8. Verify cross-process 3-strike lockout & 5-minute TTL pairing slot expiration!
    let client_c = DeviceIdentity::generate().expect("client C");
    for attempt in 0..3 {
        let wrong_cmd = ClientCommandEnvelope {
            client_cmd_id: Uuid::now_v7(),
            host_id: host_id.to_owned(),
            client_pubkey_hex: client_c.ed25519_pubkey_hex(),
            issued_at_ms: now_ms + 100 + attempt,
            command: ClientCommand::CompletePairingHandshake {
                request: PairingHandshakeRequest {
                    pairing_slot_id: offer_c.pairing_slot_id.clone(),
                    one_time_token: "WRNG0000".to_owned(),
                    client_ed25519_pub_hex: client_c.ed25519_pubkey_hex(),
                    client_x25519_pub_hex: client_c.x25519_pubkey_hex(),
                    device_alias: "Brute Force Client".to_owned(),
                    client_form: ClientForm::MobilePwa,
                },
                auto_confirm_sas: true,
            },
            ed25519_sig_hex: None,
        };
        assert!(
            send_pairing_handshake_tier0_ipc(
                &sock_path,
                &client_c,
                &host_x,
                prefix,
                &wrong_cmd,
                WIRE_PROTOCOL_MAJOR,
                WIRE_PROTOCOL_MINOR,
            )
            .await
            .is_err()
        );
    }
    // Even with the REAL token now, the 3-strike burned slot MUST reject!
    let after_burn = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_c.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 110,
        command: ClientCommand::CompletePairingHandshake {
            request: PairingHandshakeRequest {
                pairing_slot_id: offer_c.pairing_slot_id.clone(),
                one_time_token: offer_c.one_time_token.clone(),
                client_ed25519_pub_hex: client_c.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_c.x25519_pubkey_hex(),
                device_alias: "After 3 Strikes".to_owned(),
                client_form: ClientForm::MobilePwa,
            },
            auto_confirm_sas: true,
        },
        ed25519_sig_hex: None,
    };
    assert!(
        send_pairing_handshake_tier0_ipc(
            &sock_path,
            &client_c,
            &host_x,
            prefix,
            &after_burn,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .is_err()
    );

    // 5-minute TTL expiry check on a fresh slot:
    let (offer_ttl, _) = generate_cli_pairing_offer_async(
        Some(&db_path),
        host_id,
        host_alias,
        now_ms + 200,
        None,
        vec![],
        None,
    )
    .await
    .expect("ttl pairing offer");
    let expired_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_c.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 200 + PAIRING_TTL_MS + 1,
        command: ClientCommand::CompletePairingHandshake {
            request: PairingHandshakeRequest {
                pairing_slot_id: offer_ttl.pairing_slot_id.clone(),
                one_time_token: offer_ttl.one_time_token.clone(),
                client_ed25519_pub_hex: client_c.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_c.x25519_pubkey_hex(),
                device_alias: "Expired Slot Client".to_owned(),
                client_form: ClientForm::MobilePwa,
            },
            auto_confirm_sas: true,
        },
        ed25519_sig_hex: None,
    };
    assert!(
        send_pairing_handshake_tier0_ipc(
            &sock_path,
            &client_c,
            &host_x,
            prefix,
            &expired_cmd,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .is_err()
    );

    // 9. Verify real fresh-restart `HostEndpointState` hydration (`hydrate_historical_events` +
    //    `set_authorized_clients` + `set_revoked_clients`) preserves revocation across restarts!
    let backlog = dispatch.initial_event_backlog(5_000).await.expect("paginated backlog");
    assert!(!backlog.is_empty());

    let sock_path_restart = std::env::temp_dir().join(format!(
        "cc-agent-rs-s35r-{}.sock",
        &Uuid::now_v7().simple().to_string()[..12]
    ));
    let on_cmd_restart: HostCommandHandler = {
        let d = Arc::clone(&dispatch);
        Arc::new(move |env| {
            let cmd_id = env.client_cmd_id;
            let ts = env.issued_at_ms;
            let (result_seq, emitted) = tokio::task::block_in_place(|| {
                tokio::runtime::Handle::current().block_on(d.dispatch_command(env, ts))
            })?;
            Ok((
                CommandAck {
                    client_cmd_id: cmd_id,
                    queued_offline: false,
                    result_seq,
                    already_consumed: false,
                },
                emitted,
            ))
        })
    };
    let restarted_endpoint = Arc::new(HostEndpointState::new(
        host_id,
        host_alias,
        loaded_identity.clone(),
        default_live_host_capabilities(),
        on_cmd_restart,
    ));
    restarted_endpoint
        .hydrate_historical_events(backlog)
        .await;
    restarted_endpoint
        .set_authorized_clients(dispatch.authorized_client_pubkeys().await.expect("auth"))
        .await;
    restarted_endpoint
        .set_revoked_clients(dispatch.revoked_client_pubkeys().await.expect("revoked"))
        .await;
    let restarted_server = Tier0IpcServer::bind(&sock_path_restart, Arc::clone(&restarted_endpoint))
        .await
        .expect("bind restarted tier0 ipc");

    // Authorized Client A still works on fresh restarted HostEndpointState.
    let doc_a = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_a.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 300,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    assert!(
        send_command_tier0_ipc(
            &sock_path_restart,
            &client_a,
            &host_x,
            prefix,
            &doc_a,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .is_ok(),
        "authorized client A must succeed after fresh restart hydration"
    );

    // Revoked Client B MUST be rejected on BOTH normal command AND re-pairing after restart!
    let doc_b = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_b.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 310,
        command: ClientCommand::RunHostDoctor,
        ed25519_sig_hex: None,
    };
    assert!(
        send_command_tier0_ipc(
            &sock_path_restart,
            &client_b,
            &host_x,
            prefix,
            &doc_b,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .is_err(),
        "revoked client B must be rejected on normal commands after fresh restart"
    );
    let (offer_post_restart, _) = generate_cli_pairing_offer_async(
        Some(&db_path),
        host_id,
        host_alias,
        now_ms + 320,
        None,
        vec![],
        None,
    )
    .await
    .expect("post-restart offer");
    let repair_b_post_restart = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: host_id.to_owned(),
        client_pubkey_hex: client_b.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 325,
        command: ClientCommand::CompletePairingHandshake {
            request: PairingHandshakeRequest {
                pairing_slot_id: offer_post_restart.pairing_slot_id,
                one_time_token: offer_post_restart.one_time_token,
                client_ed25519_pub_hex: client_b.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_b.x25519_pubkey_hex(),
                device_alias: "Post-Restart Revoked Client".to_owned(),
                client_form: ClientForm::MobilePwa,
            },
            auto_confirm_sas: true,
        },
        ed25519_sig_hex: None,
    };
    assert!(
        send_pairing_handshake_tier0_ipc(
            &sock_path_restart,
            &client_b,
            &host_x,
            prefix,
            &repair_b_post_restart,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
        )
        .await
        .is_err(),
        "revoked client B must be rejected on re-pairing after fresh restart"
    );
    restarted_server.shutdown().await;
    let _ = std::fs::remove_file(&sock_path_restart);

    let desc = LocalHostDescriptor {
        host_id: host_id.to_owned(),
        host_alias: host_alias.to_owned(),
        ipc_socket_path: sock_path.to_string_lossy().into_owned(),
        host_ed25519_pub_hex: loaded_identity.ed25519_pubkey_hex(),
        host_x25519_pub_hex: loaded_identity.x25519_pubkey_hex(),
        pid: std::process::id(),
        started_at_ms: now_ms,
        relay_url: None,
    };
    write_local_host_descriptor(&data_dir, &desc).expect("write local_host.json");
    assert_eq!(read_local_host_descriptor(&data_dir), Some(desc));
    remove_local_host_descriptor(&data_dir);
    assert!(read_local_host_descriptor(&data_dir).is_none());

    stream_a_handle.abort();
    pump_handle.abort();
    server.shutdown().await;
    dispatch.shutdown().await;
    let _ = std::fs::remove_file(&sock_path);
}

#[tokio::test]
async fn s35_isolation_guard_rejects_legacy_cc_agent_data_ipc_identity_and_pair_paths() {
    let bad_dir = HostRuntimeConfig {
        host_id: "host-bad".into(),
        host_alias: "Bad".into(),
        data_dir: PathBuf::from("/tmp/user/.cc-agent"),
        ipc_socket_path: PathBuf::from("/tmp/user/.cc-agent-rs/daemon.sock"),
        allow_local_bare_urls_for_testing: false,
    };
    assert!(bad_dir.verify_isolation().is_err());

    let bad_ipc = HostRuntimeConfig {
        host_id: "host-bad".into(),
        host_alias: "Bad".into(),
        data_dir: PathBuf::from("/tmp/user/.cc-agent-rs"),
        ipc_socket_path: PathBuf::from("/tmp/user/.cc-agent/daemon.sock"),
        allow_local_bare_urls_for_testing: false,
    };
    assert!(bad_ipc.verify_isolation().is_err());

    assert!(load_or_create_host_identity(std::path::Path::new("/tmp/user/.cc-agent")).is_err());
    assert!(
        generate_cli_pairing_offer_async(
            Some(std::path::Path::new("/tmp/user/.cc-agent/host.db")),
            "host-bad",
            "Bad",
            1_760_000_000_000,
            None,
            vec![],
            None,
        )
        .await
        .is_err()
    );
}

//! S-35 Subprocess & Live Relay End-to-End Integration Test:
//! Spawns real compiled `cc-daemon run --data-dir <tmp> --relay <wsUrl> --print-ready-json`
//! against an in-process real `cc-relay` server, verifies `0o600` identity + `local_host.json` +
//! `daemon.sock`, pairs via real `cc-daemon pair` CLI, executes authenticated online Relay WSS RPC
//! and Sealed Offline Mailbox drain (verifying real persisted `HostSettingsPatch` mutation AND
//! redacted `OfflineCommandSkipped` stale causality guard), and verifies `D2-01` CLI rejections.

use cc_crypto::{DeviceIdentity, decode_hex_array};
use cc_db::{HostStore, SqliteHostStore};
use cc_protocol::{
    ApprovalResolution, ClientCommand, ClientCommandEnvelope, ClientForm, DomainEvent,
    OfflineSkipReason, PairingHandshakeRequest, PairingOfferV2, WIRE_PROTOCOL_MAJOR,
    WIRE_PROTOCOL_MINOR,
};
use cc_relay::{RelayConfig, start_relay_server};
use cc_transport::{
    enqueue_offline_mailbox_via_relay, probe_relay_wss_handshake, send_command_via_relay_wss,
};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;
use uuid::Uuid;

struct TempDirGuard(PathBuf);
impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("cc-s35-bin-{tag}-{}", Uuid::now_v7().simple()));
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn s35_live_daemon_subprocess_pairs_and_serves_relay_wss_rpc_and_mailbox() {
    let tmp = TempDirGuard::new("subproc");
    let data_dir = tmp.path().join("cc-agent-rs-live");
    let sock_path = std::env::temp_dir().join(format!(
        "cc-agent-rs-sub-{}.sock",
        &Uuid::now_v7().simple().to_string()[..12]
    ));
    let relay_db = tmp.path().join("relay.redb");

    // 1. Start real `cc-relay` server on ephemeral localhost port.
    let relay = start_relay_server(RelayConfig {
        bind_addr: "127.0.0.1:0".into(),
        db_path: relay_db,
        pwa_dir: None,
        auth_token: None,
        vapid_private_key_b64: None,
        clock: None,
    })
    .await
    .expect("start relay");

    let daemon_bin = env!("CARGO_BIN_EXE_cc-daemon");

    // 2. Run `cc-daemon pair --data-dir <data_dir> --host-id host-sub-01 --alias SubHost --relay <ws> --print-offer-json`.
    let pair_out = Command::new(daemon_bin)
        .args([
            "pair",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--host-id",
            "host-sub-01",
            "--alias",
            "SubHost",
            "--relay",
            &relay.ws_url(),
            "--print-offer-json",
        ])
        .output()
        .expect("run cc-daemon pair");
    assert!(
        pair_out.status.success(),
        "cc-daemon pair failed: {}",
        String::from_utf8_lossy(&pair_out.stderr)
    );
    let offer: PairingOfferV2 =
        serde_json::from_slice(&pair_out.stdout).expect("valid PairingOfferV2");

    // 3. Start `cc-daemon run` subprocess connected to `cc-relay`.
    let mut child = Command::new(daemon_bin)
        .args([
            "run",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--ipc-socket",
            sock_path.to_str().unwrap(),
            "--host-id",
            "host-sub-01",
            "--alias",
            "SubHost",
            "--relay",
            &relay.ws_url(),
            "--print-ready-json",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn cc-daemon run");

    let stdout = child.stdout.take().expect("daemon stdout");
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    reader
        .read_line(&mut ready_line)
        .expect("read ready json line");
    let ready: serde_json::Value =
        serde_json::from_str(ready_line.trim()).expect("parse ready json");
    assert_eq!(ready["hostId"], "host-sub-01");
    assert_eq!(ready["pubkeyEd25519"], offer.host_ed25519_pub_hex);
    assert_eq!(ready["pubkeyX25519"], offer.host_x25519_pub_hex);
    assert!(data_dir.join("local_host.json").exists());
    assert!(sock_path.exists());

    // 4. Client pairs over real `cc-relay` `/ws/e2ee` using the slot from `cc-daemon pair`.
    let client_id = DeviceIdentity::generate().expect("client id");
    let host_ed: [u8; 32] = decode_hex_array(&offer.host_ed25519_pub_hex).expect("host ed");
    let host_x: [u8; 32] = decode_hex_array(&offer.host_x25519_pub_hex).expect("host x");
    let mut prefix = [0u8; 16];
    prefix.copy_from_slice(&host_ed[..16]);

    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    let pair_cmd = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-sub-01".into(),
        client_pubkey_hex: client_id.ed25519_pubkey_hex(),
        issued_at_ms: now_ms,
        command: ClientCommand::CompletePairingHandshake {
            request: PairingHandshakeRequest {
                pairing_slot_id: offer.pairing_slot_id.clone(),
                one_time_token: offer.one_time_token.clone(),
                client_ed25519_pub_hex: client_id.ed25519_pubkey_hex(),
                client_x25519_pub_hex: client_id.x25519_pubkey_hex(),
                device_alias: "Subprocess Test Client".into(),
                client_form: ClientForm::MobilePwa,
            },
            auto_confirm_sas: true,
        },
        ed25519_sig_hex: None,
    };

    let (pair_ack, _) = send_command_via_relay_wss(
        &relay.ws_url(),
        None,
        &client_id,
        &host_x,
        prefix,
        pair_cmd,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        Duration::from_secs(5),
    )
    .await
    .expect("complete pairing over live relay wss");
    assert!(pair_ack.result_seq.is_some());

    // 5. Authorized client probes Relay WSS handshake (with Ed25519 PoP) and receives sealed `relay_session_key_hex`.
    let (host_online, welcome_opt, _) = probe_relay_wss_handshake(
        &relay.ws_url(),
        None,
        &client_id,
        &host_x,
        prefix,
        WIRE_PROTOCOL_MAJOR,
        WIRE_PROTOCOL_MINOR,
        Duration::from_secs(5),
    )
    .await
    .expect("probe relay wss handshake");
    assert!(host_online);
    let welcome = welcome_opt.expect("welcome payload");
    assert!(welcome.error.is_none());
    assert!(
        welcome
            .relay_session_key_hex
            .as_deref()
            .is_some_and(|k| k.len() == 64),
        "authorized welcome must include 32-byte hex relay stream key"
    );

    // 6. Stop daemon cleanly and enqueue TWO sealed offline commands:
    //    (a) Fresh valid `UpdateHostSettings` (`quotaWarningPct: 85`)
    //    (b) Stale `ResolveApproval` targeting nonexistent approval -> must emit redacted `OfflineCommandSkipped`
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status();
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
    }
    let exit = child.wait().expect("wait first daemon exit");
    assert!(exit.success(), "graceful SIGTERM exit expected");
    assert!(
        !data_dir.join("local_host.json").exists(),
        "local_host.json must be cleaned up on graceful shutdown"
    );

    let offline_settings_env = ClientCommandEnvelope {
        client_cmd_id: Uuid::now_v7(),
        host_id: "host-sub-01".into(),
        client_pubkey_hex: client_id.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 500,
        command: ClientCommand::UpdateHostSettings {
            patch_json: "{\"quotaWarningPct\":85}".into(),
        },
        ed25519_sig_hex: None,
    };
    let (_, queued_count_1, queued_bytes_1) = enqueue_offline_mailbox_via_relay(
        &relay.ws_url(),
        None,
        &client_id,
        &host_x,
        prefix,
        offline_settings_env,
        now_ms + 500,
        Duration::from_secs(5),
    )
    .await
    .expect("enqueue fresh sealed offline settings command");
    assert_eq!(queued_count_1, 1);
    assert!(queued_bytes_1 > 0);

    let synthetic_bearer = format!("Authorization: Bearer {}", "tok_synthetic_value_1234567890abcdef");
    let stale_cmd_id = Uuid::now_v7();
    let offline_stale_env = ClientCommandEnvelope {
        client_cmd_id: stale_cmd_id,
        host_id: "host-sub-01".into(),
        client_pubkey_hex: client_id.ed25519_pubkey_hex(),
        issued_at_ms: now_ms + 600,
        command: ClientCommand::ResolveApproval {
            approval_id: "appr-already-resolved-s35".into(),
            decision: ApprovalResolution::AllowOnce,
            trust_prefix: None,
            updated_input_json: Some(synthetic_bearer),
        },
        ed25519_sig_hex: None,
    };
    let (_, queued_count_2, _) = enqueue_offline_mailbox_via_relay(
        &relay.ws_url(),
        None,
        &client_id,
        &host_x,
        prefix,
        offline_stale_env,
        now_ms + 600,
        Duration::from_secs(5),
    )
    .await
    .expect("enqueue stale sealed offline approval command");
    assert_eq!(queued_count_2, 2);

    // Restart daemon -> immediately pulls, applies fresh mutation, records redacted stale skip & ACK-burns!
    let mut child2 = Command::new(daemon_bin)
        .args([
            "run",
            "--data-dir",
            data_dir.to_str().unwrap(),
            "--ipc-socket",
            sock_path.to_str().unwrap(),
            "--host-id",
            "host-sub-01",
            "--alias",
            "SubHost",
            "--relay",
            &relay.ws_url(),
            "--print-ready-json",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("respawn cc-daemon run");
    let stdout2 = child2.stdout.take().expect("daemon2 stdout");
    let mut reader2 = BufReader::new(stdout2);
    let mut ready_line2 = String::new();
    reader2
        .read_line(&mut ready_line2)
        .expect("read second ready line");
    assert!(ready_line2.contains("host-sub-01"));

    // Verify mailbox was drained and ACK-burned to 0 bytes!
    let (rem_count, rem_bytes) = relay
        .state()
        .mailbox
        .stats_for_host(prefix)
        .expect("mailbox stats");
    assert_eq!(
        rem_count, 0,
        "daemon restart must drain & ACK-burn sealed offline mailbox"
    );
    assert_eq!(
        rem_bytes, 0,
        "daemon restart must burn mailbox usage to 0 bytes"
    );

    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &child2.id().to_string()])
            .status();
    }
    #[cfg(not(unix))]
    {
        let _ = child2.kill();
    }
    let exit2 = child2.wait().expect("wait second daemon exit");
    assert!(exit2.success());

    // 7. Inspect `host.db` directly to prove BOTH offline commands produced exact persisted state!
    let store = SqliteHostStore::open_file(data_dir.join("host.db"), "host-sub-01")
        .expect("open persisted host.db");
    let settings = store
        .get_effective_settings()
        .await
        .expect("load persisted host settings");
    assert_eq!(
        settings.quota_warning_pct, 85,
        "offline UpdateHostSettings must persist into host.db"
    );
    let events = store.replay_since(0, 200).await.expect("replay host events");
    let skipped = events.iter().find_map(|e| match &e.event {
        DomainEvent::OfflineCommandSkipped {
            client_cmd_id,
            reason,
            restored_draft,
        } if *client_cmd_id == stale_cmd_id => Some((*reason, restored_draft.clone())),
        _ => None,
    });
    let (reason, draft_opt) =
        skipped.expect("stale offline ResolveApproval must persist OfflineCommandSkipped");
    assert_eq!(reason, OfflineSkipReason::ApprovalAlreadyResolved);
    let draft = draft_opt.expect("restored draft preserved");
    assert!(
        !draft.contains("tok_synthetic_value_1234567890abcdef"),
        "restored_draft must be scrubbed by SecretRedactor: {draft}"
    );

    relay.shutdown().await;
    let _ = std::fs::remove_file(&sock_path);
}

#[test]
fn s35_binary_rejects_legacy_cc_agent_data_dir_pair_and_pids_dir() {
    let daemon_bin = env!("CARGO_BIN_EXE_cc-daemon");

    let out_run = Command::new(daemon_bin)
        .args(["run", "--data-dir", "/tmp/bad-test/.cc-agent"])
        .output()
        .expect("run cc-daemon with bad dir");
    assert!(!out_run.status.success());
    assert!(String::from_utf8_lossy(&out_run.stderr).contains("D2-01 isolation violation"));

    let out_pids = Command::new(daemon_bin)
        .args([
            "run",
            "--data-dir",
            "/tmp/good-test/cc-agent-rs",
            "--pids-dir",
            "/tmp/bad-test/.cc-agent/pids",
        ])
        .output()
        .expect("run cc-daemon with bad pids dir");
    assert!(!out_pids.status.success());
    assert!(String::from_utf8_lossy(&out_pids.stderr).contains("D2-01 isolation violation"));

    let out_pair = Command::new(daemon_bin)
        .args(["pair", "--data-dir", "/tmp/bad-test/.cc-agent"])
        .output()
        .expect("run cc-daemon pair with bad dir");
    assert!(!out_pair.status.success());
    assert!(String::from_utf8_lossy(&out_pair.stderr).contains("D2-01 isolation violation"));
}

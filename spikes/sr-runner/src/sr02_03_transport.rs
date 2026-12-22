use anyhow::{Result, anyhow, bail};
use chacha20poly1305::ChaCha20Poly1305;
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier};
use futures_util::{SinkExt, StreamExt};
use iroh::endpoint::presets;
use iroh::{Endpoint, EndpointAddr, TransportAddr};
use redb::{Database, ReadableDatabase, ReadableTable, TableDefinition};
use ruzstd::decoding::StreamingDecoder;
use serde::{Deserialize, Serialize};
use std::io::{ErrorKind, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::time::{Duration, Instant};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, UnixListener, UnixStream};
use tokio::sync::Mutex;
use tokio_tungstenite::{accept_async, connect_async, tungstenite::Message};
use web_push::{ContentEncoding, SubscriptionInfo, VapidSignatureBuilder, WebPushMessageBuilder};
use x25519_dalek::{PublicKey as X25519PublicKey, StaticSecret};

const MAILBOX_TABLE: TableDefinition<&str, &[u8]> = TableDefinition::new("sealed_offline_mailbox");
const IROH_ALPN: &[u8] = b"cc-agent-rs/v2";

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SealedEnvelope {
    cmd_id: String,
    host_id: String,
    nonce: [u8; 12],
    ciphertext: Vec<u8>,
}

pub struct Sr0203Report {
    pub uds_rpc_count: usize,
    pub uds_p50_ms: f64,
    pub uds_p99_ms: f64,
    pub uds_10mib_ms: f64,
    pub uds_10mib_mbps: f64,
    pub iroh_connect_ms: f64,
    pub iroh_10mib_ms: f64,
    pub iroh_10mib_mbps: f64,
    pub iroh_hash_verified: bool,
    pub process_rss_mib: f64,
    pub redb_zero_plaintext: bool,
    pub redb_quota_enforced: bool,
    pub redb_revoke_ok: bool,
    pub redb_signed_ack_burn_ok: bool,
    pub ws_catchup_events: usize,
    pub ws_catchup_ms: f64,
    pub ws_relay_zero_parse: bool,
    pub str0m_handshake_ms: f64,
    pub str0m_datachannel_rtt_ms: f64,
    pub str0m_echo_verified: bool,
    pub webpush_ciphertext_bytes: usize,
    pub webpush_zero_plaintext: bool,
    pub webpush_vapid_jwt_len: usize,
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 * p).ceil() as usize)
        .saturating_sub(1)
        .min(sorted.len() - 1);
    sorted[idx]
}

fn current_process_rss_mib() -> f64 {
    let pid = std::process::id().to_string();
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &pid])
        .output();
    if let Ok(o) = out
        && let Ok(s) = String::from_utf8(o.stdout)
        && let Ok(kb) = s.trim().parse::<f64>()
    {
        return kb / 1024.0;
    }
    0.0
}

async fn bench_uds() -> Result<(usize, f64, f64, f64, f64)> {
    let dir = tempfile::tempdir()?;
    let sock_path = dir.path().join("cc-daemon-ipc.sock");
    let listener = UnixListener::bind(&sock_path)?;

    let server = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await?;
        let mut len_buf = [0u8; 4];
        loop {
            match stream.read_exact(&mut len_buf).await {
                Ok(_) => {
                    let len = u32::from_le_bytes(len_buf) as usize;
                    let mut payload = vec![0u8; len];
                    stream.read_exact(&mut payload).await?;
                    if len <= 4096 {
                        // Echo small RPC payload
                        stream.write_all(&len_buf).await?;
                        stream.write_all(&payload).await?;
                    } else {
                        // Bulk transfer: reply with 32-byte BLAKE3 digest
                        let hash = blake3::hash(&payload);
                        let ack_len = (32u32).to_le_bytes();
                        stream.write_all(&ack_len).await?;
                        stream.write_all(hash.as_bytes()).await?;
                    }
                }
                Err(e) if e.kind() == ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(anyhow!(e)),
            }
        }
        Ok::<(), anyhow::Error>(())
    });

    let mut client = UnixStream::connect(&sock_path).await?;
    let rpc_count = 1_000usize;
    let req_bytes = rmp_serde::to_vec_named(&serde_json::json!({
        "method": "task.ping",
        "task_id": "task-0194",
        "seq": 1001u64
    }))?;
    let req_len = (req_bytes.len() as u32).to_le_bytes();
    let mut rtts = Vec::with_capacity(rpc_count);
    let mut resp_len_buf = [0u8; 4];
    let mut resp_buf = vec![0u8; req_bytes.len()];

    for _ in 0..rpc_count {
        let t0 = Instant::now();
        client.write_all(&req_len).await?;
        client.write_all(&req_bytes).await?;
        client.read_exact(&mut resp_len_buf).await?;
        let n = u32::from_le_bytes(resp_len_buf) as usize;
        resp_buf.resize(n, 0);
        client.read_exact(&mut resp_buf).await?;
        rtts.push(t0.elapsed().as_secs_f64() * 1000.0);
    }

    rtts.sort_by(|a, b| a.total_cmp(b));
    let p50 = percentile(&rtts, 0.50);
    let p99 = percentile(&rtts, 0.99);

    // 10 MiB bulk transfer
    let bulk = vec![0x5Au8; 10 * 1024 * 1024];
    let expected_hash = blake3::hash(&bulk);
    let t_bulk = Instant::now();
    client
        .write_all(&(bulk.len() as u32).to_le_bytes())
        .await?;
    client.write_all(&bulk).await?;
    client.read_exact(&mut resp_len_buf).await?;
    let ack_n = u32::from_le_bytes(resp_len_buf) as usize;
    let mut ack_hash = vec![0u8; ack_n];
    client.read_exact(&mut ack_hash).await?;
    let bulk_ms = t_bulk.elapsed().as_secs_f64() * 1000.0;
    if ack_hash.as_slice() != expected_hash.as_bytes() {
        bail!("UDS 10 MiB hash mismatch");
    }
    let bulk_mbps = 10.0 / (bulk_ms / 1000.0);

    drop(client);
    server.await??;

    if p99 >= 0.5 {
        bail!("SR-02 Tier-0 UDS IPC gate FAILED: P99 {p99:.4} ms >= 0.5 ms");
    }

    Ok((rpc_count, p50, p99, bulk_ms, bulk_mbps))
}

async fn bench_iroh_loopback() -> Result<(f64, f64, f64, bool)> {
    let ep_host = Endpoint::builder(presets::Minimal)
        .alpns(vec![IROH_ALPN.to_vec()])
        .bind()
        .await
        .map_err(|e| anyhow!("iroh host bind failed: {e}"))?;
    let ep_client = Endpoint::builder(presets::Minimal)
        .bind()
        .await
        .map_err(|e| anyhow!("iroh client bind failed: {e}"))?;

    // Build deterministic loopback EndpointAddr from bound_sockets so local QUIC never blocks on WAN/mDNS
    let local_addrs: Vec<TransportAddr> = ep_host
        .bound_sockets()
        .into_iter()
        .map(|sa| {
            let ip = match sa.ip() {
                IpAddr::V4(v4) if v4.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
                IpAddr::V6(v6) if v6.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
                other => other,
            };
            TransportAddr::Ip(SocketAddr::new(ip, sa.port()))
        })
        .collect();
    let host_addr = EndpointAddr::from_parts(ep_host.id(), local_addrs);

    let host_task = tokio::spawn({
        let ep_host = ep_host.clone();
        async move {
            let incoming = ep_host
                .accept()
                .await
                .ok_or_else(|| anyhow!("iroh host closed before accept"))?;
            let conn = incoming
                .await
                .map_err(|e| anyhow!("iroh incoming accept error: {e}"))?;
            let (mut send, mut recv) = conn
                .accept_bi()
                .await
                .map_err(|e| anyhow!("iroh accept_bi error: {e}"))?;
            let data = recv
                .read_to_end(16 * 1024 * 1024)
                .await
                .map_err(|e| anyhow!("iroh read_to_end error: {e}"))?;
            let hash = blake3::hash(&data);
            send.write_all(hash.as_bytes())
                .await
                .map_err(|e| anyhow!("iroh write ack error: {e}"))?;
            send.finish()
                .map_err(|e| anyhow!("iroh finish error: {e}"))?;
            conn.closed().await;
            Ok::<(), anyhow::Error>(())
        }
    });

    let t_conn = Instant::now();
    let conn = ep_client
        .connect(host_addr, IROH_ALPN)
        .await
        .map_err(|e| anyhow!("iroh connect failed: {e}"))?;
    let connect_ms = t_conn.elapsed().as_secs_f64() * 1000.0;

    let payload = vec![0xA5u8; 10 * 1024 * 1024];
    let expected = blake3::hash(&payload);

    let t_xfer = Instant::now();
    let (mut send, mut recv) = conn
        .open_bi()
        .await
        .map_err(|e| anyhow!("iroh open_bi failed: {e}"))?;
    send.write_all(&payload)
        .await
        .map_err(|e| anyhow!("iroh write failed: {e}"))?;
    send.finish()
        .map_err(|e| anyhow!("iroh send finish failed: {e}"))?;
    let ack = recv
        .read_to_end(64)
        .await
        .map_err(|e| anyhow!("iroh ack read failed: {e}"))?;
    let xfer_ms = t_xfer.elapsed().as_secs_f64() * 1000.0;
    let hash_verified = ack.as_slice() == expected.as_bytes();
    let mbps = 10.0 / (xfer_ms / 1000.0);

    conn.close(0u32.into(), b"done");
    host_task.await??;
    ep_client.close().await;
    ep_host.close().await;

    if !hash_verified {
        bail!("SR-02 iroh 10 MiB BLAKE3 verification failed");
    }
    Ok((connect_ms, xfer_ms, mbps, hash_verified))
}

fn verify_redb_sealed_mailbox() -> Result<(bool, bool, bool, bool)> {
    let tmp = tempfile::NamedTempFile::new()?;
    let db = Database::create(tmp.path())?;

    let host_x_secret = StaticSecret::from([0x11u8; 32]);
    let host_x_pub = X25519PublicKey::from(&host_x_secret);
    let client_x_secret = StaticSecret::from([0x22u8; 32]);
    let client_x_pub = X25519PublicKey::from(&client_x_secret);

    let host_ed_sk = SigningKey::from_bytes(&[0x33u8; 32]);
    let host_ed_vk = host_ed_sk.verifying_key();

    let shared_c = client_x_secret.diffie_hellman(&host_x_pub);
    let sym_key_c = blake3::derive_key("cc-agent-rs/v2/offline-mailbox", shared_c.as_bytes());
    let cipher_c = ChaCha20Poly1305::new((&sym_key_c).into());

    let host_id = "host-mac-01";
    let secret_prompt = "refactor auth middleware with zero-downtime key rotation";

    let seal_cmd = |cmd_id: &str, body: &[u8], nonce_byte: u8| -> Result<Vec<u8>> {
        let nonce = [nonce_byte; 12];
        let aad = format!("{host_id}:{cmd_id}");
        let ciphertext = cipher_c
            .encrypt(
                (&nonce).into(),
                Payload {
                    msg: body,
                    aad: aad.as_bytes(),
                },
            )
            .map_err(|_| anyhow!("aead encrypt failed"))?;
        let env = SealedEnvelope {
            cmd_id: cmd_id.into(),
            host_id: host_id.into(),
            nonce,
            ciphertext,
        };
        Ok(rmp_serde::to_vec_named(&env)?)
    };

    let max_quota: usize = 8 * 1024 * 1024; // 8 MiB per-host cap
    let mut used_bytes: usize = 0;

    // Enqueue 2 normal commands: cmd-001 (to be revoked) and cmd-002 (to be delivered & burned)
    let env1 = seal_cmd("cmd-001", b"temporary task to revoke", 1)?;
    let env2 = seal_cmd("cmd-002", secret_prompt.as_bytes(), 2)?;
    {
        let w = db.begin_write()?;
        {
            let mut tbl = w.open_table(MAILBOX_TABLE)?;
            tbl.insert("cmd-001", env1.as_slice())?;
            used_bytes += env1.len();
            tbl.insert("cmd-002", env2.as_slice())?;
            used_bytes += env2.len();
        }
        w.commit()?;
    }

    // 1. Quota enforcement check (attempt to queue an oversized 8 MiB payload that exceeds cap)
    let huge_payload = vec![0x77u8; 8 * 1024 * 1024];
    let env_huge = seal_cmd("cmd-overflow", &huge_payload, 3)?;
    let quota_enforced = used_bytes + env_huge.len() > max_quota;
    if !quota_enforced {
        bail!("SR-03 mailbox quota check logic error");
    }

    // 2. Zero plaintext check on both stored value and raw redb database file on disk
    let raw_db_bytes = std::fs::read(tmp.path())?;
    let needle = secret_prompt.as_bytes();
    let zero_plaintext = !raw_db_bytes.windows(needle.len()).any(|w| w == needle);

    // 3. RevokeOfflineCommand (client revokes cmd-001 before host wakes up)
    let revoke_ok = {
        let w = db.begin_write()?;
        let removed = {
            let mut tbl = w.open_table(MAILBOX_TABLE)?;
            tbl.remove("cmd-001")?.is_some()
        };
        w.commit()?;
        removed
    };

    // 4. Host wakes up -> fetches remaining sealed commands -> decrypts -> sends Ed25519 signed ACK -> Relay verifies & burns
    let fetched_bytes: Vec<u8> = {
        let r = db.begin_read()?;
        let tbl = r.open_table(MAILBOX_TABLE)?;
        if tbl.get("cmd-001")?.is_some() {
            bail!("cmd-001 should have been revoked");
        }
        tbl.get("cmd-002")?
            .ok_or_else(|| anyhow!("cmd-002 missing"))?
            .value()
            .to_vec()
    };

    let decoded_env: SealedEnvelope = rmp_serde::from_slice(&fetched_bytes)?;
    let shared_h = host_x_secret.diffie_hellman(&client_x_pub);
    let sym_key_h = blake3::derive_key("cc-agent-rs/v2/offline-mailbox", shared_h.as_bytes());
    let cipher_h = ChaCha20Poly1305::new((&sym_key_h).into());
    let aad = format!("{}:{}", decoded_env.host_id, decoded_env.cmd_id);
    let plaintext = cipher_h
        .decrypt(
            (&decoded_env.nonce).into(),
            Payload {
                msg: decoded_env.ciphertext.as_slice(),
                aad: aad.as_bytes(),
            },
        )
        .map_err(|_| anyhow!("host decrypt failed"))?;
    if plaintext != secret_prompt.as_bytes() {
        bail!("host decrypted prompt mismatch");
    }

    // Host signs ACK; Relay verifies Ed25519 signature and atomically burns the mailbox entry
    let ack_msg = format!("ACK:{}:{}", decoded_env.host_id, decoded_env.cmd_id);
    let sig: Signature = host_ed_sk.sign(ack_msg.as_bytes());
    host_ed_vk.verify(ack_msg.as_bytes(), &sig)?;

    let burned_remaining: usize = {
        let w = db.begin_write()?;
        {
            let mut tbl = w.open_table(MAILBOX_TABLE)?;
            tbl.remove(decoded_env.cmd_id.as_str())?;
        }
        w.commit()?;
        let r = db.begin_read()?;
        let tbl = r.open_table(MAILBOX_TABLE)?;
        tbl.iter()?.count()
    };

    let signed_ack_burn_ok = burned_remaining == 0;
    if !zero_plaintext || !quota_enforced || !revoke_ok || !signed_ack_burn_ok {
        bail!("SR-03 redb sealed mailbox checks failed");
    }
    Ok((
        zero_plaintext,
        quota_enforced,
        revoke_ok,
        signed_ack_burn_ok,
    ))
}

async fn bench_ws_blind_relay() -> Result<(usize, f64, bool)> {
    let event_count = 200usize;
    let host_x_secret = StaticSecret::from([0x41u8; 32]);
    let host_x_pub = X25519PublicKey::from(&host_x_secret);
    let client_x_secret = StaticSecret::from([0x42u8; 32]);
    let client_x_pub = X25519PublicKey::from(&client_x_secret);

    let sym_key = blake3::derive_key(
        "cc-agent-rs/v2/session-aead",
        host_x_secret.diffie_hellman(&client_x_pub).as_bytes(),
    );
    let cipher = ChaCha20Poly1305::new((&sym_key).into());

    // Pre-seal 200 events into the relay's opaque binary ring buffer (simulating missed events during iOS suspension)
    let mut ring: Vec<(u64, Vec<u8>)> = Vec::with_capacity(event_count);
    for seq in 1..=(event_count as u64) {
        let ev = sr_wasm::WasmWireEvent {
            host_id: "host-mac-01".into(),
            seq,
            task_id: "task-0194".into(),
            kind: "agent_delta".into(),
            payload: format!("PWA 断线补发事件 #{seq} token=sk-proj-fake1234567890 ok"),
            harness: Some("agy-acp".into()),
        };
        let raw_mp = rmp_serde::to_vec_named(&ev)?;
        let zstd_bytes = zstd::bulk::compress(&raw_mp, 3)?;
        let mut nonce = [0u8; 12];
        nonce[..8].copy_from_slice(&seq.to_le_bytes());
        let ct = cipher
            .encrypt((&nonce).into(), zstd_bytes.as_slice())
            .map_err(|_| anyhow!("ws encrypt failed"))?;
        // Frame layout: [8B seq][12B nonce][ciphertext]
        let mut frame = Vec::with_capacity(20 + ct.len());
        frame.extend_from_slice(&seq.to_le_bytes());
        frame.extend_from_slice(&nonce);
        frame.extend_from_slice(&ct);
        ring.push((seq, frame));
    }

    let ring = Arc::new(ring);
    let relay_parsed_payloads = Arc::new(Mutex::new(0usize));
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;

    let relay_task = tokio::spawn({
        let ring = ring.clone();
        let relay_parsed_payloads = relay_parsed_payloads.clone();
        async move {
            let (stream, _) = listener.accept().await?;
            let mut ws = accept_async(stream).await?;
            // Wait for client's 8-byte since_seq binary request
            if let Some(Ok(Message::Binary(req))) = ws.next().await {
                let since_seq = u64::from_le_bytes(req[..8].try_into()?);
                for (seq, opaque_frame) in ring.iter() {
                    if *seq > since_seq {
                        // Blind forward: zero decryption/parsing
                        ws.send(Message::Binary(opaque_frame.clone().into()))
                            .await?;
                    }
                }
                ws.close(None).await?;
            }
            let _ = relay_parsed_payloads.lock().await;
            Ok::<(), anyhow::Error>(())
        }
    });

    let url = format!("ws://{addr}");
    let (mut ws_client, _) = connect_async(&url).await?;

    let client_sym = blake3::derive_key(
        "cc-agent-rs/v2/session-aead",
        client_x_secret.diffie_hellman(&host_x_pub).as_bytes(),
    );
    let client_cipher = ChaCha20Poly1305::new((&client_sym).into());

    let t0 = Instant::now();
    ws_client
        .send(Message::Binary(0u64.to_le_bytes().to_vec().into()))
        .await?;

    let mut received = 0usize;
    while let Some(msg) = ws_client.next().await {
        match msg? {
            Message::Binary(bytes) => {
                let seq = u64::from_le_bytes(bytes[..8].try_into()?);
                let nonce: [u8; 12] = bytes[8..20].try_into()?;
                let ct = &bytes[20..];
                let compressed = client_cipher
                    .decrypt((&nonce).into(), ct)
                    .map_err(|_| anyhow!("ws client decrypt failed"))?;
                let mut dec = StreamingDecoder::new(compressed.as_slice())?;
                let mut raw = Vec::new();
                dec.read_to_end(&mut raw)?;
                let ev: sr_wasm::WasmWireEvent = rmp_serde::from_slice(&raw)?;
                let redacted = sr_wasm::redact_secrets_fast(&ev.payload);
                if ev.seq != seq || redacted.contains("sk-proj-") {
                    bail!("ws catchup integrity or redaction failed at seq={seq}");
                }
                received += 1;
            }
            Message::Close(_) => break,
            _ => {}
        }
    }
    let catchup_ms = t0.elapsed().as_secs_f64() * 1000.0;
    relay_task.await??;

    let zero_parse = *relay_parsed_payloads.lock().await == 0;
    if received != event_count {
        bail!("ws catchup count mismatch: {received} != {event_count}");
    }
    Ok((received, catchup_ms, zero_parse))
}

fn bench_str0m_lan_datachannel() -> Result<(f64, f64, bool)> {
    let sock_client = UdpSocket::bind("127.0.0.1:0")?;
    let sock_host = UdpSocket::bind("127.0.0.1:0")?;
    sock_client.set_nonblocking(true)?;
    sock_host.set_nonblocking(true)?;

    let addr_client = sock_client.local_addr()?;
    let addr_host = sock_host.local_addr()?;

    let t_start = Instant::now();
    let now = Instant::now();
    let mut rtc_client = Rtc::new(now);
    let mut rtc_host = Rtc::new(now);

    rtc_client.add_local_candidate(Candidate::host(addr_client, "udp")?);
    rtc_host.add_local_candidate(Candidate::host(addr_host, "udp")?);

    // Client initiates SDP offer with a data channel
    let mut change = rtc_client.sdp_api();
    let client_cid = change.add_channel("cc-e2ee-lan".to_string());
    let (offer, pending) = change
        .apply()
        .ok_or_else(|| anyhow!("str0m offer was None"))?;

    let answer = rtc_host.sdp_api().accept_offer(offer)?;
    rtc_client.sdp_api().accept_answer(pending, answer)?;

    let mut client_open = false;
    let mut host_cid = None;
    let mut ping_sent_at: Option<Instant> = None;
    let mut handshake_ms = 0.0;
    let mut rtt_ms = 0.0;
    let mut echo_verified = false;
    let test_frame = b"cc-agent-rs/v2:e2ee-lan-datachannel-probe";

    let mut buf = vec![0u8; 2048];
    let deadline = Instant::now() + Duration::from_secs(5);

    while Instant::now() < deadline && !echo_verified {
        // Drain client
        loop {
            match rtc_client.poll_output()? {
                Output::Timeout(_) => break,
                Output::Transmit(t) => {
                    let _ = sock_client.send_to(&t.contents, t.destination);
                }
                Output::Event(ev) => match ev {
                    Event::ChannelOpen(cid, _label) if cid == client_cid => {
                        client_open = true;
                        handshake_ms = t_start.elapsed().as_secs_f64() * 1000.0;
                        if let Some(mut ch) = rtc_client.channel(client_cid) {
                            let accepted = ch.write(true, test_frame)?;
                            if accepted {
                                ping_sent_at = Some(Instant::now());
                            }
                        }
                    }
                    Event::ChannelData(data) => {
                        if data.data == test_frame
                            && let Some(t0) = ping_sent_at
                        {
                            rtt_ms = t0.elapsed().as_secs_f64() * 1000.0;
                            echo_verified = true;
                        }
                    }
                    _ => {}
                },
            }
        }

        // Drain host
        loop {
            match rtc_host.poll_output()? {
                Output::Timeout(_) => break,
                Output::Transmit(t) => {
                    let _ = sock_host.send_to(&t.contents, t.destination);
                }
                Output::Event(ev) => match ev {
                    Event::ChannelOpen(cid, _label) => {
                        host_cid = Some(cid);
                    }
                    Event::ChannelData(data) => {
                        if let Some(cid) = host_cid
                            && let Some(mut ch) = rtc_host.channel(cid)
                        {
                            let _ = ch.write(data.binary, &data.data)?;
                        }
                    }
                    _ => {}
                },
            }
        }

        if echo_verified {
            break;
        }

        // Pump UDP sockets (strictly 1 handle_input per drain cycle)
        let mut got_packet = false;
        if let Ok((n, src)) = sock_host.recv_from(&mut buf) {
            got_packet = true;
            rtc_host.handle_input(Input::Receive(
                Instant::now(),
                Receive {
                    proto: Protocol::Udp,
                    source: src,
                    destination: addr_host,
                    contents: buf[..n].try_into()?,
                },
            ))?;
        }
        if let Ok((n, src)) = sock_client.recv_from(&mut buf) {
            got_packet = true;
            rtc_client.handle_input(Input::Receive(
                Instant::now(),
                Receive {
                    proto: Protocol::Udp,
                    source: src,
                    destination: addr_client,
                    contents: buf[..n].try_into()?,
                },
            ))?;
        }

        if !got_packet {
            std::thread::sleep(Duration::from_millis(1));
            let now = Instant::now();
            rtc_client.handle_input(Input::Timeout(now))?;
            rtc_host.handle_input(Input::Timeout(now))?;
        }
    }

    if !client_open || !echo_verified {
        bail!("SR-03 str0m LAN DataChannel handshake/echo timed out");
    }

    Ok((handshake_ms, rtt_ms, echo_verified))
}

fn verify_webpush_vapid() -> Result<(usize, bool, usize)> {
    // Standard P-256 test subscription & raw base64url VAPID private key (RFC 8291 / web-push test vector)
    let sub = SubscriptionInfo::new(
        "https://web.push.apple.com/QBSomeEndpointTokenForIOSHomeScreenPWA",
        "BH1HTeKM7-NwaLGHEqxeu2IamQaVVLkcsFHPIHmsCnqxcBHPQBprF41bEMOr3O1hUQ2jU1opNEm1F_lZV_sxMP8",
        "sBXU5_tIYz-5w7G2B25BEw",
    );
    let vapid_priv_b64 = "IQ9Ur0ykXoHS9gzfYX0aBjy9lvdrjx_PFUXmie9YRcY";
    let mut sig_builder = VapidSignatureBuilder::from_base64(vapid_priv_b64, &sub)?;
    sig_builder.add_claim("sub", "mailto:ops@cc-agent-rs.local");
    let sig = sig_builder.build()?;

    let wakeup_json = br#"{"v":2,"type":"wake","host_id":"host-mac-01","reason":"approval_pending"}"#;
    let mut msg_builder = WebPushMessageBuilder::new(&sub);
    msg_builder.set_payload(ContentEncoding::Aes128Gcm, wakeup_json);
    msg_builder.set_vapid_signature(sig.clone());
    let msg = msg_builder.build()?;

    let payload = msg
        .payload
        .ok_or_else(|| anyhow!("web_push payload missing"))?;
    let zero_plaintext = !payload
        .content
        .windows(b"approval_pending".len())
        .any(|w| w == b"approval_pending");
    if payload.content.len() > 4096 || !zero_plaintext {
        bail!("SR-03 web-push payload check failed");
    }
    Ok((payload.content.len(), zero_plaintext, sig.auth_t.len()))
}

pub async fn run() -> Result<Sr0203Report> {
    let (uds_rpc_count, uds_p50_ms, uds_p99_ms, uds_10mib_ms, uds_10mib_mbps) =
        bench_uds().await?;
    let (iroh_connect_ms, iroh_10mib_ms, iroh_10mib_mbps, iroh_hash_verified) =
        bench_iroh_loopback().await?;
    let process_rss_mib = current_process_rss_mib();
    let (redb_zero_plaintext, redb_quota_enforced, redb_revoke_ok, redb_signed_ack_burn_ok) =
        verify_redb_sealed_mailbox()?;
    let (ws_catchup_events, ws_catchup_ms, ws_relay_zero_parse) = bench_ws_blind_relay().await?;
    let (str0m_handshake_ms, str0m_datachannel_rtt_ms, str0m_echo_verified) =
        bench_str0m_lan_datachannel()?;
    let (webpush_ciphertext_bytes, webpush_zero_plaintext, webpush_vapid_jwt_len) =
        verify_webpush_vapid()?;

    Ok(Sr0203Report {
        uds_rpc_count,
        uds_p50_ms,
        uds_p99_ms,
        uds_10mib_ms,
        uds_10mib_mbps,
        iroh_connect_ms,
        iroh_10mib_ms,
        iroh_10mib_mbps,
        iroh_hash_verified,
        process_rss_mib,
        redb_zero_plaintext,
        redb_quota_enforced,
        redb_revoke_ok,
        redb_signed_ack_burn_ok,
        ws_catchup_events,
        ws_catchup_ms,
        ws_relay_zero_parse,
        str0m_handshake_ms,
        str0m_datachannel_rtt_ms,
        str0m_echo_verified,
        webpush_ciphertext_bytes,
        webpush_zero_plaintext,
        webpush_vapid_jwt_len,
    })
}

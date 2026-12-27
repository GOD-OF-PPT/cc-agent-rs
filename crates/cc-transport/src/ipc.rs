//! Tier-0 local IPC transport (`UnixListener`/`UnixStream` on Unix, `NamedPipe` on Windows).

use crate::error::TransportError;
use crate::types::{
    CommandAck, RouteState, TransportHandshakeHello, TransportHandshakeWelcome, TransportRpcReply,
};
use cc_crypto::{
    DeviceIdentity, SessionCipher, SessionRole, decode_hex_array, sign_transport_stream_handshake,
    verify_command_envelope, verify_transport_stream_handshake,
};
use cc_protocol::{
    AppError, ClientCommandEnvelope, ConnectionPhase, DomainEvent, ErrorCode, EventEnvelope,
    FrameCodec, HostCapabilities, PtyControlFrame, RouteTier, StreamKind, WIRE_PROTOCOL_MAJOR,
    WIRE_PROTOCOL_MINOR, WireFrame,
};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{Mutex, broadcast, mpsc, oneshot, watch};

const SYNC_READY_MARKER: &[u8] = b"CC_SYNC_READY";

pub type HostCommandHandler = Arc<
    dyn Fn(ClientCommandEnvelope) -> Result<(CommandAck, Vec<EventEnvelope>), AppError>
        + Send
        + Sync,
>;

/// Optional Host callback handling bidirectional `StreamKind::Pty = 3` control/data frames (`S-15`).
///
/// Receives each decrypted `PtyControlFrame` plus a bounded low-priority outbound channel back to
/// the same client connection. PTY frames are never appended to `HostEndpointState::events`.
pub type PtyFrameHandler =
    Arc<dyn Fn(PtyControlFrame, mpsc::Sender<PtyControlFrame>) + Send + Sync>;

/// Shared in-process Host fixture/daemon state served over Tier-0 IPC, Tier-1/2 `iroh` QUIC,
/// and Tier-3 online WSS.
pub struct HostEndpointState {
    pub host_id: String,
    pub host_alias: String,
    pub identity: DeviceIdentity,
    pub capabilities: HostCapabilities,
    pub events: Mutex<Vec<EventEnvelope>>,
    event_bcast: broadcast::Sender<EventEnvelope>,
    authorized_allowlist: Mutex<Option<HashSet<String>>>,
    revoked_pubkeys: Mutex<HashSet<String>>,
    revocation_bcast: broadcast::Sender<String>,
    pub on_command: HostCommandHandler,
    pub on_pty_frame: Option<PtyFrameHandler>,
}

impl HostEndpointState {
    pub fn new(
        host_id: impl Into<String>,
        host_alias: impl Into<String>,
        identity: DeviceIdentity,
        capabilities: HostCapabilities,
        on_command: HostCommandHandler,
    ) -> Self {
        let (event_bcast, _) = broadcast::channel(512);
        let (revocation_bcast, _) = broadcast::channel(128);
        Self {
            host_id: host_id.into(),
            host_alias: host_alias.into(),
            identity,
            capabilities,
            events: Mutex::new(Vec::new()),
            event_bcast,
            authorized_allowlist: Mutex::new(None),
            revoked_pubkeys: Mutex::new(HashSet::new()),
            revocation_bcast,
            on_command,
            on_pty_frame: None,
        }
    }

    pub fn with_pty_handler(mut self, handler: PtyFrameHandler) -> Self {
        self.on_pty_frame = Some(handler);
        self
    }

    /// Configures an explicit Ed25519 authorized-client allowlist enforced at transport handshakes
    /// and RPC command ingress (`S-33` adversarial security hardening). Preserves `revoked ∩ allow == ∅`.
    pub async fn set_authorized_clients<I, S>(&self, pubkeys: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let revoked_guard = self.revoked_pubkeys.lock().await;
        let mut set = HashSet::new();
        for pk in pubkeys {
            let norm = pk.into().trim().to_ascii_lowercase();
            if !norm.is_empty() && !revoked_guard.contains(&norm) {
                set.insert(norm);
            }
        }
        *self.authorized_allowlist.lock().await = Some(set);
    }

    /// Immediately authorizes `client_pubkey_hex` in the live allowlist after a validated pairing (`S-35`).
    /// Holds `revoked_pubkeys` across `authorized_allowlist` (`revoked_pubkeys -> authorized_allowlist`)
    /// so `revoked_pubkeys ∩ authorized_allowlist == ∅` cannot be violated by concurrent revocations.
    pub async fn authorize_client(&self, client_pubkey_hex: &str) {
        let canonical = client_pubkey_hex.trim().to_ascii_lowercase();
        if canonical.is_empty() {
            return;
        }
        let revoked_guard = self.revoked_pubkeys.lock().await;
        if revoked_guard.contains(&canonical) {
            return;
        }
        if let Some(allow) = self.authorized_allowlist.lock().await.as_mut() {
            allow.insert(canonical);
        }
    }

    /// Seeds explicitly revoked Ed25519 client public keys loaded from `HostStore` on startup (`S-35`).
    pub async fn set_revoked_clients<I, S>(&self, pubkeys: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut revoked_guard = self.revoked_pubkeys.lock().await;
        let mut allow_guard = self.authorized_allowlist.lock().await;
        for pk in pubkeys {
            let canonical = pk.into().trim().to_ascii_lowercase();
            if canonical.is_empty() {
                continue;
            }
            revoked_guard.insert(canonical.clone());
            if let Some(allow) = allow_guard.as_mut() {
                allow.remove(&canonical);
            }
        }
    }

    /// Hydrates historical persisted events into the in-memory replay buffer during startup
    /// WITHOUT mutating live authorization/revocation tables or broadcasting duplicate live events (`S-35`).
    pub async fn hydrate_historical_events(&self, events: Vec<EventEnvelope>) {
        let mut guard = self.events.lock().await;
        let mut seen: HashSet<u64> = guard.iter().map(|e| e.event_seq).collect();
        for ev in events {
            if ev.event_seq > 0 && !seen.insert(ev.event_seq) {
                continue;
            }
            guard.push(ev);
        }
        guard.sort_by_key(|e| e.event_seq);
    }

    /// Returns `true` if `client_pubkey_hex` has been explicitly revoked (`S-35` pairing guard).
    pub async fn is_client_explicitly_revoked(&self, client_pubkey_hex: &str) -> bool {
        let canonical = client_pubkey_hex.trim().to_ascii_lowercase();
        self.revoked_pubkeys.lock().await.contains(&canonical)
    }

    /// Returns the explicit authorized-client allowlist snapshot if configured (`None` = unconstrained).
    pub async fn authorized_clients_snapshot(&self) -> Option<Vec<String>> {
        self.authorized_allowlist
            .lock()
            .await
            .as_ref()
            .map(|set| set.iter().cloned().collect())
    }

    /// Immediately marks `client_pubkey_hex` as revoked and broadcasts a teardown signal so all
    /// active streams bound to that client close in `< 100 ms` (`S-33` §一 #1).
    pub async fn revoke_client(&self, client_pubkey_hex: &str) {
        let canonical = client_pubkey_hex.trim().to_ascii_lowercase();
        if canonical.is_empty() {
            return;
        }
        {
            let mut revoked_guard = self.revoked_pubkeys.lock().await;
            revoked_guard.insert(canonical.clone());
            if let Some(allow) = self.authorized_allowlist.lock().await.as_mut() {
                allow.remove(&canonical);
            }
        }
        let _ = self.revocation_bcast.send(canonical);
    }

    pub fn subscribe_revocations(&self) -> broadcast::Receiver<String> {
        self.revocation_bcast.subscribe()
    }

    pub async fn has_client_access_policy(&self) -> bool {
        self.authorized_allowlist.lock().await.is_some()
            || !self.revoked_pubkeys.lock().await.is_empty()
    }

    /// Checks whether `client_pubkey_hex` is allowed to connect or execute commands.
    pub async fn verify_client_pubkey(&self, client_pubkey_hex: &str) -> Result<(), AppError> {
        let canonical = client_pubkey_hex.trim().to_ascii_lowercase();
        if self.revoked_pubkeys.lock().await.contains(&canonical) {
            return Err(AppError::from_code(
                ErrorCode::DeviceRevoked,
                Some(self.host_id.clone()),
                None,
            ));
        }
        if let Some(allow) = self.authorized_allowlist.lock().await.as_ref()
            && !allow.contains(&canonical)
        {
            return Err(AppError::from_code(
                ErrorCode::DeviceRevoked,
                Some(self.host_id.clone()),
                None,
            ));
        }
        Ok(())
    }

    pub async fn push_event(&self, event: EventEnvelope) {
        // Canonical lock order: `events -> revoked_pubkeys -> authorized_allowlist`.
        // Holding `events` across dedup + auth mutation guarantees concurrent deduped callers
        // never observe a stale allowlist/revocation table before `push_event` returns (`S-35` R3).
        let mut guard = self.events.lock().await;
        if event.event_seq > 0
            && guard.iter().rev().any(|e| e.event_seq == event.event_seq)
        {
            return;
        }
        guard.push(event.clone());
        if let DomainEvent::AuthorizedClientUpdated {
            ref client_pubkey_hex,
            revoked,
            ..
        } = event.event
        {
            if revoked {
                self.revoke_client(client_pubkey_hex).await;
            } else {
                self.authorize_client(client_pubkey_hex).await;
            }
        }
        let _ = self.event_bcast.send(event);
    }

    pub fn subscribe_broadcast(&self) -> broadcast::Receiver<EventEnvelope> {
        self.event_bcast.subscribe()
    }

    pub async fn events_since(&self, since_seq: u64) -> Vec<EventEnvelope> {
        self.events
            .lock()
            .await
            .iter()
            .filter(|e| e.event_seq > since_seq)
            .cloned()
            .collect()
    }
}

pub(crate) async fn write_packet<W: AsyncWrite + Unpin>(
    writer: &mut W,
    bytes: &[u8],
) -> Result<(), TransportError> {
    let len = u32::try_from(bytes.len())
        .map_err(|_| TransportError::Protocol("packet exceeds u32 length".into()))?;
    writer
        .write_all(&len.to_le_bytes())
        .await
        .map_err(|e| TransportError::Io(e.to_string()))?;
    writer
        .write_all(bytes)
        .await
        .map_err(|e| TransportError::Io(e.to_string()))?;
    Ok(())
}

pub(crate) async fn read_packet<R: AsyncRead + Unpin>(
    reader: &mut R,
    max_len: usize,
) -> Result<Vec<u8>, TransportError> {
    let mut len_buf = [0u8; 4];
    reader
        .read_exact(&mut len_buf)
        .await
        .map_err(|e| TransportError::Io(e.to_string()))?;
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > max_len {
        return Err(TransportError::Protocol(format!(
            "packet length {len} exceeds max {max_len}"
        )));
    }
    let mut buf = vec![0u8; len];
    reader
        .read_exact(&mut buf)
        .await
        .map_err(|e| TransportError::Io(e.to_string()))?;
    Ok(buf)
}

/// Runs the Host side of a single authenticated Tier-0/Tier-1/Tier-2 stream (handshake + continuous E2EE stream).
pub(crate) async fn serve_host_stream<S>(
    mut stream: S,
    state: Arc<HostEndpointState>,
) -> Result<(), TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let hello_bytes = read_packet(&mut stream, 64 * 1024).await?;
    let hello: TransportHandshakeHello = rmp_serde::from_slice(&hello_bytes)
        .map_err(|e| TransportError::Protocol(format!("decode hello: {e}")))?;

    if hello.client_major != state.capabilities.protocol_major {
        let err = AppError::protocol_major_mismatch(
            hello.client_major,
            hello.client_minor,
            state.capabilities.protocol_major,
            state.capabilities.protocol_minor,
            Some(state.host_id.clone()),
        );
        let welcome = TransportHandshakeWelcome {
            host_id: state.host_id.clone(),
            host_alias: state.host_alias.clone(),
            capabilities: state.capabilities.clone(),
            session_salt: [0u8; 32],
            error: Some(err),
            relay_session_key_hex: None,
        };
        let encoded = rmp_serde::to_vec_named(&welcome)
            .map_err(|e| TransportError::Protocol(e.to_string()))?;
        write_packet(&mut stream, &encoded).await?;
        return Ok(());
    }

    let canonical_client_pub = hello.client_ed25519_pub_hex.trim().to_ascii_lowercase();
    let pairing_only = hello.pairing_handshake_only;
    let client_x: [u8; 32] = match decode_hex_array(&hello.client_x25519_pub_hex) {
        Ok(x) => x,
        Err(_) => {
            let welcome = TransportHandshakeWelcome {
                host_id: state.host_id.clone(),
                host_alias: state.host_alias.clone(),
                capabilities: state.capabilities.clone(),
                session_salt: [0u8; 32],
                error: Some(AppError::from_code(
                    ErrorCode::FrameIntegrityFailed,
                    Some(state.host_id.clone()),
                    None,
                )),
                relay_session_key_hex: None,
            };
            let encoded = rmp_serde::to_vec_named(&welcome)
                .map_err(|e| TransportError::Protocol(e.to_string()))?;
            write_packet(&mut stream, &encoded).await?;
            return Ok(());
        }
    };
    let pop_valid = hello.handshake_sig_hex.as_deref().is_some_and(|sig| {
        verify_transport_stream_handshake(
            &canonical_client_pub,
            &state.identity.x25519_pubkey_bytes(),
            hello.client_major,
            hello.client_minor,
            pairing_only,
            &client_x,
            sig,
        )
        .is_ok()
    });
    let mut revoke_rx = state.subscribe_revocations();
    let auth_check = if !pop_valid {
        Err(AppError::from_code(
            ErrorCode::FrameIntegrityFailed,
            Some(state.host_id.clone()),
            None,
        ))
    } else if pairing_only {
        if state
            .is_client_explicitly_revoked(&canonical_client_pub)
            .await
        {
            Err(AppError::from_code(
                ErrorCode::DeviceRevoked,
                Some(state.host_id.clone()),
                None,
            ))
        } else {
            Ok(())
        }
    } else {
        state.verify_client_pubkey(&canonical_client_pub).await
    };
    if let Err(err) = auth_check {
        let welcome = TransportHandshakeWelcome {
            host_id: state.host_id.clone(),
            host_alias: state.host_alias.clone(),
            capabilities: state.capabilities.clone(),
            session_salt: [0u8; 32],
            error: Some(err),
            relay_session_key_hex: None,
        };
        let encoded = rmp_serde::to_vec_named(&welcome)
            .map_err(|e| TransportError::Protocol(e.to_string()))?;
        write_packet(&mut stream, &encoded).await?;
        return Ok(());
    }

    let shared = state.identity.diffie_hellman(&client_x)?;
    let mut session_salt = [0u8; 32];
    session_salt.copy_from_slice(blake3::hash(hello_bytes.as_slice()).as_bytes());
    if session_salt.iter().all(|&b| b == 0) {
        session_salt[0] = 1;
    }

    let welcome = TransportHandshakeWelcome {
        host_id: state.host_id.clone(),
        host_alias: state.host_alias.clone(),
        capabilities: state.capabilities.clone(),
        session_salt,
        error: None,
        relay_session_key_hex: None,
    };
    let encoded_welcome =
        rmp_serde::to_vec_named(&welcome).map_err(|e| TransportError::Protocol(e.to_string()))?;
    write_packet(&mut stream, &encoded_welcome).await?;

    let mut cipher =
        SessionCipher::from_session_material(&shared, &session_salt, SessionRole::Host)?;
    let prefix = state.identity.target_key_prefix();

    // Subscribe BEFORE reading backlog so zero live events can be missed between backlog and live stream.
    let mut bcast_rx = state.subscribe_broadcast();
    let streaming_events = !pairing_only && hello.since_seq != u64::MAX;
    let mut high_water_seq = hello.since_seq;

    if streaming_events {
        let backlog = state.events_since(hello.since_seq).await;
        for ev in backlog {
            high_water_seq = high_water_seq.max(ev.event_seq);
            let (payload, compressed) = FrameCodec::encode_named(&ev)?;
            let wf = cipher.seal_frame(
                StreamKind::Event,
                prefix,
                ev.event_seq,
                &payload,
                compressed,
            )?;
            write_packet(&mut stream, &wf.encode_wire()?).await?;
        }
        // Emit backlog-complete marker so client can hand back EventStream immediately while staying open for live events.
        let ready_wf = cipher.seal_frame(
            StreamKind::Rpc,
            prefix,
            high_water_seq,
            SYNC_READY_MARKER,
            false,
        )?;
        write_packet(&mut stream, &ready_wf.encode_wire()?).await?;
    }

    let (mut reader, mut writer) = tokio::io::split(stream);
    let (pty_out_tx, mut pty_out_rx) = mpsc::channel::<PtyControlFrame>(4);
    let mut pty_out_seq = 1u64;

    struct AbortOnDrop(tokio::task::JoinHandle<()>);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }

    // Cancel-safe inbound frame pump: `read_packet` uses non-cancel-safe `read_exact`, so we
    // isolate reading into a dedicated task and multiplex only cancel-safe `mpsc::Receiver::recv`
    // against 60fps `pty_out_rx` inside `tokio::select!` (`S-15` framing integrity).
    let (in_tx, mut in_rx) = mpsc::channel::<Result<Vec<u8>, TransportError>>(32);
    let _reader_guard = AbortOnDrop(tokio::spawn(async move {
        loop {
            let res = read_packet(&mut reader, 5 * 1024 * 1024).await;
            let is_err = res.is_err();
            if in_tx.send(res).await.is_err() || is_err {
                break;
            }
        }
    }));

    if streaming_events {
        loop {
            // Strict priority scheduling (`S-15` §4.2): Revocation, Rpc commands & Event broadcasts
            // always preempt low-priority `StreamKind::Pty` chunks so approval cards never stall.
            tokio::select! {
                biased;
                revoked = revoke_rx.recv() => {
                    match revoked {
                        Ok(pk) if pk == canonical_client_pub => break,
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            if state.is_client_explicitly_revoked(&canonical_client_pub).await {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                        _ => {}
                    }
                }
                incoming = in_rx.recv() => {
                    let Some(Ok(raw_frame)) = incoming else { break };
                    let wf = WireFrame::decode_wire(&raw_frame)?;
                    if wf.header.target_key_prefix != prefix {
                        return Err(TransportError::Protocol("forged target_key_prefix".into()));
                    }
                    let plaintext = cipher.open_frame(&wf)?;
                    if wf.header.stream_kind == StreamKind::Pty {
                        if pairing_only {
                            break;
                        }
                        let pty_frame: PtyControlFrame =
                            FrameCodec::decode_named(&plaintext, wf.header.is_compressed())?;
                        if let Some(handler) = &state.on_pty_frame {
                            (handler)(pty_frame, pty_out_tx.clone());
                        }
                        continue;
                    }
                    let cmd: ClientCommandEnvelope =
                        FrameCodec::decode_named(&plaintext, wf.header.is_compressed())?;
                    let pairing_req = match &cmd.command {
                        cc_protocol::ClientCommand::CompletePairingHandshake { request, .. } => {
                            Some(request)
                        }
                        _ => None,
                    };
                    let auth_err = if cmd.host_id != state.host_id {
                        Some(AppError::from_code(
                            ErrorCode::FrameIntegrityFailed,
                            Some(state.host_id.clone()),
                            None,
                        ))
                    } else if pairing_only && pairing_req.is_none() {
                        Some(AppError::from_code(
                            ErrorCode::DeviceRevoked,
                            Some(state.host_id.clone()),
                            None,
                        ))
                    } else if let Some(req) = pairing_req {
                        let req_ed = req.client_ed25519_pub_hex.trim();
                        let req_x = req.client_x25519_pub_hex.trim();
                        if verify_command_envelope(&cmd).is_err() {
                            Some(AppError::from_code(
                                ErrorCode::FrameIntegrityFailed,
                                Some(state.host_id.clone()),
                                None,
                            ))
                        } else if state.is_client_explicitly_revoked(&cmd.client_pubkey_hex).await
                            || state.is_client_explicitly_revoked(req_ed).await
                            || !cmd
                                .client_pubkey_hex
                                .trim()
                                .eq_ignore_ascii_case(&canonical_client_pub)
                            || !req_ed.eq_ignore_ascii_case(&canonical_client_pub)
                            || !req_x.eq_ignore_ascii_case(hello.client_x25519_pub_hex.trim())
                        {
                            Some(AppError::from_code(
                                ErrorCode::DeviceRevoked,
                                Some(state.host_id.clone()),
                                None,
                            ))
                        } else {
                            None
                        }
                    } else if let Err(err) = state.verify_client_pubkey(&cmd.client_pubkey_hex).await {
                        Some(err)
                    } else if state.has_client_access_policy().await
                        && !cmd.client_pubkey_hex.trim().eq_ignore_ascii_case(&canonical_client_pub)
                    {
                        Some(AppError::from_code(
                            ErrorCode::DeviceRevoked,
                            Some(state.host_id.clone()),
                            None,
                        ))
                    } else {
                        None
                    };
                    let reply = if let Some(err) = auth_err {
                        TransportRpcReply::Err(err)
                    } else {
                        match (state.on_command)(cmd) {
                            Ok((ack, emitted)) => {
                                for ev in emitted {
                                    high_water_seq = high_water_seq.max(ev.event_seq);
                                    state.push_event(ev.clone()).await;
                                    let (ev_payload, ev_comp) = FrameCodec::encode_named(&ev)?;
                                    let ev_wf = cipher.seal_frame(
                                        StreamKind::Event,
                                        prefix,
                                        ev.event_seq,
                                        &ev_payload,
                                        ev_comp,
                                    )?;
                                    write_packet(&mut writer, &ev_wf.encode_wire()?).await?;
                                }
                                TransportRpcReply::Ack(ack)
                            }
                            Err(app_err) => TransportRpcReply::Err(app_err),
                        }
                    };
                    let (rep_payload, rep_comp) = FrameCodec::encode_named(&reply)?;
                    let rep_wf = cipher.seal_frame(
                        StreamKind::Rpc,
                        prefix,
                        wf.header.seq_or_req_id,
                        &rep_payload,
                        rep_comp,
                    )?;
                    write_packet(&mut writer, &rep_wf.encode_wire()?).await?;
                }
                live = bcast_rx.recv() => {
                    match live {
                        Ok(ev) => {
                            if ev.event_seq > high_water_seq {
                                high_water_seq = ev.event_seq;
                                let (ev_payload, ev_comp) = FrameCodec::encode_named(&ev)?;
                                let ev_wf = cipher.seal_frame(
                                    StreamKind::Event,
                                    prefix,
                                    ev.event_seq,
                                    &ev_payload,
                                    ev_comp,
                                )?;
                                if write_packet(&mut writer, &ev_wf.encode_wire()?).await.is_err() {
                                    break;
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            let missed = state.events_since(high_water_seq).await;
                            for ev in missed {
                                high_water_seq = high_water_seq.max(ev.event_seq);
                                let (ev_payload, ev_comp) = FrameCodec::encode_named(&ev)?;
                                let ev_wf = cipher.seal_frame(
                                    StreamKind::Event,
                                    prefix,
                                    ev.event_seq,
                                    &ev_payload,
                                    ev_comp,
                                )?;
                                if write_packet(&mut writer, &ev_wf.encode_wire()?).await.is_err() {
                                    return Ok(());
                                }
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    }
                }
                Some(pty_out) = pty_out_rx.recv() => {
                    let (pty_payload, pty_comp) = FrameCodec::encode_named(&pty_out)?;
                    let pty_wf = cipher.seal_frame(
                        StreamKind::Pty,
                        prefix,
                        pty_out_seq,
                        &pty_payload,
                        pty_comp,
                    )?;
                    pty_out_seq = pty_out_seq.wrapping_add(1);
                    if write_packet(&mut writer, &pty_wf.encode_wire()?).await.is_err() {
                        break;
                    }
                }
            }
        }
    } else {
        loop {
            tokio::select! {
                biased;
                revoked = revoke_rx.recv() => {
                    match revoked {
                        Ok(pk) if pk == canonical_client_pub => break,
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            if state.is_client_explicitly_revoked(&canonical_client_pub).await {
                                break;
                            }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                        _ => {}
                    }
                }
                incoming = in_rx.recv() => {
                    let Some(Ok(raw_frame)) = incoming else { break };
                    let wf = WireFrame::decode_wire(&raw_frame)?;
                    if wf.header.target_key_prefix != prefix {
                        return Err(TransportError::Protocol("forged target_key_prefix".into()));
                    }
                    let plaintext = cipher.open_frame(&wf)?;
                    if wf.header.stream_kind == StreamKind::Pty {
                        if pairing_only {
                            break;
                        }
                        let pty_frame: PtyControlFrame =
                            FrameCodec::decode_named(&plaintext, wf.header.is_compressed())?;
                        if let Some(handler) = &state.on_pty_frame {
                            (handler)(pty_frame, pty_out_tx.clone());
                        }
                        continue;
                    }
                    let cmd: ClientCommandEnvelope =
                        FrameCodec::decode_named(&plaintext, wf.header.is_compressed())?;
                    let pairing_req = match &cmd.command {
                        cc_protocol::ClientCommand::CompletePairingHandshake { request, .. } => {
                            Some(request)
                        }
                        _ => None,
                    };
                    let auth_err = if cmd.host_id != state.host_id {
                        Some(AppError::from_code(
                            ErrorCode::FrameIntegrityFailed,
                            Some(state.host_id.clone()),
                            None,
                        ))
                    } else if pairing_only && pairing_req.is_none() {
                        Some(AppError::from_code(
                            ErrorCode::DeviceRevoked,
                            Some(state.host_id.clone()),
                            None,
                        ))
                    } else if let Some(req) = pairing_req {
                        let req_ed = req.client_ed25519_pub_hex.trim();
                        let req_x = req.client_x25519_pub_hex.trim();
                        if verify_command_envelope(&cmd).is_err() {
                            Some(AppError::from_code(
                                ErrorCode::FrameIntegrityFailed,
                                Some(state.host_id.clone()),
                                None,
                            ))
                        } else if state.is_client_explicitly_revoked(&cmd.client_pubkey_hex).await
                            || state.is_client_explicitly_revoked(req_ed).await
                            || !cmd
                                .client_pubkey_hex
                                .trim()
                                .eq_ignore_ascii_case(&canonical_client_pub)
                            || !req_ed.eq_ignore_ascii_case(&canonical_client_pub)
                            || !req_x.eq_ignore_ascii_case(hello.client_x25519_pub_hex.trim())
                        {
                            Some(AppError::from_code(
                                ErrorCode::DeviceRevoked,
                                Some(state.host_id.clone()),
                                None,
                            ))
                        } else {
                            None
                        }
                    } else if let Err(err) = state.verify_client_pubkey(&cmd.client_pubkey_hex).await {
                        Some(err)
                    } else if state.has_client_access_policy().await
                        && !cmd.client_pubkey_hex.trim().eq_ignore_ascii_case(&canonical_client_pub)
                    {
                        Some(AppError::from_code(
                            ErrorCode::DeviceRevoked,
                            Some(state.host_id.clone()),
                            None,
                        ))
                    } else {
                        None
                    };
                    let reply = if let Some(err) = auth_err {
                        TransportRpcReply::Err(err)
                    } else {
                        match (state.on_command)(cmd) {
                            Ok((ack, emitted)) => {
                                for ev in emitted {
                                    state.push_event(ev.clone()).await;
                                    let (ev_payload, ev_comp) = FrameCodec::encode_named(&ev)?;
                                    let ev_wf = cipher.seal_frame(
                                        StreamKind::Event,
                                        prefix,
                                        ev.event_seq,
                                        &ev_payload,
                                        ev_comp,
                                    )?;
                                    write_packet(&mut writer, &ev_wf.encode_wire()?).await?;
                                }
                                TransportRpcReply::Ack(ack)
                            }
                            Err(app_err) => TransportRpcReply::Err(app_err),
                        }
                    };
                    let (rep_payload, rep_comp) = FrameCodec::encode_named(&reply)?;
                    let rep_wf = cipher.seal_frame(
                        StreamKind::Rpc,
                        prefix,
                        wf.header.seq_or_req_id,
                        &rep_payload,
                        rep_comp,
                    )?;
                    write_packet(&mut writer, &rep_wf.encode_wire()?).await?;
                }
                Some(pty_out) = pty_out_rx.recv() => {
                    let (pty_payload, pty_comp) = FrameCodec::encode_named(&pty_out)?;
                    let pty_wf = cipher.seal_frame(
                        StreamKind::Pty,
                        prefix,
                        pty_out_seq,
                        &pty_payload,
                        pty_comp,
                    )?;
                    pty_out_seq = pty_out_seq.wrapping_add(1);
                    if write_packet(&mut writer, &pty_wf.encode_wire()?).await.is_err() {
                        break;
                    }
                }
            }
        }
    }

    Ok(())
}

/// Runs the Client side handshake over any bidirectional stream (`Tier0Ipc` / `IrohQuic`).
pub(crate) async fn client_handshake_stream<S>(
    stream: &mut S,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    client_major: u8,
    client_minor: u8,
    since_seq: u64,
) -> Result<(TransportHandshakeWelcome, SessionCipher, u32), TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    client_handshake_stream_with_mode(
        stream,
        client_identity,
        host_x25519_pub,
        client_major,
        client_minor,
        since_seq,
        false,
    )
    .await
}

pub(crate) async fn client_handshake_stream_with_mode<S>(
    stream: &mut S,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    client_major: u8,
    client_minor: u8,
    since_seq: u64,
    pairing_handshake_only: bool,
) -> Result<(TransportHandshakeWelcome, SessionCipher, u32), TransportError>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let t0 = Instant::now();
    let client_x = client_identity.x25519_pubkey_bytes();
    let handshake_sig_hex = sign_transport_stream_handshake(
        client_identity,
        host_x25519_pub,
        client_major,
        client_minor,
        pairing_handshake_only,
        &client_x,
    );
    let hello = TransportHandshakeHello {
        client_major,
        client_minor,
        client_ed25519_pub_hex: client_identity.ed25519_pubkey_hex(),
        client_x25519_pub_hex: client_identity.x25519_pubkey_hex(),
        since_seq,
        pairing_handshake_only,
        handshake_sig_hex: Some(handshake_sig_hex),
    };
    let encoded =
        rmp_serde::to_vec_named(&hello).map_err(|e| TransportError::Protocol(e.to_string()))?;
    write_packet(stream, &encoded).await?;

    let welcome_bytes = read_packet(stream, 64 * 1024).await?;
    let rtt_us = (t0.elapsed().as_micros().max(1)).min(u32::MAX as u128) as u32;
    let welcome: TransportHandshakeWelcome = rmp_serde::from_slice(&welcome_bytes)
        .map_err(|e| TransportError::Protocol(format!("decode welcome: {e}")))?;

    if let Some(err) = welcome.error {
        if err.code == cc_protocol::ErrorCode::ProtocolMajorMismatch {
            return Err(TransportError::MajorMismatch {
                client_major,
                client_minor,
                host_major: welcome.capabilities.protocol_major,
                host_minor: welcome.capabilities.protocol_minor,
            });
        }
        return Err(map_app_error_to_transport(err));
    }
    if welcome.capabilities.protocol_major != client_major {
        return Err(TransportError::MajorMismatch {
            client_major,
            client_minor,
            host_major: welcome.capabilities.protocol_major,
            host_minor: welcome.capabilities.protocol_minor,
        });
    }

    let shared = client_identity.diffie_hellman(host_x25519_pub)?;
    let cipher =
        SessionCipher::from_session_material(&shared, &welcome.session_salt, SessionRole::Client)?;
    Ok((welcome, cipher, rtt_us))
}

/// Reads initial backlog frames up to `SYNC_READY_MARKER` synchronously into `tx`, returning highest seq.
pub(crate) async fn drain_initial_stream_backlog<R: AsyncRead + Unpin>(
    reader: &mut R,
    cipher: &mut SessionCipher,
    tx: &mpsc::UnboundedSender<EventEnvelope>,
    mut max_seq: u64,
) -> Result<u64, TransportError> {
    loop {
        let raw = read_packet(reader, 5 * 1024 * 1024).await?;
        let wf = WireFrame::decode_wire(&raw)?;
        let pt = cipher.open_frame(&wf)?;
        if wf.header.stream_kind == StreamKind::Rpc && pt.as_slice() == SYNC_READY_MARKER {
            return Ok(max_seq);
        }
        if wf.header.stream_kind == StreamKind::Event {
            let ev: EventEnvelope = FrameCodec::decode_named(&pt, wf.header.is_compressed())?;
            max_seq = max_seq.max(ev.event_seq);
            let _ = tx.send(ev);
        }
    }
}

/// Continues pumping live E2EE `EventEnvelope` frames until stream EOF or caller drops `EventStream`.
pub(crate) async fn pump_live_stream_events<R: AsyncRead + Unpin>(
    mut reader: R,
    mut cipher: SessionCipher,
    tx: mpsc::UnboundedSender<EventEnvelope>,
    route_tx: Arc<watch::Sender<RouteState>>,
    mut max_seq: u64,
) -> u64 {
    loop {
        tokio::select! {
            _ = tx.closed() => break,
            pkt = read_packet(&mut reader, 5 * 1024 * 1024) => {
                let Ok(raw) = pkt else { break };
                let Ok(wf) = WireFrame::decode_wire(&raw) else { break };
                let Ok(pt) = cipher.open_frame(&wf) else { break };
                if wf.header.stream_kind == StreamKind::Event
                    && let Ok(ev) = FrameCodec::decode_named::<EventEnvelope>(&pt, wf.header.is_compressed())
                {
                    max_seq = max_seq.max(ev.event_seq);
                    route_tx.send_modify(|s| {
                        s.last_event_seq = s.last_event_seq.max(max_seq);
                    });
                    if tx.send(ev).is_err() {
                        break;
                    }
                }
            }
        }
    }
    max_seq
}

#[cfg(unix)]
pub struct Tier0IpcServer {
    socket_path: PathBuf,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: Option<tokio::task::JoinHandle<()>>,
}

#[cfg(unix)]
impl Tier0IpcServer {
    pub async fn bind(
        socket_path: impl AsRef<Path>,
        state: Arc<HostEndpointState>,
    ) -> Result<Self, TransportError> {
        let path = socket_path.as_ref().to_path_buf();
        if path.exists() {
            let _ = std::fs::remove_file(&path);
        }
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).map_err(|e| TransportError::Io(e.to_string()))?;
        }
        let listener = tokio::net::UnixListener::bind(&path)
            .map_err(|e| TransportError::Io(format!("bind UDS {}: {e}", path.display())))?;
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let join = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _)) => {
                                let st = state.clone();
                                tokio::spawn(async move {
                                    let _ = serve_host_stream(stream, st).await;
                                });
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        });
        Ok(Self {
            socket_path: path,
            shutdown_tx: Some(shutdown_tx),
            join: Some(join),
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.await;
        }
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

#[cfg(unix)]
impl Drop for Tier0IpcServer {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
            if let Some(join) = self.join.take() {
                join.abort();
            }
            let _ = std::fs::remove_file(&self.socket_path);
        }
    }
}

#[cfg(windows)]
fn to_windows_pipe_name(path: &Path) -> String {
    let raw = path.to_string_lossy();
    if raw.starts_with(r"\\.\pipe\") {
        return raw.into_owned();
    }
    let hash = blake3::hash(raw.as_bytes());
    let hex = cc_crypto::encode_hex(&hash.as_bytes()[..8]);
    format!(r"\\.\pipe\cc-agent-rs-{hex}")
}

#[cfg(windows)]
pub struct Tier0IpcServer {
    socket_path: PathBuf,
    shutdown_tx: Option<oneshot::Sender<()>>,
    join: tokio::task::JoinHandle<()>,
}

#[cfg(windows)]
impl Tier0IpcServer {
    pub async fn bind(
        socket_path: impl AsRef<Path>,
        state: Arc<HostEndpointState>,
    ) -> Result<Self, TransportError> {
        use tokio::net::windows::named_pipe::ServerOptions;
        let path = socket_path.as_ref().to_path_buf();
        let pipe_name = to_windows_pipe_name(&path);
        let mut server = ServerOptions::new()
            .first_pipe_instance(true)
            .create(&pipe_name)
            .map_err(|e| TransportError::Io(format!("bind NamedPipe {pipe_name}: {e}")))?;

        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();
        let join = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    connected = server.connect() => {
                        match connected {
                            Ok(()) => {
                                let connected_pipe = server;
                                let st = state.clone();
                                tokio::spawn(async move {
                                    let _ = serve_host_stream(connected_pipe, st).await;
                                });
                                match ServerOptions::new().create(&pipe_name) {
                                    Ok(next_srv) => server = next_srv,
                                    Err(_) => break,
                                }
                            }
                            Err(_) => break,
                        }
                    }
                }
            }
        });

        Ok(Self {
            socket_path: path,
            shutdown_tx: Some(shutdown_tx),
            join,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub async fn shutdown(mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
        let _ = self.join.await;
    }
}

#[cfg(unix)]
async fn connect_tier0_stream(path: &Path) -> Result<tokio::net::UnixStream, TransportError> {
    tokio::net::UnixStream::connect(path)
        .await
        .map_err(|e| TransportError::Io(format!("connect UDS: {e}")))
}

#[cfg(windows)]
async fn connect_tier0_stream(
    path: &Path,
) -> Result<tokio::net::windows::named_pipe::NamedPipeClient, TransportError> {
    use tokio::net::windows::named_pipe::ClientOptions;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const ERROR_PIPE_BUSY: i32 = 231;

    let pipe_name = to_windows_pipe_name(path);
    for attempt in 0..25usize {
        match ClientOptions::new().open(&pipe_name) {
            Ok(client) => return Ok(client),
            Err(err)
                if err.raw_os_error() == Some(ERROR_PIPE_BUSY)
                    || (attempt < 5 && err.raw_os_error() == Some(ERROR_FILE_NOT_FOUND)) =>
            {
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            Err(err) => {
                return Err(TransportError::Io(format!(
                    "connect NamedPipe {pipe_name}: {err}"
                )));
            }
        }
    }
    ClientOptions::new()
        .open(&pipe_name)
        .map_err(|e| TransportError::Io(format!("connect NamedPipe {pipe_name}: {e}")))
}

/// Probes Tier-0 local IPC (UDS on Unix, NamedPipe on Windows) and returns telemetry + capabilities.
pub async fn probe_tier0_ipc(
    socket_path: &Path,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    client_major: u8,
    client_minor: u8,
) -> Result<(TransportHandshakeWelcome, u32), TransportError> {
    let mut stream = connect_tier0_stream(socket_path).await?;
    let (welcome, _cipher, rtt_us) = client_handshake_stream(
        &mut stream,
        client_identity,
        host_x25519_pub,
        client_major,
        client_minor,
        u64::MAX,
    )
    .await?;
    Ok((welcome, rtt_us))
}

/// Sends a single E2EE `ClientCommandEnvelope` over Tier-0 IPC and collects emitted events.
pub async fn send_command_tier0_ipc(
    socket_path: &Path,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    env: &ClientCommandEnvelope,
    client_major: u8,
    client_minor: u8,
) -> Result<(CommandAck, Vec<EventEnvelope>, u32), TransportError> {
    send_command_tier0_ipc_with_mode(
        socket_path,
        client_identity,
        host_x25519_pub,
        target_key_prefix,
        env,
        client_major,
        client_minor,
        false,
    )
    .await
}

/// Sends a one-time `CompletePairingHandshake` over Tier-0 IPC for a newly installing desktop client (`S-35`).
#[allow(clippy::too_many_arguments)]
pub async fn send_pairing_handshake_tier0_ipc(
    socket_path: &Path,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    env: &ClientCommandEnvelope,
    client_major: u8,
    client_minor: u8,
) -> Result<(CommandAck, Vec<EventEnvelope>, u32), TransportError> {
    send_command_tier0_ipc_with_mode(
        socket_path,
        client_identity,
        host_x25519_pub,
        target_key_prefix,
        env,
        client_major,
        client_minor,
        true,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn send_command_tier0_ipc_with_mode(
    socket_path: &Path,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    env: &ClientCommandEnvelope,
    client_major: u8,
    client_minor: u8,
    pairing_handshake_only: bool,
) -> Result<(CommandAck, Vec<EventEnvelope>, u32), TransportError> {
    let mut stream = connect_tier0_stream(socket_path).await?;
    let (_welcome, mut cipher, _hs_rtt) = client_handshake_stream_with_mode(
        &mut stream,
        client_identity,
        host_x25519_pub,
        client_major,
        client_minor,
        u64::MAX,
        pairing_handshake_only,
    )
    .await?;

    let t0 = Instant::now();
    let mut signed_env = env.clone();
    client_identity.sign_command_envelope(&mut signed_env)?;
    let (payload, compressed) = FrameCodec::encode_named(&signed_env)?;
    let wf = cipher.seal_frame(StreamKind::Rpc, target_key_prefix, 1, &payload, compressed)?;
    write_packet(&mut stream, &wf.encode_wire()?).await?;

    let mut emitted = Vec::new();
    loop {
        let raw = read_packet(&mut stream, 5 * 1024 * 1024).await?;
        let resp_wf = WireFrame::decode_wire(&raw)?;
        let pt = cipher.open_frame(&resp_wf)?;
        if resp_wf.header.stream_kind == StreamKind::Event {
            let ev: EventEnvelope = FrameCodec::decode_named(&pt, resp_wf.header.is_compressed())?;
            emitted.push(ev);
            continue;
        }
        let reply: TransportRpcReply =
            FrameCodec::decode_named(&pt, resp_wf.header.is_compressed())?;
        let rtt_us = (t0.elapsed().as_micros().max(1)).min(u32::MAX as u128) as u32;
        return match reply {
            TransportRpcReply::Ack(ack) => Ok((ack, emitted, rtt_us)),
            TransportRpcReply::Err(app_err) => Err(map_app_error_to_transport(app_err)),
        };
    }
}

/// Opens a continuous Tier-0 IPC event stream starting strictly after `since_seq`.
#[allow(clippy::too_many_arguments)]
pub async fn stream_events_tier0_ipc(
    socket_path: &Path,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    since_seq: u64,
    client_major: u8,
    client_minor: u8,
    tx: mpsc::UnboundedSender<EventEnvelope>,
    route_tx: Arc<watch::Sender<RouteState>>,
) -> Result<(u64, tokio::task::JoinHandle<u64>), TransportError> {
    let mut stream = connect_tier0_stream(socket_path).await?;
    let (welcome, mut cipher, rtt_us) = client_handshake_stream(
        &mut stream,
        client_identity,
        host_x25519_pub,
        client_major,
        client_minor,
        since_seq,
    )
    .await?;

    let max_seq = drain_initial_stream_backlog(&mut stream, &mut cipher, &tx, since_seq).await?;
    route_tx.send_modify(|s| {
        s.phase = ConnectionPhase::Ready;
        s.route_tier = RouteTier::Tier0Ipc;
        s.rtt_us = Some(rtt_us);
        s.capabilities = welcome.capabilities;
        s.last_event_seq = s.last_event_seq.max(max_seq);
        s.status_error = None;
    });

    let handle = tokio::spawn(async move {
        pump_live_stream_events(stream, cipher, tx, route_tx, max_seq).await
    });
    Ok((max_seq, handle))
}

/// Opens a full-duplex E2EE `StreamKind::Pty` tunnel over Tier-0 IPC (`S-35` / `S-37`).
#[allow(clippy::too_many_arguments)]
pub async fn open_pty_stream_tier0_ipc(
    socket_path: &Path,
    client_identity: &DeviceIdentity,
    host_x25519_pub: &[u8; 32],
    target_key_prefix: [u8; 16],
    client_major: u8,
    client_minor: u8,
) -> Result<
    (
        mpsc::Sender<PtyControlFrame>,
        mpsc::Receiver<PtyControlFrame>,
        tokio::task::JoinHandle<()>,
    ),
    TransportError,
> {
    let mut stream = connect_tier0_stream(socket_path).await?;
    let (_welcome, cipher, _rtt_us) = client_handshake_stream(
        &mut stream,
        client_identity,
        host_x25519_pub,
        client_major,
        client_minor,
        u64::MAX,
    )
    .await?;

    let (mut reader, mut writer) = tokio::io::split(stream);
    let (in_tx, mut in_rx) = mpsc::channel::<PtyControlFrame>(32);
    let (out_tx, out_rx) = mpsc::channel::<PtyControlFrame>(32);

    let handle = tokio::spawn(async move {
        let mut seq = 1u64;
        let mut cipher = cipher;
        let (raw_tx, mut raw_rx) = mpsc::channel::<Result<Vec<u8>, TransportError>>(32);
        struct AbortOnDrop(tokio::task::JoinHandle<()>);
        impl Drop for AbortOnDrop {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _reader_guard = AbortOnDrop(tokio::spawn(async move {
            loop {
                let res = read_packet(&mut reader, 5 * 1024 * 1024).await;
                let is_err = res.is_err();
                if raw_tx.send(res).await.is_err() || is_err {
                    break;
                }
            }
        }));
        loop {
            tokio::select! {
                outbound = in_rx.recv() => {
                    let Some(frame) = outbound else { break };
                    if let Ok((payload, compressed)) = FrameCodec::encode_named(&frame)
                        && let Ok(wf) = cipher.seal_frame(StreamKind::Pty, target_key_prefix, seq, &payload, compressed)
                        && let Ok(raw) = wf.encode_wire()
                    {
                        seq = seq.saturating_add(1);
                        if write_packet(&mut writer, &raw).await.is_err() {
                            break;
                        }
                    }
                }
                inbound = raw_rx.recv() => {
                    let Some(Ok(raw)) = inbound else { break };
                    let Ok(wf) = WireFrame::decode_wire(&raw) else { continue };
                    if wf.header.stream_kind != StreamKind::Pty {
                        continue;
                    }
                    if let Ok(pt) = cipher.open_frame(&wf)
                        && let Ok(frame) = FrameCodec::decode_named::<PtyControlFrame>(&pt, wf.header.is_compressed())
                        && out_tx.send(frame).await.is_err()
                    {
                        break;
                    }
                }
            }
        }
    });

    Ok((in_tx, out_rx, handle))
}

pub(crate) fn map_app_error_to_transport(err: AppError) -> TransportError {
    match err.code {
        cc_protocol::ErrorCode::ProtocolMajorMismatch => TransportError::MajorMismatch {
            client_major: WIRE_PROTOCOL_MAJOR,
            client_minor: WIRE_PROTOCOL_MINOR,
            host_major: 0,
            host_minor: 0,
        },
        cc_protocol::ErrorCode::MailboxQuotaExceeded => TransportError::MailboxQuotaExceeded,
        cc_protocol::ErrorCode::RelayUnreachable => TransportError::RelayUnreachable(err.summary),
        cc_protocol::ErrorCode::OfflineCmdAlreadyConsumed => {
            TransportError::OfflineCmdAlreadyConsumed
        }
        cc_protocol::ErrorCode::DeviceRevoked => TransportError::DeviceRevoked,
        _ => TransportError::Protocol(err.summary),
    }
}

#[cfg(test)]
mod pty_multiplex_tests {
    use super::*;
    use cc_protocol::{ApprovalResolution, ClientCommand, DomainEvent};
    use std::time::Duration;
    use uuid::Uuid;

    #[tokio::test]
    async fn s15_stream_kind_pty_flood_never_blocks_rpc_approval_p99_under_5ms() {
        let host_id_obj = DeviceIdentity::generate().expect("host identity");
        let client_id_obj = DeviceIdentity::generate().expect("client identity");
        let host_x_pub = host_id_obj.x25519_pubkey_bytes();
        let prefix = host_id_obj.target_key_prefix();

        let caps = HostCapabilities {
            protocol_major: WIRE_PROTOCOL_MAJOR,
            protocol_minor: WIRE_PROTOCOL_MINOR,
            supports_turn_rollback: true,
            supports_remote_clone: true,
            supports_rmcp_team: true,
            supports_str0m_lan: false,
        };

        let next_seq = Arc::new(std::sync::atomic::AtomicU64::new(1));
        let on_cmd: HostCommandHandler = Arc::new(move |env| {
            let seq = next_seq.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let ack = CommandAck {
                client_cmd_id: env.client_cmd_id,
                queued_offline: false,
                result_seq: Some(seq),
                already_consumed: false,
            };
            let ev = EventEnvelope {
                host_id: env.host_id,
                event_seq: seq,
                project_id: Some("proj-1".into()),
                task_id: Some("task-15".into()),
                session_id: None,
                ts_ms: env.issued_at_ms,
                causality_cmd_id: Some(env.client_cmd_id),
                event: DomainEvent::ApprovalResolved {
                    approval_id: "appr-s15".into(),
                    decision: ApprovalResolution::AllowOnce,
                    decided_by: "Desktop".into(),
                    updated_input_json: None,
                },
            };
            Ok((ack, vec![ev]))
        });

        let flood_stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flood_stop_handler = Arc::clone(&flood_stop);
        let pty_handler: PtyFrameHandler = Arc::new(move |frame, out_tx| {
            if let PtyControlFrame::Open { task_id, .. } = frame {
                let stop = Arc::clone(&flood_stop_handler);
                tokio::spawn(async move {
                    // Models a `10 MB/s` raw flood after the `16 ms` / `32 KiB` coalescer (`S-15` §一 #2).
                    let payload = vec![b'y'; 32 * 1024];
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        let chunk = PtyControlFrame::Output {
                            task_id: task_id.clone(),
                            bytes: payload.clone(),
                            dropped_bytes: 128 * 1024,
                            shared_client_count: 1,
                            is_replay: false,
                        };
                        let _ = out_tx.try_send(chunk);
                        tokio::time::sleep(Duration::from_millis(16)).await;
                    }
                });
            }
        });

        let state = Arc::new(
            HostEndpointState::new("host-s15", "MacBook-Pro", host_id_obj, caps, on_cmd)
                .with_pty_handler(pty_handler),
        );

        let short_id = Uuid::now_v7().simple().to_string();
        let sock_path = std::env::temp_dir().join(format!(
            "cc-s15-mux-{}.sock",
            &short_id[..8]
        ));
        let server = Tier0IpcServer::bind(&sock_path, Arc::clone(&state))
            .await
            .expect("bind tier0 ipc");

        let mut stream = connect_tier0_stream(&sock_path).await.expect("connect ipc");
        let (_welcome, mut cipher, _rtt) = client_handshake_stream(
            &mut stream,
            &client_id_obj,
            &host_x_pub,
            WIRE_PROTOCOL_MAJOR,
            WIRE_PROTOCOL_MINOR,
            u64::MAX,
        )
        .await
        .expect("handshake");

        // Trigger high-rate StreamKind::Pty flood on the same multiplexed E2EE stream.
        let open_frame = PtyControlFrame::Open {
            task_id: "task-15".into(),
            cols: 120,
            rows: 32,
            client_id: Some("desktop-1".into()),
        };
        let (pty_payload, pty_comp) = FrameCodec::encode_named(&open_frame).unwrap();
        let pty_wf = cipher
            .seal_frame(StreamKind::Pty, prefix, 1, &pty_payload, pty_comp)
            .unwrap();
        write_packet(&mut stream, &pty_wf.encode_wire().unwrap())
            .await
            .unwrap();

        tokio::time::sleep(Duration::from_millis(25)).await;

        // Measure 25 back-to-back StreamKind::Rpc approval commands while PTY flood is active.
        let mut latencies_us = Vec::with_capacity(25);
        let mut received_pty_frames = 0usize;
        for req_seq in 1u64..=25 {
            let cmd = ClientCommandEnvelope {
                client_cmd_id: Uuid::now_v7(),
                host_id: "host-s15".into(),
                client_pubkey_hex: client_id_obj.ed25519_pubkey_hex(),
                issued_at_ms: 1_760_000_000_000,
                command: ClientCommand::ResolveApproval {
                    approval_id: format!("appr-{req_seq}"),
                    decision: ApprovalResolution::AllowOnce,
                    updated_input_json: None,
                    trust_prefix: None,
                },
                ed25519_sig_hex: None,
            };
            let (payload, comp) = FrameCodec::encode_named(&cmd).unwrap();
            let wf = cipher
                .seal_frame(StreamKind::Rpc, prefix, req_seq, &payload, comp)
                .unwrap();

            let t0 = Instant::now();
            write_packet(&mut stream, &wf.encode_wire().unwrap())
                .await
                .unwrap();

            loop {
                let raw = read_packet(&mut stream, 5 * 1024 * 1024).await.unwrap();
                let resp_wf = WireFrame::decode_wire(&raw).unwrap();
                let pt = cipher.open_frame(&resp_wf).unwrap();
                if resp_wf.header.stream_kind == StreamKind::Pty {
                    received_pty_frames += 1;
                    continue;
                }
                if resp_wf.header.stream_kind == StreamKind::Event {
                    continue;
                }
                assert_eq!(resp_wf.header.stream_kind, StreamKind::Rpc);
                let reply: TransportRpcReply =
                    FrameCodec::decode_named(&pt, resp_wf.header.is_compressed()).unwrap();
                assert!(matches!(reply, TransportRpcReply::Ack(_)));
                latencies_us.push(t0.elapsed().as_micros() as u64);
                break;
            }
        }

        flood_stop.store(true, std::sync::atomic::Ordering::Relaxed);
        latencies_us.sort_unstable();
        let p99_idx = ((latencies_us.len() as f64) * 0.99).ceil() as usize - 1;
        let p99_us = latencies_us[p99_idx.min(latencies_us.len() - 1)];

        assert!(
            received_pty_frames > 0,
            "expected concurrent StreamKind::Pty flood frames during RPC measurement"
        );
        assert!(
            p99_us < 5_000,
            "StreamKind::Rpc P99 latency during PTY flood was {p99_us} us (>= 5000 us)"
        );

        // Verify PTY bytes NEVER polluted HostEndpointState.events (`S-15` §五 zero DB/event writes).
        let recorded_events = state.events.lock().await;
        assert_eq!(
            recorded_events.len(),
            25,
            "only the 25 ApprovalResolved events should be recorded; 0 PTY frames allowed"
        );

        drop(stream);
        server.shutdown().await;
    }
}

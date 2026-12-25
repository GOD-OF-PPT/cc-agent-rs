import type { RtcSignalFrame } from './generated';

/** Ordered binary WebRTC DataChannel label shared with native `str0m 0.26.0` (`S-32` §一). */
export const WEBRTC_LAN_CHANNEL_LABEL = 'cc-e2ee-v2';

/** Hard upper bound for background Make-Before-Break LAN direct probe (`S-32` §三). */
export const WEBRTC_LAN_PROBE_BUDGET_MS = 1_500;

/** Active DataChannel keepalive timeout before silent Tier-3 WSS fallback (`interval + timeout = 1,700 ms < 2 s` SLA, `S-32` §4.2). */
export const WEBRTC_LAN_KEEPALIVE_TIMEOUT_MS = 1_200;

/** Periodic interval between AEAD LanPing keepalives once LAN direct is active (`500 + 1,200 = 1,700 ms < 2 s`). */
export const WEBRTC_LAN_KEEPALIVE_INTERVAL_MS = 500;

export interface BrowserWebRtcLanSession {
  readonly channelLabel: string;
  readonly rttUs: number;
  isOpen(): boolean;
  sendWireFrame(bytes: Uint8Array): boolean;
  close(): void;
}

export interface BrowserWebRtcAeadKeepalive {
  /** Builds a freshly sealed L0 AEAD `WireFrame` (`StreamKind::Rtc`, `RtcSignalFrame::LanPing`). */
  buildPingFrame: () => Uint8Array;
  /**
   * Single-pass incoming DataChannel binary frame classifier (guarantees every `WireFrame` is
   * decrypted at most once — never double-opened against a stateful anti-replay window!):
   * - `'pong'`: authenticates as L0 AEAD `LanPong` (completing initial probe or active keepalive).
   * - `'consumed'`: already decrypted & handled (or rejected as tampered); do NOT forward to `onWireFrame`.
   * - `'forward'`: not handled by keepalive; pass through to `onWireFrame`.
   */
  classifyFrame: (bytes: Uint8Array) => 'pong' | 'consumed' | 'forward';
  /** Optional override for periodic keepalive cadence (defaults to `WEBRTC_LAN_KEEPALIVE_INTERVAL_MS`). */
  intervalMs?: number;
  /** Optional override for per-ping timeout (clamped to `<= WEBRTC_LAN_KEEPALIVE_TIMEOUT_MS`). */
  timeoutMs?: number;
}

export interface ProbeBrowserWebRtcLanOptions {
  /** Exchanges E2EE-authenticated `RtcSignalFrame::WebRtcLanOffer` -> `WebRtcLanAnswer` over active WSS. */
  exchangeSignal: (offer: RtcSignalFrame) => Promise<RtcSignalFrame>;
  /** Invoked for every non-pong binary L0 AEAD `WireFrame` received on `cc-e2ee-v2`. */
  onWireFrame?: (bytes: Uint8Array) => void;
  /** Invoked at most once when the LAN DataChannel, ICE transport, or AEAD keepalive drops (`< 2 s` WSS fallback). */
  onDisconnected?: () => void;
  /**
   * First-frame L0 AEAD `LanPing`/`LanPong` verifier AND post-promotion periodic keepalive loop.
   * When provided, promotion NEVER succeeds without an authenticated `LanPong` inside `probeBudgetMs`,
   * and any subsequent silent UDP blackout triggers `onDisconnected()` within `WEBRTC_LAN_KEEPALIVE_TIMEOUT_MS`.
   */
  verifyAndKeepalive?: BrowserWebRtcAeadKeepalive;
  /** Maximum end-to-end probe duration in milliseconds (clamped to `<= 1,500 ms`). */
  probeBudgetMs?: number;
}

function generateNonceHex(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.getRandomValues === 'function') {
    const buf = new Uint8Array(8);
    crypto.getRandomValues(buf);
    return Array.from(buf, (b) => b.toString(16).padStart(2, '0')).join('');
  }
  return Math.floor(Date.now()).toString(16).padStart(16, '0');
}

function nowMs(): number {
  return typeof performance !== 'undefined' && typeof performance.now === 'function'
    ? performance.now()
    : Date.now();
}

function remainingMs(deadlineMs: number): number {
  return Math.max(0, Math.floor(deadlineMs - nowMs()));
}

function raceWithBudget<T>(promise: Promise<T>, budgetMs: number): Promise<T> {
  if (budgetMs <= 0) {
    void promise.catch(() => {});
    return Promise.reject(new Error('LAN probe budget exhausted'));
  }
  return new Promise<T>((resolve, reject) => {
    const timer = globalThis.setTimeout(() => {
      reject(new Error('LAN probe budget exhausted'));
    }, budgetMs);
    promise.then(
      (val) => {
        globalThis.clearTimeout(timer);
        resolve(val);
      },
      (err) => {
        globalThis.clearTimeout(timer);
        reject(err);
      },
    );
  });
}

async function waitForIceGatheringOrCap(pc: RTCPeerConnection, capMs: number): Promise<void> {
  if (pc.iceGatheringState === 'complete' || capMs <= 0) return;
  await new Promise<void>((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      globalThis.clearTimeout(timer);
      pc.removeEventListener?.('icegatheringstatechange', onState);
      resolve();
    };
    const onState = () => {
      if (pc.iceGatheringState === 'complete') finish();
    };
    const timer = globalThis.setTimeout(finish, capMs);
    pc.addEventListener?.('icegatheringstatechange', onState);
  });
}

async function rawMessageToUint8Array(data: unknown): Promise<Uint8Array | null> {
  if (data instanceof Uint8Array) return data;
  if (data instanceof ArrayBuffer) return new Uint8Array(data);
  if (ArrayBuffer.isView(data)) {
    return new Uint8Array(data.buffer, data.byteOffset, data.byteLength);
  }
  if (typeof Blob !== 'undefined' && data instanceof Blob) {
    return new Uint8Array(await data.arrayBuffer());
  }
  return null;
}

function toExactArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

/**
 * Browser-side Make-Before-Break `str0m` WebRTC DataChannel LAN upgrader (`S-32` §一 & §三).
 *
 * Strictly LAN-only (`iceServers: []`, zero external STUN/TURN traffic), strictly bounded by a
 * single end-to-end `WEBRTC_LAN_PROBE_BUDGET_MS` (`1,500 ms`) deadline, verifies first-frame L0
 * AEAD `LanPing`/`LanPong` before promotion, and runs a `<= 1,500 ms` active keepalive loop for
 * deterministic `< 2 s` silent WSS fallback on Wi-Fi -> 5G UDP drop.
 */
export async function probeBrowserWebRtcLanDirect(
  options: ProbeBrowserWebRtcLanOptions,
): Promise<BrowserWebRtcLanSession | null> {
  if (typeof RTCPeerConnection === 'undefined') {
    return null;
  }

  const budgetMs = Math.min(
    WEBRTC_LAN_PROBE_BUDGET_MS,
    Math.max(100, options.probeBudgetMs ?? WEBRTC_LAN_PROBE_BUDGET_MS),
  );
  const startMs = nowMs();
  const deadlineMs = startMs + budgetMs;

  let pc: RTCPeerConnection | null = null;
  let dc: RTCDataChannel | null = null;
  let closed = false;
  let disconnectNotified = false;
  let pendingPongWaiter: {
    resolve: () => void;
    reject: (err: Error) => void;
  } | null = null;
  let keepaliveIntervalTimer: ReturnType<typeof globalThis.setInterval> | null = null;
  let keepaliveInFlight = false;

  const clearKeepaliveTimers = () => {
    if (keepaliveIntervalTimer !== null) {
      globalThis.clearInterval(keepaliveIntervalTimer);
      keepaliveIntervalTimer = null;
    }
  };

  const teardown = (notifyDisconnect: boolean) => {
    if (closed) return;
    closed = true;
    clearKeepaliveTimers();
    if (pendingPongWaiter) {
      const waiter = pendingPongWaiter;
      pendingPongWaiter = null;
      waiter.reject(new Error('LAN DataChannel closed'));
    }
    try {
      if (dc) {
        dc.onopen = null;
        dc.onmessage = null;
        dc.onclose = null;
        dc.onerror = null;
        if (dc.readyState === 'open' || dc.readyState === 'connecting') {
          dc.close();
        }
      }
    } catch {
      // Ignore teardown errors
    }
    try {
      if (pc) {
        pc.oniceconnectionstatechange = null;
        pc.close();
      }
    } catch {
      // Ignore teardown errors
    }
    if (notifyDisconnect && !disconnectNotified) {
      disconnectNotified = true;
      options.onDisconnected?.();
    }
  };

  const sendPingAndAwaitPong = (
    keepalive: BrowserWebRtcAeadKeepalive,
    timeoutBudgetMs: number,
  ): Promise<number> => {
    if (timeoutBudgetMs <= 0) {
      return Promise.reject(new Error('LAN ping budget exhausted'));
    }
    const pingStart = nowMs();
    const waitPong = new Promise<number>((resolve, reject) => {
      if (closed || !dc || dc.readyState !== 'open') {
        reject(new Error('datachannel not open for AEAD ping'));
        return;
      }
      pendingPongWaiter = {
        resolve: () => resolve(Math.max(100, Math.round((nowMs() - pingStart) * 1000))),
        reject,
      };
      try {
        const frame = keepalive.buildPingFrame();
        dc.send(toExactArrayBuffer(frame));
      } catch (err) {
        pendingPongWaiter = null;
        reject(err instanceof Error ? err : new Error('datachannel ping send failed'));
      }
    });
    return raceWithBudget(waitPong, timeoutBudgetMs).catch((err) => {
      pendingPongWaiter = null;
      throw err;
    });
  };

  try {
    pc = new RTCPeerConnection({ iceServers: [] });
    dc = pc.createDataChannel(WEBRTC_LAN_CHANNEL_LABEL, { ordered: true });
    dc.binaryType = 'arraybuffer';

    const channelOpenPromise = new Promise<void>((resolve, reject) => {
      if (!dc) {
        reject(new Error('missing data channel'));
        return;
      }
      if (dc.readyState === 'open') {
        resolve();
        return;
      }
      dc.onopen = () => resolve();
      dc.onerror = () => reject(new Error('datachannel error during open'));
      dc.onclose = () => reject(new Error('datachannel closed before open'));
    });
    void channelOpenPromise.catch(() => {});

    const offerDesc = await raceWithBudget(pc.createOffer(), remainingMs(deadlineMs));
    await raceWithBudget(pc.setLocalDescription(offerDesc), remainingMs(deadlineMs));
    await waitForIceGatheringOrCap(pc, Math.min(350, remainingMs(deadlineMs)));

    const localSdp = pc.localDescription?.sdp ?? offerDesc.sdp ?? '';
    if (!localSdp.trim()) {
      teardown(false);
      return null;
    }

    const answerFrame = await raceWithBudget(
      options.exchangeSignal({
        kind: 'web_rtc_lan_offer',
        sdp: localSdp,
        nonce_hex: generateNonceHex(),
      }),
      remainingMs(deadlineMs),
    );

    if (
      answerFrame.kind !== 'web_rtc_lan_answer' ||
      !answerFrame.accepted ||
      !answerFrame.sdp.trim()
    ) {
      teardown(false);
      return null;
    }

    await raceWithBudget(
      pc.setRemoteDescription({ type: 'answer', sdp: answerFrame.sdp }),
      remainingMs(deadlineMs),
    );

    await raceWithBudget(channelOpenPromise, remainingMs(deadlineMs));

    const keepalive = options.verifyAndKeepalive;
    dc.onmessage = (evt) => {
      void rawMessageToUint8Array(evt.data)
        .then((bytes) => {
          if (!bytes || closed) return;
          if (keepalive) {
            const outcome = keepalive.classifyFrame(bytes);
            if (outcome === 'pong') {
              if (pendingPongWaiter) {
                const waiter = pendingPongWaiter;
                pendingPongWaiter = null;
                waiter.resolve();
              }
              return;
            }
            if (outcome === 'consumed') {
              return;
            }
          }
          options.onWireFrame?.(bytes);
        })
        .catch(() => {});
    };

    let measuredRttUs = Math.max(100, Math.round((nowMs() - startMs) * 1000));
    if (keepalive) {
      // Strictly bounded inside remaining probe budget (zero overshoot beyond 1,500 ms)
      measuredRttUs = await sendPingAndAwaitPong(keepalive, remainingMs(deadlineMs));
    }

    dc.onclose = () => teardown(true);
    dc.onerror = () => teardown(true);
    pc.oniceconnectionstatechange = () => {
      const state = pc?.iceConnectionState;
      if (state === 'disconnected' || state === 'failed' || state === 'closed') {
        teardown(true);
      }
    };

    // Active AEAD keepalive guaranteeing < 2 s silent WSS fallback on Wi-Fi -> 5G UDP blackout
    if (keepalive) {
      const intervalMs = Math.max(100, keepalive.intervalMs ?? WEBRTC_LAN_KEEPALIVE_INTERVAL_MS);
      const pingTimeoutMs = Math.min(
        WEBRTC_LAN_KEEPALIVE_TIMEOUT_MS,
        Math.max(100, keepalive.timeoutMs ?? WEBRTC_LAN_KEEPALIVE_TIMEOUT_MS),
      );
      keepaliveIntervalTimer = globalThis.setInterval(() => {
        if (closed || keepaliveInFlight) return;
        keepaliveInFlight = true;
        void sendPingAndAwaitPong(keepalive, pingTimeoutMs)
          .catch(() => {
            teardown(true);
          })
          .finally(() => {
            keepaliveInFlight = false;
          });
      }, intervalMs);
    }

    return {
      channelLabel: WEBRTC_LAN_CHANNEL_LABEL,
      rttUs: measuredRttUs,
      isOpen: () => !closed && dc?.readyState === 'open',
      sendWireFrame: (bytes: Uint8Array) => {
        if (closed || !dc || dc.readyState !== 'open') return false;
        try {
          dc.send(toExactArrayBuffer(bytes));
          return true;
        } catch {
          teardown(true);
          return false;
        }
      },
      close: () => teardown(false),
    };
  } catch {
    teardown(false);
    return null;
  }
}

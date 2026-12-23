/**
 * Localhost & Private LAN Dev-Server URL Matcher (`S-15` §15, §三 row 4 & `B-06`).
 *
 * Recognizes `http(s)://(localhost|127.0.0.1|[::1]|0.0.0.0|192.168.x.x|10.x.x.x|172.16-31.x.x):PORT`
 * links printed by workspace dev servers so Desktop hands them off directly to the OS native
 * browser (strictly zero embedded iframes) and iOS PWA offers one-tap copy / LAN open.
 */

export interface DetectedTerminalUrl {
  /** Exact matched URL string (trailing punctuation stripped). */
  url: string;
  /** Whether the host is loopback (`localhost` / `127.0.0.1` / `0.0.0.0` / `[::1]`) or private LAN IPv4. */
  scope: 'localhost' | 'lan';
  /** Start character index in the scanned line. */
  startIndex: number;
  /** End character index (exclusive) in the scanned line. */
  endIndex: number;
}

const ANSI_CSI_OSC_RE =
  // eslint-disable-next-line no-control-regex
  /\x1b(?:\][^\x07\x1b]*(?:\x07|\x1b\\)|\[[0-?]*[ -/]*[@-~])/g;

const CANDIDATE_URL_RE =
  /\bhttps?:\/\/(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\]|\d{1,3}(?:\.\d{1,3}){3}):(\d{1,5})(?:\/[^\s"'<>)\]]*)?/gi;

const TRAILING_PUNCT_RE = /[.,;:!?)]+$/;

/** Strips ANSI CSI/OSC escape sequences so URLs wrapped in terminal color codes match cleanly. */
export function stripAnsiSequences(input: string): string {
  return input.replace(ANSI_CSI_OSC_RE, '');
}

function isValidOctet(raw: string): boolean {
  if (!/^\d{1,3}$/.test(raw)) return false;
  const n = Number(raw);
  return Number.isInteger(n) && n >= 0 && n <= 255;
}

function classifyHost(host: string): 'localhost' | 'lan' | null {
  const lower = host.toLowerCase();
  if (
    lower === 'localhost' ||
    lower === '127.0.0.1' ||
    lower === '0.0.0.0' ||
    lower === '[::1]'
  ) {
    return 'localhost';
  }
  const parts = lower.split('.');
  if (parts.length !== 4 || !parts.every(isValidOctet)) {
    return null;
  }
  const a = Number(parts[0]);
  const b = Number(parts[1]);
  if (a === 10) return 'lan';
  if (a === 192 && b === 168) return 'lan';
  if (a === 172 && b >= 16 && b <= 31) return 'lan';
  return null;
}

/**
 * Validates whether a single URL string is an allowed local/LAN dev-server HTTP(S) endpoint.
 */
export function classifyAllowedDevServerUrl(rawUrl: string): 'localhost' | 'lan' | null {
  const trimmed = rawUrl.trim();
  const match =
    /^https?:\/\/(localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\]|\d{1,3}(?:\.\d{1,3}){3}):(\d{1,5})(?:\/[^\s"'<>)\]]*)?$/i.exec(
      trimmed,
    );
  if (!match) return null;
  const host = match[1];
  const port = Number(match[2]);
  if (!host || !Number.isInteger(port) || port < 1 || port > 65535) {
    return null;
  }
  return classifyHost(host);
}

/**
 * Extracts all valid `localhost` and private LAN `http(s)://...:PORT` URLs from terminal text.
 */
export function findDevServerUrlsInText(rawLine: string): DetectedTerminalUrl[] {
  const clean = stripAnsiSequences(rawLine);
  const results: DetectedTerminalUrl[] = [];
  CANDIDATE_URL_RE.lastIndex = 0;

  let match: RegExpExecArray | null;
  while ((match = CANDIDATE_URL_RE.exec(clean)) !== null) {
    const rawMatched = match[0];
    const url = rawMatched.replace(TRAILING_PUNCT_RE, '');
    const scope = classifyAllowedDevServerUrl(url);
    if (!scope) continue;
    results.push({
      url,
      scope,
      startIndex: match.index,
      endIndex: match.index + url.length,
    });
  }
  return results;
}

/**
 * Regex suitable for `@xterm/addon-web-links` restricted to localhost & RFC1918 LAN URLs with port.
 */
export const XTERM_LOCAL_LAN_URL_REGEX =
  /\bhttps?:\/\/(?:localhost|127\.0\.0\.1|0\.0\.0\.0|\[::1\]|10\.\d{1,3}\.\d{1,3}\.\d{1,3}|192\.168\.\d{1,3}\.\d{1,3}|172\.(?:1[6-9]|2\d|3[0-1])\.\d{1,3}\.\d{1,3}):\d{1,5}(?:\/[^\s"'<>)\]]*)?/i;

/**
 * Normalizes `0.0.0.0` bind addresses to `localhost` when opening on the user's native OS browser.
 */
export function normalizeUrlForNativeBrowser(url: string): string {
  return url.replace(/^(https?:\/\/)0\.0\.0\.0(?=:\d)/i, '$1localhost');
}

import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { expect, test, type Page } from '@playwright/test';

const CURRENT_DIR = path.dirname(fileURLToPath(import.meta.url));
const CLIENT_DIR = path.resolve(CURRENT_DIR, '..');
const REPO_ROOT = path.resolve(CLIENT_DIR, '../..');
const DIST_DIR = path.join(CLIENT_DIR, 'dist');

function resolveBinary(name: string): string {
  const debugBin = path.join(REPO_ROOT, 'target', 'debug', name);
  if (fs.existsSync(debugBin)) return debugBin;
  const releaseBin = path.join(REPO_ROOT, 'target', 'release', name);
  if (fs.existsSync(releaseBin)) return releaseBin;
  throw new Error(
    `Missing compiled binary '${name}'. Run 'cargo build -p ${name}' before running s36-pwa-live-wasm.spec.ts`,
  );
}

async function allocateFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const addr = server.address();
      if (!addr || typeof addr === 'string') {
        server.close();
        reject(new Error('Failed to allocate ephemeral TCP port'));
        return;
      }
      const { port } = addr;
      server.close((err) => {
        if (err) reject(err);
        else resolve(port);
      });
    });
  });
}

async function waitForHttpOk(url: string, timeoutMs = 10_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      const resp = await fetch(url);
      if (resp.ok) return;
    } catch {
      // Server still booting
    }
    await new Promise((r) => setTimeout(r, 100));
  }
  throw new Error(`Timed out waiting for HTTP 200 at ${url}`);
}

async function waitForDaemonReadyLine(child: ChildProcess, timeoutMs = 15_000): Promise<void> {
  return new Promise((resolve, reject) => {
    let stdoutBuf = '';
    let stderrBuf = '';
    let settled = false;

    const detach = () => {
      child.stdout?.off('data', onStdout);
      child.stderr?.off('data', onStderr);
      child.off('exit', onExit);
    };

    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      detach();
      reject(
        new Error(
          `cc-daemon run did not emit ready JSON within ${timeoutMs}ms\nstdout=${stdoutBuf}\nstderr=${stderrBuf}`,
        ),
      );
    }, timeoutMs);

    const onStdout = (chunk: Buffer) => {
      stdoutBuf += chunk.toString('utf8');
      for (const line of stdoutBuf.split('\n')) {
        const trimmed = line.trim();
        if (!trimmed.startsWith('{')) continue;
        try {
          const parsed = JSON.parse(trimmed) as { hostId?: string; ipcSocket?: string };
          if (typeof parsed.hostId === 'string' && typeof parsed.ipcSocket === 'string' && !settled) {
            settled = true;
            clearTimeout(timer);
            detach();
            // Keep draining pipes cleanly after readiness so child cannot block on full pipe buffers
            child.stdout?.resume();
            child.stderr?.resume();
            resolve();
            return;
          }
        } catch {
          // Incomplete JSON line
        }
      }
    };

    const onStderr = (chunk: Buffer) => {
      stderrBuf += chunk.toString('utf8');
    };

    const onExit = (code: number | null, signal: NodeJS.Signals | null) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      detach();
      reject(
        new Error(
          `cc-daemon exited before ready (code=${code}, signal=${signal})\nstdout=${stdoutBuf}\nstderr=${stderrBuf}`,
        ),
      );
    };

    child.stdout?.on('data', onStdout);
    child.stderr?.on('data', onStderr);
    child.once('exit', onExit);
  });
}

async function terminateProcess(child: ChildProcess | null): Promise<void> {
  if (!child || child.exitCode !== null || child.signalCode !== null || child.killed) return;
  await new Promise<void>((resolve) => {
    let done = false;
    const finish = () => {
      if (done) return;
      done = true;
      resolve();
    };
    const killTimer = setTimeout(() => {
      try {
        child.kill('SIGKILL');
      } catch {
        // Already exited
      }
      finish();
    }, 3_000);
    child.once('exit', () => {
      clearTimeout(killTimer);
      finish();
    });
    try {
      child.kill('SIGTERM');
    } catch {
      clearTimeout(killTimer);
      finish();
    }
  });
}

function attachErrorListeners(page: Page): string[] {
  const errors: string[] = [];
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(`console.error: ${msg.text()}`);
    }
  });
  page.on('pageerror', (err) => {
    errors.push(`pageerror: ${err.message}`);
  });
  return errors;
}

test.describe('S-36 Tier-2 Live Chromium WASM + cc-relay --pwa-dir + cc-daemon Pairing Smoke', () => {
  let tmpDir = '';
  let relayProc: ChildProcess | null = null;
  let daemonProc: ChildProcess | null = null;
  let relayPort = 0;
  let pairingUri = '';

  test.beforeAll(async () => {
    const relayBin = resolveBinary('cc-relay');
    const daemonBin = resolveBinary('cc-daemon');
    if (!fs.existsSync(path.join(DIST_DIR, 'wasm', 'cc_client_wasm_bg.wasm'))) {
      throw new Error(
        `Missing built PWA WASM bundle in ${DIST_DIR}/wasm/. Run 'npm --prefix apps/client run build' first.`,
      );
    }

    // Keep tmp path short so Unix domain socket stays well under macOS 104-byte SUN_LEN and passes D2-01.
    tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'cc-s36-'));
    const hostDataDir = path.join(tmpDir, 'host');
    fs.mkdirSync(hostDataDir, { recursive: true });
    const relayDbPath = path.join(tmpDir, 'relay.redb');
    const ipcSockPath = path.join(tmpDir, 'cc-agent-rs.sock');

    relayPort = await allocateFreePort();
    const relayWsUrl = `ws://127.0.0.1:${relayPort}/ws/e2ee`;

    relayProc = spawn(
      relayBin,
      [
        '--bind',
        `127.0.0.1:${relayPort}`,
        '--db',
        relayDbPath,
        '--pwa-dir',
        DIST_DIR,
      ],
      { stdio: 'ignore' },
    );
    await waitForHttpOk(`http://127.0.0.1:${relayPort}/healthz`);

    daemonProc = spawn(
      daemonBin,
      [
        'run',
        '--data-dir',
        hostDataDir,
        '--ipc-socket',
        ipcSockPath,
        '--host-id',
        'host-s36-live',
        '--alias',
        'Mac-S36-Live',
        '--relay',
        relayWsUrl,
        '--print-ready-json',
      ],
      { stdio: ['ignore', 'pipe', 'pipe'] },
    );
    await waitForDaemonReadyLine(daemonProc);

    // Wait briefly for daemon's Relay RegisterHost handshake to settle on localhost
    await new Promise((r) => setTimeout(r, 300));

    // Mint a real cross-process pairing slot using `cc-daemon pair`
    const pairStdout = execFileSync(
      daemonBin,
      [
        'pair',
        '--data-dir',
        hostDataDir,
        '--host-id',
        'host-s36-live',
        '--alias',
        'Mac-S36-Live',
        '--relay',
        relayWsUrl,
      ],
      { encoding: 'utf8' },
    );
    const uriMatch = pairStdout.match(/cc-agent:\/\/pair\?v=2[^\s]+/);
    if (!uriMatch) {
      throw new Error(`Failed to extract cc-agent://pair?v=2 URI from cc-daemon pair:\n${pairStdout}`);
    }
    pairingUri = uriMatch[0];
  });

  test.afterAll(async () => {
    await terminateProcess(daemonProc);
    await terminateProcess(relayProc);
    if (tmpDir && fs.existsSync(tmpDir)) {
      fs.rmSync(tmpDir, { recursive: true, force: true });
    }
  });

  test('loads real compiled cc-client-wasm, serves PWA shell/manifest/SW, pairs live cc-daemon via /ws/e2ee, and reconnects after reload', async ({
    browser,
  }) => {
    const baseUrl = `http://127.0.0.1:${relayPort}`;

    // 1. Verify PWA manifest & service worker served cleanly by cc-relay --pwa-dir
    const manifestResp = await fetch(`${baseUrl}/manifest.webmanifest`);
    expect(manifestResp.status).toBe(200);
    const manifest = (await manifestResp.json()) as { display?: string; name?: string };
    expect(manifest.display).toBe('standalone');
    expect(manifest.name).toContain('CC-AGENT-RS');

    const swResp = await fetch(`${baseUrl}/sw.js`);
    expect(swResp.status).toBe(200);
    const swText = await swResp.text();
    expect(swText).toContain('/ws/');

    const context = await browser.newContext({ viewport: { width: 1440, height: 900 } });
    try {
      const page = await context.newPage();
      const errors = attachErrorListeners(page);

      // 2. Open production bundle served by cc-relay and verify real Rust WASM auto-bootstrap
      await page.goto(`${baseUrl}/`, { waitUntil: 'networkidle' });
      const hasFixture = await page.evaluate(() => '__CC_PAIRING_FIXTURE__' in window);
      expect(hasFixture).toBe(false);

      await page.waitForFunction(
        () =>
          (
            window as unknown as {
              __CC_WASM_RUNTIME__?: { protocol_major?: () => number };
            }
          ).__CC_WASM_RUNTIME__?.protocol_major?.() === 2,
        { timeout: 10_000 },
      );

      // 3. Pair live cc-daemon using real cc-agent://pair?v=2 URI through the UI wizard
      await expect(page.getByTestId('home-empty-state')).toBeVisible();
      await page.getByTestId('empty-state-cta').click();
      await expect(page.getByTestId('pairing-wizard-overlay')).toBeVisible();
      await page.getByTestId('pairing-code-input').fill(pairingUri);
      await page.getByTestId('pairing-submit-btn').click();

      // Wait for SAS confirmation auto-close & live online connection over /ws/e2ee
      await expect(page.getByTestId('pairing-wizard-overlay')).toBeHidden({ timeout: 12_000 });
      const connPill = page.getByTestId('host-connection-pill');
      await expect(connPill).toBeVisible({ timeout: 10_000 });
      await expect(connPill).toContainText('Mac-S36-Live');
      await expect(connPill).toContainText('中继加密');

      // 4. Reload browser page and verify persisted device identity + host record reconnect cleanly
      await page.reload({ waitUntil: 'networkidle' });
      await page.waitForFunction(
        () =>
          (
            window as unknown as {
              __CC_WASM_RUNTIME__?: { protocol_major?: () => number };
            }
          ).__CC_WASM_RUNTIME__?.protocol_major?.() === 2,
        { timeout: 10_000 },
      );
      await expect(page.getByTestId('host-connection-pill')).toContainText('Mac-S36-Live', {
        timeout: 10_000,
      });
      await expect(page.getByTestId('host-connection-pill')).toContainText('中继加密', {
        timeout: 10_000,
      });

      expect(errors).toEqual([]);
    } finally {
      await context.close();
    }
  });
});

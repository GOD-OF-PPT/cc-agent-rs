#!/usr/bin/env node
/**
 * Reproducible zero-global-install PWA WASM builder (`S-36` / `SR-11`).
 *
 * 1. Compiles `cc-client-wasm` for `wasm32-unknown-unknown` in release mode (`opt-level = "z"`).
 * 2. Runs workspace binary `cc-wasm-gen` (`wasm-bindgen-cli-support = "=0.2.130"`) to emit
 *    `--target web` ES module glue + `.wasm` into `apps/client/public/wasm/`.
 * 3. Enforces hard `SR-11` gzip budget (`< 409,600` bytes).
 */

import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import zlib from 'node:zlib';

const MAX_WASM_GZIP_BYTES = 409_600;
const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(SCRIPT_DIR, '..');
const WASM_ARTIFACT = path.join(
  REPO_ROOT,
  'target',
  'wasm32-unknown-unknown',
  'wasm-release',
  'cc_client_wasm.wasm',
);
const OUT_DIR = path.join(REPO_ROOT, 'apps', 'client', 'public', 'wasm');
const OUT_NAME = 'cc_client_wasm';

function buildCargoEnv() {
  const env = { ...process.env };
  const rustupCargoBin = path.join(os.homedir(), '.cargo', 'bin');
  const cargoExe = process.platform === 'win32' ? 'cargo.exe' : 'cargo';
  const rustupExe = process.platform === 'win32' ? 'rustup.exe' : 'rustup';
  if (
    fs.existsSync(path.join(rustupCargoBin, cargoExe)) &&
    fs.existsSync(path.join(rustupCargoBin, rustupExe))
  ) {
    env.PATH = env.PATH
      ? `${rustupCargoBin}${path.delimiter}${env.PATH}`
      : rustupCargoBin;
  }
  return env;
}

const CARGO_ENV = buildCargoEnv();

function runStep(cmd, args) {
  execFileSync(cmd, args, {
    cwd: REPO_ROOT,
    env: CARGO_ENV,
    stdio: 'inherit',
  });
}

runStep('cargo', [
  'build',
  '--target',
  'wasm32-unknown-unknown',
  '--profile',
  'wasm-release',
  '-p',
  'cc-client-wasm',
]);

fs.mkdirSync(OUT_DIR, { recursive: true });

runStep('cargo', [
  'run',
  '--release',
  '-p',
  'cc-wasm-gen',
  '--',
  '--input',
  WASM_ARTIFACT,
  '--out-dir',
  OUT_DIR,
  '--out-name',
  OUT_NAME,
]);

const bgWasmPath = path.join(OUT_DIR, `${OUT_NAME}_bg.wasm`);
if (!fs.existsSync(bgWasmPath)) {
  console.error(`ERROR: Expected wasm-bindgen output missing at ${bgWasmPath}`);
  process.exit(1);
}

const rawBytes = fs.readFileSync(bgWasmPath);
const gzipBytes = zlib.gzipSync(rawBytes, { level: 9 });
console.log(
  `WASM_RAW_BYTES=${rawBytes.byteLength} WASM_GZIP_BYTES=${gzipBytes.byteLength} BUDGET=${MAX_WASM_GZIP_BYTES}`,
);

if (gzipBytes.byteLength >= MAX_WASM_GZIP_BYTES) {
  console.error(
    `SR-11 BUDGET EXCEEDED: cc_client_wasm_bg.wasm gzip size ${gzipBytes.byteLength} B >= ${MAX_WASM_GZIP_BYTES} B`,
  );
  process.exit(1);
}

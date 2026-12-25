import type { BurnInCutoverReport } from '../../bridge/generated';

export const DEFAULT_V1_MANIFEST_PATH = '~/.cc-agent/projects.json';
export const SUPPORT_CONTACT_EMAIL = 'gordonhu2025@gmail.com';
export const REQUIRED_BURNIN_DAYS = 7;

const BLAKE3_IV = new Uint32Array([
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
  0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
]);

const BLAKE3_MSG_PERMUTATION = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8] as const;
const BLAKE3_BLOCK_LEN = 64;
const BLAKE3_CHUNK_LEN = 1024;
const FLAG_CHUNK_START = 1;
const FLAG_CHUNK_END = 2;
const FLAG_PARENT = 4;
const FLAG_ROOT = 8;

function rotr32(x: number, n: number): number {
  return ((x >>> n) | (x << (32 - n))) >>> 0;
}

function blake3G(
  state: Uint32Array,
  a: number,
  b: number,
  c: number,
  d: number,
  mx: number,
  my: number,
): void {
  state[a] = (state[a]! + state[b]! + mx) >>> 0;
  state[d] = rotr32((state[d]! ^ state[a]!) >>> 0, 16);
  state[c] = (state[c]! + state[d]!) >>> 0;
  state[b] = rotr32((state[b]! ^ state[c]!) >>> 0, 12);
  state[a] = (state[a]! + state[b]! + my) >>> 0;
  state[d] = rotr32((state[d]! ^ state[a]!) >>> 0, 8);
  state[c] = (state[c]! + state[d]!) >>> 0;
  state[b] = rotr32((state[b]! ^ state[c]!) >>> 0, 7);
}

function blake3Round(state: Uint32Array, m: Uint32Array): void {
  blake3G(state, 0, 4, 8, 12, m[0]!, m[1]!);
  blake3G(state, 1, 5, 9, 13, m[2]!, m[3]!);
  blake3G(state, 2, 6, 10, 14, m[4]!, m[5]!);
  blake3G(state, 3, 7, 11, 15, m[6]!, m[7]!);

  blake3G(state, 0, 5, 10, 15, m[8]!, m[9]!);
  blake3G(state, 1, 6, 11, 12, m[10]!, m[11]!);
  blake3G(state, 2, 7, 8, 13, m[12]!, m[13]!);
  blake3G(state, 3, 4, 9, 14, m[14]!, m[15]!);
}

function blake3Compress(
  cv: Uint32Array,
  blockWords: Uint32Array,
  counter: number,
  blockLen: number,
  flags: number,
): Uint32Array {
  const state = new Uint32Array(16);
  state[0] = cv[0]!;
  state[1] = cv[1]!;
  state[2] = cv[2]!;
  state[3] = cv[3]!;
  state[4] = cv[4]!;
  state[5] = cv[5]!;
  state[6] = cv[6]!;
  state[7] = cv[7]!;
  state[8] = BLAKE3_IV[0]!;
  state[9] = BLAKE3_IV[1]!;
  state[10] = BLAKE3_IV[2]!;
  state[11] = BLAKE3_IV[3]!;
  state[12] = counter >>> 0;
  state[13] = Math.floor(counter / 0x100000000) >>> 0;
  state[14] = blockLen >>> 0;
  state[15] = flags >>> 0;

  let m = new Uint32Array(blockWords);
  const nextM = new Uint32Array(16);
  for (let round = 0; round < 7; round += 1) {
    blake3Round(state, m);
    if (round < 6) {
      for (let i = 0; i < 16; i += 1) {
        nextM[i] = m[BLAKE3_MSG_PERMUTATION[i]!]!;
      }
      m.set(nextM);
    }
  }

  for (let i = 0; i < 8; i += 1) {
    state[i] = (state[i]! ^ state[i + 8]!) >>> 0;
    state[i + 8] = (state[i + 8]! ^ cv[i]!) >>> 0;
  }
  return state;
}

function readBlockWordsLE(bytes: Uint8Array, offset: number, len: number): Uint32Array {
  const block = new Uint8Array(BLAKE3_BLOCK_LEN);
  block.set(bytes.subarray(offset, offset + len));
  const words = new Uint32Array(16);
  for (let i = 0; i < 16; i += 1) {
    const o = i * 4;
    words[i] =
      ((block[o]! | (block[o + 1]! << 8) | (block[o + 2]! << 16) | (block[o + 3]! << 24)) >>> 0);
  }
  return words;
}

interface Blake3Output {
  inputCv: Uint32Array;
  blockWords: Uint32Array;
  counter: number;
  blockLen: number;
  flags: number;
}

function outputChainingValue(out: Blake3Output): Uint32Array {
  return blake3Compress(
    out.inputCv,
    out.blockWords,
    out.counter,
    out.blockLen,
    out.flags,
  ).slice(0, 8);
}

function parentOutput(leftCv: Uint32Array, rightCv: Uint32Array): Blake3Output {
  const blockWords = new Uint32Array(16);
  blockWords.set(leftCv, 0);
  blockWords.set(rightCv, 8);
  return {
    inputCv: BLAKE3_IV,
    blockWords,
    counter: 0,
    blockLen: BLAKE3_BLOCK_LEN,
    flags: FLAG_PARENT,
  };
}

function chunkOutput(
  bytes: Uint8Array,
  chunkOffset: number,
  chunkLen: number,
  chunkCounter: number,
): Blake3Output {
  let cv: Uint32Array = new Uint32Array(BLAKE3_IV);
  let pos = 0;
  let blocksCompressed = 0;
  while (chunkLen - pos > BLAKE3_BLOCK_LEN) {
    const words = readBlockWordsLE(bytes, chunkOffset + pos, BLAKE3_BLOCK_LEN);
    const blockFlags = blocksCompressed === 0 ? FLAG_CHUNK_START : 0;
    cv = blake3Compress(cv, words, chunkCounter, BLAKE3_BLOCK_LEN, blockFlags).slice(0, 8);
    pos += BLAKE3_BLOCK_LEN;
    blocksCompressed += 1;
  }
  const remLen = chunkLen - pos;
  const finalWords = readBlockWordsLE(bytes, chunkOffset + pos, remLen);
  const finalFlags = (blocksCompressed === 0 ? FLAG_CHUNK_START : 0) | FLAG_CHUNK_END;
  return {
    inputCv: cv,
    blockWords: finalWords,
    counter: chunkCounter,
    blockLen: remLen,
    flags: finalFlags,
  };
}

/**
 * Pure-TypeScript RFC/official BLAKE3-256 hex digest matching Rust `blake3::hash(bytes).to_hex()`
 * bit-for-bit across empty, single-block, single-chunk, and arbitrary multi-chunk inputs (`S-34` §五).
 */
export function blake3Hex(bytes: Uint8Array): string {
  const cvStack: Uint32Array[] = [];
  let chunkCounter = 0;
  let offset = 0;

  while (bytes.length - offset > BLAKE3_CHUNK_LEN) {
    const out = chunkOutput(bytes, offset, BLAKE3_CHUNK_LEN, chunkCounter);
    let newCv = outputChainingValue(out);
    chunkCounter += 1;
    let totalChunks = chunkCounter;
    while ((totalChunks & 1) === 0) {
      const leftCv = cvStack.pop();
      if (!leftCv) break;
      newCv = outputChainingValue(parentOutput(leftCv, newCv));
      totalChunks = Math.floor(totalChunks / 2);
    }
    cvStack.push(newCv);
    offset += BLAKE3_CHUNK_LEN;
  }

  let rootOut = chunkOutput(bytes, offset, bytes.length - offset, chunkCounter);
  while (cvStack.length > 0) {
    const leftCv = cvStack.pop()!;
    rootOut = parentOutput(leftCv, outputChainingValue(rootOut));
  }

  const rootWords = blake3Compress(
    rootOut.inputCv,
    rootOut.blockWords,
    0,
    rootOut.blockLen,
    rootOut.flags | FLAG_ROOT,
  );
  let hex = '';
  for (let i = 0; i < 8; i += 1) {
    const w = rootWords[i]!;
    hex += (w & 0xff).toString(16).padStart(2, '0');
    hex += ((w >>> 8) & 0xff).toString(16).padStart(2, '0');
    hex += ((w >>> 16) & 0xff).toString(16).padStart(2, '0');
    hex += ((w >>> 24) & 0xff).toString(16).padStart(2, '0');
  }
  return hex;
}

/**
 * Validates a local read-only v1 manifest path (`200 ms` inline preflight).
 * Rejects leading `-`, NUL/control characters, or non-`.json` paths.
 */
export function validateV1ManifestPath(raw: string): string | null {
  const trimmed = raw.trim();
  if (!trimmed) {
    return null;
  }
  if (trimmed.startsWith('-')) {
    return '清单路径不可以 - 开头';
  }
  for (let i = 0; i < trimmed.length; i += 1) {
    const code = trimmed.charCodeAt(i);
    if (code < 0x20 || code === 0x7f) {
      return '清单路径不可包含控制字符';
    }
  }
  if (!trimmed.toLowerCase().endsWith('.json')) {
    return '请输入以 .json 结尾的旧版 v1 项目清单文件路径';
  }
  return null;
}

/**
 * Generates the complete Markdown "v2 Cutover & v1 Zero-Downtime Retirement Checklist"
 * (`S-34` §一 #2 / §三 / §6.1), matching the Rust backend canonical format byte-for-byte.
 */
export function buildCutoverRetirementMarkdown(report: BurnInCutoverReport): string {
  const isoMark = report.isolationVerified ? 'x' : ' ';
  const lines: string[] = [
    '# CC-AGENT v2 正式切流与 v1 零停机退役核对单',
    '',
    `- 宿主机 ID：\`${report.hostId}\``,
    `- 报告生成时间戳（ms）：\`${report.generatedAtMs}\``,
    `- 影子压测累计天数：\`${report.burninDaysElapsed} / ${REQUIRED_BURNIN_DAYS} 天\``,
    `- 双轨物理隔离核验（D2-01）：\`${report.isolationVerified ? 'PASS' : 'BLOCKED'}\``,
    `- 切流终审就绪态：\`${report.readyForCutover ? 'READY FOR CUTOVER' : 'GATES INCOMPLETE'}\``,
  ];
  if (report.signedOffAtMs !== null) {
    lines.push(`- 已签署切流时间戳（ms）：\`${report.signedOffAtMs}\``);
  }
  if (report.signedOffNote && report.signedOffNote.trim().length > 0) {
    lines.push(`- 签署备注：${report.signedOffNote.trim()}`);
  }

  lines.push(
    '',
    '## 一、双轨物理隔离核对（D2-01）',
    '',
    `- [${isoMark}] v2 宿主机独立数据目录：\`~/.cc-agent-rs/\`（与旧版 \`~/.cc-agent/\` 100% 隔离且零写入）`,
    `- [${isoMark}] v2 本地控制面通信：\`~/.cc-agent-rs/daemon.sock\` / \`\\\\.\\pipe\\cc-agent-rs\``,
    `- [${isoMark}] v2 独立后台守护服务：\`com.ccagent.rs.daemon\` / \`CCAgentRsDaemon\``,
    '',
    '## 二、7 天双轨影子压测硬指标（13 项）',
    '',
    '| 指标 | 实测值 | 目标阈值 | 状态 |',
    '|---|---|---|---|',
  );

  for (const row of report.metrics) {
    lines.push(
      `| ${row.label} | \`${row.observedValue}\` | \`${row.targetThreshold}\` | ${row.passed ? 'PASS' : 'FAIL'} |`,
    );
  }

  lines.push('', '## 三、GAS-01 ~ GAS-04 黄金验收场景签署矩阵', '');
  for (const scenario of report.goldenScenarios) {
    lines.push(
      `- [${scenario.passed ? 'x' : ' '}] **${scenario.id}** — ${scenario.title}（证据：${scenario.evidence}）`,
    );
  }

  lines.push(
    '',
    '## 四、v1 零停机停机退役核对步骤',
    '',
    '1. 确认 `~/.cc-agent/` 保持 100% 只读归档且所有活跃 Git 仓库已幂等导入 `~/.cc-agent-rs/host.db`。',
    '2. 确认桌面端（Tauri v2）与 iOS 主屏幕 PWA 已稳定接入 `cc-daemon` + `cc-relay`（直连分流 `>= 85%`）。',
    '3. 按旧版运维流程停止 Node.js 后端服务与 VPS PostgreSQL 实例，仅保留只读备份快照。',
    `4. 如需切流复核或反馈支持，请联系 \`${SUPPORT_CONTACT_EMAIL}\`。`,
    '',
  );

  return lines.join('\n');
}

/**
 * Computes the canonical 64-character lowercase BLAKE3-256 hex digest of a Markdown checklist,
 * matching Rust `compute_cutover_checklist_digest` byte-for-byte.
 */
export async function computeChecklistDigestHex(markdown: string): Promise<string> {
  const bytes = new TextEncoder().encode(markdown);
  return blake3Hex(bytes);
}

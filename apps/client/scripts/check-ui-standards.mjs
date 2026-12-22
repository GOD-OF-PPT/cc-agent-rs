#!/usr/bin/env node
/**
 * CI Static Standards Gate (CODING_STANDARDS.md CS-04 / CS-06 & S-01 §6)
 *
 * Hard-fails with non-zero exit code on any violation:
 * 1. Any file in src/ containing `transition: all` or `transition-all`.
 * 2. Any file in src/ containing `outline: none`/`outline: 0`/`outline-none` without `:focus-visible` + `--ring-focus`.
 * 3. Any file in src/features/ containing raw `<button`, `<input`, `<textarea`, `<div onClick`, or `<span onClick` (handles JSX arrow props containing `>`).
 * 4. Any file in src/features/ OR any `.css` outside `src/design-system/tokens.css` containing hardcoded hex/rgb/rgba colors or raw numeric `z-index`, or Layer-1 `--p-*` primitive tokens inside `src/features/`.
 * 5. Any `.css` referencing `var(--token)` that is not defined in `src/design-system/tokens.css` or locally in the same file.
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const CODE_EXTENSIONS = new Set(['.ts', '.tsx', '.js', '.jsx', '.css']);

function walkFiles(dir, out = []) {
  if (!fs.existsSync(dir)) return out;
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === 'node_modules' || entry.name === 'generated' || entry.name === '__tests__') {
        continue;
      }
      walkFiles(full, out);
    } else if (CODE_EXTENSIONS.has(path.extname(entry.name))) {
      out.push(full);
    }
  }
  return out;
}

function stripCssComments(text) {
  return text.replace(/\/\*[\s\S]*?\*\//g, (match) => match.replace(/[^\n]/g, ' '));
}

function lineNumberAt(text, index) {
  let line = 1;
  for (let i = 0; i < index; i += 1) {
    if (text.charCodeAt(i) === 10) line += 1;
  }
  return line;
}

/**
 * Scan JSX opening tags for `<div ... onClick=` or `<span ... onClick=`,
 * properly balancing `{...}` braces and quoted strings so `() => {}` props cannot bypass the check.
 */
function findClickableDivOrSpan(content) {
  const hits = [];
  const openRe = /<(div|span)(?=[\s/>])/g;
  let match;
  while ((match = openRe.exec(content)) !== null) {
    const start = match.index;
    let i = start + match[0].length;
    let braceDepth = 0;
    let quote = null;

    while (i < content.length) {
      const ch = content[i];
      if (quote) {
        if (ch === '\\') {
          i += 2;
          continue;
        }
        if (ch === quote) quote = null;
      } else if (ch === '"' || ch === "'" || ch === '`') {
        quote = ch;
      } else if (ch === '{') {
        braceDepth += 1;
      } else if (ch === '}') {
        braceDepth = Math.max(0, braceDepth - 1);
      } else if (ch === '>' && braceDepth === 0) {
        const tagSlice = content.slice(start, i + 1);
        if (/\bonClick\s*=/.test(tagSlice)) {
          hits.push({ index: start, snippet: tagSlice.slice(0, 40) });
        }
        break;
      }
      i += 1;
    }
  }
  return hits;
}

/**
 * Scan a client source tree (`apps/client/src`) and return violations.
 * @param {string} srcDir Absolute path to `apps/client/src`
 * @returns {Array<{ file: string; line: number; rule: string; message: string }>}
 */
export function scanUiStandards(srcDir) {
  const violations = [];
  const files = walkFiles(srcDir);

  const tokensPath = path.join(srcDir, 'design-system', 'tokens.css');
  const definedGlobalTokens = new Set();
  if (fs.existsSync(tokensPath)) {
    const tokensText = stripCssComments(fs.readFileSync(tokensPath, 'utf8'));
    for (const m of tokensText.matchAll(/(--[a-zA-Z0-9-]+)\s*:/g)) {
      definedGlobalTokens.add(m[1]);
    }
  }

  for (const absFile of files) {
    const rel = path.relative(srcDir, absFile).split(path.sep).join('/');
    const ext = path.extname(absFile);
    const raw = fs.readFileSync(absFile, 'utf8');
    const content = ext === '.css' ? stripCssComments(raw) : raw;
    const isTokensCss = rel === 'design-system/tokens.css';
    const isFeatures = rel.startsWith('features/');

    // Rule 1: Ban `transition: all` or `transition-all` anywhere in src/
    const transitionAllRe = /\btransition\s*:\s*all\b|\btransition-all\b/gi;
    for (const m of content.matchAll(transitionAllRe)) {
      violations.push({
        file: rel,
        line: lineNumberAt(content, m.index ?? 0),
        rule: 'CS-04/no-transition-all',
        message: `Forbidden "${m[0]}"; animate only transform, opacity, color, background-color, or border-color.`,
      });
    }

    // Rule 2: Ban naked `outline: none` / `outline: 0` / `outline-none` without :focus-visible + --ring-focus
    if (ext === '.css') {
      const ruleBlockRe = /([^{}]+)\{([^{}]+)\}/g;
      for (const m of content.matchAll(ruleBlockRe)) {
        const selector = m[1] ?? '';
        const body = m[2] ?? '';
        if (/\boutline\s*:\s*(?:none|0)\b/i.test(body)) {
          const hasFocusVisible = /:focus-visible\b/.test(selector);
          const hasRingFocus = /--ring-focus\b/.test(body);
          if (!hasFocusVisible || !hasRingFocus) {
            violations.push({
              file: rel,
              line: lineNumberAt(content, m.index ?? 0),
              rule: 'CS-06/no-naked-outline-none',
              message: `Forbidden outline: none/0 without :focus-visible paired with var(--ring-focus).`,
            });
          }
        }
      }
    } else {
      const lines = content.split('\n');
      lines.forEach((line, idx) => {
        if (/\boutline-none\b|\boutline\s*:\s*(?:['"](?:none|0)['"]|0\b)/i.test(line)) {
          if (!/focus-visible/.test(line) || !/--ring-focus|ring-focus/.test(line)) {
            violations.push({
              file: rel,
              line: idx + 1,
              rule: 'CS-06/no-naked-outline-none',
              message: `Forbidden outline-none/outline:none/0 without focus-visible replacement.`,
            });
          }
        }
      });
    }

    // Rule 3: Ban raw interactive HTML elements & clickable div/span in src/features/
    if (isFeatures && ext !== '.css') {
      const rawControlRe = /<(button|input|textarea)(?=[\s/>])/g;
      for (const m of content.matchAll(rawControlRe)) {
        violations.push({
          file: rel,
          line: lineNumberAt(content, m.index ?? 0),
          rule: 'CS-04/primitives-only-in-features',
          message: `Forbidden raw interactive element "${m[0]}"; import controlled primitives from design-system.`,
        });
      }
      for (const hit of findClickableDivOrSpan(content)) {
        violations.push({
          file: rel,
          line: lineNumberAt(content, hit.index),
          rule: 'CS-04/primitives-only-in-features',
          message: `Forbidden clickable div/span "${hit.snippet}"; use controlled Button/IconButton.`,
        });
      }
    }

    // Rule 4: Ban hardcoded colors & raw numeric z-index in src/features/ and non-token CSS
    const enforceTokens = isFeatures || (ext === '.css' && !isTokensCss);
    if (enforceTokens) {
      const hexOrRgbRe = /#[0-9a-fA-F]{3,8}\b|\brgba?\s*\(/g;
      for (const m of content.matchAll(hexOrRgbRe)) {
        violations.push({
          file: rel,
          line: lineNumberAt(content, m.index ?? 0),
          rule: 'CS-04/token-only-colors',
          message: `Hardcoded color "${m[0]}" is forbidden outside design-system/tokens.css.`,
        });
      }

      const rawZIndexRe = /\bz-index\s*:\s*-?\d+\b|\bzIndex\s*:\s*-?\d+\b/g;
      for (const m of content.matchAll(rawZIndexRe)) {
        violations.push({
          file: rel,
          line: lineNumberAt(content, m.index ?? 0),
          rule: 'CS-04/token-only-z-index',
          message: `Raw numeric "${m[0]}" is forbidden; use var(--z-base .. --z-critical).`,
        });
      }
    }

    // Rule 5: Ban Layer-1 Primitive Tokens (--p-*) in src/features/ (ui-design-spec.md §2)
    if (isFeatures) {
      const primTokenRe = /--p-[a-z0-9-]+\b/g;
      for (const m of content.matchAll(primTokenRe)) {
        violations.push({
          file: rel,
          line: lineNumberAt(content, m.index ?? 0),
          rule: 'CS-04/no-primitive-tokens-in-features',
          message: `Layer-1 primitive token "${m[0]}" is forbidden in features/; use Layer-2/3 semantic tokens.`,
        });
      }
    }

    // Rule 6: Ban undefined CSS custom property references (`var(--unknown)`) when tokens.css exists
    if (ext === '.css' && !isTokensCss && definedGlobalTokens.size > 0) {
      const localDefs = new Set();
      for (const def of content.matchAll(/(--[a-zA-Z0-9-]+)\s*:/g)) {
        localDefs.add(def[1]);
      }
      for (const m of content.matchAll(/var\(\s*(--[a-zA-Z0-9-]+)/g)) {
        const tokenName = m[1];
        if (!definedGlobalTokens.has(tokenName) && !localDefs.has(tokenName)) {
          violations.push({
            file: rel,
            line: lineNumberAt(content, m.index ?? 0),
            rule: 'CS-04/no-undefined-css-token',
            message: `Undefined CSS token "${tokenName}" is not declared in design-system/tokens.css.`,
          });
        }
      }
    }
  }

  return violations;
}

const isMain = process.argv[1] && path.resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (isMain) {
  const scriptDir = path.dirname(fileURLToPath(import.meta.url));
  const srcDir = path.resolve(scriptDir, '../src');
  const violations = scanUiStandards(srcDir);
  if (violations.length > 0) {
    console.error(`[check-ui-standards] FAILED with ${violations.length} violation(s):`);
    for (const v of violations) {
      console.error(`  - ${v.file}:${v.line} [${v.rule}] ${v.message}`);
    }
    process.exit(1);
  }
  console.log(`[check-ui-standards] PASS (0 violations in ${srcDir})`);
}

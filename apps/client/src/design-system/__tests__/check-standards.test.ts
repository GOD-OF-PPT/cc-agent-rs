import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { describe, expect, it } from 'vitest';
// @ts-expect-error ESM script without d.ts declaration
import { scanUiStandards } from '../../../scripts/check-ui-standards.mjs';

describe('check-ui-standards static CI gate (CS-04 / CS-06)', () => {
  it('passes with 0 violations on real apps/client/src', () => {
    const realSrc = path.resolve(__dirname, '../..');
    const violations = scanUiStandards(realSrc);
    expect(violations).toEqual([]);
  });

  it('blocks transition:all, naked outline:none, raw controls, hardcoded colors, and numeric z-index', () => {
    const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'cc-ui-std-'));
    try {
      fs.mkdirSync(path.join(tmp, 'design-system'), { recursive: true });
      fs.writeFileSync(
        path.join(tmp, 'design-system', 'tokens.css'),
        `:root { --fg-primary: #ffffff; }`,
      );
      fs.mkdirSync(path.join(tmp, 'features'), { recursive: true });
      fs.writeFileSync(
        path.join(tmp, 'features', 'BadView.tsx'),
        `export function Bad() {
  return (
    <div onKeyDown={() => {}} onClick={() => {}}>
      <button style={{ color: '#ff0000', zIndex: 9999, outline: 0 }} onClick={() => {}}>Bad</button>
    </div>
  );
}`,
      );
      fs.writeFileSync(
        path.join(tmp, 'features', 'bad.css'),
        `.x { transition: all 0.2s; outline: none; background: rgba(0, 0, 0, 0.5); color: var(--p-slate-900); border-color: var(--undefined-token); z-index: 999; }`,
      );

      const violations = scanUiStandards(tmp);
      const rules = new Set(violations.map((v: { rule: string }) => v.rule));
      expect(rules.has('CS-04/no-transition-all')).toBe(true);
      expect(rules.has('CS-06/no-naked-outline-none')).toBe(true);
      expect(rules.has('CS-04/primitives-only-in-features')).toBe(true);
      expect(rules.has('CS-04/token-only-colors')).toBe(true);
      expect(rules.has('CS-04/token-only-z-index')).toBe(true);
      expect(rules.has('CS-04/no-primitive-tokens-in-features')).toBe(true);
      expect(rules.has('CS-04/no-undefined-css-token')).toBe(true);
      expect(
        violations.some(
          (v: { file: string; message: string }) =>
            v.file === 'features/BadView.tsx' && v.message.includes('clickable div/span'),
        ),
      ).toBe(true);
      expect(
        violations.some(
          (v: { file: string; rule: string }) =>
            v.file === 'features/BadView.tsx' && v.rule === 'CS-06/no-naked-outline-none',
        ),
      ).toBe(true);
    } finally {
      fs.rmSync(tmp, { recursive: true, force: true });
    }
  });
});

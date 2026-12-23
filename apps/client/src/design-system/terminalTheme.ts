import type { ITheme } from '@xterm/xterm';
import type { ThemeMode } from './theme';

function readCssToken(style: CSSStyleDeclaration | null, name: string, fallback: string): string {
  const raw = style?.getPropertyValue(name).trim();
  return raw && raw.length > 0 ? raw : fallback;
}

/**
 * Resolves Layer-2 semantic CSS tokens (`tokens.css`) into an `xterm.js` `ITheme` palette.
 *
 * Lives strictly inside `design-system/` (`CS-04`) so `features/terminal/` contains zero
 * hardcoded hex/rgb values while automatically synchronizing dark/light theme switches.
 */
export function resolveTerminalTheme(theme: ThemeMode): ITheme {
  const style =
    typeof window !== 'undefined' && typeof document !== 'undefined'
      ? window.getComputedStyle(document.documentElement)
      : null;

  if (theme === 'light') {
    return {
      background: readCssToken(style, '--bg-code', '#f5f7fa'),
      foreground: readCssToken(style, '--fg-primary', '#111318'),
      cursor: readCssToken(style, '--accent-primary', '#4f5bd5'),
      cursorAccent: readCssToken(style, '--bg-code', '#f5f7fa'),
      selectionBackground: readCssToken(style, '--accent-primary-tint', 'rgba(79, 91, 213, 0.20)'),
      black: readCssToken(style, '--fg-primary', '#111318'),
      red: readCssToken(style, '--status-danger', '#dc2626'),
      green: readCssToken(style, '--status-success', '#15803d'),
      yellow: readCssToken(style, '--status-warning', '#b45309'),
      blue: readCssToken(style, '--status-running', '#2563eb'),
      magenta: readCssToken(style, '--syn-kw', '#7e22ce'),
      cyan: readCssToken(style, '--syn-type', '#0369a1'),
      white: readCssToken(style, '--bg-surface', '#ffffff'),
      brightBlack: readCssToken(style, '--fg-muted', '#7a8292'),
      brightRed: readCssToken(style, '--status-danger-hover', '#b91c1c'),
      brightGreen: readCssToken(style, '--syn-str', '#15803d'),
      brightYellow: readCssToken(style, '--syn-num', '#b45309'),
      brightBlue: readCssToken(style, '--syn-fn', '#1d4ed8'),
      brightMagenta: readCssToken(style, '--syn-kw', '#7e22ce'),
      brightCyan: readCssToken(style, '--syn-type', '#0369a1'),
      brightWhite: readCssToken(style, '--bg-app', '#f7f8fa'),
    };
  }

  return {
    background: readCssToken(style, '--bg-code', '#0b0d11'),
    foreground: readCssToken(style, '--fg-primary', '#eceef2'),
    cursor: readCssToken(style, '--accent-primary', '#5e6ad2'),
    cursorAccent: readCssToken(style, '--bg-code', '#0b0d11'),
    selectionBackground: readCssToken(style, '--accent-primary-tint', 'rgba(94, 106, 210, 0.28)'),
    black: readCssToken(style, '--bg-app', '#090a0c'),
    red: readCssToken(style, '--status-danger', '#e5484d'),
    green: readCssToken(style, '--status-success', '#22a06b'),
    yellow: readCssToken(style, '--status-warning', '#e09112'),
    blue: readCssToken(style, '--status-running', '#3b82f6'),
    magenta: readCssToken(style, '--syn-kw', '#c084fc'),
    cyan: readCssToken(style, '--syn-type', '#38bdf8'),
    white: readCssToken(style, '--fg-primary', '#eceef2'),
    brightBlack: readCssToken(style, '--fg-muted', '#68707e'),
    brightRed: readCssToken(style, '--diff-del-fg', '#fca5a5'),
    brightGreen: readCssToken(style, '--diff-add-fg', '#6ee7b7'),
    brightYellow: readCssToken(style, '--syn-num', '#fbbf24'),
    brightBlue: readCssToken(style, '--syn-fn', '#60a5fa'),
    brightMagenta: readCssToken(style, '--syn-kw', '#c084fc'),
    brightCyan: readCssToken(style, '--syn-type', '#38bdf8'),
    brightWhite: readCssToken(style, '--fg-on-accent', '#ffffff'),
  };
}

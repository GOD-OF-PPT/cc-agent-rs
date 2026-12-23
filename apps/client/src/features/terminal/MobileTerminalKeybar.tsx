import { useEffect, useState } from 'react';
import { Button } from '../../design-system';

export interface MobileTerminalKeybarProps {
  disabled: boolean;
  onSendBytes: (bytes: Uint8Array) => void;
}

interface ShortcutKeyDef {
  id: string;
  label: string;
  ariaLabel: string;
  bytes: readonly number[];
}

/**
 * Five >= 44x44px VT100 control keys for iOS PWA emergency terminal (`S-15` §16 & §三 row 7).
 */
export const MOBILE_TERMINAL_SHORTCUT_KEYS: readonly ShortcutKeyDef[] = [
  { id: 'esc', label: 'Esc', ariaLabel: '发送 Esc 键', bytes: [0x1b] },
  { id: 'tab', label: 'Tab', ariaLabel: '发送 Tab 补全键', bytes: [0x09] },
  { id: 'ctrl-c', label: 'Ctrl+C', ariaLabel: '发送 Ctrl+C 中断信号', bytes: [0x03] },
  { id: 'up', label: '↑', ariaLabel: '上一条历史命令', bytes: [0x1b, 0x5b, 0x41] },
  { id: 'down', label: '↓', ariaLabel: '下一条历史命令', bytes: [0x1b, 0x5b, 0x42] },
];

/**
 * Mobile-only auxiliary VT100 keybar anchored flush above `window.visualViewport` (`S-15` §4.1).
 */
export function MobileTerminalKeybar({ disabled, onSendBytes }: MobileTerminalKeybarProps) {
  const [keyboardInsetPx, setKeyboardInsetPx] = useState(0);

  useEffect(() => {
    if (typeof window === 'undefined' || !window.visualViewport) return;
    const vv = window.visualViewport;
    const updateInset = () => {
      const inset = Math.max(0, Math.round(window.innerHeight - vv.height - vv.offsetTop));
      setKeyboardInsetPx(inset);
    };
    updateInset();
    vv.addEventListener('resize', updateInset);
    vv.addEventListener('scroll', updateInset);
    return () => {
      vv.removeEventListener('resize', updateInset);
      vv.removeEventListener('scroll', updateInset);
    };
  }, []);

  return (
    <div
      className="cc-pty-mobile-keybar"
      style={keyboardInsetPx > 0 ? { marginBottom: `${keyboardInsetPx}px` } : undefined}
      role="toolbar"
      aria-label="移动端终端快捷按键条"
      data-testid="pty-mobile-keybar"
    >
      {MOBILE_TERMINAL_SHORTCUT_KEYS.map((keyDef) => (
        <Button
          key={keyDef.id}
          variant="secondary"
          size="sm"
          className="cc-pty-mobile-key-btn"
          disabled={disabled}
          aria-label={keyDef.ariaLabel}
          onClick={() => onSendBytes(new Uint8Array(keyDef.bytes))}
          data-testid={`pty-key-${keyDef.id}`}
        >
          <span translate="no">{keyDef.label}</span>
        </Button>
      ))}
    </div>
  );
}

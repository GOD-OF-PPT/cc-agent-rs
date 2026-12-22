export interface KbdProps {
  keys: readonly string[];
  platformOverride?: 'mac' | 'windows';
}

function detectMacPlatform(): boolean {
  if (typeof navigator === 'undefined') return true;
  return /Mac|iPhone|iPad|iPod/i.test(navigator.platform || navigator.userAgent);
}

function formatKeyCap(key: string, isMac: boolean): string {
  switch (key) {
    case 'Mod':
      return isMac ? '⌘' : 'Ctrl';
    case 'Alt':
      return isMac ? '⌥' : 'Alt';
    case 'Shift':
      return isMac ? '⇧' : 'Shift';
    case 'Enter':
      return isMac ? '↵' : 'Enter';
    case 'Esc':
    case 'Escape':
      return 'Esc';
    default:
      return key;
  }
}

export function Kbd({ keys, platformOverride }: KbdProps) {
  const isMac = platformOverride ? platformOverride === 'mac' : detectMacPlatform();

  return (
    <span className="cc-kbd-group" translate="no">
      {keys.map((key, idx) => (
        <kbd key={`${key}-${idx}`} className="cc-kbd">
          {formatKeyCap(key, isMac)}
        </kbd>
      ))}
    </span>
  );
}

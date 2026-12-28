import { useCallback, useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { Kbd } from './Kbd';
import { useOptionalOverlayStack } from './OverlayStackContext';

export interface IconButtonProps {
  /** Mandatory accessible name (compile error if omitted, S-01 #2). */
  ariaLabel: string;
  /** Logical shortcut string (e.g. `"Mod+B"`) or key array (`["Mod", "B"]`). */
  shortcut?: string | readonly string[];
  active?: boolean;
  disabled?: boolean;
  /** Zero-hook fast path for dense virtualized rows (e.g. 10k-line Diff rows) where custom hover tooltips are unneeded. */
  disableTooltip?: boolean;
  onClick: () => void;
  children: ReactNode;
  'data-testid'?: string;
}

function isFinePointer(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return true;
  return window.matchMedia('(pointer: fine)').matches;
}

function normalizeShortcut(shortcut?: string | readonly string[]): readonly string[] {
  if (!shortcut) return [];
  if (typeof shortcut === 'string') {
    return shortcut
      .split('+')
      .map((s) => s.trim())
      .filter(Boolean);
  }
  return shortcut;
}

function TooltipIconButton({
  ariaLabel,
  shortcut,
  active = false,
  disabled = false,
  onClick,
  children,
  'data-testid': testId,
}: IconButtonProps) {
  const [tooltipVisible, setTooltipVisible] = useState(false);
  const timerRef = useRef<number | null>(null);
  const tooltipStackId = useId();
  const overlayStack = useOptionalOverlayStack();

  const clearTimer = useCallback(() => {
    if (timerRef.current !== null) {
      window.clearTimeout(timerRef.current);
      timerRef.current = null;
    }
  }, []);

  const hideTooltip = useCallback(() => {
    clearTimer();
    setTooltipVisible(false);
  }, [clearTimer]);

  useEffect(() => clearTimer, [clearTimer]);

  // Esc dismisses open tooltip first on the global altitude stack (ui-design-spec §6.1)
  useEffect(() => {
    if (!tooltipVisible) return;
    if (overlayStack) {
      overlayStack.push(tooltipStackId, hideTooltip, 'tooltip');
      return () => overlayStack.remove(tooltipStackId);
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        event.stopImmediatePropagation();
        hideTooltip();
      }
    };
    window.addEventListener('keydown', onKeyDown, true);
    return () => window.removeEventListener('keydown', onKeyDown, true);
  }, [tooltipVisible, overlayStack, tooltipStackId, hideTooltip]);

  const scheduleShow = () => {
    if (!isFinePointer() || disabled) return;
    clearTimer();
    timerRef.current = window.setTimeout(() => {
      setTooltipVisible(true);
      timerRef.current = null;
    }, 300);
  };

  const keys = normalizeShortcut(shortcut);

  return (
    <span className="cc-icon-btn-anchor">
      <button
        type="button"
        className={`cc-icon-btn${active ? ' cc-icon-btn--active' : ''}`}
        aria-label={ariaLabel}
        aria-pressed={active || undefined}
        disabled={disabled}
        data-testid={testId}
        onClick={onClick}
        onMouseEnter={scheduleShow}
        onMouseLeave={hideTooltip}
        onFocus={(event) => {
          if (event.currentTarget.matches(':focus-visible')) {
            scheduleShow();
          }
        }}
        onBlur={hideTooltip}
      >
        {children}
      </button>
      {tooltipVisible ? (
        <span className="cc-tooltip" role="tooltip">
          <span>{ariaLabel}</span>
          {keys.length > 0 ? <Kbd keys={keys} /> : null}
        </span>
      ) : null}
    </span>
  );
}

export function IconButton(props: IconButtonProps) {
  if (props.disableTooltip) {
    const {
      ariaLabel,
      active = false,
      disabled = false,
      onClick,
      children,
      'data-testid': testId,
    } = props;
    return (
      <button
        type="button"
        className={`cc-icon-btn${active ? ' cc-icon-btn--active' : ''}`}
        aria-label={ariaLabel}
        title={ariaLabel}
        aria-pressed={active || undefined}
        disabled={disabled}
        data-testid={testId}
        onClick={onClick}
      >
        {children}
      </button>
    );
  }
  return <TooltipIconButton {...props} />;
}

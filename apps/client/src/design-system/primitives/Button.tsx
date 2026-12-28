import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { useOptionalOverlayStack } from './OverlayStackContext';

export interface ArmToConfirmConfig {
  armedLabel: string;
  timeoutMs?: number;
}

export interface ButtonProps {
  variant: 'primary' | 'secondary' | 'ghost' | 'danger';
  size?: 'sm' | 'md';
  type?: 'button' | 'submit';
  loading?: boolean;
  /** Suppresses spinner flicker for fast local IPC (< 150 ms by default, Q2). */
  loadingDelayMs?: number;
  loadingLabel?: string;
  disabled?: boolean;
  disabledReason?: string;
  armToConfirm?: ArmToConfirmConfig;
  onClick?: () => void;
  title?: string;
  className?: string;
  role?: 'tab' | 'radio' | 'option' | 'menuitem' | 'switch' | 'checkbox';
  'aria-label'?: string;
  'aria-haspopup'?: 'listbox' | 'menu' | 'dialog' | boolean;
  'aria-selected'?: boolean;
  'aria-checked'?: boolean;
  'aria-expanded'?: boolean;
  'aria-pressed'?: boolean;
  'aria-describedby'?: string;
  'aria-current'?: 'page' | 'step' | 'location' | 'date' | 'time' | 'true' | 'false' | boolean;
  'data-selected'?: 'true' | 'false';
  'data-delivery-ready'?: 'true' | 'false';
  'data-resolution-tier'?: string;
  children: ReactNode;
  'data-testid'?: string;
}

function normalizeEllipsis(label: string): string {
  return label.replace(/\.\.\./g, '…');
}

export function Button({
  variant,
  size = 'md',
  type = 'button',
  loading = false,
  loadingDelayMs = 150,
  loadingLabel,
  disabled = false,
  disabledReason,
  armToConfirm,
  onClick,
  title,
  className,
  role,
  'aria-label': ariaLabel,
  'aria-haspopup': ariaHasPopup,
  'aria-selected': ariaSelected,
  'aria-checked': ariaChecked,
  'aria-expanded': ariaExpanded,
  'aria-pressed': ariaPressed,
  'aria-describedby': ariaDescribedBy,
  'aria-current': ariaCurrent,
  'data-selected': dataSelected,
  'data-delivery-ready': dataDeliveryReady,
  'data-resolution-tier': dataResolutionTier,
  children,
  'data-testid': testId,
}: ButtonProps) {
  const [showSpinner, setShowSpinner] = useState(false);
  const [armed, setArmed] = useState(false);
  const reasonId = useId();
  const armStackId = useId();
  const overlayStack = useOptionalOverlayStack();
  const armTimerRef = useRef<number | null>(null);
  const loadingTimerRef = useRef<number | null>(null);

  const isDisabled = disabled || Boolean(disabledReason);

  // Q2 anti-flicker loading timer (zero spinner for < loadingDelayMs while immediately blocking re-entry)
  useEffect(() => {
    if (!loading) {
      setShowSpinner(false);
      if (loadingTimerRef.current !== null) {
        window.clearTimeout(loadingTimerRef.current);
        loadingTimerRef.current = null;
      }
      return;
    }

    if (loadingDelayMs <= 0) {
      setShowSpinner(true);
      return;
    }

    loadingTimerRef.current = window.setTimeout(() => {
      setShowSpinner(true);
      loadingTimerRef.current = null;
    }, loadingDelayMs);

    return () => {
      if (loadingTimerRef.current !== null) {
        window.clearTimeout(loadingTimerRef.current);
        loadingTimerRef.current = null;
      }
    };
  }, [loading, loadingDelayMs]);

  // Arm-to-Confirm 3s auto-reset & altitude-isolated Esc cancel (CS-06 / CS-07 / S-01 §5.2)
  useEffect(() => {
    if (!armed) return;
    const timeoutMs = armToConfirm?.timeoutMs ?? 3000;
    armTimerRef.current = window.setTimeout(() => {
      setArmed(false);
      armTimerRef.current = null;
    }, timeoutMs);

    if (overlayStack) {
      overlayStack.push(armStackId, () => setArmed(false), 'armed');
      return () => {
        if (armTimerRef.current !== null) {
          window.clearTimeout(armTimerRef.current);
          armTimerRef.current = null;
        }
        overlayStack.remove(armStackId);
      };
    }

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.isComposing || event.keyCode === 229) return;
      if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        event.stopImmediatePropagation();
        setArmed(false);
      }
    };
    window.addEventListener('keydown', onKeyDown, true);

    return () => {
      if (armTimerRef.current !== null) {
        window.clearTimeout(armTimerRef.current);
        armTimerRef.current = null;
      }
      window.removeEventListener('keydown', onKeyDown, true);
    };
  }, [armed, armToConfirm?.timeoutMs, overlayStack, armStackId]);

  const handleClick = () => {
    if (isDisabled || loading) return;

    if (armToConfirm) {
      if (!armed) {
        setArmed(true);
        return;
      }
      setArmed(false);
      onClick?.();
      return;
    }

    onClick?.();
  };

  const classes = [
    'cc-btn',
    `cc-btn--${variant}`,
    size === 'sm' ? 'cc-btn--sm' : '',
    armed ? 'cc-btn--armed' : '',
    loading ? 'cc-btn--loading' : '',
    className ?? '',
  ]
    .filter(Boolean)
    .join(' ');

  const content = armed && armToConfirm
    ? armToConfirm.armedLabel
    : showSpinner && loadingLabel
      ? normalizeEllipsis(loadingLabel)
      : children;

  const mergedDescribedBy =
    [disabledReason ? reasonId : null, ariaDescribedBy].filter(Boolean).join(' ') || undefined;
  const effectiveTitle =
    title ?? (isDisabled && disabledReason ? normalizeEllipsis(disabledReason) : undefined);

  const buttonNode = (
    <button
      type={type}
      title={effectiveTitle}
      className={classes}
      role={role}
      disabled={isDisabled}
      aria-label={ariaLabel}
      aria-haspopup={ariaHasPopup}
      aria-selected={ariaSelected}
      aria-checked={ariaChecked}
      aria-expanded={ariaExpanded}
      aria-pressed={ariaPressed}
      aria-current={ariaCurrent}
      aria-busy={loading || undefined}
      aria-disabled={isDisabled || loading || undefined}
      aria-describedby={mergedDescribedBy}
      data-armed={armed ? 'true' : undefined}
      data-loading-phase={loading ? (showSpinner ? 'visible' : 'silent') : undefined}
      data-selected={dataSelected}
      data-delivery-ready={dataDeliveryReady}
      data-resolution-tier={dataResolutionTier}
      data-testid={testId}
      onClick={handleClick}
    >
      {showSpinner ? <span className="cc-spinner" data-spinner="true" aria-hidden="true" /> : null}
      <span>{content}</span>
    </button>
  );

  if (disabledReason === undefined && !armToConfirm) {
    return buttonNode;
  }

  return (
    <span className="cc-btn-wrap">
      {buttonNode}
      {armToConfirm ? (
        <span className="cc-sr-only" role="status" aria-live="polite">
          {armed ? armToConfirm.armedLabel : ''}
        </span>
      ) : null}
      {disabledReason ? (
        <span id={reasonId} className="cc-btn-reason">
          {disabledReason}
        </span>
      ) : null}
    </span>
  );
}

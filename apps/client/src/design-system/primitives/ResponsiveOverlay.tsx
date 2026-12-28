import {
  useCallback,
  useEffect,
  useId,
  useLayoutEffect,
  useRef,
  useState,
  type MutableRefObject,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type RefObject,
} from 'react';
import { createPortal } from 'react-dom';
import { Button } from './Button';
import { IconButton } from './IconButton';
import { useOverlayStack } from './OverlayStackContext';

export interface DirtyConfirmCopy {
  message?: string;
  keepLabel?: string;
  discardLabel?: string;
}

export interface ResponsiveOverlayProps {
  open: boolean;
  onClose: () => void;
  title: string;
  altitude: 'popover' | 'overlay' | 'palette';
  desktopVariant: 'modal' | 'popover' | 'drawer';
  desktopSize?: 'default' | 'medium' | 'wide';
  anchorRef?: RefObject<HTMLElement | null>;
  isDirty?: boolean;
  dirtyConfirm?: DirtyConfirmCopy;
  onKeepEditing?: () => void;
  /** Optional handle allowing footer cancel buttons inside children to trigger the same `isDirty` guard as Esc/backdrop/X. */
  requestDismissRef?: MutableRefObject<(() => void) | null>;
  /** Omits the standard modal title bar & body padding for Spotlight/Linear palettes (Board 04). */
  hideHeader?: boolean;
  children: ReactNode;
  'data-testid'?: string;
}

const FOCUSABLE_SELECTOR =
  'button:not([disabled]), [href], input:not([disabled]), select:not([disabled]), textarea:not([disabled]), [tabindex]:not([tabindex="-1"])';

const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';
const POPOVER_MAX_WIDTH = 380;
const VIEWPORT_MARGIN = 12;

function detectMobileViewport(): boolean {
  if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return false;
  return window.matchMedia(MOBILE_MEDIA_QUERY).matches;
}

export function ResponsiveOverlay({
  open,
  onClose,
  title,
  altitude,
  desktopVariant,
  desktopSize = 'default',
  anchorRef,
  isDirty = false,
  dirtyConfirm,
  onKeepEditing,
  requestDismissRef,
  hideHeader = false,
  children,
  'data-testid': testId,
}: ResponsiveOverlayProps) {
  const id = useId();
  const titleId = useId();
  const stack = useOverlayStack();
  const panelRef = useRef<HTMLDivElement | null>(null);
  const bodyRef = useRef<HTMLDivElement | null>(null);
  const lastBodyFocusRef = useRef<HTMLElement | null>(null);
  const triggerRef = useRef<HTMLElement | null>(null);
  const dragStartYRef = useRef<number | null>(null);
  const [confirmingDiscard, setConfirmingDiscard] = useState(false);
  const [isMobile, setIsMobile] = useState<boolean>(detectMobileViewport);
  const [anchorPos, setAnchorPos] = useState<{
    top?: number;
    bottom?: number;
    left: number;
    maxHeight: number;
  } | null>(null);
  const [sheetViewportMaxH, setSheetViewportMaxH] = useState<number | null>(null);

  useEffect(() => {
    if (typeof window === 'undefined' || typeof window.matchMedia !== 'function') return;
    const mq = window.matchMedia(MOBILE_MEDIA_QUERY);
    const onChange = () => setIsMobile(mq.matches);
    onChange();
    mq.addEventListener('change', onChange);
    return () => mq.removeEventListener('change', onChange);
  }, []);

  // Measure desktop popover anchor position when anchorRef is provided
  useLayoutEffect(() => {
    if (!open || isMobile || desktopVariant !== 'popover' || !anchorRef?.current) {
      setAnchorPos(null);
      return;
    }

    const updatePosition = () => {
      const anchor = anchorRef.current;
      if (!anchor) {
        setAnchorPos(null);
        return;
      }
      const rect = anchor.getBoundingClientRect();
      const vw = window.innerWidth;
      const vh = window.innerHeight;
      const panelWidth = Math.min(POPOVER_MAX_WIDTH, Math.max(200, vw - VIEWPORT_MARGIN * 2));
      const maxLeft = Math.max(VIEWPORT_MARGIN, vw - panelWidth - VIEWPORT_MARGIN);
      const left = Math.min(Math.max(VIEWPORT_MARGIN, rect.left), maxLeft);
      const spaceBelow = vh - rect.bottom - 8 - VIEWPORT_MARGIN;
      const spaceAbove = rect.top - 8 - VIEWPORT_MARGIN;
      const measuredHeight = panelRef.current?.getBoundingClientRect().height ?? 320;
      const shouldFlipUp =
        spaceBelow < Math.min(Math.max(measuredHeight, 260), 420) && spaceAbove > spaceBelow;
      if (shouldFlipUp) {
        const bottom = Math.max(VIEWPORT_MARGIN, Math.round(vh - rect.top + 8));
        const maxHeight = Math.max(200, Math.round(spaceAbove));
        setAnchorPos({ bottom, left: Math.round(left), maxHeight });
      } else {
        const top = Math.max(VIEWPORT_MARGIN, Math.round(rect.bottom + 8));
        const maxHeight = Math.max(200, Math.round(Math.max(160, spaceBelow)));
        setAnchorPos({ top, left: Math.round(left), maxHeight });
      }
    };

    updatePosition();
    window.addEventListener('resize', updatePosition);
    window.addEventListener('scroll', updatePosition, true);
    return () => {
      window.removeEventListener('resize', updatePosition);
      window.removeEventListener('scroll', updatePosition, true);
    };
  }, [open, isMobile, desktopVariant, anchorRef]);

  useEffect(() => {
    if (!open || !isMobile || typeof window === 'undefined' || !window.visualViewport) {
      setSheetViewportMaxH(null);
      return;
    }
    const vv = window.visualViewport;
    const syncViewport = () => {
      setSheetViewportMaxH(Math.max(240, Math.round(vv.height * 0.88)));
    };
    syncViewport();
    vv.addEventListener('resize', syncViewport);
    vv.addEventListener('scroll', syncViewport);
    return () => {
      vv.removeEventListener('resize', syncViewport);
      vv.removeEventListener('scroll', syncViewport);
    };
  }, [open, isMobile]);

  useEffect(() => {
    if (!open || !isDirty) {
      setConfirmingDiscard(false);
    }
  }, [open, isDirty]);

  const requestDismiss = useCallback(() => {
    if (isDirty) {
      setConfirmingDiscard(true);
      return;
    }
    onClose();
  }, [isDirty, onClose]);

  useEffect(() => {
    if (!requestDismissRef) return;
    requestDismissRef.current = requestDismiss;
    return () => {
      if (requestDismissRef.current === requestDismiss) {
        requestDismissRef.current = null;
      }
    };
  }, [requestDismissRef, requestDismiss]);

  const dismissDirtyConfirmAndRestoreFocus = useCallback(() => {
    setConfirmingDiscard(false);
    window.requestAnimationFrame(() => {
      if (onKeepEditing) {
        onKeepEditing();
        return;
      }
      const last = lastBodyFocusRef.current;
      if (last && bodyRef.current?.contains(last) && !last.hasAttribute('disabled')) {
        last.focus();
        return;
      }
      const first = bodyRef.current?.querySelector<HTMLElement>(FOCUSABLE_SELECTOR);
      (first ?? panelRef.current)?.focus();
    });
  }, [onKeepEditing]);

  const handleEscape = useCallback(() => {
    if (confirmingDiscard) {
      dismissDirtyConfirmAndRestoreFocus();
      return;
    }
    requestDismiss();
  }, [confirmingDiscard, dismissDirtyConfirmAndRestoreFocus, requestDismiss]);

  // Register on altitude stack & capture/restore focus on open/close
  useEffect(() => {
    if (!open) return;

    triggerRef.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    stack.push(id, handleEscape, altitude);

    // Move focus into overlay body on desktop (never auto-focus inputs on mobile or header Close button)
    const rafId = window.requestAnimationFrame(() => {
      const panel = panelRef.current;
      if (!panel) return;
      if (isMobile) {
        panel.focus();
      } else {
        const bodyFocusable = bodyRef.current?.querySelector<HTMLElement>(FOCUSABLE_SELECTOR);
        (bodyFocusable ?? panel).focus();
      }
    });

    return () => {
      window.cancelAnimationFrame(rafId);
      stack.remove(id);
      const prev = triggerRef.current;
      if (prev && document.contains(prev)) {
        prev.focus();
      }
      triggerRef.current = null;
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open, id]);

  useEffect(() => {
    if (!open) return;
    stack.update(id, handleEscape, altitude);
  }, [open, id, handleEscape, altitude, stack]);

  // Desktop Focus Trap (only active for topmost overlay)
  useEffect(() => {
    if (!open || isMobile) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== 'Tab' || !stack.isTopOverlay(id)) return;
      const panel = panelRef.current;
      if (!panel) return;
      const focusables = Array.from(panel.querySelectorAll<HTMLElement>(FOCUSABLE_SELECTOR));
      if (focusables.length === 0) {
        event.preventDefault();
        panel.focus();
        return;
      }
      const first = focusables[0];
      const last = focusables[focusables.length - 1];
      if (!first || !last) return;

      if (event.shiftKey) {
        if (document.activeElement === first || document.activeElement === panel) {
          event.preventDefault();
          last.focus();
        }
      } else if (document.activeElement === last) {
        event.preventDefault();
        first.focus();
      }
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [open, isMobile, id, stack]);

  if (!open) return null;

  const handlePointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!isMobile) return;
    dragStartYRef.current = event.clientY;
    event.currentTarget.setPointerCapture?.(event.pointerId);
  };

  const handlePointerCancel = (event: ReactPointerEvent<HTMLDivElement>) => {
    dragStartYRef.current = null;
    if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
  };

  const handlePointerUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (event.currentTarget.hasPointerCapture?.(event.pointerId)) {
      event.currentTarget.releasePointerCapture(event.pointerId);
    }
    if (!isMobile || dragStartYRef.current === null) return;
    const deltaY = event.clientY - dragStartYRef.current;
    dragStartYRef.current = null;
    if (deltaY >= 80) {
      requestDismiss();
    }
  };

  const renderVariant = isMobile ? 'sheet' : desktopVariant;
  const isAnchoredPopover = !isMobile && desktopVariant === 'popover' && anchorPos !== null;
  const rootClass = [
    'cc-overlay-root',
    `cc-overlay-root--${altitude}`,
    isMobile ? 'cc-overlay-root--sheet' : '',
    !isMobile && desktopVariant === 'drawer' ? 'cc-overlay-root--drawer' : '',
    isAnchoredPopover ? 'cc-overlay-root--anchored' : '',
  ]
    .filter(Boolean)
    .join(' ');

  const backdropClass = [
    'cc-overlay-backdrop',
    isAnchoredPopover ? 'cc-overlay-backdrop--transparent' : '',
  ]
    .filter(Boolean)
    .join(' ');

  const panelClass = [
    'cc-overlay-panel',
    isMobile
      ? 'cc-overlay-panel--sheet'
      : desktopVariant === 'popover'
        ? 'cc-overlay-panel--popover'
        : desktopVariant === 'drawer'
          ? 'cc-overlay-panel--drawer'
          : desktopSize === 'wide'
            ? 'cc-overlay-panel--wide'
            : desktopSize === 'medium'
              ? 'cc-overlay-panel--medium'
              : '',
    isAnchoredPopover ? 'cc-overlay-panel--anchored' : '',
    hideHeader ? 'cc-overlay-panel--frameless' : '',
  ]
    .filter(Boolean)
    .join(' ');

  const overlayContent = (
    <div
      className={rootClass}
      data-testid={testId}
      data-overlay-variant={renderVariant}
      data-overlay-anchored={isAnchoredPopover ? 'true' : undefined}
    >
      <div
        className={backdropClass}
        data-testid={testId ? `${testId}-backdrop` : undefined}
        aria-hidden="true"
        onClick={requestDismiss}
      />
      <div
        ref={panelRef}
        role="dialog"
        aria-modal="true"
        aria-labelledby={hideHeader ? undefined : titleId}
        aria-label={hideHeader ? title : undefined}
        tabIndex={-1}
        className={panelClass}
        style={
          isAnchoredPopover
            ? {
                ...(anchorPos.top !== undefined ? { top: `${anchorPos.top}px` } : {}),
                ...(anchorPos.bottom !== undefined ? { bottom: `${anchorPos.bottom}px` } : {}),
                left: `${anchorPos.left}px`,
                maxHeight: `${anchorPos.maxHeight}px`,
              }
            : isMobile && sheetViewportMaxH !== null
              ? { maxHeight: `${sheetViewportMaxH}px` }
              : undefined
        }
        data-overlay-panel="true"
      >
        {isMobile ? (
          <div
            className="cc-overlay-handle-zone"
            onPointerDown={handlePointerDown}
            onPointerUp={handlePointerUp}
            onPointerCancel={handlePointerCancel}
          >
            <span className="cc-overlay-handle" aria-hidden="true" />
          </div>
        ) : null}

        {!hideHeader ? (
          <div className="cc-overlay-header">
            <h3 id={titleId} className="cc-overlay-title">
              {title}
            </h3>
            <IconButton ariaLabel={`关闭 ${title}`} shortcut={['Esc']} onClick={requestDismiss}>
              <span aria-hidden="true">×</span>
            </IconButton>
          </div>
        ) : null}

        <div
          ref={bodyRef}
          className="cc-overlay-body"
          onFocusCapture={(event) => {
            if (event.target instanceof HTMLElement) {
              lastBodyFocusRef.current = event.target;
            }
          }}
        >
          {children}
        </div>

        {confirmingDiscard ? (
          <div className="cc-overlay-dirty-bar" role="alert" data-testid="overlay-dirty-guard">
            <span>{dirtyConfirm?.message ?? '当前有未保存的修改，确定放弃吗？'}</span>
            <div className="cc-overlay-dirty-actions">
              <Button
                variant="secondary"
                size="sm"
                data-testid="overlay-dirty-keep"
                onClick={dismissDirtyConfirmAndRestoreFocus}
              >
                {dirtyConfirm?.keepLabel ?? '继续编辑'}
              </Button>
              <Button
                variant="danger"
                size="sm"
                data-testid="overlay-dirty-discard"
                onClick={() => {
                  setConfirmingDiscard(false);
                  onClose();
                }}
              >
                {dirtyConfirm?.discardLabel ?? '放弃修改'}
              </Button>
            </div>
          </div>
        ) : null}
      </div>
    </div>
  );

  return typeof document !== 'undefined'
    ? createPortal(overlayContent, document.body)
    : overlayContent;
}

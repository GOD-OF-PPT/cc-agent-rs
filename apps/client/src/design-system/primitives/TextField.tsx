import { useEffect, useId, useRef, type ChangeEvent, type KeyboardEvent, type RefObject } from 'react';

export interface TextFieldProps {
  label: string;
  value: string;
  onChange: (nextValue: string) => void;
  onSubmit?: () => void;
  placeholder?: string;
  helperText?: string;
  error?: string | null;
  monospace?: boolean;
  autoFocusDesktop?: boolean;
  disabled?: boolean;
  readOnly?: boolean;
  maxLength?: number;
  autoComplete?: string;
  inputMode?: 'text' | 'url' | 'numeric';
  spellCheck?: boolean;
  inputRef?: RefObject<HTMLInputElement | null>;
  'data-testid'?: string;
}

const MOBILE_MEDIA_QUERY = '(max-width: 767px), (pointer: coarse)';

export function TextField({
  label,
  value,
  onChange,
  onSubmit,
  placeholder,
  helperText,
  error,
  monospace = false,
  autoFocusDesktop = false,
  disabled = false,
  readOnly = false,
  maxLength,
  autoComplete = 'off',
  inputMode = 'text',
  spellCheck = false,
  inputRef,
  'data-testid': testId,
}: TextFieldProps) {
  const inputId = useId();
  const helperId = useId();
  const errorId = useId();
  const internalRef = useRef<HTMLInputElement | null>(null);
  const composingRef = useRef(false);

  const resolvedRef = inputRef ?? internalRef;

  // Desktop-only autofocus (CS-06 / S-04 §3: strictly suppressed on iOS / coarse pointer)
  useEffect(() => {
    if (!autoFocusDesktop || disabled || readOnly) return;
    if (typeof window === 'undefined') return;
    const isMobile =
      typeof window.matchMedia === 'function' && window.matchMedia(MOBILE_MEDIA_QUERY).matches;
    if (isMobile) return;
    const rafId = window.requestAnimationFrame(() => {
      resolvedRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(rafId);
  }, [autoFocusDesktop, disabled, readOnly, resolvedRef]);

  const handleChange = (event: ChangeEvent<HTMLInputElement>) => {
    onChange(event.target.value);
  };

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (!onSubmit || event.key !== 'Enter') return;
    // Dual Chinese IME guard (CS-05): ignore Enter during composition
    const native = event.nativeEvent as globalThis.KeyboardEvent & { keyCode?: number };
    if (composingRef.current || native.isComposing || native.keyCode === 229) {
      return;
    }
    event.preventDefault();
    onSubmit();
  };

  const describedBy =
    [error ? errorId : null, helperText ? helperId : null].filter(Boolean).join(' ') || undefined;

  const inputClasses = [
    'cc-textfield-input',
    monospace ? 'cc-textfield-input--mono' : '',
    error ? 'cc-textfield-input--invalid' : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <div className="cc-textfield">
      <label className="cc-textfield-label" htmlFor={inputId}>
        {label}
      </label>
      <input
        ref={resolvedRef}
        id={inputId}
        type="text"
        className={inputClasses}
        value={value}
        placeholder={placeholder}
        disabled={disabled}
        readOnly={readOnly}
        maxLength={maxLength}
        autoComplete={autoComplete}
        inputMode={inputMode}
        spellCheck={spellCheck}
        translate={monospace ? 'no' : undefined}
        aria-invalid={error ? true : undefined}
        aria-describedby={describedBy}
        data-testid={testId}
        onChange={handleChange}
        onCompositionStart={() => {
          composingRef.current = true;
        }}
        onCompositionEnd={() => {
          composingRef.current = false;
        }}
        onKeyDown={handleKeyDown}
      />
      {error ? (
        <span id={errorId} className="cc-textfield-error" role="alert">
          {error}
        </span>
      ) : null}
      {helperText ? (
        <span id={helperId} className="cc-textfield-helper">
          {helperText}
        </span>
      ) : null}
    </div>
  );
}

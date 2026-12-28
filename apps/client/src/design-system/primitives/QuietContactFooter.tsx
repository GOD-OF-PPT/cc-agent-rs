import { useCallback, useEffect, useRef, useState } from 'react';
import { Button } from './Button';

const CONTACT_EMAIL = 'gordonhu2025@gmail.com';

export interface QuietContactFooterProps {
  compact?: boolean;
  noSafeAreaBottom?: boolean;
}

export function QuietContactFooter({
  compact = false,
  noSafeAreaBottom = false,
}: QuietContactFooterProps) {
  const [copied, setCopied] = useState(false);
  const resetTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (resetTimerRef.current !== null) {
        window.clearTimeout(resetTimerRef.current);
      }
    };
  }, []);

  const handleCopyEmail = useCallback(() => {
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(CONTACT_EMAIL).catch(() => {
        // Ignore restricted clipboard environments
      });
    }
    setCopied(true);
    if (resetTimerRef.current !== null) {
      window.clearTimeout(resetTimerRef.current);
    }
    resetTimerRef.current = window.setTimeout(() => {
      resetTimerRef.current = null;
      setCopied(false);
    }, 2000);
  }, []);

  const footerClasses = [
    'cc-contact-footer',
    compact ? 'cc-contact-footer--sidebar' : '',
    noSafeAreaBottom ? 'cc-contact-footer--no-safe-bottom' : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <footer className={footerClasses} data-testid="quiet-contact-footer">
      {compact ? (
        <>
          <a
            className="cc-contact-link cc-contact-link--sidebar"
            href={`mailto:${CONTACT_EMAIL}`}
            title={`发送邮件至 ${CONTACT_EMAIL}`}
            translate="no"
          >
            <svg width="11" height="11" viewBox="0 0 16 16" fill="none" aria-hidden="true">
              <rect
                x="1.75"
                y="3.25"
                width="12.5"
                height="9.5"
                rx="1.5"
                stroke="currentColor"
                strokeWidth="1.3"
              />
              <path
                d="M2.25 4.25L8 8.5L13.75 4.25"
                stroke="currentColor"
                strokeWidth="1.3"
                strokeLinecap="round"
                strokeLinejoin="round"
              />
            </svg>
            <span>{CONTACT_EMAIL}</span>
          </a>
          <span className="cc-contact-sidebar-right">
            <Button
              variant="ghost"
              size="sm"
              className="cc-contact-copy-btn cc-contact-copy-btn--sidebar"
              aria-label={copied ? '已复制联系邮箱' : '复制联系邮箱'}
              title={copied ? '已复制联系邮箱' : '复制联系邮箱'}
              onClick={handleCopyEmail}
              data-testid="contact-footer-copy-btn"
            >
              {copied ? (
                <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <path
                    d="M3.5 8.5L6.5 11.5L12.5 4.75"
                    stroke="currentColor"
                    strokeWidth="1.5"
                    strokeLinecap="round"
                    strokeLinejoin="round"
                  />
                </svg>
              ) : (
                <svg width="12" height="12" viewBox="0 0 16 16" fill="none" aria-hidden="true">
                  <rect
                    x="5.5"
                    y="5.5"
                    width="8"
                    height="8"
                    rx="1.25"
                    stroke="currentColor"
                    strokeWidth="1.3"
                  />
                  <path
                    d="M3.5 10.5H3C2.45 10.5 2 10.05 2 9.5V3C2 2.45 2.45 2 3 2H9.5C10.05 2 10.5 2.45 10.5 3V3.5"
                    stroke="currentColor"
                    strokeWidth="1.3"
                    strokeLinecap="round"
                  />
                </svg>
              )}
            </Button>
            <span className="cc-contact-version" title="v0.1.0" translate="no">
              v0.1
            </span>
          </span>
        </>
      ) : (
        <>
          <span translate="no">CC-AGENT-RS · v0.1.0</span>
          <span aria-hidden="true">·</span>
          <a
            className="cc-contact-link"
            href={`mailto:${CONTACT_EMAIL}`}
            translate="no"
          >
            {CONTACT_EMAIL}
          </a>
          <Button
            variant="ghost"
            size="sm"
            className="cc-contact-copy-btn"
            aria-label="复制联系邮箱"
            onClick={handleCopyEmail}
            data-testid="contact-footer-copy-btn"
          >
            {copied ? '已复制' : '复制邮箱'}
          </Button>
        </>
      )}
    </footer>
  );
}

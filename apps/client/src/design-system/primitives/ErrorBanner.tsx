import type { ReactNode } from 'react';
import { Badge, type BadgeTone } from './Badge';
import { Button } from './Button';

export interface ErrorBannerProps {
  summary: string;
  hostLabel?: string;
  harness?: 'codex' | 'claude' | 'droid' | 'agy';
  tone?: 'danger' | 'warning';
  stacked?: boolean;
  className?: string;
  extraTags?: ReactNode;
  details?: ReactNode;
  actions?: ReactNode;
  recoveryLabel?: string;
  onRecover?: () => void;
  secondaryLabel?: string;
  onSecondary?: () => void;
  'data-testid'?: string;
  'data-error-code'?: string;
}

const HARNESS_LABEL: Record<'codex' | 'claude' | 'droid' | 'agy', string> = {
  codex: 'Codex',
  claude: 'Claude',
  droid: 'Droid',
  agy: 'AGY',
};

export function ErrorBanner({
  summary,
  hostLabel,
  harness,
  tone = 'danger',
  stacked = false,
  className,
  extraTags,
  details,
  actions,
  recoveryLabel,
  onRecover,
  secondaryLabel,
  onSecondary,
  'data-testid': testId,
  'data-error-code': errorCode,
}: ErrorBannerProps) {
  const bannerClass = [
    'cc-banner',
    tone === 'warning' ? 'cc-banner--warning' : '',
    stacked ? 'cc-banner--stacked' : '',
    className ?? '',
  ]
    .filter(Boolean)
    .join(' ');
  const harnessTone: BadgeTone | undefined = harness;

  return (
    <div
      className={bannerClass}
      role="alert"
      data-testid={testId}
      data-error-code={errorCode}
    >
      <div className="cc-banner-main">
        {hostLabel || harness || extraTags ? (
          <div className="cc-banner-tags">
            {hostLabel ? (
              <Badge tone={tone === 'warning' ? 'warning' : 'danger'} dot>
                <span translate="no">{hostLabel}</span>
              </Badge>
            ) : null}
            {harness && harnessTone ? (
              <Badge tone={harnessTone} dot>
                <span translate="no">{HARNESS_LABEL[harness]}</span>
              </Badge>
            ) : null}
            {extraTags}
          </div>
        ) : null}
        <p className="cc-banner-summary">{summary}</p>
        {details}
      </div>

      <div className="cc-banner-actions">
        {actions ? (
          actions
        ) : (
          <>
            {recoveryLabel && onRecover ? (
              <Button variant="secondary" size="sm" onClick={onRecover}>
                {recoveryLabel}
              </Button>
            ) : null}
            {secondaryLabel && onSecondary ? (
              <Button variant="ghost" size="sm" onClick={onSecondary}>
                {secondaryLabel}
              </Button>
            ) : null}
          </>
        )}
      </div>
    </div>
  );
}

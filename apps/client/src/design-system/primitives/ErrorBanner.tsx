import { Badge, type BadgeTone } from './Badge';
import { Button } from './Button';

export interface ErrorBannerProps {
  summary: string;
  hostLabel?: string;
  harness?: 'codex' | 'claude' | 'droid' | 'agy';
  tone?: 'danger' | 'warning';
  recoveryLabel: string;
  onRecover: () => void;
  secondaryLabel?: string;
  onSecondary?: () => void;
  'data-testid'?: string;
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
  recoveryLabel,
  onRecover,
  secondaryLabel,
  onSecondary,
  'data-testid': testId,
}: ErrorBannerProps) {
  const bannerClass = `cc-banner${tone === 'warning' ? ' cc-banner--warning' : ''}`;
  const harnessTone: BadgeTone | undefined = harness;

  return (
    <div className={bannerClass} role="alert" data-testid={testId}>
      <div className="cc-banner-main">
        {hostLabel || harness ? (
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
          </div>
        ) : null}
        <p className="cc-banner-summary">{summary}</p>
      </div>

      <div className="cc-banner-actions">
        <Button variant="secondary" size="sm" onClick={onRecover}>
          {recoveryLabel}
        </Button>
        {secondaryLabel && onSecondary ? (
          <Button variant="ghost" size="sm" onClick={onSecondary}>
            {secondaryLabel}
          </Button>
        ) : null}
      </div>
    </div>
  );
}

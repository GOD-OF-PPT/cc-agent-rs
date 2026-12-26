import { Badge, Button, ErrorBanner } from '../../design-system';
import type { AppError, ExecutorTriple, HarnessKind, MgmRoutingSuggestionDto } from '../../bridge/generated';
import './Memory.css';

const HARNESS_LABEL: Record<HarnessKind, string> = {
  claude: 'Claude',
  codex: 'Codex',
  agy: 'AGY',
  droid: 'Droid',
};

export interface MgmRoutingPillProps {
  suggestion: MgmRoutingSuggestionDto | null;
  dismissed: boolean;
  switching?: boolean;
  error?: AppError | null;
  hostLabel?: string;
  onApply: (triple: ExecutorTriple) => void;
  onDismiss: () => void;
}

/**
 * Non-intrusive Composer *MGM* routing recommendation pill (`S-39` §三 / `FD-8`).
 * Shown only when real `harness_routing_priors` accumulate `>= 3` samples and have not been dismissed.
 * Switching or dismissing NEVER clears the user's active Composer draft; failures surface `<ErrorBanner />`.
 */
export function MgmRoutingPill({
  suggestion,
  dismissed,
  switching = false,
  error = null,
  hostLabel,
  onApply,
  onDismiss,
}: MgmRoutingPillProps) {
  if (!suggestion || dismissed || suggestion.sampleCount < 3) {
    return null;
  }

  const harnessLabel = HARNESS_LABEL[suggestion.recommendedTriple.harness];
  const winPct = Math.round(suggestion.winRatePct);

  return (
    <div className="cc-memory-form-grid">
      <aside
        className="cc-mgm-pill"
        aria-label="MGM 跨引擎路由推荐"
        data-testid="mgm-routing-pill"
      >
        <div className="cc-mgm-pill-copy">
          <Badge tone="accent">MGM 推荐</Badge>
          <span translate="no">
            {harnessLabel} · {suggestion.recommendedTriple.modelId}
          </span>
          <span className="cc-mgm-pill-rationale">
            <span translate="no">{suggestion.domainKey}</span> 域胜率 {winPct}%（
            {suggestion.sampleCount} 次样本）
          </span>
        </div>
        <div className="cc-mgm-pill-actions">
          <Button
            variant="primary"
            size="sm"
            loading={switching}
            onClick={() => onApply(suggestion.recommendedTriple)}
            data-testid="mgm-apply-btn"
          >
            切换为推荐执行器
          </Button>
          <Button
            variant="ghost"
            size="sm"
            disabled={switching}
            onClick={onDismiss}
            data-testid="mgm-dismiss-btn"
          >
            忽略本次
          </Button>
        </div>
      </aside>
      {error ? (
        <ErrorBanner
          summary={error.summary}
          hostLabel={hostLabel}
          harness={error.harness ?? undefined}
          recoveryLabel={error.recovery.label || '重试切换'}
          onRecover={() => onApply(suggestion.recommendedTriple)}
          data-testid="mgm-switch-error-banner"
          data-error-code={error.code}
        />
      ) : null}
    </div>
  );
}

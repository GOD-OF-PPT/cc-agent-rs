import { Button } from './Button';

export type EmptyStateProps =
  | {
      title: string;
      description: string;
      actionLabel: string;
      onAction: () => void;
      'data-testid'?: string;
    }
  | {
      title: string;
      description: string;
      actionLabel?: undefined;
      onAction?: undefined;
      'data-testid'?: string;
    };

export function EmptyState({
  title,
  description,
  actionLabel,
  onAction,
  'data-testid': testId,
}: EmptyStateProps) {
  return (
    <section className="cc-empty" data-testid={testId}>
      <h1 className="cc-empty-title">{title}</h1>
      <p className="cc-empty-desc">{description}</p>
      {actionLabel && onAction ? (
        <Button variant="primary" size="md" onClick={onAction} data-testid="empty-state-cta">
          {actionLabel}
        </Button>
      ) : null}
    </section>
  );
}

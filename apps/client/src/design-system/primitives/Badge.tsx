import type { ReactNode } from 'react';

export type BadgeTone =
  | 'neutral'
  | 'accent'
  | 'success'
  | 'warning'
  | 'danger'
  | 'codex'
  | 'claude'
  | 'droid'
  | 'agy';

export interface BadgeProps {
  tone: BadgeTone;
  dot?: boolean;
  pulse?: boolean;
  numeric?: boolean;
  children: ReactNode;
  'data-testid'?: string;
}

export function Badge({
  tone,
  dot = false,
  pulse = false,
  numeric = false,
  children,
  'data-testid': testId,
}: BadgeProps) {
  const classes = [
    'cc-badge',
    tone !== 'neutral' ? `cc-badge--${tone}` : '',
    numeric ? 'cc-badge--numeric' : '',
  ]
    .filter(Boolean)
    .join(' ');

  return (
    <span className={classes} data-testid={testId}>
      {dot ? (
        <span
          className={`cc-badge-dot${pulse ? ' cc-badge-dot--pulse' : ''}`}
          aria-hidden="true"
        />
      ) : null}
      <span>{children}</span>
    </span>
  );
}

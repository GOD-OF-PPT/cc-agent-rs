export interface MiddleTruncateProps {
  text: string;
  tailSegments?: number;
  'data-testid'?: string;
}

export function MiddleTruncate({
  text,
  tailSegments = 1,
  'data-testid': testId,
}: MiddleTruncateProps) {
  const isUnc = text.startsWith('\\\\');
  const isAbsolutePosix = !isUnc && text.startsWith('/');
  const leadingPrefix = isUnc ? '//' : isAbsolutePosix ? '/' : '';
  const stripped = isUnc ? text.slice(2) : isAbsolutePosix ? text.slice(1) : text;
  const normalized = stripped.replace(/\\/g, '/');
  const parts = normalized.split('/').filter(Boolean);
  const keepCount = Math.max(1, tailSegments);

  if (parts.length <= keepCount) {
    return (
      <span className="cc-mid-trunc" translate="no" title={text} data-testid={testId}>
        <span className="cc-mid-trunc-single" data-tail="true">
          {text}
        </span>
      </span>
    );
  }

  const head = `${leadingPrefix}${parts.slice(0, parts.length - keepCount).join('/')}`;
  const tail = `/${parts.slice(parts.length - keepCount).join('/')}`;

  return (
    <span className="cc-mid-trunc" translate="no" title={text} data-testid={testId}>
      <span className="cc-mid-trunc-head">{head}</span>
      <span className="cc-mid-trunc-tail" data-tail="true">
        {tail}
      </span>
    </span>
  );
}

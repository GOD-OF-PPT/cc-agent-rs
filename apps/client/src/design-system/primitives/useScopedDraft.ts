import { useCallback, useEffect, useState } from 'react';

const DRAFT_PREFIX = 'cc-agent-draft:';

function readDraft(scopeKey: string): string {
  try {
    return localStorage.getItem(`${DRAFT_PREFIX}${scopeKey}`) ?? '';
  } catch {
    return '';
  }
}

function writeDraft(scopeKey: string, value: string): void {
  try {
    if (value.length === 0) {
      localStorage.removeItem(`${DRAFT_PREFIX}${scopeKey}`);
    } else {
      localStorage.setItem(`${DRAFT_PREFIX}${scopeKey}`, value);
    }
  } catch {
    // Ignore restricted storage mode
  }
}

/**
 * Task-scoped persisted draft hook keyed by `hostId:taskId` (Q4 / FD-1).
 * Switching `scopeKey` restores that task's exact draft with zero cross-task leakage.
 */
export function useScopedDraft(scopeKey: string): [string, (next: string) => void] {
  const [value, setValueState] = useState<string>(() => readDraft(scopeKey));

  useEffect(() => {
    setValueState(readDraft(scopeKey));
  }, [scopeKey]);

  const setValue = useCallback(
    (next: string) => {
      setValueState(next);
      writeDraft(scopeKey, next);
    },
    [scopeKey],
  );

  return [value, setValue];
}

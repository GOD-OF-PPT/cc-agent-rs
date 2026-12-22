import { useCallback, useEffect, useRef, useState } from 'react';
import type { ClientBridge } from '../../bridge';
import type { ContextMention } from '../../bridge/generated';
import {
  isAllowedImageMime,
  type DraftImageAttachment,
  type PersistedImageAttachment,
  type ScopedComposerDraftMeta,
} from './composerTypes';

const DRAFT_META_PREFIX = 'cc-agent-draft-meta:';

interface InMemoryScopeDraft {
  mentions: ContextMention[];
  attachments: DraftImageAttachment[];
}

function readPersistedMeta(scopeKey: string): ScopedComposerDraftMeta | null {
  try {
    const raw = localStorage.getItem(`${DRAFT_META_PREFIX}${scopeKey}`);
    if (!raw) return null;
    const parsed = JSON.parse(raw) as Partial<ScopedComposerDraftMeta>;
    const mentions = Array.isArray(parsed.mentions)
      ? parsed.mentions.filter(
          (m): m is ContextMention =>
            Boolean(m) && typeof m.relPath === 'string' && typeof m.isDir === 'boolean',
        )
      : [];
    const attachments = Array.isArray(parsed.attachments)
      ? parsed.attachments.filter(
          (a): a is PersistedImageAttachment =>
            Boolean(a) &&
            typeof a.blake3Hex === 'string' &&
            typeof a.relPath === 'string' &&
            typeof a.name === 'string' &&
            typeof a.mime === 'string' &&
            isAllowedImageMime(a.mime),
        )
      : [];
    return {
      mentions,
      attachments,
      updatedAtMs: typeof parsed.updatedAtMs === 'number' ? parsed.updatedAtMs : Date.now(),
    };
  } catch {
    return null;
  }
}

function writePersistedMeta(
  scopeKey: string,
  mentions: ContextMention[],
  attachments: DraftImageAttachment[],
): void {
  try {
    const persistedReady: PersistedImageAttachment[] = attachments
      .filter((a) => a.status === 'ready' && a.blake3Hex && a.relPath)
      .map((a) => ({
        id: a.id,
        name: a.name,
        mime: a.mime,
        byteLen: a.byteLen,
        blake3Hex: a.blake3Hex as string,
        relPath: a.relPath as string,
      }));
    if (mentions.length === 0 && persistedReady.length === 0) {
      localStorage.removeItem(`${DRAFT_META_PREFIX}${scopeKey}`);
      return;
    }
    const payload: ScopedComposerDraftMeta = {
      mentions,
      attachments: persistedReady,
      updatedAtMs: Date.now(),
    };
    localStorage.setItem(`${DRAFT_META_PREFIX}${scopeKey}`, JSON.stringify(payload));
  } catch {
    // Ignore restricted storage mode
  }
}

function loadScopeDraft(
  scopeKey: string,
  memoryCache: Map<string, InMemoryScopeDraft>,
): InMemoryScopeDraft {
  const mem = memoryCache.get(scopeKey);
  if (mem) return mem;
  const persisted = readPersistedMeta(scopeKey);
  if (!persisted) {
    return { mentions: [], attachments: [] };
  }
  return {
    mentions: persisted.mentions,
    attachments: persisted.attachments.map((p) => ({
      id: p.id,
      name: p.name,
      mime: p.mime,
      byteLen: p.byteLen,
      status: 'ready',
      progressPct: 100,
      blake3Hex: p.blake3Hex,
      relPath: p.relPath,
      previewUrl: null,
      errorMessage: null,
    })),
  };
}

/**
 * Task-scoped (`hostId:taskId`) persistence for `@` mention chips & uploaded image attachment chips
 * (`CS-07` / `S-12` §4.1 & §6.1 #2). Switching tasks restores each task's exact chips without bleed.
 */
export function useScopedComposerAttachments(
  scopeKey: string,
  hostId: string,
  bridge: ClientBridge,
) {
  const memoryCacheRef = useRef<Map<string, InMemoryScopeDraft>>(new Map());
  const scopeKeyRef = useRef(scopeKey);
  scopeKeyRef.current = scopeKey;

  const [state, setState] = useState<{
    scopeKey: string;
    mentions: ContextMention[];
    attachments: DraftImageAttachment[];
  }>(() => {
    const initial = loadScopeDraft(scopeKey, memoryCacheRef.current);
    memoryCacheRef.current.set(scopeKey, initial);
    return { scopeKey, mentions: initial.mentions, attachments: initial.attachments };
  });

  useEffect(() => {
    const loaded = loadScopeDraft(scopeKey, memoryCacheRef.current);
    memoryCacheRef.current.set(scopeKey, loaded);
    setState({ scopeKey, mentions: loaded.mentions, attachments: loaded.attachments });

    // Hydrate preview URLs for persisted ready image hashes via `ClientBridge.resolveAssetUrl`
    const missingPreview = loaded.attachments.filter(
      (a) => a.status === 'ready' && a.blake3Hex && !a.previewUrl,
    );
    if (missingPreview.length === 0) return;

    let cancelled = false;
    void Promise.all(
      missingPreview.map(async (att) => {
        try {
          const url = await bridge.resolveAssetUrl(hostId, att.blake3Hex as string);
          return { id: att.id, url };
        } catch {
          return { id: att.id, url: '' };
        }
      }),
    ).then((resolved) => {
      if (cancelled) return;
      const urlById = new Map(resolved.filter((r) => r.url).map((r) => [r.id, r.url]));
      if (urlById.size === 0) return;
      const prev = memoryCacheRef.current.get(scopeKey);
      if (!prev) return;
      const updatedAttachments = prev.attachments.map((att) => {
        const nextUrl = urlById.get(att.id);
        return nextUrl ? { ...att, previewUrl: nextUrl } : att;
      });
      const nextDraft = { mentions: prev.mentions, attachments: updatedAttachments };
      memoryCacheRef.current.set(scopeKey, nextDraft);
      if (scopeKeyRef.current === scopeKey) {
        setState({ scopeKey, mentions: nextDraft.mentions, attachments: nextDraft.attachments });
      }
    });

    return () => {
      cancelled = true;
    };
  }, [scopeKey, hostId, bridge]);

  const updateForScope = useCallback(
    (
      targetScope: string,
      updater: (prev: InMemoryScopeDraft) => InMemoryScopeDraft,
    ) => {
      const prev = loadScopeDraft(targetScope, memoryCacheRef.current);
      const next = updater(prev);
      memoryCacheRef.current.set(targetScope, next);
      writePersistedMeta(targetScope, next.mentions, next.attachments);
      if (scopeKeyRef.current === targetScope) {
        setState({ scopeKey: targetScope, mentions: next.mentions, attachments: next.attachments });
      }
    },
    [],
  );

  const setMentions = useCallback(
    (
      updater: ContextMention[] | ((prev: ContextMention[]) => ContextMention[]),
      explicitScope?: string,
    ) => {
      const targetScope = explicitScope ?? scopeKeyRef.current;
      updateForScope(targetScope, (prev) => ({
        ...prev,
        mentions: typeof updater === 'function' ? updater(prev.mentions) : updater,
      }));
    },
    [updateForScope],
  );

  const setAttachments = useCallback(
    (
      updater:
        | DraftImageAttachment[]
        | ((prev: DraftImageAttachment[]) => DraftImageAttachment[]),
      explicitScope?: string,
    ) => {
      const targetScope = explicitScope ?? scopeKeyRef.current;
      updateForScope(targetScope, (prev) => ({
        ...prev,
        attachments: typeof updater === 'function' ? updater(prev.attachments) : updater,
      }));
    },
    [updateForScope],
  );

  const activeDraft =
    state.scopeKey === scopeKey
      ? { mentions: state.mentions, attachments: state.attachments }
      : loadScopeDraft(scopeKey, memoryCacheRef.current);

  return {
    mentions: activeDraft.mentions,
    attachments: activeDraft.attachments,
    setMentions,
    setAttachments,
  };
}

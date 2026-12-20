/**
 * Registry of live narrowed-tenant transcript ID providers (Chat, Space
 * Scratchpad, Chat Scratchpad, Task Assistant).
 *
 * `releaseUnseenTranscripts` in `store/sessions.ts` evicts non-live coding
 * transcripts on navigation while preserving every LIVE session. Narrowed
 * tenants deliberately stay out of `useSessions.sessions` so they never appear
 * in the Spaces sidebar (ADR 0135 / ADR 0138); without this seam, navigating
 * Spaces or opening a coding session deleted their live
 * `useSessions.messages[id]` slices — leaving resumed chats showing stale
 * `resumedHistory` snapshots and Scratchpads looking blank and new on re-entry.
 *
 * Leaf module: imports nothing from any store, keeping the store dependency
 * graph strictly acyclic (`sessions.ts` reads this; tenant stores register
 * into this at module initialization).
 */
export type LiveTranscriptIdProvider = () => Iterable<string>;

const providers = new Set<LiveTranscriptIdProvider>();

export function registerLiveTranscriptIdProvider(
  provider: LiveTranscriptIdProvider,
): () => void {
  providers.add(provider);
  return () => {
    providers.delete(provider);
  };
}

export function collectLiveTranscriptIds(): string[] {
  const ids: string[] = [];
  for (const provider of providers) {
    for (const id of provider()) {
      ids.push(id);
    }
  }
  return ids;
}

import { Spinner } from "../ui/spinner";

export interface TranscriptHeaderContext {
  loadingMore: boolean;
  hasMore: boolean;
  onStartReached: () => void;
}

export function TranscriptHeader({
  context,
}: {
  context?: TranscriptHeaderContext;
}) {
  if (!context) return null;
  return (
    <div className="pt-4">
      <div className="flex h-6 items-center justify-center">
        {context.loadingMore ? (
          <Spinner className="size-4 text-foreground-subtle" />
        ) : context.hasMore ? (
          <button
            type="button"
            data-testid="load-older-messages"
            onClick={context.onStartReached}
            className="cursor-pointer rounded-full bg-m3-surface-high/60 px-3 py-1 text-ui-xs font-medium text-foreground-subtle transition-colors hover:bg-m3-secondary-container hover:text-m3-on-secondary-container"
          >
            Load older messages
          </button>
        ) : (
          <p className="text-ui-sm text-foreground-subtlest">
            Start of session
          </p>
        )}
      </div>
    </div>
  );
}

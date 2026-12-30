import { useEffect, useMemo, useRef, useState } from "react";
import { Gauge } from "lucide-react";
import {
  getProviderBudget,
  type ProviderBudgetRowDto,
} from "../lib/tauri";
import {
  budgetRemainingPercent,
  budgetRowLabel,
  summarizeProviderBudget,
} from "../lib/providerBudget";
import { formatBucketReset, usageLeftRampFor } from "../lib/usageLeft";
import { moneyOf } from "./SessionCostLine";
import { cn } from "./lib/utils";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "./ui/tooltip";

interface ProviderBudgetChipProps {
  /** Active native provider id (`null` when an external harness or no model is active). */
  providerId: string | null;
  /** Friendly provider display name for the tooltip header. */
  providerName: string;
  /** Changes when the session consumes tokens so the cached budget re-reads. */
  refreshTrigger?: number;
  /** Shared button-reset classes matching the context & usage-left chips. */
  triggerClassName?: string;
}

export function ProviderBudgetChip({
  providerId,
  providerName,
  refreshTrigger,
  triggerClassName,
}: ProviderBudgetChipProps) {
  const [rows, setRows] = useState<ProviderBudgetRowDto[] | undefined>(
    undefined,
  );
  const [forceRefreshNonce, setForceRefreshNonce] = useState(0);
  const pendingForceRef = useRef(false);
  const [tooltipOpen, setTooltipOpen] = useState(false);
  const [now, setNow] = useState(() => Date.now());

  useEffect(() => {
    if (!tooltipOpen) return;
    const id = window.setInterval(() => setNow(Date.now()), 30_000);
    return () => window.clearInterval(id);
  }, [tooltipOpen]);

  useEffect(() => {
    if (!providerId) {
      pendingForceRef.current = false;
      setRows(undefined);
      return;
    }
    let cancelled = false;
    const forceArg = pendingForceRef.current ? providerId : undefined;
    pendingForceRef.current = false;
    void getProviderBudget(forceArg)
      .then((all) => {
        if (cancelled) return;
        const match = all.find((dto) => dto.providerId === providerId);
        setRows(match?.rows);
      })
      .catch(() => {
        if (!cancelled) setRows(undefined);
      });
    return () => {
      cancelled = true;
    };
  }, [providerId, forceRefreshNonce, refreshTrigger]);

  const summary = useMemo(() => summarizeProviderBudget(rows), [rows]);
  if (!providerId || !summary) return null;

  const { remainingPercent, primaryRow } = summary;
  const ramp =
    remainingPercent !== null ? usageLeftRampFor(remainingPercent) : null;
  const chipText =
    remainingPercent !== null
      ? `${remainingPercent}%`
      : (moneyOf(primaryRow.spend) ?? "—");
  const ariaLabel =
    remainingPercent !== null
      ? `${remainingPercent}% budget left — click to refresh`
      : `${chipText} spent — click to refresh`;

  return (
    <TooltipProvider>
      <Tooltip
        open={tooltipOpen}
        onOpenChange={(open) => {
          setTooltipOpen(open);
          if (open) setNow(Date.now());
        }}
      >
        <TooltipTrigger asChild>
          <button
            type="button"
            data-testid="provider-budget-bar"
            aria-label={ariaLabel}
            onClick={() => {
              pendingForceRef.current = true;
              setForceRefreshNonce((n) => n + 1);
            }}
            className={cn(
              "inline-flex shrink-0 cursor-pointer items-center gap-1 rounded-full px-1.5 py-1 text-left",
              triggerClassName,
            )}
          >
            <Gauge
              className="size-3.5 shrink-0 text-foreground-subtle"
              aria-hidden
              data-testid="provider-budget-icon"
            />
            <span
              data-testid="provider-budget"
              className={cn(
                "shrink-0 text-ui-sm tabular-nums",
                ramp ? ramp.label : "text-foreground-subtle",
              )}
            >
              {chipText}
            </span>
          </button>
        </TooltipTrigger>
        <TooltipContent
          side="top"
          align="end"
          className="max-w-md flex-col items-stretch gap-1.5 py-2"
        >
          <div className="font-medium">
            {providerName || providerId} budget
          </div>
          {primaryRow.level === "team" &&
          primaryRow.remaining !== null &&
          Number.isFinite(primaryRow.remaining) ? (
            <div className="text-xs text-foreground-subtle">
              {primaryRow.remaining < 0
                ? `${moneyOf(Math.abs(primaryRow.remaining))} over the shared team budget`
                : `${moneyOf(primaryRow.remaining)} remaining in the shared team budget`}
            </div>
          ) : null}
          <div
            data-testid="provider-budget-grid"
            className="grid grid-cols-[auto_auto_1fr] items-baseline gap-x-3 gap-y-1 text-xs"
          >
            {summary.rows.map((row) => {
              const pct = budgetRemainingPercent(row);
              const spendStr = moneyOf(row.spend) ?? "—";
              const maxStr = moneyOf(row.maxBudget) ?? "unlimited";
              const reset = formatBucketReset(row.budgetResetAt ?? undefined, now);
              return (
                <div
                  key={`${row.level}:${row.label ?? ""}`}
                  data-testid="provider-budget-row"
                  className="col-span-3 grid grid-cols-subgrid items-baseline"
                >
                  <span className="max-w-40 truncate">
                    {budgetRowLabel(row)}
                  </span>
                  <span className="text-right font-medium tabular-nums">
                    {spendStr} / {maxStr}
                    {pct !== null ? ` (${pct}%)` : ""}
                  </span>
                  {reset && (
                    <span
                      data-testid="provider-budget-reset"
                      className="whitespace-nowrap opacity-70"
                    >
                      {reset}
                    </span>
                  )}
                </div>
              );
            })}
          </div>
        </TooltipContent>
      </Tooltip>
    </TooltipProvider>
  );
}

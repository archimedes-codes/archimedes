import type { ProviderBudgetRowDto } from "./tauri";

export interface ProviderBudgetSummary {
  /** Remaining budget percentage (0–100) for the primary hop, or `null` when
   *  the hop is unlimited (`maxBudget` absent/non-positive) or `remaining` is unknown. */
  remainingPercent: number | null;
  /** The primary row driving the compact chip: a bounded shared team budget
   * takes precedence over an unlimited key's spend-only display. */
  primaryRow: ProviderBudgetRowDto;
  /** Every budget row that carries at least one figure, ordered key → user → team. */
  rows: ProviderBudgetRowDto[];
}

const LEVEL_RANK: Record<ProviderBudgetRowDto["level"], number> = {
  key: 0,
  user: 1,
  team: 2,
};

function hasBudgetFigure(row: ProviderBudgetRowDto): boolean {
  return row.spend !== null || row.maxBudget !== null;
}

export function budgetRemainingPercent(row: ProviderBudgetRowDto): number | null {
  if (
    row.maxBudget === null ||
    row.maxBudget <= 0 ||
    row.remaining === null ||
    !Number.isFinite(row.maxBudget) ||
    !Number.isFinite(row.remaining)
  ) {
    return null;
  }
  const fraction = Math.max(0, Math.min(1, row.remaining / row.maxBudget));
  return Math.round(fraction * 100);
}

export function budgetRowLabel(row: ProviderBudgetRowDto): string {
  const base =
    row.level === "key" ? "Key" : row.level === "user" ? "User" : "Team";
  const trimmed = row.label?.trim();
  return trimmed ? `${base} · ${trimmed}` : base;
}

/**
 * Derive the compact chip + tooltip summary for a provider's LiteLLM budget rows.
 * Returns `null` when no row carries any spend or max-budget figure.
 */
export function summarizeProviderBudget(
  rows: readonly ProviderBudgetRowDto[] | undefined,
): ProviderBudgetSummary | null {
  if (!rows || rows.length === 0) return null;
  const visible = rows
    .filter(hasBudgetFigure)
    .sort((a, b) => LEVEL_RANK[a.level] - LEVEL_RANK[b.level]);
  if (visible.length === 0) return null;
  const teamRows = visible.filter((row) => row.level === "team");
  const singleBoundedTeam =
    teamRows.length === 1 && budgetRemainingPercent(teamRows[0]!) !== null
      ? teamRows[0]!
      : null;
  const primaryRow =
    singleBoundedTeam ??
    visible.find(
      (row) => row.level !== "team" && budgetRemainingPercent(row) !== null,
    ) ??
    visible[0]!;
  return {
    remainingPercent: budgetRemainingPercent(primaryRow),
    primaryRow,
    rows: visible,
  };
}

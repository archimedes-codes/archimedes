import { cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ProviderBudgetChip } from "./ProviderBudgetChip";
import { getProviderBudget, type ProviderBudgetDto } from "../lib/tauri";

vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    getProviderBudget: vi.fn(),
  };
});

describe("ProviderBudgetChip", () => {
  beforeEach(() => {
    vi.mocked(getProviderBudget).mockReset();
  });

  afterEach(() => {
    cleanup();
  });

  it("renders nothing when providerId is null or no budget rows exist", async () => {
    vi.mocked(getProviderBudget).mockResolvedValue([]);
    const { rerender } = render(
      <ProviderBudgetChip providerId={null} providerName="LiteLLM" />,
    );
    expect(screen.queryByTestId("provider-budget-bar")).toBeNull();
    expect(getProviderBudget).not.toHaveBeenCalled();

    rerender(
      <ProviderBudgetChip providerId="litellm" providerName="LiteLLM" />,
    );
    await waitFor(() => expect(getProviderBudget).toHaveBeenCalledTimes(1));
    expect(screen.queryByTestId("provider-budget-bar")).toBeNull();
  });

  it("shows remaining budget percentage with the gauge chip and force-refreshes on click", async () => {
    const payload: ProviderBudgetDto[] = [
      {
        providerId: "litellm",
        rows: [
          {
            level: "key",
            entitled: true,
            label: null,
            spend: 3.86,
            maxBudget: 9.96,
            remaining: 6.1,
            budgetResetAt: null,
          },
        ],
      },
    ];
    vi.mocked(getProviderBudget).mockResolvedValue(payload);

    const { rerender } = render(
      <ProviderBudgetChip
        providerId="litellm"
        providerName="LiteLLM"
        refreshTrigger={100}
      />,
    );

    const value = await screen.findByTestId("provider-budget");
    expect(value.textContent).toBe("61%");
    expect(getProviderBudget).toHaveBeenCalledWith(undefined);

    fireEvent.click(screen.getByTestId("provider-budget-bar"));
    await waitFor(() =>
      expect(getProviderBudget).toHaveBeenCalledWith("litellm"),
    );

    // Subsequent token updates must go back to cached reads (no sticky force refresh).
    rerender(
      <ProviderBudgetChip
        providerId="litellm"
        providerName="LiteLLM"
        refreshTrigger={200}
      />,
    );
    await waitFor(() => expect(getProviderBudget).toHaveBeenCalledTimes(3));
    expect(vi.mocked(getProviderBudget).mock.calls[2]).toEqual([undefined]);
  });

  it("shows the shared team budget when the key itself is unlimited", async () => {
    vi.mocked(getProviderBudget).mockResolvedValue([
      {
        providerId: "litellm",
        rows: [
          {
            level: "key",
            entitled: true,
            label: null,
            spend: 12.99,
            maxBudget: null,
            remaining: null,
            budgetResetAt: null,
          },
          {
            level: "team",
            entitled: true,
            label: "Family",
            spend: 514.325018,
            maxBudget: 562.325018,
            remaining: 48,
            budgetResetAt: null,
          },
        ],
      },
    ]);

    render(<ProviderBudgetChip providerId="litellm" providerName="RIP Tokens" />);

    expect((await screen.findByTestId("provider-budget")).textContent).toBe("9%");
    expect(screen.getByTestId("provider-budget-bar").getAttribute("aria-label")).toBe(
      "9% budget left — click to refresh",
    );
  });

  it("shows an explicit over-budget message in the tooltip when a shared team exceeds its budget", async () => {
    vi.mocked(getProviderBudget).mockResolvedValue([
      {
        providerId: "litellm",
        rows: [
          {
            level: "key",
            entitled: true,
            label: null,
            spend: 12.99,
            maxBudget: null,
            remaining: null,
            budgetResetAt: null,
          },
          {
            level: "team",
            entitled: true,
            label: "Family",
            spend: 112.5,
            maxBudget: 100,
            remaining: -12.5,
            budgetResetAt: null,
          },
        ],
      },
    ]);

    render(<ProviderBudgetChip providerId="litellm" providerName="RIP Tokens" />);

    expect((await screen.findByTestId("provider-budget")).textContent).toBe("0%");
    fireEvent.focus(screen.getByTestId("provider-budget-bar"));
    expect(
      (await screen.findAllByText("$12.50 over the shared team budget")).length,
    ).toBeGreaterThan(0);
  });

  it("shows dollar spend when maxBudget is unlimited", async () => {
    vi.mocked(getProviderBudget).mockResolvedValue([
      {
        providerId: "litellm",
        rows: [
          {
            level: "key",
            entitled: true,
            label: null,
            spend: 3.86,
            maxBudget: null,
            remaining: null,
            budgetResetAt: null,
          },
        ],
      },
    ]);

    render(<ProviderBudgetChip providerId="litellm" providerName="LiteLLM" />);

    const value = await screen.findByTestId("provider-budget");
    expect(value.textContent).toBe("$3.86");
  });
});

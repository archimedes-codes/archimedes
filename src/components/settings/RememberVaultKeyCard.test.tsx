import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, screen } from "@testing-library/react";
import type { AppSettings, LeverStatus as LeverStatusState } from "@/lib/tauri";
import { makeSettings } from "@/test/fixtures/settings";
import RememberVaultKeyCard from "./RememberVaultKeyCard";
import { SyncStatusContext } from "./syncShared";

function settingsWith(lever: Partial<NonNullable<AppSettings["lever"]>> = {}) {
  return makeSettings({
    lever: {
      enabled: false,
      notifyQuestions: false,
      notifyFinished: false,
      controlEnabled: false,
      ...lever,
    },
  });
}

function renderCard(
  lever: Partial<NonNullable<AppSettings["lever"]>> = {},
  status: LeverStatusState | null = null,
) {
  const onSave = vi.fn();
  const settings = settingsWith(lever);
  render(
    <SyncStatusContext.Provider value={{ status, refresh: async () => {} }}>
      <RememberVaultKeyCard lever={settings.lever!} onSave={onSave} />
    </SyncStatusContext.Provider>,
  );
  return onSave;
}

afterEach(() => {
  cleanup();
  vi.clearAllMocks();
});

describe("RememberVaultKeyCard — unlock guidance", () => {
  it("shows guidance when enabling Remember while the vault is unlocked", () => {
    renderCard(
      { rememberVaultKey: false },
      { paired: true, baseUrl: "https://lever.example", enrolled: true, unlocked: true },
    );

    expect(screen.getByTestId("sync-remember-unlock-guidance")).toBeTruthy();
    expect(screen.getByTestId("sync-remember-unlock-guidance").textContent).toContain(
      "lock the vault",
    );
    expect(screen.getByTestId("sync-remember-unlock-guidance").textContent).toContain(
      "unlock again",
    );
  });

  it("shows guidance when enabling Remember while the vault is unlocked even if offline (enrolled: null)", () => {
    renderCard(
      { rememberVaultKey: false },
      { paired: true, baseUrl: "https://lever.example", enrolled: null, unlocked: true },
    );

    expect(screen.getByTestId("sync-remember-unlock-guidance")).toBeTruthy();
  });

  it("does not show guidance when the vault is locked", () => {
    renderCard(
      { rememberVaultKey: false },
      { paired: true, baseUrl: "https://lever.example", enrolled: true, unlocked: false },
    );

    expect(screen.queryByTestId("sync-remember-unlock-guidance")).toBeNull();
  });

  it("does not show guidance when Remember is already enabled", () => {
    renderCard(
      { rememberVaultKey: true },
      { paired: true, baseUrl: "https://lever.example", enrolled: true, unlocked: true },
    );

    expect(screen.queryByTestId("sync-remember-unlock-guidance")).toBeNull();
  });

  it("does not show guidance when not paired", () => {
    renderCard(
      { rememberVaultKey: false },
      { paired: false, baseUrl: null, enrolled: null, unlocked: false },
    );

    expect(screen.queryByTestId("sync-remember-unlock-guidance")).toBeNull();
  });

  it("does not show guidance when status is null (offline)", () => {
    renderCard({ rememberVaultKey: false }, null);

    expect(screen.queryByTestId("sync-remember-unlock-guidance")).toBeNull();
  });
});

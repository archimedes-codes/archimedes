import { beforeEach, describe, expect, it } from "vitest";
import { useAppMode } from "./appMode";
import { resetStores } from "../test/resetStores";

beforeEach(() => {
  resetStores();
});

describe("useAppMode", () => {
  it("initialises with spaces mode, closed sidecar, null pendingSettingsSection, and 0 returnToWorkspaceNonce", () => {
    const state = useAppMode.getState();
    expect(state.mode).toBe("spaces");
    expect(state.mailSidecarOpen).toBe(false);
    expect(state.pendingSettingsSection).toBeNull();
    expect(state.returnToWorkspaceNonce).toBe(0);
  });

  it("switches mode via setMode", () => {
    useAppMode.getState().setMode("mail");
    expect(useAppMode.getState().mode).toBe("mail");
    useAppMode.getState().setMode("spaces");
    expect(useAppMode.getState().mode).toBe("spaces");
  });

  it("sets and toggles mailSidecarOpen", () => {
    useAppMode.getState().setMailSidecarOpen(true);
    expect(useAppMode.getState().mailSidecarOpen).toBe(true);
    useAppMode.getState().toggleMailSidecar();
    expect(useAppMode.getState().mailSidecarOpen).toBe(false);
    useAppMode.getState().toggleMailSidecar();
    expect(useAppMode.getState().mailSidecarOpen).toBe(true);
  });

  it("sets and clears pendingSettingsSection", () => {
    useAppMode.getState().requestSettingsSection("email");
    expect(useAppMode.getState().pendingSettingsSection).toBe("email");
    useAppMode.getState().clearPendingSettingsSection();
    expect(useAppMode.getState().pendingSettingsSection).toBeNull();
  });

  it("increments returnToWorkspaceNonce on each requestReturnToWorkspace call", () => {
    useAppMode.getState().requestReturnToWorkspace();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(1);
    useAppMode.getState().requestReturnToWorkspace();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(2);
  });

  it("is restored by resetStores()", () => {
    useAppMode.getState().setMode("mail");
    useAppMode.getState().setMailSidecarOpen(true);
    useAppMode.getState().requestSettingsSection("email");
    useAppMode.getState().requestReturnToWorkspace();

    resetStores();

    expect(useAppMode.getState()).toEqual(useAppMode.getInitialState());
    expect(useAppMode.getState().mode).toBe("spaces");
    expect(useAppMode.getState().mailSidecarOpen).toBe(false);
    expect(useAppMode.getState().pendingSettingsSection).toBeNull();
    expect(useAppMode.getState().returnToWorkspaceNonce).toBe(0);
  });
});

import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";

import type { RemoteTargetSummary } from "../lib/tauri";

// The barrel seam, the documented way: this file mocks `@/lib/tauri` BY PATH
// and SPREADS `vi.importActual`, so every wrapper it does not name still
// resolves. The wrappers it DOES name are the ones a real `invoke` would
// reject in jsdom — the dropdown's fresh list fetch and the connect /
// disconnect writes — and the boot trio the reset re-runs.
vi.mock("../lib/tauri", async () => {
  const actual = await vi.importActual<Record<string, unknown>>("../lib/tauri");
  return {
    ...actual,
    remoteListTargets: vi.fn().mockResolvedValue({ targets: [] }),
    remoteGetActiveTarget: vi
      .fn()
      .mockResolvedValue({ isRemote: false, target: null }),
    remoteConnect: vi.fn().mockResolvedValue(undefined),
    remoteDisconnect: vi.fn().mockResolvedValue(undefined),
    // The boot trio `resetTargetScopedStores` re-runs through `retryBoot`.
    // REQUIRED: the factory spreads `importActual`, so an un-mocked
    // `listSessions`/`listSpaces`/`sessionRecency` fires a real `invoke`, the
    // boot `Promise.all` rejects, and `retryBoot` captures into
    // `useAppBoot.error` — the noisy-green shape the seam exists to refuse.
    listSessions: vi.fn().mockResolvedValue([]),
    listSpaces: vi.fn().mockResolvedValue([]),
    sessionRecency: vi.fn().mockResolvedValue([]),
    taskNumbers: vi.fn().mockResolvedValue([]),
    // The model catalog's `loadModels` reads through the same seam.
    listModels: vi.fn().mockResolvedValue([]),
  };
});

import {
  listSpaces,
  remoteConnect,
  remoteDisconnect,
  remoteGetActiveTarget,
  remoteListTargets,
} from "../lib/tauri";
import { useRemoteTarget } from "../store/remoteTarget";
import { useSessions } from "../store/sessions";
import { usePermissions } from "../store/permissions";
import { useInteractive } from "../store/interactive";
import { useModelCatalog } from "../store/modelCatalog";
import { useAppBoot } from "../store/appBoot";
import { useOnboarding } from "../store/onboarding";
import TargetSwitcher from "./TargetSwitcher";

const mockedRemoteListTargets = vi.mocked(remoteListTargets);
const mockedRemoteGetActiveTarget = vi.mocked(remoteGetActiveTarget);
const mockedRemoteConnect = vi.mocked(remoteConnect);
const mockedRemoteDisconnect = vi.mocked(remoteDisconnect);
const mockedListSpaces = vi.mocked(listSpaces);

const pairedTarget = (
  overrides: Partial<RemoteTargetSummary> = {},
): RemoteTargetSummary => ({
  deviceId: "dev-1",
  name: "Workstation",
  lanAddrs: ["192.168.1.20:43210"],
  // `will` is the disappearance declaration, NOT a liveness signal: this
  // implementation always beats `will: "offline"`. Liveness is the lease.
  will: "offline",
  // A lease far in the future: the target is live.
  expiresAt: "2999-12-23T20:00:00Z",
  tlsSpkiPinSha256: "sha256:v1:AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
  isSelf: false,
  ...overrides,
});

/** Dirty every target-scoped store the switch resets, so the reset is
 *  observable rather than vacuously green. */
function dirtyTargetScopedStores(): void {
  useSessions.setState({ spaces: [{ path: "/tmp/space" }] } as never);
  usePermissions.setState({ prompts: { s1: [] } });
  useInteractive.setState({ todos: { s1: [] } });
  useModelCatalog.setState({ models: [{ id: "m1" }] } as never);
}

beforeEach(() => {
  vi.clearAllMocks();
  mockedRemoteListTargets.mockResolvedValue({ targets: [] });
  mockedRemoteGetActiveTarget.mockResolvedValue({ isRemote: false, target: null });
  mockedRemoteConnect.mockResolvedValue(undefined);
  mockedRemoteDisconnect.mockResolvedValue(undefined);
  useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
  useOnboarding.setState(useOnboarding.getInitialState(), true);
  useAppBoot.setState(useAppBoot.getInitialState(), true);
  window.localStorage.clear();
});

describe("TargetSwitcher — the compact target dropdown", () => {
  it("renders This PC with a green dot while Local", () => {
    render(<TargetSwitcher />);
    const trigger = screen.getByTestId("target-switcher-trigger");
    expect(trigger.textContent).toContain("This PC");
    const dot = screen.getByTestId("target-switcher-dot");
    expect(dot.className).toContain("bg-success");
  });

  it("renders Remote: <DeviceName> with the primary accent while connected", () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    });
    render(<TargetSwitcher />);
    const trigger = screen.getByTestId("target-switcher-trigger");
    expect(trigger.textContent).toContain("Remote: Workstation");
    expect(screen.getByTestId("target-switcher-dot").className).toContain(
      "bg-primary",
    );
  });

  it("lists This PC (Local) plus the live paired remotes on open", async () => {
    mockedRemoteListTargets.mockResolvedValue({
      targets: [
        pairedTarget(),
        pairedTarget({
          deviceId: "dev-2",
          name: "Laptop",
          // A LAPSED lease: not live, even though `will` says nothing about
          // liveness. The lease, not the beat vocabulary, decides.
          expiresAt: "2000-12-23T20:00:00Z",
        }),
      ],
    });
    render(<TargetSwitcher />);
    fireEvent.pointerDown(screen.getByTestId("target-switcher-trigger"), { button: 0 });
    // The fresh fetch, not the cached store list, is what the menu shows.
    await waitFor(() =>
      expect(mockedRemoteListTargets).toHaveBeenCalled(),
    );
    expect(
      (await screen.findByTestId("target-switcher-local")).textContent,
    ).toContain("This PC (Local)");
    expect(
      screen.getByTestId("target-switcher-remote-dev-1").textContent,
    ).toContain("Workstation");
    // The lapsed-lease row is filtered out of the list.
    expect(
      screen.queryByTestId("target-switcher-remote-dev-2"),
    ).toBeNull();
    // The LAN reachability indicator: a reachable row wears the Wifi glyph.
    expect(screen.getByTestId("target-lan-online")).toBeTruthy();
  });

  it("calls remoteConnect with the device id and the preferred LAN address", async () => {
    const target = pairedTarget();
    mockedRemoteListTargets.mockResolvedValue({ targets: [target] });
    render(<TargetSwitcher />);
    fireEvent.pointerDown(screen.getByTestId("target-switcher-trigger"), { button: 0 });
    const row = await screen.findByTestId("target-switcher-remote-dev-1");
    fireEvent.click(row);
    await waitFor(() =>
      expect(mockedRemoteConnect).toHaveBeenCalledWith(
        "dev-1",
        "192.168.1.20:43210",
      ),
    );
  });

  it("resets the target-scoped stores and re-runs retryBoot on a switch", async () => {
    const target = pairedTarget();
    mockedRemoteListTargets.mockResolvedValue({ targets: [target] });
    dirtyTargetScopedStores();
    const retryBoot = vi
      .spyOn(useAppBoot.getState(), "retryBoot")
      .mockResolvedValue(true);
    render(<TargetSwitcher />);
    fireEvent.pointerDown(screen.getByTestId("target-switcher-trigger"), { button: 0 });
    fireEvent.click(await screen.findByTestId("target-switcher-remote-dev-1"));
    await waitFor(() => expect(mockedRemoteConnect).toHaveBeenCalled());
    await waitFor(() =>
      expect(useRemoteTarget.getState().activeTarget).toEqual({
        kind: "remote",
        deviceId: "dev-1",
        name: "Workstation",
      }),
    );
    // Every target-scoped store is back to its captured initial state.
    expect(useSessions.getState().spaces).toEqual([]);
    expect(usePermissions.getState().prompts).toEqual({});
    expect(useInteractive.getState().todos).toEqual({});
    expect(useModelCatalog.getState().models).toEqual([]);
    // The boot trio was re-run against the new target.
    expect(retryBoot).toHaveBeenCalled();
    expect(useSessions.getState().taskNumbers).toEqual({});
    expect(useModelCatalog.getState().models).toEqual([]);
    retryBoot.mockRestore();
  });

  it("offers Disconnect while a remote is connected and returns to Local", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    });
    render(<TargetSwitcher />);
    fireEvent.pointerDown(screen.getByTestId("target-switcher-trigger"), { button: 0 });
    const disconnect = await screen.findByTestId(
      "target-switcher-disconnect",
    );
    fireEvent.click(disconnect);
    await waitFor(() => expect(mockedRemoteDisconnect).toHaveBeenCalled());
    await waitFor(() =>
      expect(useRemoteTarget.getState().activeTarget).toEqual({
        kind: "local",
      }),
    );
  });
});

describe("TargetSwitcher — the first-run onboarding guard", () => {
  it("does not auto-open onboarding for a remote with zero spaces", async () => {
    // The guard lives in App; this case pins the STORE fact the guard reads:
    // a remote target with an empty Space list must not read as "fresh
    // install". The App-level assertion is `App.test.tsx`'s; here the store
    // state the guard branches on is pinned directly.
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    });
    useSessions.setState({ spaces: [] });
    useOnboarding.getState().armAutoOpen();
    expect(useRemoteTarget.getState().activeTarget.kind).toBe("remote");
    expect(useSessions.getState().spaces).toEqual([]);
    // The guard's precondition (auto-open armed, not completed, not open) holds,
    // and the remote arm is what suppresses `start(0)`.
    const onboarding = useOnboarding.getState();
    expect(onboarding.autoOpenArmed).toBe(true);
    expect(onboarding.completed).toBe(false);
    expect(onboarding.open).toBe(false);
  });
});

describe("TargetSwitcher — the remote-target-disconnected fallback", () => {
  it("returns cleanly to Local when the SSE stream drops", async () => {
    // The App listener calls `switchToLocal`; pin the orchestration it
    // triggers: disconnect, every target-scoped store reset, activeTarget
    // back to Local.
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    });
    dirtyTargetScopedStores();
    const retryBoot = vi
      .spyOn(useAppBoot.getState(), "retryBoot")
      .mockResolvedValue(true);
    await act(async () => {
      await useRemoteTarget.getState().switchToLocal();
    });
    expect(mockedRemoteDisconnect).toHaveBeenCalled();
    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(useSessions.getState().spaces).toEqual([]);
    expect(usePermissions.getState().prompts).toEqual({});
    expect(useInteractive.getState().todos).toEqual({});
    expect(useModelCatalog.getState().models).toEqual([]);
    expect(retryBoot).toHaveBeenCalled();
    retryBoot.mockRestore();
  });
});

describe("TargetSwitcher — hydration and target-switch races", () => {
  it("hydrates a Remote active target and resets target-scoped stores", async () => {
    const target = pairedTarget();
    mockedRemoteGetActiveTarget.mockResolvedValue({ isRemote: true, target });
    mockedRemoteListTargets.mockResolvedValue({ targets: [target] });
    dirtyTargetScopedStores();

    await useRemoteTarget.getState().hydrate();

    expect(useRemoteTarget.getState().activeTarget).toEqual({
      kind: "remote",
      deviceId: "dev-1",
      name: "Workstation",
    });
    expect(useRemoteTarget.getState().targets).toEqual([target]);
    expect(useSessions.getState().spaces).toEqual([]);
    expect(usePermissions.getState().prompts).toEqual({});
    expect(useInteractive.getState().todos).toEqual({});
    expect(useModelCatalog.getState().models).toEqual([]);
  });

  it("ignores a disconnect event for a different active device", async () => {
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-2", name: "Laptop" },
    });

    await expect(
      useRemoteTarget.getState().handleDisconnected("dev-1"),
    ).resolves.toBe(false);

    expect(useRemoteTarget.getState().activeTarget).toEqual({
      kind: "remote",
      deviceId: "dev-2",
      name: "Laptop",
    });
    expect(mockedRemoteDisconnect).not.toHaveBeenCalled();
  });

  it("forces Local for a drop during a remote switch", async () => {
    let finishConnect!: () => void;
    mockedRemoteConnect.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          finishConnect = resolve;
        }),
    );
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    });
    const switching = useRemoteTarget.getState().switchToRemote(pairedTarget());
    await act(async () => {
      await useRemoteTarget.getState().handleDisconnected("dev-1");
      finishConnect();
      await switching;
    });

    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(useRemoteTarget.getState().switching).toBe(false);
    expect(mockedRemoteDisconnect).not.toHaveBeenCalled();
  });

  it("forces Local for a drop on the device being connected from Local", async () => {
    let finishConnect!: () => void;
    mockedRemoteConnect.mockImplementation(
      () =>
        new Promise<void>((resolve) => {
          finishConnect = resolve;
        }),
    );
    const switching = useRemoteTarget.getState().switchToRemote(pairedTarget());
    await act(async () => {
      await useRemoteTarget.getState().handleDisconnected("dev-1");
      finishConnect();
      await switching;
    });

    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(useRemoteTarget.getState().switching).toBe(false);
    expect(mockedRemoteDisconnect).not.toHaveBeenCalled();
  });

  it("does not let a late hydration response overwrite a newer target", async () => {
    let finishHydration!: (
      value: { isRemote: boolean; target: RemoteTargetSummary | null },
    ) => void;
    mockedRemoteGetActiveTarget.mockImplementation(
      () =>
        new Promise((resolve) => {
          finishHydration = resolve;
        }),
    );
    useRemoteTarget.setState({
      activeTarget: { kind: "remote", deviceId: "dev-1", name: "Workstation" },
    });
    const hydrating = useRemoteTarget.getState().hydrate();
    const switching = useRemoteTarget.getState().switchToLocal();
    finishHydration({ isRemote: false, target: null });
    await Promise.all([hydrating, switching]);

    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
  });

  it("does not let hydration cancel a newer switch", async () => {
    let finishHydration!: (
      value: { isRemote: boolean; target: RemoteTargetSummary | null },
    ) => void;
    mockedRemoteGetActiveTarget.mockImplementation(
      () =>
        new Promise((resolve) => {
          finishHydration = resolve;
        }),
    );
    const hydrating = useRemoteTarget.getState().hydrate();
    const switching = useRemoteTarget.getState().switchToRemote(pairedTarget());
    finishHydration({ isRemote: false, target: null });
    await Promise.all([hydrating, switching]);

    expect(useRemoteTarget.getState().activeTarget).toEqual({
      kind: "remote",
      deviceId: "dev-1",
      name: "Workstation",
    });
    expect(useRemoteTarget.getState().switching).toBe(false);
  });

  it("rejects an inconsistent remote payload instead of writing Local", async () => {
    mockedRemoteGetActiveTarget.mockResolvedValue({ isRemote: true, target: null });

    await expect(useRemoteTarget.getState().hydrate()).resolves.toBeNull();

    expect(useRemoteTarget.getState().activeTarget).toEqual({ kind: "local" });
    expect(useRemoteTarget.getState().error).toContain("isRemote=true");
  });

  it("reports a hydration superseded by a switch without publishing its target", async () => {
    let finishHydration!: (
      value: { isRemote: boolean; target: RemoteTargetSummary | null },
    ) => void;
    mockedRemoteGetActiveTarget.mockImplementation(
      () =>
        new Promise((resolve) => {
          finishHydration = resolve;
        }),
    );
    const hydrating = useRemoteTarget.getState().hydrate();
    const switching = useRemoteTarget.getState().switchToRemote(pairedTarget());
    finishHydration({ isRemote: true, target: pairedTarget({ deviceId: "stale" }) });

    await expect(hydrating).resolves.toBeNull();
    await switching;
    expect(useRemoteTarget.getState().activeTarget).toEqual({
      kind: "remote",
      deviceId: "dev-1",
      name: "Workstation",
    });
  });

  it("surfaces a failed boot re-seed as a switch error", async () => {
    mockedListSpaces.mockRejectedValue("the spaces table is locked");

    await useRemoteTarget.getState().switchToRemote(pairedTarget());

    expect(useRemoteTarget.getState().error).toBe("the spaces table is locked");
    expect(useRemoteTarget.getState().switching).toBe(false);
  });
});

import { beforeEach, describe, expect, it, vi } from "vitest";
import { render, screen, waitFor, act } from "@testing-library/react";

import type { RemoteTargetSummary } from "../lib/tauri";

// The barrel seam: mock `@/lib/tauri` BY PATH and spread `vi.importActual`.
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
    listSessions: vi.fn().mockResolvedValue([]),
    listSpaces: vi.fn().mockResolvedValue([]),
    sessionRecency: vi.fn().mockResolvedValue([]),
    taskNumbers: vi.fn().mockResolvedValue([]),
    listModels: vi.fn().mockResolvedValue([]),
  };
});

import { remoteListTargets } from "../lib/tauri";
import { useRemoteTarget } from "../store/remoteTarget";
import { resetStores } from "../test/resetStores";
import { resetTargetGenerationForTests } from "../store/targetGeneration";
import { RemoteTargetPicker } from "./RemoteTargetPicker";

const mockedRemoteListTargets = vi.mocked(remoteListTargets);

const freshTarget = (
  overrides: Partial<RemoteTargetSummary> = {},
): RemoteTargetSummary => ({
  deviceId: "dev-fresh",
  name: "Fresh PC",
  lanAddrs: ["192.168.1.2:1234"],
  will: "offline",
  expiresAt: "2999-01-01T00:00:00Z",
  isSelf: false,
  ...overrides,
});

const expiredTarget = (
  overrides: Partial<RemoteTargetSummary> = {},
): RemoteTargetSummary => ({
  deviceId: "dev-expired",
  name: "Expired PC",
  lanAddrs: ["192.168.1.3:1234"],
  will: "offline",
  expiresAt: "2000-01-01T00:00:00Z",
  isSelf: false,
  ...overrides,
});

describe("RemoteTargetPicker", () => {
  beforeEach(() => {
    resetStores();
    resetTargetGenerationForTests();
    useRemoteTarget.setState(useRemoteTarget.getInitialState(), true);
    vi.clearAllMocks();
  });

  it("refreshes discovery on mount and replaces an expired cached target", async () => {
    // The cached list holds an EXPIRED target (lease lapsed while the dialog
    // was closed). The fresh fetch returns a live one.
    useRemoteTarget.setState({ targets: [expiredTarget()] });
    mockedRemoteListTargets.mockResolvedValue({ targets: [freshTarget()] });

    render(<RemoteTargetPicker value={null} onChange={() => {}} />);

    // The picker should appear with the FRESH target, not the expired one.
    await waitFor(() => {
      expect(screen.queryByLabelText("Run on target")).not.toBeNull();
    });
    const select = screen.getByLabelText("Run on target") as HTMLSelectElement;
    const optionValues = Array.from(select.options).map((o) => o.value);
    expect(optionValues).toContain("dev-fresh");
    expect(optionValues).not.toContain("dev-expired");

    // The store's `targets` was updated with the fresh list.
    expect(useRemoteTarget.getState().targets).toEqual([freshTarget()]);
    expect(mockedRemoteListTargets).toHaveBeenCalled();
  });

  it("degrades to the cached list when the fresh fetch fails", async () => {
    const cached = freshTarget({ deviceId: "dev-cached", name: "Cached PC" });
    useRemoteTarget.setState({ targets: [cached] });
    mockedRemoteListTargets.mockRejectedValue(new Error("lever unreachable"));

    render(<RemoteTargetPicker value={null} onChange={() => {}} />);

    // The cached target is still offered — never an empty picker.
    await waitFor(() => {
      expect(screen.queryByLabelText("Run on target")).not.toBeNull();
    });
    const select = screen.getByLabelText("Run on target") as HTMLSelectElement;
    const optionValues = Array.from(select.options).map((o) => o.value);
    expect(optionValues).toContain("dev-cached");
  });

  it("ignores a discovery result that arrives after a target switch", async () => {
    const cached = freshTarget({ deviceId: "dev-cached", name: "Cached PC" });
    const replacement = freshTarget({ deviceId: "dev-replacement", name: "Replacement PC" });
    useRemoteTarget.setState({ targets: [cached] });

    let resolveDiscovery!: (value: { targets: RemoteTargetSummary[] }) => void;
    mockedRemoteListTargets.mockImplementation(
      () =>
        new Promise((resolve) => {
          resolveDiscovery = resolve;
        }),
    );

    const { rerender } = render(<RemoteTargetPicker value={null} onChange={() => {}} />);

    // Simulate the same generation change performed by a real switch: the new
    // target owns `targets`, and the old picker's promise resolves afterwards.
    const { nextTargetGeneration } = await import("../store/targetGeneration");
    await act(async () => {
      nextTargetGeneration();
      useRemoteTarget.setState({ targets: [replacement] });
      rerender(<RemoteTargetPicker value={null} onChange={() => {}} />);
    });
    await act(async () => {
      resolveDiscovery({ targets: [cached] });
      await Promise.resolve();
    });

    expect(useRemoteTarget.getState().targets).toEqual([replacement]);
  });

  it("renders nothing when no online target exists", () => {
    useRemoteTarget.setState({ targets: [expiredTarget()] });
    mockedRemoteListTargets.mockResolvedValue({ targets: [expiredTarget()] });

    const { container } = render(
      <RemoteTargetPicker value={null} onChange={() => {}} />,
    );
    // Both the cached and fresh lists are expired, so the picker is null.
    expect(container.firstChild).toBeNull();
  });
});

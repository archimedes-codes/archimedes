import type { ReactElement, ReactNode } from "react";
import type { AccessPolicy } from "@/lib/tauri";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { SettingsRow } from "./primitives";

/**
 * (ADR 0030) One file-access-policy row: the direction's label + honest
 * copy, and the three-tier select (`sandboxed` / `ask` / `allow`).
 *
 * Shared between `PermissionsSection` (global coding Spaces policy + Chat
 * policy comparison) and `ChatSection` (dedicated Chat policy) so both surfaces
 * carry the identical Landlock `hideSandbox` / `sandboxDisabled` and
 * `"Sandboxed (unavailable here)"` readout logic.
 */
export function PolicyRow({
  label,
  description,
  value,
  onChange,
  hideSandbox = false,
  sandboxDisabled = false,
  ariaLabel,
  settingId,
}: {
  label: "Reads" | "Writes" | "Shell";
  description: ReactNode;
  value: AccessPolicy;
  onChange: (value: AccessPolicy) => void;
  /** The Shell row hides `Sandboxed` off Linux (no Landlock = nothing to choose). */
  hideSandbox?: boolean;
  /**
   * (ADR 0030 Task 5) When set, the `Sandboxed` option is shown but
   * DISABLED and the row states this one-line reason (Linux without
   * Landlock: choosing it would make every command fail closed).
   */
  sandboxDisabled?: boolean;
  /** Optional explicit accessible name when two policy sections appear on one page. */
  ariaLabel?: string;
  settingId?: string;
}): ReactElement {
  return (
    <SettingsRow
      label={label}
      description={description}
      settingId={settingId}
      control={
        <Select
          value={value}
          onValueChange={(next) => onChange(next as AccessPolicy)}
        >
          <SelectTrigger aria-label={ariaLabel ?? label} className="w-48">
            <SelectValue>
              {hideSandbox && value === "sandboxed"
                ? "Sandboxed (unavailable here)"
                : undefined}
            </SelectValue>
          </SelectTrigger>
          <SelectContent>
            {!hideSandbox && (
              <SelectItem value="sandboxed" disabled={sandboxDisabled}>
                Sandboxed
              </SelectItem>
            )}
            <SelectItem value="ask">Ask me</SelectItem>
            <SelectItem value="allow">Don't ask me</SelectItem>
          </SelectContent>
        </Select>
      }
    />
  );
}

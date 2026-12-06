import type { ReactElement } from "react";
import type { AppSettings, ModelDto } from "@/lib/tauri";
import ModelPicker from "@/components/ModelPicker";
import { modelItemsFromCatalog } from "@/components/ModelPickerDialog";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@/components/ui/select";
import { Button } from "@/components/ui/button";
import { Switch } from "@/components/ui/switch";
import { alertSoundUrl, playAlertCue } from "@/lib/alertSound";
import { SettingsDataRow, SettingsGroupCard, SettingsRow } from "./primitives";

/** The General section's props (every piece of state stays in `SettingsPage`). */
interface GeneralSectionProps {
  settings: AppSettings | null;
  models: ModelDto[];
  /** The native harness's tool names (the enabled-tools checkbox list). */
  tools: string[];
  /** The immediate-save pattern. */
  onSave: (patch: Partial<AppSettings>) => void;
  /** Toggle one tool in the enabled-tools list (immediate save). */
  onToggleTool: (name: string) => void;
  /** Re-trigger the guided onboarding flow from Step 1. */
  onRunOnboarding?: () => void;
}

/**
 * The delay options the attention-alert select offers, in SECONDS (the wire
 * unit — the `s` suffix is UI-only). 15 is the backend default
 * (`default_attention_delay_secs`); the others bracket it. Deliberately NOT a
 * union type: a hand-edited `settings.json` is a real producer and there is no
 * clamping layer, so a value outside this list is a value the UI must still
 * display (see the `SelectValue` children below).
 */
const ATTENTION_DELAYS: number[] = [5, 15, 30, 60];

/** The three modes the Primary mode select can hold, in the order the rows lists them. */
const PRIMARY_MODES = ["spaces", "mail", "chat"] as const;

/**
 * The no-clamping rule, expressed as a RENDER/SAVE clamp rather than a
 * correction: a hand-edited `settings.json` is a real producer and the backend
 * reads `primaryMode` VERBATIM, so a value outside the three must not fail the
 * load. What it does is make the control show what the app will actually DO
 * (`modeForLaunch` treats anything outside the three as Spaces) instead of
 * Radix's empty placeholder, and it keeps a click from saving a value nothing
 * can interpret.
 *
 * Widened from the `=== "mail" ? "mail" : "spaces"` ternary this row used to
 * carry, which was correct while two modes existed and would otherwise have
 * silently rewritten a saved `primaryMode: "chat"` back to Spaces the first time
 * the row was touched.
 */
function clampPrimaryMode(value: string): AppSettings["primaryMode"] {
  return (PRIMARY_MODES as readonly string[]).includes(value)
    ? (value as AppSettings["primaryMode"])
    : "spaces";
}

/** The dropdown's options, in display order. Deliberately NOT a union type: a hand-edited
 *  `settings.json` is a real producer and there is no clamping layer, so an id outside this list
 *  must still render as stored (see the `SelectValue` children, and `ATTENTION_DELAYS` above). */
const ALERT_SOUNDS: { value: string; label: string }[] = [
  { value: "system", label: "System default" },
  { value: "none", label: "None" },
  { value: "pop", label: "Message pop" },
  { value: "chime", label: "Chime" },
  { value: "alert", label: "Alert" },
];

/** The General section: the MCP mention toggle / session naming / attention alerts / tools. */
export default function GeneralSection({
  settings,
  models,
  tools,
  onSave,
  onToggleTool,
  onRunOnboarding,
}: GeneralSectionProps): ReactElement | null {
  if (settings === null) return null;
  return (
    <div className="space-y-3">
    <SettingsGroupCard>
      {/* The `#` MCP-mention trigger (ADR 0031's follow-up). OFF by default,
          and the copy says WHY: `#` is the one prefix that collides with the
          text a coding user pastes, so an accidental mention is the failure
          mode here rather than a missing feature. It gates the TRIGGER only —
          a message already sent with a `#` mention keeps rendering its chip. */}
      <SettingsRow
        label="Mention MCP servers with #"
        description="Type # to name an MCP server in a message. # collides with pasted text such as #include or an issue number #123, so it is off by default: an accidental mention can fire whenever a server shares such a name. The $ and @ mentions are always on."
        control={
          <Switch
            checked={settings.mcpMentionsEnabled}
            aria-label="Mention MCP servers with #"
            onCheckedChange={(checked) =>
              onSave({ mcpMentionsEnabled: checked })
            }
          />
        }
      />
      {/* Session naming (the port of pi's `/archimedes` naming controls):
          the master switch, then the model the title request uses. The
          copy carries the once-only rule — naming NEVER overwrites a name
          a session already has, so turning it back on cannot relabel an
          existing session. `sessionNamingReasoning` stays JSON-only by
          decision (pi keeps it JSON-only too). */}
      <SettingsRow
        label="Name sessions automatically"
        description="A short model-written name for each session after its first exchange. A session keeps the name it already has — naming never overwrites one."
        control={
          <Switch
            checked={settings.sessionNamingEnabled}
            aria-label="Name sessions automatically"
            onCheckedChange={(checked) =>
              onSave({ sessionNamingEnabled: checked })
            }
          />
        }
      />
      <SettingsRow
        label="Session naming model"
        description="Model used to write session titles (the session's own model when unset)"
        control={
          // The SHARED `ModelPicker` again (the "Default model" row's
          // shape): the same catalog derivation + the unset row, whose
          // value `""` saves `sessionNamingModel: null` (= the session's
          // own model). The `placeholder` repeats that row's name because
          // an unset picker renders the PLACEHOLDER, not the matched item
          // (`ModelPicker` short-circuits on `value === ""`) — without it
          // the trigger would be an empty box. `label` is the trigger's
          // accessible name (the component sets `aria-label={label}`).
          <ModelPicker
            label="Session naming model"
            value={settings.sessionNamingModel ?? ""}
            placeholder="Session's own model"
            items={[
              ...modelItemsFromCatalog(
                models.map((model) => `${model.provider}/${model.id}`),
                settings.providers,
              ),
              { value: "", name: "Session's own model" },
            ]}
            onSelect={(value) =>
              onSave({ sessionNamingModel: value === "" ? null : value })
            }
          />
        }
      />
      {/* The attention alerts (ADR 0038/0039): the OS notification raised when
          a session has been paused on you — a run that finished, or a gate
          awaiting an answer — for longer than the delay below. The copy states
          the two suppressions, because they are the feature: nothing fires
          while you are in the window, and any keystroke, click or scroll
          cancels a pending alert. Per-trigger toggles are deliberately absent
          (one switch, app-wide). */}
      <SettingsRow
        label="Alert when the app is waiting on you"
        description="An alert when a session has been waiting on you — finished, or needing an answer — for longer than the delay below. Nothing is sent while this window is focused, and typing, clicking or scrolling here cancels a pending alert."
        control={
          <Switch
            checked={settings.attentionAlertsEnabled}
            aria-label="Alert when the app is waiting on you"
            onCheckedChange={(checked) =>
              onSave({ attentionAlertsEnabled: checked })
            }
          />
        }
      />
      <SettingsRow
        label="Delay before alerting"
        description="How long a session must be waiting on you before the alert goes out. The delay is read when a countdown starts, so changing it does not re-time one already running."
        control={
          <Select
            value={`${settings.attentionAlertDelaySecs}s`}
            onValueChange={(value) =>
              onSave({
                attentionAlertDelaySecs: Number(value.replace("s", "")),
              })
            }
          >
            <SelectTrigger aria-label="Delay before alerting" className="w-48">
              <SelectValue>
                {/* A hand-edited `settings.json` can hold a delay outside this
                    list (there is no clamping layer on purpose), and Radix
                    renders the PLACEHOLDER for a value with no matching item —
                    an empty control would misrepresent what is saved. Name the
                    stored value instead, exactly as `PolicyRow` does for a
                    `sandboxed` shell off Linux. The value is untouched. */}
                {ATTENTION_DELAYS.includes(settings.attentionAlertDelaySecs)
                  ? undefined
                  : `${settings.attentionAlertDelaySecs}s`}
              </SelectValue>
            </SelectTrigger>
            <SelectContent>
              {ATTENTION_DELAYS.map((secs) => (
                <SelectItem key={secs} value={`${secs}s`}>
                  {`${secs}s`}
                </SelectItem>
              ))}
            </SelectContent>
          </Select>
        }
      />
      {/* The alert's AUDIBLE cue (ADR 0133). The app plays the clip itself, and
          the copy says so: the notification server was deliberately told to be
          quiet, because an Attention alert can only fire while this window is
          UNFOCUSED — the user is looking elsewhere, so a silent banner is
          invisible by construction and the sound is the whole point of the event.
          The preview plays the SAME `/sounds/<id>.mp3` file an alert plays, which
          is why the row can honestly promise "the preview is the sound you will
          hear": both go through `lib/alertSound.ts`'s one preset map.

          `system` is the one option this app cannot honour — it means the
          notification server's own sound, which the app suppressed — so it
          previews nothing, and the button says `No sound to preview` rather than
          looking dead. `none` is an explicit silence and previews nothing for the
          same structural reason: `alertSoundUrl` has no entry for it. */}
      <SettingsRow
        label="Alert sound"
        description="The sound the app plays when an alert arrives, for the times you are not looking at this window. The app plays it itself rather than the system notification, so the cue arrives even when notifications are silent. Play preview plays the same file an alert plays."
        control={
          <div className="flex items-center gap-2">
            <Select
              value={settings.attentionAlertSound}
              onValueChange={(value) => {
                onSave({ attentionAlertSound: value });
                // The pick is HEARD at the moment it is made. Fire-and-forget:
                // a cue never blocks, and an id the map has no clip for plays
                // nothing without throwing (`playAlertCue` swallows it).
                playAlertCue(value);
              }}
            >
              <SelectTrigger aria-label="Alert sound" className="w-48">
                <SelectValue>
                  {/* The no-clamping rule, copied from the delay row above: a
                      hand-edited `settings.json` can hold an id this list never
                      heard of, and Radix would render the PLACEHOLDER for a value
                      with no matching item. Name the stored value instead — the
                      document stays untouched either way, and `lib/alertSound.ts`
                      is the only place that decides silence. */}
                  {ALERT_SOUNDS.some(
                    (s) => s.value === settings.attentionAlertSound,
                  )
                    ? undefined
                    : settings.attentionAlertSound}
                </SelectValue>
              </SelectTrigger>
              <SelectContent>
                {ALERT_SOUNDS.map((sound) => (
                  <SelectItem key={sound.value} value={sound.value}>
                    {sound.label}
                  </SelectItem>
                ))}
              </SelectContent>
            </Select>
            <Button
              type="button"
              variant="outline"
              onClick={() => playAlertCue(settings.attentionAlertSound)}
              // The one rule this button reads is the SAME lookup the cue player
              // uses, so "there is nothing to preview" can never disagree with
              // "pressing it does nothing".
              disabled={alertSoundUrl(settings.attentionAlertSound) === undefined}
            >
              {alertSoundUrl(settings.attentionAlertSound) === undefined
                ? "No sound to preview"
                : "Play preview"}
            </Button>
          </div>
        }
      />
      {/* Mail Mode's two controls (the mode switcher at the top of the sidebar).
          `mailModeEnabled` is a VISIBILITY switch, not a disable: the account,
          its credentials and every synced message are untouched, and turning it
          back on restores the button exactly as it was. The description says so
          because "turn off Mail" reads alarmingly like "delete Mail".
          It is the ONE gate on entering Mail Mode — the segment, the launch
          mode, and a Space's linked-mail handoff all consult it. */}
      <SettingsRow
        label="Show Mail in the mode switcher"
        description="Adds the Mail button to the mode switcher at the top of the sidebar. Accounts, messages and settings are untouched when this is off — it only hides the button, and turning it back on restores Mail exactly as it was."
        control={
          <Switch
            checked={settings.mailModeEnabled}
            aria-label="Show Mail in the mode switcher"
            onCheckedChange={(checked) => onSave({ mailModeEnabled: checked })}
          />
        }
      />
      {/* Chat Mode's switch — the Mail row's mirror image, deliberately placed
          beside it so the two OPTIONAL workspace modes read as the pair they are
          and the Primary mode select below them reads as the thing that orders
          them.

          The direction is the opposite of Mail's and the copy says why:
          `chatEnabled` is the backend's `default = "default_true"`. Mail is
          unusable without live JMAP credentials, so a button into an
          unconfigured feature is a trap and its switch ships off; Chat needs
          nothing (its workspace is created on first use, its allowlist is
          fixed), and a feature that ships switched off is a feature that did
          not ship. `src/test/fixtures/settings.ts` carries the same pair of
          defaults, so this row's prose and the fixture agree.

          Like Mail's, this is a VISIBILITY switch and not a disable — the
          description says so because "turn off Chat" reads alarmingly like
          "delete Chat". The sessions and their transcripts are untouched, and
          turning it back on restores the segment exactly as it was.

          It is also the ONE gate on entering Chat Mode, in the same sense the
          Mail row is for Mail: `ModeSwitcher` renders the segment from this
          flag and `App`'s content arm below it is reached only through that
          segment. What happens to the RUNNING mode when it is switched off from
          here is NOT this row's business — `modeForLaunch` /
          `modeAfterSettingsChange` (`src/store/appMode.ts`) hold that a
          DISABLED MODE BEATS a `primaryMode` that names it, and `App`'s effect
          applies that, so flipping this while Chat is primary moves the person
          to Spaces rather than stranding them in a mode whose button is gone.
          That is why this row saves ONLY `chatEnabled` and never rewrites
          `primaryMode`: the stored choice survives, and re-enabling Chat puts it
          back to work. */}
      <SettingsRow
        label="Show Chat in the mode switcher"
        description="Adds the Chat button to the mode switcher at the top of the sidebar. On by default, unlike Mail: Mail needs live JMAP credentials before its button is worth showing, and Chat needs nothing. Chat sessions and their transcripts are untouched when this is off — it only hides the button, and turning it back on restores Chat exactly as it was."
        control={
          <Switch
            checked={settings.chatEnabled}
            aria-label="Show Chat in the mode switcher"
            onCheckedChange={(checked) => onSave({ chatEnabled: checked })}
          />
        }
      />
      {/* Which mode is FIRST in the switcher and which one a launch OPENS in.
          Settings is always the LAST button and is deliberately not a choice
          here — it is not a workspace mode.
          Rendered while EITHER optional mode is enabled: with one mode there is
          nothing to order, so a row with a single choice would be a dead control
          implying the ordering still does something. The STORED value survives
          untouched, so hiding the row cannot reset the person's choice. */}
      {(settings.mailModeEnabled || settings.chatEnabled) && (
        <SettingsRow
          label="Primary mode"
          description="Which mode opens first and appears leftmost in the switcher. Settings always stays on the right."
          control={
            // The `Select` shape the "Delay before alerting" row uses, and the
            // same no-clamping rule: a hand-edited `primaryMode` is read
            // verbatim, so the value is rendered as stored and a value outside
            // the three known modes would otherwise render an empty trigger.
            // Anything outside those three behaves as Spaces — the direction
            // `modeForLaunch` takes.
            <Select
              value={clampPrimaryMode(settings.primaryMode)}
              onValueChange={(value) =>
                onSave({ primaryMode: clampPrimaryMode(value) })
              }
            >
              <SelectTrigger aria-label="Primary mode" className="w-48">
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="spaces">Spaces</SelectItem>
                <SelectItem value="mail">Mail</SelectItem>
                <SelectItem value="chat">Chat</SelectItem>
              </SelectContent>
            </Select>
          }
        />
      )}
      {/* The enabled-tools list (the tool filter — `[]` = all tools: "none
          checked" is a valid, meaningful state, it means all).
          AS OF ADR 0102 / issue #183 D2 this list is the COMPOSED set: the
          engine's 19 **Engine tool**s ++ this repo's 7 **Host tool**s (the board
          and artifact verbs), which is what `list_tools` now returns and what the
          engine composes onto a Session from `StartEnv.host_tools`. Before that
          commit it read only the crate's `tool_specs()`, so the seven host verbs
          were advertised to the model and invisible here — un-disableable through
          `enabledTools`. They are deliberately NOT visually grouped or badged: a
          Host tool is a first-class tool on every surface the engine owns, and a
          second class of row would be a UI feature with no design behind it.
          Task C8: this row hand-rolled the settings data-row shell WITHOUT
          `first:border-t-0`, which C2 recorded as the reason it was not a
          drop-in `SettingsDataRow`. Checked rather than assumed: this row is the
          card's LAST child (after three `PolicyRow`s and eight `SettingsRow`s),
          so `first:` (`:first-child`) could never match and the missing reset was
          inert. The primitive's shell is therefore identical here. */}
      <SettingsDataRow>
        <div className="text-ui-base font-medium text-foreground">
          Enabled tools
        </div>
        <div className="mt-1 text-ui-base leading-6 text-foreground-subtle">
          The tools new sessions start with — empty = all tools
        </div>
        {tools.length === 0 ? (
          <div className="mt-2 text-ui-sm text-foreground-subtlest">
            Loading…
          </div>
        ) : (
          <div className="mt-2 flex flex-wrap gap-x-4 gap-y-2">
            {tools.map((name) => (
              <label
                key={name}
                className="flex items-center gap-2 text-ui-base text-foreground"
              >
                <input
                  type="checkbox"
                  checked={settings.enabledTools.includes(name)}
                  aria-label={`Enable tool ${name}`}
                  onChange={() => onToggleTool(name)}
                />
                {name}
              </label>
            ))}
          </div>
        )}
      </SettingsDataRow>
    </SettingsGroupCard>
    {onRunOnboarding && (
      <SettingsGroupCard>
        <SettingsRow
          label="Onboarding"
          description="Re-run the guided setup flow to configure a provider, pick a theme, review the default workflow, install starter skills, and open a space."
          control={
            <Button
              type="button"
              variant="outline"
              onClick={onRunOnboarding}
            >
              Run onboarding
            </Button>
          }
        />
      </SettingsGroupCard>
    )}
    </div>
  );
}

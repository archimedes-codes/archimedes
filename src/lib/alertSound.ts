import { playAlertSound } from "./tauri";

/**
 * The Attention alert's cue player (ADR 0133) — no React.
 *
 * WHY THE APP PLAYS THE CLIP rather than the notification server: the alert is
 * delivered through the desktop notification server, which was told to be quiet
 * for this event, because the only moment an Attention alert can fire is while
 * the window is UNFOCUSED — the user is looking at something else, so a silent
 * banner is invisible by construction. A sound is the whole point of the event,
 * and the renderer is the half that knows which preset the person chose.
 *
 * The cue is the SAME file the Settings preview plays, and that honesty is the
 * reason the map below holds literal `/sounds/*.mp3` paths rather than building
 * one from the id: a preview that played a different asset than an alert would
 * make the setting a lie about what the user will hear.
 *
 * NOT re-exported from `lib/tauri.ts` — the `attentionFocusSignal.ts` precedent:
 * the barrel's whole job is the IPC seam, and a module that crosses no boundary
 * entering it would drag `tauriBarrel.test.ts`'s pinned API lists along for a
 * lookup table. Import it by path (`@/lib/alertSound`).
 */

/** The playable presets: the logical id → the asset served from `public/sounds/`. `system` and
 *  `none` are deliberately ABSENT — "absent" IS the no-clamping rule: a hand-edited
 *  `settings.json` holding `"Pop"`, `"pop "` or `"bell"` finds no entry and plays nothing, without
 *  the load failing and without a silent substitution. */
export const ALERT_SOUND_FILES: Record<string, string> = {
  pop: "/sounds/pop.mp3",
  chime: "/sounds/chime.mp3",
  mention: "/sounds/mention.mp3",
  alert: "/sounds/alert.mp3",
};

/** The asset for a preset id, or `undefined` for anything not shipped — the
 *  same lookup the preview button uses to decide it has nothing to preview.
 *
 *  The `hasOwnProperty` guard is load-bearing, not hygiene. The id arrives
 *  VERBATIM from `settings.json` (no validation on the whole path), so
 *  `{"attentionAlertSound": "constructor"}` is a real value, and a bare
 *  `ALERT_SOUND_FILES[id]` answers a key inherited from `Object.prototype` with
 *  a FUNCTION — truthy, so `playAlertCue` would build `new Audio("function
 *  Object() { [native code] }")` and, worse, `GeneralSection`'s
 *  `alertSoundUrl(...) === undefined` test would ENABLE the Preview button for a
 *  preset that has no sound, breaking the one promise that button makes: its
 *  enabled state and "pressing it does nothing" must never disagree.
 *  `Object.hasOwn` would read better but this project targets ES2020. */
export function alertSoundUrl(id: string): string | undefined {
  return Object.prototype.hasOwnProperty.call(ALERT_SOUND_FILES, id)
    ? ALERT_SOUND_FILES[id]
    : undefined;
}

/** Fire-and-forget. `factory` is injectable so tests can assert HTMLAudio
 *  behaviour synchronously without a decoder. In production (no `factory`),
 *  asks Rust first via `playAlertSound(id)`: on Linux, Rust plays the embedded
 *  MP3 via a host player (`pw-play`/`paplay`/etc.) and returns `true` so
 *  WebKitGTK never touches GStreamer `<audio>` (which aborts `WebKitWebProcess`
 *  inside AppImages); on Windows/macOS Rust returns `false` and this falls back
 *  to `new Audio(url).play()`. */
export function playAlertCue(
  id: string,
  factory?: (url: string) => HTMLAudioElement,
): void {
  const url = alertSoundUrl(id);
  // No entry: nothing to play, and nothing to substitute. Covers `system` (the
  // server's own sound, which we suppressed), `none`, and every id the map has
  // never heard of — a hand-edited file is a real producer.
  if (url === undefined) return;

  const playHtmlAudio = (): void => {
    try {
      const result = (factory ?? ((u: string) => new Audio(u)))(url).play();
      // `play()` returns a promise on every engine the app ships on, but a double
      // may return `undefined`, so the catch is attached only when there is something
      // to attach it to. `debug`, not `warn`: playback can legitimately be refused
      // (a platform that demands a gesture, a clipped asset), and a cue that fails
      // quietly is a cosmetic miss, not a client-side failure the user must read.
      if (result && typeof result.catch === "function") {
        result.catch((e) => console.debug("attention cue playback failed:", e));
      }
    } catch (e) {
      // A synchronous throw (no decoder, no `Audio` in the environment) is the
      // same cosmetic miss. It must not escape into the Tauri event callback or
      // the Settings click handler that calls this.
      console.debug("attention cue playback failed:", e);
    }
  };

  if (factory !== undefined) {
    playHtmlAudio();
    return;
  }

  void playAlertSound(id)
    .then((handledNatively) => {
      if (!handledNatively) playHtmlAudio();
    })
    .catch(() => {
      playHtmlAudio();
    });
}

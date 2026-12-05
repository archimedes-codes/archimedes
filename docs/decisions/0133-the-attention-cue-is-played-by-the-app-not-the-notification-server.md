---
status: accepted
date: 2026-12-05
superseded-by:
---

# The attention cue is played by the app, not by the notification server

An **Attention alert** exists only for a user who has left the window: ADR 0038 decided that the
alert is DROPPED — silently, one-shot, never retried — when the countdown expires while the window
holds focus. That decision has a consequence nobody priced at the time. The alert's only surface is
a banner on a screen the app has just established the user is not looking at, so an alert that makes
no sound announces nothing at all: the event is invisible in exactly the one situation it is written
for. Silence is not a cosmetic gap here, it is the feature failing closed.

So the app needs a sound, and the freedesktop design says the sound is the notification server's
job — you hand it a `sound-file` and it plays it. This ADR decides the opposite: **the app plays the
clip in its own webview, and the notification server is told to be quiet.** That inversion is
deliberate, it contradicts what the desktop spec's hint vocabulary suggests, and it is the reason
this file exists: without it the next reader will "fix" the absent `.sound()` call in
`src-tauri/src/attention/delivery/plugin.rs` or re-add a `sound-file` hint as an obvious omission.
It is neither. It is what the measurement below forced.

## The measurement that decided it

Measured on this box — `quickshell` 1.2 / DMS, `niri`, Wayland — watching
`dbus-monitor "interface='org.freedesktop.Notifications'"` to confirm each hint actually reached the
bus, and PulseAudio's sink inputs to see whether anything was actually audible:

| Send | Hint reached the bus | Audio stream |
|---|---|---|
| no hints | — | yes, ~310 ms |
| `suppress-sound:true` | yes | **none — silence** |
| `sound-file:` a 0.1 s WAV | yes | ~367 ms |
| `sound-file:` a 1.0 s WAV | yes | ~308 ms |
| `sound-file:` a 2.0 s WAV | yes | ~370 ms |
| `sound-file:` `/nope/x.wav` | yes | ~316 ms |
| `sound-name:bell` | yes | ~310 ms |

Read the second column with the third. Every hint arrives — this is not a serialisation bug and no
amount of fixing the payload would change it — and every one of them produces the SAME stream: a
length that does not track the file length, and a nonexistent path that sounds identical to a real
one. The server is playing its own fixed cue whatever we send, and on this box that cue is
`/usr/share/sounds/freedesktop/stereo/message.oga`, whose duration is 0.311 s — the ~310 ms in every
row. **`sound-file` and `sound-name` are ignored; only `suppress-sound` is honoured.**

That is a property of THIS server, and the sentence has to stay in the file. The Desktop
Notifications Specification deliberately leaves sound handling implementation-defined: it names the
hints and declines to say what a server must do with them. A server that honours `sound-file` is
conformant, and a server that ignores it is conformant. The same file therefore cannot be relied on
to make a sound on any given desktop, and a feature whose entire purpose is to reach someone who is
not looking cannot rest on which notification daemon happens to be running.

Two footnotes, both of which cost a probe run:

- **This box's `notify-send` rejects `str:` and wants `string:`.** A first probe run used `str:`
  throughout, sent nothing at all, and reported silence for every row — a false negative of the worst
  shape, because it looked like a finding about the server. Confirm the hint reached the bus before
  believing any row of a table like this one; that is why the middle column exists.
- **`notify-send`'s own stream is attributed `media.name = "quickshell"`,** not to `notify-send` and
  not to the app id — so attributing a stream to a sender by name does not work here, and the
  instrument for "did anything play" is the sink input, not its label.

## The decision

**The app plays the clip.** It is a frontend asset under `public/`, played with `new Audio()` in the
renderer. The clip and its `sounds/` directory arrive with the task that ships them, not with this
commit — `public/` holds only the icons at the time this file is written, which is why the path is
named by directory and not by a file that does not exist yet.

**The server is suppressed**, with `suppress-sound: true` on the `Notify` call for every preset id
except `"system"`. The arming carries the chosen preset id the same way it already carries the
`click_token` — as a value handed down by the renderer — and Rust derives exactly one fact from it:
suppress, or don't. It still reads no settings file and knows no Session vocabulary, so ADR 0039's
boundary holds.

**Omitting the hint is NOT the silent option.** No hint means "server default", which on this box is
audible and on another box may be anything. An explicit **None** in the Settings dropdown must
therefore mean `suppress-sound: true` and no clip — a different choice from an absent hint, and the
reason `"system"` is a preset id of its own rather than the absence of one. `"system"` is the only
row that sends no hint, and it is the only row whose sound is not this app's to guarantee.

**The cue rides a new `attention-alert-sound` event**, emitted from the transport after a
non-refused delivery — after an `Outcome::Accepted` or `Outcome::HandedOff`, never after a `Refused`
(ADR 0103 owns `Outcome` and what each variant is evidence of). The name joins `IPC_EVENTS` in
`src/lib/ipc/events.ts` beside `attentionAlertClicked`, and the listener wrapper joins
`listenAttentionAlertClicked` in `src/lib/tauri/events.ts`, so the one-name-per-owner rule that
module exists to enforce keeps holding.

## Why an event, and not just the renderer playing it

The renderer is where the sound would be easiest to play, and it cannot be the one to decide. The
focus drop happens **inside Rust, after the countdown expires**: the task `AttentionTimer::arm`
spawns in `src-tauri/src/attention.rs` does `if focus() { …log the drop…; return; }` BEFORE it ever
calls `deliver`. The renderer handed over a delay and some text and heard nothing since — ADR 0039
put the clock in Rust precisely because a renderer-side timer is throttled away on a hidden window,
and the protocol is one-way, so the renderer has no idea whether its armed alert survived, was
dropped for focus, or was displaced. It cannot decide when to make noise, because it does not know
whether there is anything to be noise about.

Playing the cue at ARM time is not a workaround, it is the one thing ADR 0038 exists to forbid: the
countdown was armed while the user was sitting in the window, so the cue sounds at the moment they
are demonstrably looking at the answer. The cue has to be triggered by the same event that produces
the banner, and only Rust knows when that is.

ADR 0040 is covered by the same choice, and it is worth naming because it is a bug avoided rather
than a feature gained: one alert at a time means a displaced countdown never delivers, so a cue tied
to delivery never sounds for a displaced alert either. A cue tied to arming would have had to
re-derive that ladder to know the same thing.

## Considered Options

- **`sound-file` with the clip in `bundle.resources`, or materialised into `app_data_dir`** (the
  shape the pre-implementation research proposed) — rejected on the measurement above: it is ignored
  on this box. And it has a second, independent defect. A `public/` asset has **no on-disk path at
  all** in a production build — Tauri v2 embeds the frontend in the binary and serves it over a
  custom protocol — so there is no path to put in the hint, and the "just materialise it at startup"
  fix buys a file write, a lifecycle, and a directory to clean up to obtain a path into a hint this
  server ignores. The trap is that `sound-file` appears to work under `tauri dev`, because Vite
  serves `public/` from real disk, and breaks in the thing that actually ships.
- **Per-platform sound-name mapping** — rejected. macOS bare names are undocumented for
  `NSUserNotification.soundName` (the documented values are `default` and a sound inside the app
  bundle's library) and macOS 14 reportedly renamed the system set — reported, and **not checked
  here**, because there is no macOS host in this repository. Windows is worse, and this part IS read
  off the pinned source (the pins are `src-tauri/Cargo.toml`, per ADR 0125's rule that an anchor names
  the crate and not its version): `notify-rust`'s `build_toast` (crate-relative `src/windows.rs`) maps
  the name through `winrt_notification::Sound::from_str(chosen_sound_name).ok()`; the names
  `tauri-winrt-notification` accepts are `Default`, `IM`, `Mail`, `Reminder`, `SMS` (plus the loopable
  `Alarm*`/`Call*` set), and anything else — `"Chime"` among them — is a parse error that `.ok()`
  turns into `None`, which its XML writer renders as `<audio silent="true"/>`. **Passing a nice sound
  name on Windows does not pick a different sound, it mutes the toast.**
- And the same reading shows **both non-Linux routes are already silent today**, which this decision
  does not change: the alert builder in `plugin.rs` never calls `.sound()`, so on macOS `notify-rust`
  passes `None` to `mac-notification-sys`'s `maybe_sound`, which writes `""` into the options
  dictionary, `notify.m`'s `if (options[@"sound"] && ![options[@"sound"] isEqualToString:@""])`
  guard fails, and `soundName` stays `nil` = no sound; on Windows the `None` from the bullet above
  lands on the same silent branch. This is a source reading of the pinned crates and was **never run
  on either platform** — there is no macOS host and no Windows desktop here.
- **A Rust audio decoder (`rodio`, `symphonia`, `cpal`)** — rejected: a new dependency, an audio
  device to open and error-handle on the delivery path, for three clips of ~13 KB each, duplicating a
  decoder the webview already ships and already runs for the app's own media.
- **A new Tauri command** (`play_attention_sound` or similar) — rejected: the delivery already knows
  it delivered, the renderer already has an attention listener, and a command would move
  `scripts/check-commands.sh`'s registered/consumed census for no gain. An event is the direction
  this data actually flows.

## Consequences

**macOS and Windows alerts are silent today and stay silent as notifications** — the cue is the only
sound either platform makes for an Attention alert, and it is the only one this app controls. The
paragraph above is a source reading, not a run: no check in this repository drives a macOS or a
Windows desktop, and that gap is recorded in
`docs/features/attention-alert-click-known-gaps.md` rather than closed here.

**The cue plays on a desktop whose notification server plays no sound at all.** That is the point,
not a side effect: the sound no longer depends on the daemon, its theme, its sound theme, or whether
it implements a hint the spec leaves optional.

**The renderer has to be alive for the cue to sound.** ADR 0039 already accepts the reload case (a
webview reload wipes the renderer's memory and runs no cleanup); this adds a second, sharper
instance, because a cue is a one-shot that cannot be replayed from a page that missed it. The
related open question is recorded, not resolved: `backgroundThrottling: "none"` is documented as
macOS/iOS-only (Linux/Windows/Android unsupported), and whether a native→webview event resumes a
suspended WebContent process on macOS 14+ is **unverified**. It belongs to the known-gaps file above,
next to the macOS thread question.

**The shipped format is MP3, not OGG**, because Ogg Vorbis is supported by Safari/WKWebView only
from 18.4 onward and macOS ships the system WebKit rather than one the app pins. MP3 is the format
every engine in scope decodes; picking the smaller file and losing the cue on macOS would be the
same mistake as trusting `sound-file`, one layer down.

## What may not be claimed

**No log line may say a sound played.** `Outcome` describes a SEND — `Accepted` (the server answered
with an id), `HandedOff` (the plugin's call returned), `Refused` (with its `Display`) — and whether a
cue reached anyone's ears is unknowable from the transport, on every platform, by construction. The
delivery line gains nothing about audio; the emit is a `let _ =` on a channel that has no
acknowledgement on the other end. A log line reading "sound played" would be the one sentence this
feature can never earn, and ADR 0103's discipline about what each variant is evidence of is what
keeps it out of the wording.

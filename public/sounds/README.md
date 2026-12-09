# Alert cues — provenance

Three audio cues the renderer (and on Linux, `src-tauri/src/attention/sound.rs`)
plays when an Attention alert fires. The window is by definition **unfocused**
when an Attention alert fires (that is what "attention" means here), so a silent
banner is invisible; these are the audible cue. They are served from
`public/sounds/` as part of `frontendDist` (and embedded via `include_bytes!`
for native Linux playback) — no `assetProtocol`, no resource directory, no
on-disk path.

**The source pack is CC0 1.0 Universal.** CC0 1.0 §2 waives rights "in any
current or future medium and for any number of copies… for any purpose
whatsoever", and **CC0 requires no attribution**. The `LICENSE-AUDIO` file in
the upstream repository was read in full on the day these files were added (see
the verbatim quotation below), and the transformations listed per file — gain,
re-encode — do not affect the licence claim in any way: they are
derivative-making on a work already dedicated to the public domain.

| Shipped file | Pack | Upstream path | Licence |
| --- | --- | --- | --- |
| `pop.mp3`     | `romainsimon/uisfx` (*minimal*) | `packages/uisfx/sounds/minimal/receive.mp3`      | CC0 1.0 |
| `chime.mp3`   | `romainsimon/uisfx` (*minimal*) | `packages/uisfx/sounds/minimal/notification.mp3` | CC0 1.0 |
| `mention.mp3` | `romainsimon/uisfx` (*minimal*) | `packages/uisfx/sounds/minimal/mention.mp3`      | CC0 1.0 |
| `alert.mp3`   | `romainsimon/uisfx` (*minimal*) | `packages/uisfx/sounds/minimal/warning.mp3`      | CC0 1.0 |

- **Upstream repository:** <https://github.com/romainsimon/uisfx>
- **Pinned commit:** `9950fe66f993a6660dab9c2651dcbcd899ffd83b`
- **Licence:** Creative Commons Zero (CC0 1.0) —
  <https://creativecommons.org/publicdomain/zero/1.0/legalcode>

---

## `pop.mp3`

- **Upstream path:** `packages/uisfx/sounds/minimal/receive.mp3`
  (upstream measured: 0.391 s, peak −8.2 dBFS)
- **Transformations applied:** gain `volume=6.4dB` (peak-matched to −1.8 dBFS),
  `-t 1.5` ceiling (not reached), re-encoded to MP3 (`libmp3lame`, `-q:a 3` ≈
  190 kbps VBR), 44.1 kHz
- **Measured output:** duration 0.391 s, `max_volume` −1.8 dBFS, 5 987 bytes,
  first three bytes `494433` (`ID3`)

## `chime.mp3`

- **Upstream path:** `packages/uisfx/sounds/minimal/notification.mp3`
  (upstream measured: 0.466 s, peak −7.9 dBFS)
- **Transformations applied:** gain `volume=6.1dB` (peak-matched to −1.8 dBFS),
  `-t 1.5` ceiling (not reached), re-encoded to MP3 (`libmp3lame`, `-q:a 3` ≈
  190 kbps VBR), 44.1 kHz
- **Measured output:** duration 0.466 s, `max_volume` −1.8 dBFS, 4 134 bytes,
  first three bytes `494433` (`ID3`)

## `mention.mp3`

- **Upstream path:** `packages/uisfx/sounds/minimal/mention.mp3`
  (upstream measured: 0.524 s, peak −7.9 dBFS)
- **Transformations applied:** gain `volume=6.1dB` (peak-matched to −1.8 dBFS),
  `-t 1.5` ceiling (not reached), re-encoded to MP3 (`libmp3lame`, `-q:a 3` ≈
  190 kbps VBR), 44.1 kHz
- **Measured output:** duration 0.524 s, `max_volume` −1.8 dBFS, 4 678 bytes,
  first three bytes `494433` (`ID3`)

## `alert.mp3`

- **Upstream path:** `packages/uisfx/sounds/minimal/warning.mp3`
  (upstream measured: 0.536 s, peak −7.9 dBFS)
- **Transformations applied:** gain `volume=6.1dB` (peak-matched to −1.8 dBFS),
  `-t 1.5` ceiling (not reached), re-encoded to MP3 (`libmp3lame`, `-q:a 3` ≈
  190 kbps VBR), 44.1 kHz
- **Measured output:** duration 0.536 s, `max_volume` −1.8 dBFS, 4 027 bytes,
  first three bytes `494433` (`ID3`)

---

## Licence string, read verbatim from upstream

From `LICENSE-AUDIO` at `romainsimon/uisfx` commit
`9950fe66f993a6660dab9c2651dcbcd899ffd83b`:

```
UI SFX audio assets are dedicated to the public domain under the Creative
Commons CC0 1.0 Universal Public Domain Dedication.

To the extent possible under law, Yuki Capital has waived all copyright and
related or neighboring rights to the procedurally generated audio files in
`packages/uisfx/sounds`.

You may copy, modify, distribute, and use these files, including for commercial
purposes, without asking permission. Attribution is appreciated but not
required.

This dedication does not apply to files under `.generated`, including any
provider-backed research or evaluation output.

Legal code: https://creativecommons.org/publicdomain/zero/1.0/legalcode
SPDX identifier: CC0-1.0
```

## Why MP3 and not Ogg

Ogg Vorbis decodes in Safari/WKWebView only from 18.04 / 18.4 onward, and macOS
ships system WebKit, so an `.ogg` cue would be **silently unplayable on older
macOS**. MP3 decodes in Chromium, in WebKitGTK (via `gst-libav` / `mpg123`),
and in WebKit/Safari. The three outputs carry an `ID3` header (`494433`), which
is one of the magic bytes Tauri's embedded-frontend asset sniffer recognises as
audio — alongside `fffb` / `fff3` / `fff2` — rather than falling back to
`text/html`, which would break playback in a packaged build.

## Deliberately not shipped

- **`mixkit-message-pop-alert-2354.mp3`** cannot ship: Mixkit's terms forbid
  redistributing the Item "on its own, as stock, **in a tool or template, or
  with source files**".
- **`juntos-607.mp3`** is unidentified and ships nowhere.
- **Pixabay** was rejected as a source: its terms §5 forbid distributing Content
  "on a Standalone basis… as an image, audio… digital file".
- **"You succeeded" / correct-answer tones are excluded on purpose**: this cue
  fires when a Session is *waiting on you*, not when something finished well.

## Swapping a cue

A cue that "sounds wrong" is a one-file swap, not a licence question. Re-encode
with the recipe above (`-t 1.5` ceiling, gain computed from
`ffmpeg -i SRC -af volumedetect -f null -`, `-ar 44100 -c:a libmp3lame -q:a 3`)
and keep the output peak between −2.0 and −1.0 dBFS so the roster stays
level-matched — a loud cue beside a quiet one reads as a bug.

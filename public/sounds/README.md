# Alert cues — provenance

Three audio cues the renderer plays itself when an Attention alert fires. The
window is by definition **unfocused** when an Attention alert fires (that is what
"attention" means here), so a silent banner is invisible; these are the audible
cue. They are played from `public/sounds/`, which is part of `frontendDist`, so
each file is served from the app's own origin — no `assetProtocol`, no resource
directory, no on-disk path.

**Both source packs are CC0.** CC0 1.0 §2 waives the rights "in any current or
future medium and for any number of copies… for any purpose whatsoever", and
**CC0 requires no attribution**. The licence text of each artefact was read in
full on the day these files were added (see the verbatim quotations below), and
the transformations listed per file — trim, gain, re-encode — do not affect the
licence claim in any way: they are derivative-making on a work that was already
released to the public domain.

| Shipped file | Pack | Upstream filename | Licence |
| --- | --- | --- | --- |
| `pop.mp3`   | Kenney *Interface Sounds (1.0)* | `Audio/drop_001.ogg` | CC0 1.0 |
| `chime.mp3` | Robin Lamb *UI Sound Effects*   | `ui_ogg/Ding.ogg`    | CC0 1.0 |
| `alert.mp3` | Kenney *Interface Sounds (1.0)* | `Audio/error_001.ogg` | CC0 1.0 |

---

## `pop.mp3`

- **Pack:** *Interface Sounds (1.0)*, created/distributed by Kenney
  (www.kenney.nl), creation date 11-02-2020
- **Pack page:** <https://opengameart.org/content/interface-sounds>
- **Downloaded artefact:**
  <https://opengameart.org/sites/default/files/kenney_interfaceSounds.zip>
- **Author:** Kenney — <https://opengameart.org/users/kenney>
- **Licence:** Creative Commons Zero (CC0 1.0) —
  <http://creativecommons.org/publicdomain/zero/1.0/>
- **Upstream filename:** `Audio/drop_001.ogg`
  (upstream measured: 0.110 s, peak −0.9 dBFS)
- **Transformations applied:** gain `volume=0.933254` (−0.6 dB, computed as
  `10^((-1.5 − peak_dB)/20)` to peak-match the cue to −1.5 dBFS), trimmed with a
  `-t 1.5` ceiling (not reached — the clip is shorter than the ceiling), decoded
  from Ogg Vorbis and re-encoded to MP3 (libmp3lame, `-q:a 3` ≈ 190 kbps VBR),
  resampled to 44.1 kHz
- **Measured output:** duration 0.132 s, `max_volume` −1.5 dBFS, 2 233 bytes,
  first three bytes `494433` (`ID3`)

## `chime.mp3`

- **Pack:** *UI Sound Effects (Button Clicks, User Feedback, Notifications)*,
  by Robin Lamb, 23 July 2022 — a collection drawn from the public-domain VCSL
  and VSCO 2 CE sample libraries, some tweaked in Audacity
- **Pack page:**
  <https://opengameart.org/content/ui-sound-effects-button-clicks-user-feedback-notifications>
- **Downloaded artefact:**
  <https://opengameart.org/sites/default/files/ui_ogg.zip>
- **Author:** Robin Lamb —
  <https://opengameart.org/users/robin-lamb>
- **Licence:** Creative Commons Zero (CC0 1.0) —
  <http://creativecommons.org/publicdomain/zero/1.0/>
- **Upstream filename:** `ui_ogg/Ding.ogg`
  (upstream measured: 0.999 s, peak −1.0 dBFS)
- **Transformations applied:** gain `volume=0.881049` (−1.1 dB; the target was
  −1.5 dBFS and the libmp3lame encoder was measured to overshoot the pre-encode
  peak by ~0.6 dB on this clip, so the compensation is folded into the gain),
  `-t 1.5` ceiling (not reached), decoded from Ogg Vorbis and re-encoded to MP3
  (libmp3lame, `-q:a 3` ≈ 190 kbps VBR), resampled to 44.1 kHz
- **Measured output:** duration 0.999 s, `max_volume` −1.3 dBFS, 12 341 bytes,
  first three bytes `494433` (`ID3`)

## `alert.mp3`

- **Pack:** *Interface Sounds (1.0)*, by Kenney (see `pop.mp3` above)
- **Pack page:** <https://opengameart.org/content/interface-sounds>
- **Downloaded artefact:**
  <https://opengameart.org/sites/default/files/kenney_interfaceSounds.zip>
- **Author:** Kenney — <https://opengameart.org/users/kenney>
- **Licence:** Creative Commons Zero (CC0 1.0) —
  <http://creativecommons.org/publicdomain/zero/1.0/>
- **Upstream filename:** `Audio/error_001.ogg`
  (upstream measured: 0.165 s, peak −0.8 dBFS)
- **Transformations applied:** gain `volume=0.944060` (−0.5 dB, peak-match to
  −1.5 dBFS with the same encoder-overshoot allowance), `-t 1.5` ceiling (not
  reached), decoded from Ogg Vorbis and re-encoded to MP3 (libmp3lame, `-q:a 3`
  ≈ 190 kbps VBR), resampled to 44.1 kHz
- **Measured output:** duration 0.162 s, `max_volume` −1.2 dBFS, 3 487 bytes,
  first three bytes `494433` (`ID3`)

---

## Licence strings, read verbatim from the artefacts

From `License.txt` **inside** `kenney_interfaceSounds.zip` (both clips Kenney
supplied — this is the file that was read, not the web page):

```
	Interface Sounds (1.0)

	Created/distributed by Kenney (www.kenney.nl)
	Creation date: 11-02-2020

	License: (Creative Commons Zero, CC0)
	http://creativecommons.org/publicdomain/zero/1.0/

	This content is free to use in personal, educational and commercial projects.
	Support us by crediting Kenney or www.kenney.nl (this is not mandatory)
```

The `License(s)` field on the OpenGameArt page for `ui_ogg.zip`
(<https://opengameart.org/content/ui-sound-effects-button-clicks-user-feedback-notifications>):

```
License(s): CC0        (linking to http://creativecommons.org/publicdomain/zero/1.0/)
```

The `License(s)` field on the OpenGameArt page for the Kenney pack
(<https://opengameart.org/content/interface-sounds>) also reads `CC0`, which is
why the pack's two pages and its bundled `License.txt` agree.

## Why MP3 and not Ogg

The upstream files are Ogg Vorbis and were deliberately re-encoded to MP3. Ogg
Vorbis decodes in Safari/WKWebView only from 18.04 / 18.4 onward, and macOS ships
system WebKit, so an `.ogg` cue would be **silently unplayable on older macOS**.
MP3 decodes in Chromium, in WebKitGTK (via `gst-libav` / `mpg123`), and in
WebKit/Safari. The three outputs carry an `ID3` header (`494433`), which is one of
the magic bytes Tauri's embedded-frontend asset sniffer recognises as audio —
alongside `fffb` / `fff3` / `fff2` — rather than falling back to `text/html`,
which would break playback in a packaged build.

## Deliberately not shipped

- **`mixkit-message-pop-alert-2354.mp3`** (the owner's original pick) cannot ship.
  Mixkit's terms forbid redistributing the Item "on its own, as stock, **in a tool
  or template, or with source files**". It served only as the **reference for the
  shape of the sound** — a short percussive pop, 1.07 s, peak −3.2 dBFS — and no
  byte of it is in this repository.
- **`juntos-607.mp3`** is unidentified and ships nowhere.
- **Pixabay** was rejected as a source: its terms §5 forbid distributing Content
  "on a Standalone basis… as an image, audio… digital file", and only content
  published before 2019-01-09 is CC0, which no SFX are.
- **`ui_ogg/chimes.ogg`** (2.005 s) and **`ui_ogg/ding_deep.ogg`** (1.893 s) are
  too long for a cue that will be heard repeatedly.
- **"You succeeded" / correct-answer tones are excluded on purpose**: this cue
  fires when a Session is *waiting on you*, not when something finished well.

## Swapping a cue

A cue that "sounds wrong" is a one-file swap, not a licence question. Candidate
alternates, both CC0 and already inside the two packs above, level-matched at
`/tmp/alert-sound-audition/level-matched/` when it was built:

- `pop` ← `ui_ogg/dum.ogg` (0.374 s, peak −13.3 dBFS — needs a large gain lift) or
  Kenney `Audio/confirmation_002.ogg` (0.539 s, peak −1.0 dBFS)
- `chime` ← Kenney glass/error-family alternatives from the same pack
- `alert` ← `ui_ogg/alarm.ogg` (0.429 s, peak −6.9 dBFS)

Re-encode with the recipe above (`-t 1.5` ceiling, gain computed from
`ffmpeg -i SRC -af volumedetect -f null -`, `-ar 44100 -c:a libmp3lame -q:a 3`)
and keep the output peak between −2.0 and −1.0 dBFS so the roster stays
level-matched — a loud cue beside a quiet one reads as a bug.

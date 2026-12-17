# Screenshots

The image assets the root `README.md` embeds, and the rules for keeping them honest.

## Why this file exists

A screenshot in a README is a claim about the current release. This repo ships often, and
the UI moves — a shot that outlives its release is worse than no shot at all, because a
reader who installs and sees something different concludes the docs lie. So the convention
is **version the filename, and review the set when the version moves**:

```
<subject>-v<app-version>.png        board-v0.24.png
```

The version is the **app's** (`package.json` / `src-tauri/Cargo.toml` / `tauri.conf.json` —
all three agree, and `scripts/check-versions.sh` proves it). It is *not* the engine's
`0.12.x` line; the two are independent on purpose.

**Renaming beats editing.** When a shot goes stale, add the new version's file and delete
the old one in the same commit — never retouch pixels in place, because a retouched image
still carries the old release's layout and no filename says so.

**If a shot cannot be kept current, delete it.** An absent screenshot costs nothing; a
stale one costs the reader's trust in every other claim on the page.

## The set

Three shots, in the order the README shows them. Each is referenced by exactly one
`<img>` in the root README, with descriptive alt text — an image with no alt text is
invisible to a screen reader and to anyone grepping the repo for what it shows.

| File | Shows | Why it earns its place |
|---|---|---|
| `board-v<version>.png` | The Task Board mid-flight: several columns, a card in *Implement* with a live session on it, the per-card session count and cost chip | The app's primary job, and the whole pitch in one frame — a card moving through stages with an agent on it |
| `session-sidecar-v<version>.png` | One open session's side panel: cost, active time, the git branch with its staged/unstaged/untracked breakdown, and the Todos checklist | The instrumentation a reader cannot guess at — what the app tracks while an agent works |
| `model-picker-v<version>.png` | The model picker with a search box, listing models from more than one source | Proves the "bring any model" claim in one image rather than a paragraph |

Two of the three are **rendered, not photographed**, and that is deliberate — see
*Reproducing the board and sidecar shots* below. The picker is a real capture.

## Reproducing the board and sidecar shots

Those two are **the real app rendering synthetic data**, not screenshots of a working
Space — because a real capture drags your Spaces, card titles, branch names and spend
figures into a public repo, and an image is never diffed like text, so nothing in CI
would ever notice.

Every IPC call the frontend makes crosses ONE function — `@tauri-apps/api/core`'s
`invoke`, a one-line delegation to `window.__TAURI_INTERNALS__.invoke` — so the whole
backend can be replaced by a table. The recipe, in the order that matters:

1. `pnpm install && pnpm build` — the shot needs the REAL bundle and the REAL
   stylesheet. `dist/` is gitignored, so this is per-worktree.
2. Serve `dist/` over HTTP. `file://` breaks the module script and the CSS.
3. Launch headless Chromium and install the stub with **`addInitScript`**, not
   `addScriptTag`: the stub has to exist before the bundle's first line runs, because
   `@tauri-apps/api/window`'s `getCurrentWindow()` reads
   `__TAURI_INTERNALS__.metadata.currentWindow.label` SYNCHRONOUSLY.
4. Click the **Tasks** door (it is a real `<Button>` with a `<span>Tasks</span>`, so
   `getByRole('button', { name: 'Tasks' })` finds it) and shoot.

The stub answers a table of commands and nothing else. Four things it must get right,
each learned by building it:

- **`get_settings` needs a COMPLETE document.** `AppSettings` has dozens of required
  top-level fields; `src/test/fixtures/settings.ts` is the typed spelling of one and is
  the thing to copy from, not the Rust struct.
- **A missing `metadata` is a blank page, not an error banner.** The first cut stubbed
  only `invoke` and rendered zero children with one console error.
- **`Active time` is DERIVED, so fake the timestamps, not the number.**
  `computeActiveAgentDurationMs` sums each `user` message to the last non-`user` message
  before the next. Three synthetic turns at 9 / 7 / 6 minutes produce a genuine
  `22m 00s`, which is why the figure in the shot is arithmetic rather than a string.
- **The git block comes from a real repo scan** (`get_git_summary`), so a mocked shot
  would show your actual branch or nothing at all. Stub it with a branch that does not
  exist.

Playwright is deliberately NOT a dependency of this repo — the same posture
`scripts/palette-preview.mjs` takes, which resolves `playwright-core` through
`createRequire` and prints one clear skip line when it is absent. Install it outside the
repo (`npm i playwright-core` in a scratch directory) rather than adding it here.

**Never point this at a real Space.** The stub exists so the shot cannot contain real
data; running the real app against your real board reintroduces every problem the mock
was built to remove.

## Capturing a fresh set

Capture against a **scratch Space**, not a working one. Concretely, before you shoot:

- **Open a throwaway repo as the Space.** Real card titles name real projects, and the
  board is the most legible surface in the app — a title is the first thing a reader reads.
- **Scrub the Space tabs.** The tab strip lists every Space you have open by its real
  directory name. Close or rename them, or crop the strip out.
- **Use a neutral git branch and a synthetic cost.** A real branch name (`feature/…`) and
  a real dollar figure are both identifiable; a generic one reads the same and says nothing.
- **Prefer stock provider names in the picker.** A picker listing your own gateway's slug
  tells a reader nothing they can act on.

Then, per shot:

- **PNG**, cropped to the window — not the desktop. The board shot may include the tab
  strip only if every tab in it is neutral.
- **Under ~1600 px wide.** These are scaled in the README; a 4K capture renders tiny and
  costs the reader a zoom to read a card title.
- **No personal paths, no keys, no email, no token in frame.** Check the composer, the
  sidebar and any toast before committing — an image is not diffed like text, so nothing
  in CI will ever catch a secret in one.

## Refreshing on release

```sh
# 1. Read the app version the shots must be named for
node -p "require('./package.json').version"

# 2. Capture the three, then replace the old versions
ls docs/screenshots/

# 3. Update the <img src> in README.md and delete the superseded files in the SAME commit
grep -n "docs/screenshots/" README.md
```

Step 3 is the one that gets skipped. A versioned filename only helps if the README points
at the new one — grep for it, don't trust memory.
# AGENTS.md

Context for coding agents working on MiniGit. **Keep this file current.** Update it
in the same change whenever you make a meaningful change, clarify an assumption,
or learn something non-obvious about the project. Remove anything that has
become stale. Keep it short; don't duplicate what the code or README says plainly.

## What this is

A small native Git client: Rust, egui/eframe 0.36, wgpu (Metal on macOS). Status,
staging, commit, history, branches, merge, tags, remotes, clone/fetch/pull/push,
conflict handling, built-in diff, external diff/merge tools. It is a sibling of
[MiniDiff](https://github.com/signalwerk/miniDiff) and shares its setup: diff
engine, highlighting, theme, updater, packaging, release pipeline and site style.
User docs are in `README.md`; the landing page is in `site/`.

## Decisions (don't undo without the maintainer)

- **Drive the `git` CLI, not libgit2.** Users' credential helpers, SSH config,
  hooks, `diff.tool`/`merge.tool` and other config keep working, and errors are
  Git's own. Commands use plumbing/porcelain formats (`status --porcelain=v2 -z`,
  `for-each-ref --format`, `log` with NUL/RS separators) and `LANGUAGE=C` /
  `LC_MESSAGES=C` so `GitError::hint` can match messages.
- **Never prompt in a terminal.** Every command sets `GIT_TERMINAL_PROMPT=0`,
  `GIT_EDITOR=true`, `GIT_MERGE_AUTOEDIT=no`. Network commands (`Cmd::network`) also
  set `GIT_ASKPASS`/`SSH_ASKPASS` to our own executable, `SSH_ASKPASS_REQUIRE=force`
  and `MINIGIT_ASKPASS_SOCKET`. `main` checks that variable first and runs as the
  askpass client (prints the answer, exit 0; exit 1 on cancel or no app).
  Remembered answers live in memory for the session only and are dropped on an auth error.
- **Scope:** everyday Git. No interactive rebase, stash, submodules, hunk staging
  or blame for now.
- **Contributions:** no code PRs, only prompt contributions in issues, which the
  maintainer runs. The README states the project is created with LLM assistance.
- **Platforms:** macOS (universal, self-updating) and Linux x86_64 (tar.gz built on
  ubuntu-22.04, no self-update). Windows is unsupported (Unix socket askpass,
  `/bin/sh` tool commands). CI keeps Linux at zero clippy warnings.
- **License:** MIT.

## Commands

```sh
scripts/demo-repo.sh DIR [conflict]               # demo repo (fixed authors/dates), optional merge conflict
cargo run -- DIR/trail-notes
cargo test                                        # parsers, e2e git workflow, merge tool, askpass (needs git)
cargo clippy --all-targets                        # keep at zero warnings
scripts/bundle-macos.sh [universal] [--install]   # → target/release/bundle/MiniGit.app
scripts/package-linux.sh [--install]              # → target/release/MiniGit-linux-<arch>.tar.gz
scripts/release.sh patch|minor|major|X.Y.Z        # bump, screenshots, tag vX.Y.Z, push → CI release
scripts/make-icons.sh                             # SVG → app/site icons + colours (resvg, macOS)
scripts/screenshots.py                            # native captures → site/img/ (1120×700 pt, 2×)
scripts/capture-linux.sh out.png 1280 800 -- REPO # headless Linux capture (Xvfb)
```

## Layout

- `src/git/mod.rs`: `Git` (resolved executable, extended PATH for Finder launches,
  command log, cancellable progress), `Cmd` builder, `GitError` + `hint()`, `redact()`
  for URLs with passwords. `parse.rs`: pure parsers with tests. `repo.rs`: `Snapshot`
  (status + refs + log in one refresh), every operation as a free function, and
  `end_to_end_workflow`, a test that runs real git in a temp folder.
- `src/worker.rs`: one serial thread for mutating ops and refreshes (keeps them
  ordered and off the UI thread), background threads for read-only loads (diffs,
  commit details). Results come back as `Done`.
- `src/app.rs`: `MiniGitApp`. Views return `Intent`s and `apply()` runs them;
  destructive ones go through `Dialog::Confirm` → `Intent::Confirmed`. `Op` covers
  dialog submissions. After each op the snapshot refreshes (`After`).
- `src/ui/`: `sidebar`, `changes`, `history`, `diff_view` (custom-painted rows in
  `ScrollArea::show_rows`, own horizontal offset), `dialogs` (all modals +
  Preferences/About/Shortcuts), `welcome`, `code` (shared line painter), `mod.rs` widgets.
- `src/tools.rs`: tool presets and templates (`$LOCAL $REMOTE $BASE $MERGED`, run
  via `/bin/sh -c`), `merge_file` (stages 1–3 to temp files, MERGED = worktree file;
  resolved = exit 0 and no markers).
- `src/diff.rs`, `text.rs`, `highlight.rs`, `theme.rs`, `ui/code.rs`, `update.rs`,
  `platform/macos.rs`, `scripts/make-icons.sh`, `screenshot-window.swift`: copied from
  MiniDiff and trimmed. Port fixes both ways when they apply.
- `site/`: Midnight style, same as MiniDiff. Screenshots come from
  `scripts/screenshots.py` with demo repos, a neutral `origin` URL and
  `GIT_CONFIG_GLOBAL=/dev/null`, so no personal identity or path appears.

## Gotchas

- **egui 0.36 API**: `App::ui(&mut self, ui, frame)`, `egui::Panel::left/top(id).show(ui, …)`
  (`show_inside` is deprecated), `CentralPanel::no_frame()`, `egui::Modal`,
  `DroppedFile::path()` is a method. Check the registry source when unsure.
- **Glyphs:** verify a bundled font has a symbol before using it (⑂ rendered as
  tofu; ⎇ is in the emoji-icon font).
- **Status codes:** untracked files show `?`, conflicts `U`. Unborn HEAD needs
  `git rm --cached` instead of `restore --staged` to unstage.
- **Log order:** use `--date-order`; demo/test commits in the same second otherwise
  come out in an unstable order. Pin tag dates (`GIT_COMMITTER_DATE`) in demos too.
- **Stale askpass dirs:** `minigit-<pid>` folders of killed instances are removed
  at startup when their socket refuses connections.
- **Screenshot automation:** `MINIGIT_STORAGE_PATH` (isolated RON profile) and
  `MINIGIT_VIEW=history|preferences|clone`. Window IDs come from the Swift helper;
  capture with `screencapture -l`.
- **Persisted settings:** `~/Library/Application Support/MiniGit/app.ron` on macOS,
  written on a clean exit.

## Release & update pipeline

Same as MiniDiff: only `vX.Y.Z` tags (matching `Cargo.toml`) trigger
`release.yml`. It publishes `MiniGit-macos-universal.zip` /
`MiniGit-linux-x86_64.tar.gz` with `.sha256` files to the GitHub Release and
deploys `site/` + `update.json` + CNAME `minigit.signalwerk.ch` to GitHub Pages.
Pages must use Actions (`build_type: workflow`), and the `github-pages`
environment must allow `v*` tags. The app is ad-hoc signed, not notarized.

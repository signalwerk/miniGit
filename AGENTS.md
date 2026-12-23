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
- **Scope:** everyday Git. No interactive rebase or blame for now.
- **Contributions:** no code PRs, only prompt contributions in issues, which the
  maintainer runs. The README states the project is created with LLM assistance.
- **Platforms:** macOS (universal, self-updating) and Linux x86_64 (tar.gz built on
  ubuntu-22.04, no self-update). Windows is unsupported (Unix socket askpass,
  `/bin/sh` tool commands). CI keeps Linux at zero clippy warnings.
- **Menus:** no top-left repository menu. File actions live in the native macOS
  File menu (Linux: app menu). The toolbar starts with Fetch. Switch branches in the
  sidebar. Tags use 🏷 and the labeled reveal button uses 🗀 from the bundled emoji-icon font.
- **Shortcuts:** define commands and defaults in `src/shortcuts.rs`. Settings store
  only overrides and explicit unbindings. A saved custom binding takes priority
  over a new default for the same keys. Preferences → Shortcuts records before
  dispatch. Keep AppKit equivalents suspended while recording and synchronize them
  from the focused window. File navigation uses the action's original modifiers.
- **Typography:** preserve the fonts’ natural letter spacing throughout the native
  app and website; do not add letter-spacing or tracking overrides.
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
  `DroppedFile::path()` is a method. Hover overlays use `Ui::place`, not `put`
  (which advances the layout cursor and shifts following rows). Check the registry source when unsure.
- **File browsing:** `ui/files.rs` shares flat/tree rendering between Changes and
  History; folder IDs are scoped by list and repository. File toggles are local to
  each window; `session.rs` atomically merges only changed checkboxes into new-window
  defaults, so stale saves/focus never reset them. `Snapshot.unchanged` is NUL-delimited `ls-files --stage` paths minus
  all status paths; `Selection::Unchanged` reads the working tree without staging
  actions. Diff views with no hunks keep all lines visible, even with Collapse on.
- **Partial changes:** only unstaged text diffs allow line actions. Unified picks
  deletions and insertions independently, Split picks paired rows. `git/lines.rs`
  uses the displayed pairing, rechecks index and worktree bytes after confirmation,
  then runs `git apply --cached` for stage or `git apply` for discard.
- **Diff selection:** all text diffs support copying. Only presses in changed
  unstaged gutters start line toggles. Keep gestures independent across drags.
  Escape clears text before marked lines. Endpoints track
  display rows, source bytes and tab-expanded glyph columns. Rebuilds clear them.
  Copy skips folds and filler cells and stays in the starting Split pane.
- **Branch drag and drop:** sidebar branch rows use `Sense::click_and_drag` and a
  repository-scoped `BranchDrag` payload. Only the current local branch accepts a
  drop; it emits `Intent::Merge` to open the existing dialog before merging.
- **Remote URL edits:** keep the full fetch URL from `git remote -v`, including
  spaces in local paths. Recheck it before `remote set-url`. Preserve explicit push
  URLs and use the original value for editing, never the redacted sidebar label.
- **Commit editor:** `Repo.commit_subject` and `commit_description` are separate
  drafts. Compose as subject + blank line + optional description; a subject is required.
  Amend/merge prefill splits Git messages into both fields only when the draft is empty.
  Successful commit/continue clears both; validation or Git errors preserve them.
- **Changes list:** one row per path, combining both status sides and optional unchanged
  files. Checkboxes stage/unstage files and folders; mixed means stage the remainder.
  Conflicts are excluded from checkbox actions. Status badges select the staged or
  working-tree diff. Refresh preserves the selected path when its staging side changes.
  `ui/changes/navigation.rs` tracks selected rows, anchor, focus and the pre-range
  selection independently of the single diff preview. Collapse prunes hidden rows.
  Folder IDs derive from the list and full path so recursive actions reach hidden
  folders. Explicit clearing survives refresh. Space applies checkbox logic once to
  the deduplicated selection (literal Git paths). Cmd+Space toggles only the focused
  row. Cancel egui's directional focus traversal when consuming arrows.
- **Ignore:** Changes presets escape literal paths in `git/ignore.rs`. Only custom
  patterns accept raw globs. Append to the root `.gitignore` on the serial worker
  without following symlinks, staging rules or untracking files.
- **Submodules:** mode 160000 in the index identifies a gitlink. Match
  `.gitmodules` settings by path, not section name. Porcelain v2 `S<c><m><u>`
  distinguishes stageable commit changes from edits inside the child. Never
  treat a gitlink as a blob. Verify the child root before opening a separate
  viewport (Git discovery in an empty checkout returns the parent). Recheck
  settings and checkout before mutations. Never force removal.
- **Stashes:** `git/stash.rs` locks mutations across MiniGit workers in the common
  Git dir. Apply by hash and verify the numbered selector again before dropping.
  Use per-path `:(literal)` (global literal mode breaks untracked cleanup). Scoped
  stashes include the whole index, so guard against unrelated staged files.
  Stashes share History’s detail UI. Compare the worktree and index (second
  parent) with the first parent. Untracked files come from the third parent.
- **History navigation:** click local/remote branches or tags to browse their scoped
  history without checkout; no History sidebar row. `Repo.history_ref` stores a fully
  qualified ref (branch/tag names can collide). Snapshots carry `HistoryScope`; stale
  scope results are discarded and refreshed. Double-click checkout and drag merging remain.
  Ref parsers strip known prefixes, rather than Git's ambiguous `refname:short` names.
- **History arrows:** Head includes fetched upstream commits when behind. Head and
  All compare the current branch to its upstream via `rev-list --left-right`.
  Explicit refs stay scoped. Match local and remote pairs by full upstream ref.
- **Ref folders:** sidebar branches (including remote names) and tags split `/` into
  collapsible folders through `ui/files.rs`. Labels show only the leaf; intents and
  tooltips retain full names. Folder IDs are scoped by repository and ref section.
- **Sidebar menus:** register background clicks before interactive rows. Key row
  menus by full ref or repository path so refreshes cannot retarget an open menu.
- **History tag menus:** painted badges hit-test the initial right-click and retain
  the exact tag name by commit while the pointer moves into the commit context menu.
- **Glyphs:** verify a bundled font has a symbol before using it (⑂ rendered as
  tofu; ⎇ is in the emoji-icon font).
- **Status codes:** untracked files show `?`, conflicts `U`. Unborn HEAD needs
  `git rm --cached` instead of `restore --staged` to unstage.
- **Log order:** use `--date-order`; demo/test commits in the same second otherwise
  come out in an unstable order. Pin tag dates (`GIT_COMMITTER_DATE`) in demos too.
- **Askpass:** each window owns a `minigit-<pid>-<index>` socket directory and
  prompt queue. Startup probes (including legacy PID-only dirs) send no data.
  Ignore EOF and wake the listener on window close.
- **Screenshot automation:** `MINIGIT_STORAGE_PATH` (isolated RON profile) and
  `MINIGIT_SCREENSHOT_PROFILE=1` seed the native window geometry despite per-window
  session profiles; `MINIGIT_VIEW=history|preferences|shortcuts|clone` selects a view. Window IDs come from the Swift helper;
  capture with `screencapture -l`.
- **Windows:** `src/app/windows.rs` owns one eframe event loop. Cmd+N and session restore
  use deferred native viewports. Route menus to the focused window. Closing the
  root with peers hides it and cancels eframe's exit until the last peer closes.
  Window titles show Repositories or the repo name and optional branch, without an app-name suffix.
  Cmd+W sends a native close request to the focused viewport. Close Repository
  is a separate command that returns to the overview in the same window.
  Scope panel IDs with `ui::window_id` and list resizable panels in `PANELS`.
- **Repositories:** Cmd+N and `--repositories` (`--projects` alias) open the overview.
  The left sidebar owns the saved list. Double-click opens in that window. Drops validate Git folders
  and prepend the root without opening or initializing; repository-window drops open directly.
  `projects::Project` reads legacy path strings and titled entries. Paths identify
  repositories. Reopening moves the entry with its title, and clearing restores the folder name.
  Sidebar search is temporary per window. Filter only saved rows, keeping Recent
  deduplicated against the full saved list.
- **Repository removal:** `Dialog::RemoveRepository` offers list-only or system Trash
  via `Intent::Confirmed`. Trash runs serially, verifies the exact root, and forgets
  the entry only on success (`After::RemoveRepository`). Use the `trash` crate; never
  fall back to permanent deletion. List-only removal also clears the recent entry.
- **Persisted settings:** eframe uses `storage_dir("minigit")/app.ron` (macOS:
  `~/Library/Application Support/minigit/app.ron`). Repositories migrate from
  `Settings.projects` to adjacent `projects.ron`; locked read/modify/atomic-replace
  writes prevent separate windows losing edits. Reload on focus and before saving
  the legacy settings mirror. `MINIGIT_STORAGE_PATH` uses a sibling `.projects.ron`.
- **Session restoration:** `session.rs` maintains adjacent `app.session.ron` and
  `app.windows/<id>.ron` native profiles (geometry and egui memory). Lifetime file
  locks identify live windows without PID reuse. A normal launch with no live windows
  claims the saved session once and acquires its peers’ leases in-process.
  Quit broadcasts to all windows and retains their entries; closing a window removes
  only that entry. `App::logic` processes results and quit signals even when minimized.
  Window records preserve repository, view/history/selection, file/diff options and
  both commit fields + amend. Missing repositories retain their drafts with a load error.
  `Settings.reopen_last` is the legacy key for the Restore open windows preference.


## Release & update pipeline

The toolbar and Preferences → Updates share `ui::update_control`. The updater
is shared across windows, so each state change repaints all viewports.

CI and release actions target Node.js 24. Check composite actions too when
upgrading, since `upload-pages-artifact` pins its own `upload-artifact`.

Same as MiniDiff: only `vX.Y.Z` tags (matching `Cargo.toml`) trigger
`release.yml`. It publishes `MiniGit-macos-universal.zip` /
`MiniGit-linux-x86_64.tar.gz` with `.sha256` files to the GitHub Release and
deploys `site/` + `update.json` + CNAME `minigit.signalwerk.ch` to GitHub Pages.
Pages must use Actions (`build_type: workflow`), and the `github-pages`
environment must allow `v*` tags. The app is ad-hoc signed, not notarized.

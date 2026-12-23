# MiniGit

A small native **Git client**, built in Rust with
[egui](https://github.com/emilk/egui). It covers the everyday work: status,
staging, commits, branches, merges, tags, push and pull, with a built-in diff
view.

**[Download for macOS](https://github.com/signalwerk/miniGit/releases/latest/download/MiniGit-macos-universal.zip)**
· [Homepage](https://minigit.signalwerk.ch/)

> MiniGit was created with the assistance of LLM agents.

## Features

- **Status and commits**
  - One file tree/list for all changes. Checkboxes stage or unstage files and folders;
    two status columns show staged and working-tree changes. Discard changes after a confirmation.
  - Commit with a required **Subject** and optional multiline **Description**, or
    **Stage All & Commit** when nothing is staged.
    **Amend last commit** rewrites the previous one.
- **Stashes** save unfinished work locally. Search, preview and restore saved changes.
- **Diff view**
  - Unified or side-by-side, with tree-sitter syntax colours and word-level emphasis.
  - Select lines to stage or discard part of a file.
  - Fold unchanged lines, ignore whitespace, step through changes with `n` / `p`.
- **History**: commits of the current branch or all branches, with branch and tag
  labels, a filter (message, author, hash) and the changes of each commit.
- **Branches**: create (from any commit), switch, rename, delete, check out remote
  branches, merge (optionally with a merge commit). The toolbar shows how far the
  current branch is ahead of or behind its upstream.
- **Tags**: lightweight or annotated, on any commit; push one tag or all, delete
  locally and on the remote.
- **Submodules**: add, initialize, edit, update and remove linked repositories.
  Open a submodule in its own window to work on its files.
- **Remotes**: clone, fetch, pull (merge, rebase or fast-forward only), push (with
  tags, or force-with-lease), add, edit and remove remotes. Network operations show
  progress and can be cancelled.
- **Conflicts**: a banner shows the merge, rebase, cherry-pick or revert in
  progress. For each conflicted file you can compare both sides, use ours or
  theirs, open your merge tool, or mark it resolved; then commit or abort.
- **External tools**: choose a diff tool and a merge tool in Preferences (see
  [External diff and merge tools](#external-diff-and-merge-tools)).
- **Clear errors**: when Git refuses, MiniGit shows Git's message with a short
  hint on what to do next. **Log** (`Mod+L`) lists every Git command it ran
  and its output.
- **Self-updating macOS app** from GitHub Releases.

## Requirements

MiniGit runs the `git` command that is already installed. On macOS, install the
Xcode command-line tools (`xcode-select --install`) or Git from Homebrew. If
Git lives elsewhere, set its path in **Preferences → Git → Git executable**.

## Install

### macOS

1. Download [MiniGit-macos-universal.zip](https://github.com/signalwerk/miniGit/releases/latest/download/MiniGit-macos-universal.zip) from [GitHub Releases](https://github.com/signalwerk/miniGit/releases/latest) (Apple Silicon and Intel, macOS 11+).
2. Unzip it and move the app to `/Applications/MiniGit.app`.
3. The app is not notarized, so open it the first time with right-click → **Open**.

MiniGit checks for new releases on startup and every 24 hours. When a release
is available, choose **Update** in the toolbar or **Preferences → Updates**.
MiniGit downloads the release, verifies its SHA-256 checksum and replaces the app.
Choose **Restart to update** in either place to finish. The Updates tab also
lets you check manually or turn off automatic checks.

### Linux

1. Download [MiniGit-linux-x86_64.tar.gz](https://github.com/signalwerk/miniGit/releases/latest/download/MiniGit-linux-x86_64.tar.gz) from [GitHub Releases](https://github.com/signalwerk/miniGit/releases/latest).
2. Unpack it and put `MiniGit/minigit` on your `PATH`, for example:

   ```sh
   tar xzf MiniGit-linux-x86_64.tar.gz
   install -Dm755 MiniGit/minigit ~/.local/bin/minigit
   install -Dm644 MiniGit/minigit.png ~/.local/share/icons/hicolor/256x256/apps/minigit.png
   install -Dm644 MiniGit/minigit.desktop ~/.local/share/applications/minigit.desktop
   ```

The window needs `libxkbcommon-x11-0` (X11) and a Vulkan or EGL driver, such as
Mesa (`mesa-vulkan-drivers`). The Linux build does not update itself; download new
releases from GitHub. From a source checkout, `scripts/package-linux.sh --install`
builds the same archive and installs it into `~/.local`.

### Other platforms

Windows is not supported: sign-in prompts use a Unix socket between Git and the
app. Porting help is welcome; see [Contributing](#contributing).

## Open a repository

- **Open…** (`Mod+O`) a folder inside a working tree, **Clone…** (`Mod+Shift+O`) a
  URL, or create a **New** repository (`Mod+Shift+N`). Recent repositories are listed
  on the start screen. On launch, MiniGit restores the windows from your last session.
- **New Window** (`Mod+N`) opens the **Repositories** overview in a new window
  of the same MiniGit instance. Double-click a saved repository in the left sidebar
  to open it in that window. **Close Window** (`Mod+W`) closes the focused window
  from either the overview or an open repository.
- **Tree view** and **Show unchanged** belong to each window. Changing either also
  sets that option’s default for new windows, including after restarting MiniGit.
- **Quit** saves all open windows, their sizes/layouts, selected views and unfinished
  commit subjects/descriptions (including Amend). Launching again restores them.
  Closing an individual window removes it from the session. Turn off **Restore open
  windows on startup** in Preferences to start without restoring the session.
- Use **+ Add Repository…** or drop a Git repository folder onto the overview to save
  it at the top of the list. Repositories are saved in preferences and shared between windows.
- The **Repositories** sidebar uses the folder name by default. Right-click a saved
  repository and choose **Edit Title…** to give it a custom title in MiniGit. Clear
  the field and save to restore the folder name. The folder itself stays unchanged.
- Use **Search repositories** at the top of the sidebar to filter saved repositories
  by title, folder name or path. Click **×** in the search field to show them all.
- Click a repository's **×** or choose **Remove Repository…** from its context menu.
  The dialog offers **Remove from List** (keeps all files), **Move to Trash** (moves the
  entire folder, including Git history and uncommitted changes, to the system Trash),
  or **Cancel**. A failed Trash operation leaves the saved entry in place.
- Opening, cloning, or creating a repository also saves it in the list. **Close
  Repository** returns to the overview. In a repository window, dropping a folder
  opens it directly; on macOS, folders can also be dropped on the app icon.
- From a terminal: `minigit path/to/repo`. On macOS the executable is
  `/Applications/MiniGit.app/Contents/MacOS/minigit`.

## Private repositories

MiniGit uses your Git setup, so whatever works in a terminal works here:

- **HTTPS**: credential helpers (macOS Keychain, Git Credential Manager,
  `store`, …) answer first. If none does, MiniGit asks for the username and
  password in the window. For GitHub, GitLab and similar hosts, use a personal
  access token as the password.
- **SSH**: your keys, `~/.ssh/config` and `ssh-agent` are used. A passphrase
  or host-key confirmation is asked in the window.

When it asks, MiniGit can remember an answer until it quits. It is kept in memory
only, never written to disk, and forgotten when a sign-in fails. To store
credentials permanently, configure a credential helper, for example
`git config --global credential.helper osxkeychain` on macOS.

How it works: for network commands MiniGit sets `GIT_ASKPASS` and `SSH_ASKPASS`
to its own executable. Git starts that helper when it needs a secret. The helper
forwards the prompt over a private Unix socket (in a folder only you can read)
to the open window and returns your answer. `GIT_TERMINAL_PROMPT=0` makes sure
Git never waits for a terminal.

## Browse files

Changes shows each file once, including files with both staged and unstaged edits.
Check a file to stage it; uncheck a fully staged file to unstage it. A mixed checkbox
means some changes are staged: click to stage the remaining changes, or right-click
and choose **Unstage**. Folder checkboxes apply to their changed files. Conflicted
files must be resolved before staging.

Right-click a file or folder and choose **Ignore** to add a rule to the repository’s
root `.gitignore`. Choose just that path, the same name anywhere, or a file extension.
**Custom Pattern…** lets you edit the rule before adding it. Git keeps tracking
files already in the index. Review and stage `.gitignore` to share your rules.

Click a file or folder to select it. **Cmd-click** toggles a row and sets the
anchor for the next range. **Shift-click** selects from the anchor through the
clicked row. **Cmd-Shift-click** adds that range to the existing selection.
Ranges span visible rows at every depth. Selecting a folder leaves its children
independent. Click the disclosure triangle to expand or collapse it. Collapsing
removes hidden rows from the selection. Click empty space or press **Esc** to clear.

Use **Up/Down** to move between rows and **Option-Up/Down** to jump to the first
or last row. **Left/Right** collapse or expand a folder, or move to its parent or
first child. Add **Option** to collapse or expand recursively. **Cmd** moves focus
without changing the selection. **Shift** and **Cmd-Shift** extend ranges as with
the mouse. **Cmd-Space** toggles the focused row. **Space** stages all remaining
changes in the selected files and folders. If everything selected is already
staged, **Space** unstages the selection. On Linux use Ctrl for Cmd and Alt for Option.

The two status badges show **staged** and **working-tree** changes. Click a badge to
inspect that version. For partially staged files, the diff toolbar also switches
between **Staged** and **Unstaged**. The checkbox above the list stages or unstages all.

In any text diff, drag across code to select it. Press **Cmd+C** (**Ctrl+C** on
Linux) or click **Copy**. Copying leaves the lines marked for staging intact.

In an **Unstaged** text diff, click the checkbox or line number beside a change
to mark or unmark it. Drag down the line numbers to mark or unmark a range.
Shift-click extends the range. Choose **Stage Lines** to include the marked
changes in your next commit, or **Discard Lines** to discard them after confirmation.
In **Unified**, mark both the removed and added lines to take a replacement
together. In **Split**, either checkbox marks the pair. **Esc** clears selected
text first, then marked lines.

In Changes, enable **Tree view** to group files into collapsible folders, or turn
it off for the flat list. **Show unchanged** adds tracked files without local
changes; select one to read its full contents. Ignored files stay hidden. Both
choices are saved in preferences. The tree toggle is also available for a commit's
changed files in History.

## Submodules

In the sidebar, choose **Submodules → + Add Submodule…** and paste a GitHub
HTTPS or SSH URL. Choose a folder relative to the parent repository and an
optional tracking branch. Git stages the new submodule and `.gitmodules`.

Click a submodule in the sidebar or double-click it in **Changes** to open it in
a separate window. After cloning a parent, click an uninitialized submodule to
check out the recorded commit and open it. Git often checks out submodules with
a detached HEAD. Switch to a branch or create one before starting work.

1. Edit, stage, commit and push in the submodule window.
2. Return to the parent window. Select the submodule in **Changes** to compare
   the recorded and checked-out commits.
3. Choose **Stage New Commit**, then commit and push the parent. The parent
   records a specific commit. Local file edits stay inside the submodule.

Right-click a submodule to edit its URL, tracking branch or folder, check out
the commit in the parent index, or update from the remote branch. Review
`.gitmodules` after edits. **Remove Submodule…** asks for confirmation and
stages removal from the parent. It leaves the remote repository intact.

## Stashes

Choose **Stashes → Stash Changes…** or right-click **Changes** in the sidebar.
Enter an optional message and choose whether to include untracked files or leave
staged changes in place. Ignored files stay on disk.

To save just part of your work, right-click a file, folder or multi-selection in
Changes. If other files are staged, unstage them first. Git saves the entire
index even when you specify paths.

Open **Stashes** to search by message, branch or hash. Select a stash to inspect
the saved working tree and any staged changes. Right-click a stash or use the
buttons above its preview.

- **Apply…** restores the changes on your current branch and keeps the stash.
- **Apply & Delete…** deletes the stash only after a successful apply.
- **Delete Stash…** asks for confirmation before removing the stash without applying it.

Enable **Restore which changes were staged** to restore the saved staging state.
If applying causes conflicts, the stash stays available. Review the files in
**Changes** before retrying because some changes may already have applied.

## Browse history

Branch and tag names containing `/` appear in collapsible sidebar folders, including
remote branches. For example, `feature/api/login` appears under **feature → api → login**.
Actions still use the full name.

Click a local branch, remote branch, or tag in the sidebar to see its history without
checking it out. The selected reference is highlighted. Double-click a branch to check
it out, or use its context menu. **All branches** shows the combined history;
`Mod+2` returns to History and `Mod+1` returns to Changes.

In History, **↑** marks local commits to push and **↓** marks incoming commits to
pull. Shared commits have no arrow. **Fetch** updates the comparison. Default
History includes incoming commits, and **All branches** uses the checked-out
branch and its upstream for the arrows.

Drag across text in a commit’s diff, then press **Cmd+C** (**Ctrl+C** on Linux)
or click **Copy**. In **Split**, the selection stays on the side where you started.
Copy preserves tabs and skips line numbers, diff markers and collapsed lines.
Press **Esc** to clear the selection.

## Merge branches

Drag a local or remote branch in the sidebar onto the current branch (marked **●**).
The target highlights when it accepts the drop. Dropping opens the merge dialog with
that branch selected; choose **Merge** to proceed. Press Escape to cancel a drag.

## External diff and merge tools

In **Preferences → Tools**, choose a tool for **External Diff** (any file, staged or
not, and files in history) and **Open in Merge Tool** (conflicted files):

| Preset | Diff | Merge |
| --- | --- | --- |
| Git config | `git difftool` | `git mergetool` |
| MiniDiff | ✓ | ✓ |
| FileMerge (`opendiff`) | ✓ | ✓ |
| Kaleidoscope (`ksdiff`) | ✓ | ✓ |
| Visual Studio Code (`code`) | ✓ | ✓ |
| Meld | ✓ | ✓ |
| Beyond Compare (`bcomp`) | ✓ | ✓ |
| KDiff3 | ✓ | ✓ |
| Custom | your command | your command |

**Git config** uses the `diff.tool` / `merge.tool` settings you already have.
Custom commands run through `/bin/sh` with Git's variables, quoted:

```sh
mytool "$LOCAL" "$REMOTE"                       # diff
mytool "$LOCAL" "$REMOTE" "$BASE" -o "$MERGED"  # merge
```

`$LOCAL` is the old version and `$REMOTE` the new one (for a conflict, ours and
theirs). `$BASE` is the common ancestor and `$MERGED` the file in your working
tree. A conflict counts as resolved when the tool exits with 0 and the file
has no conflict markers left; MiniGit then stages it. On first launch MiniGit
selects MiniDiff if it is installed.

## Keyboard

Open **Preferences → Shortcuts** or choose **Keyboard Shortcuts** from the menu.
Search for an action, click its current binding and press the new keys. Esc cancels
recording. If a key combination is already taken, clear it with **×** on the other
action first. **Reset** restores one default and **Reset All** restores them all.
Shortcuts apply across windows. **Close repository**, **Stage selected lines**
and **Discard selected lines** are available to assign and start without shortcuts.

The table shows the defaults. `Mod` means Command (`⌘`) on macOS and Ctrl on other platforms.

| Action | Keys |
| --- | --- |
| New repository overview window | `Mod+N` |
| Open / clone / new repository | `Mod+O` / `Mod+Shift+O` / `Mod+Shift+N` |
| Close focused window | `Mod+W` |
| Changes / history | `Mod+1` / `Mod+2` |
| Fetch / pull / push | `Mod+Shift+F` / `Mod+Shift+L` / `Mod+Shift+P` |
| New branch / merge / new tag | `Mod+Shift+B` / `Mod+Shift+M` / `Mod+Shift+T` |
| Commit | `Mod+Enter` |
| Refresh / show log | `Mod+R` / `Mod+L` |
| Show in file manager | `Mod+Shift+R` |
| Preferences | `Mod+,` |
| Changes: previous / next row | `↑` / `↓` |
| Changes: select all visible / clear | `Mod+A` / `Esc` |
| Changes: toggle focused row | `Mod+Space` |
| Changes tree: collapse / expand folder | `←` / `→` |
| Changes: stage / unstage selection | `Space` |
| Diff: next / previous change | `n` `p` (or `j` `k`) |
| Diff: unified ⇄ side by side / collapse / whitespace | `u` / `c` / `w` |
| Diff: font size | `+` `−` |

Double-click a file to stage or unstage it, and a branch to check it out.
Right-click files, branches, tags, remotes and commits for more actions.
To change a repository address, right-click its entry under **Remotes** and choose
**Edit Remote URL…**. A separately configured push URL stays unchanged.

## Scope

MiniGit is for everyday Git work, not every Git feature. Interactive rebase and blame are not included for now.

## Contributing

**Code contributions (pull requests) are not accepted.** Prompt
contributions are welcome instead:

1. [Open an issue](https://github.com/signalwerk/miniGit/issues) and describe
   the change as a prompt for an LLM coding agent: what should change, why,
   and how to verify it.
2. If the maintainer accepts it, they run the prompt and commit the result.

## Development

```sh
scripts/demo-repo.sh /tmp/demo              # demo repository with history and changes
cargo run -- /tmp/demo/trail-notes
cargo test                                  # includes a real git workflow and askpass tests
cargo clippy --all-targets
```

| Path | What |
| --- | --- |
| `src/git/` | Runs `git` (`mod.rs`), parses its output (`parse.rs`), repository operations (`repo.rs`) |
| `src/askpass.rs` | Sign-in prompts: askpass helper mode and the socket server |
| `src/worker.rs` | Serial queue for Git operations, background loads |
| `src/tools.rs` | External diff and merge tools |
| `src/diff.rs`, `src/highlight.rs` | Line and word diff, tree-sitter highlighting |
| `src/app.rs` | App state, intents, toolbar, dialogs and status bar |
| `src/ui/` | Views: welcome, sidebar, changes, history, diff, dialogs |
| `src/update.rs` | Self-updater (manifest on GitHub Pages, assets on GitHub Releases) |
| `src/platform/` | macOS menus and "open document" Apple Events |
| `site/` | Landing page deployed to [minigit.signalwerk.ch](https://minigit.signalwerk.ch) |

App bundles and archives:

```sh
scripts/bundle-macos.sh [universal] [--install]   # → target/release/bundle/MiniGit.app
scripts/package-linux.sh [--install]              # → target/release/MiniGit-linux-<arch>.tar.gz
```

**Icons:** `assets/icon.svg` is the source. `scripts/make-icons.sh` (macOS,
`brew install resvg`) renders the PNGs, the `.icns` and the website icons; commit
the results.

**Screenshots:** `scripts/screenshots.py` (macOS) builds the app, creates demo
repositories and captures `site/img/{changes,history,conflict}.png` at 2× with
isolated settings and no global Git config. It needs Screen Recording permission
for the terminal. On Linux, `scripts/capture-linux.sh` renders a view headlessly
with Xvfb.

### Releases

```sh
scripts/release.sh patch        # or minor / major / 1.2.3
```

The script bumps the version, runs the tests, refreshes the screenshots, then
commits, tags `vX.Y.Z` and pushes after a confirmation. The tag triggers
[`.github/workflows/release.yml`](.github/workflows/release.yml), which builds
the universal macOS app and the Linux archive, attaches them to a GitHub Release,
and deploys `site/` with `update.json` to GitHub Pages. The app reads
`https://minigit.signalwerk.ch/update.json`; release assets must be public for
updates to work.

## License

[MIT](LICENSE)

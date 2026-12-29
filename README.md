<h1><img src="assets/logo.svg" alt="" width="48" height="48" align="center"> stak</h1>

A terminal UI for stacked pull requests that only ever merges upward.

A stack is a chain of branches, each built on the one below it, with its own
pull request against that branch. When a branch gets new commits, stak merges
it into the branch above, then that one into the next, up to the top. Nothing
is rebased and nothing is force-pushed, so reviewers' comments stay attached
and teammates can push to the same branches.

```
main ──● schema ──● api ──● validation ──● ui ──● analytics ──● flags
         #412       #413     #414          #415    #417          #418
```

![A stack of five branches in stak. One has a new commit, the three above it are marked out of sync, and the sync plan is on the right.](assets/screenshots/out-of-sync.png)

## What it does

- **Stack view.** Every branch in the stack with its PR, commit count and
  status: in sync, behind its parent, or waiting on a lower branch. It also
  shows how each branch compares with `origin`.
- **Sync.** Merges each out-of-date branch into the one above it, bottom to
  top. On a conflict it stops, lists the conflicted files with a preview, and
  opens them in your editor. You commit the merge and carry on, or abort and
  every branch goes back where it was. If you quit mid-sync, stak picks up on
  the same step next time.
- **Finish.** Pushes the branches that changed and opens or updates their pull
  requests, fixing any PR whose base is wrong. Each PR's description gets a
  map of the whole stack. A failed push doesn't stop the others, and running
  it again retries only what failed.
- **Edits.** Change the stack's base, reorder branches, add or remove a branch,
  and land the bottom PR once it merges. Each edit shows a preview before it
  runs, and the last one can be undone.
- **Set up.** Finds chains in your existing branches and adopts them as
  stacks, or rebuilds a stack from open PRs on GitHub. Outside a repository it
  lists recent repositories, and can `git init`, clone or open a path.

## Screenshots

**A stack in sync.** stak's own ten pull requests, each with its PR number and
status.

![stak showing its own stack of ten branches, all in sync](assets/screenshots/stack-view.png)

**A stack behind `main`.** Six feature branches in pesa-view, with the merges
that will bring them up to date.

![stak showing six pesa-view branches waiting to sync after main got two new commits](assets/screenshots/behind-main.png)

**A conflict during a sync.** stak stops at the merge that failed and shows
which lines clash.

![A sync paused on a merge conflict, with the conflicted file and a preview](assets/screenshots/merge-conflict.png)

<details>
<summary>More screenshots: reordering branches and detecting stacks</summary>

**Reordering.** Move a branch and see the merges it needs before you apply it.

![The reorder screen with a branch moved up and the resulting merges listed](assets/screenshots/reorder.png)

**Detecting stacks.** The first time you open a repository, stak looks for
chains in its branches.

![stak offering to adopt a chain of ten branches as a stack](assets/screenshots/detect-stacks.png)

</details>

## Requirements

- git 2.30 or newer
- For GitHub features, one of these:
  - the [GitHub CLI](https://cli.github.com/), signed in with `gh auth login`
  - a token in `STAK_GITHUB_TOKEN`, `GH_TOKEN` or `GITHUB_TOKEN`

stak runs on Linux, macOS and Windows.

## Install

On macOS and Linux, and in Git Bash on Windows:

```sh
curl -fsSL https://raw.githubusercontent.com/Ogwenya/stak/main/install.sh | sh
```

In PowerShell on Windows:

```powershell
irm https://raw.githubusercontent.com/Ogwenya/stak/main/install.ps1 | iex
```

Both download the latest release and verify its checksum.

stak goes into `/usr/local/bin` on macOS and Linux, using `sudo` if that folder
needs it. On Windows it goes into `%LOCALAPPDATA%\Programs\stak`, which is added
to your `PATH`.

### Update

```sh
stak update
```

Or press `u` in stak: once to check for a new version, and again to install it.
Both replace the copy of stak you're running with the latest release.

### Uninstall

```sh
stak uninstall
```

This removes the program and leaves your settings. To delete stak's key
bindings, settings, list of recent repositories and log as well, use
`stak uninstall --purge`. Your repositories and the stacks saved in them are
never touched.

### Choose a version or folder

On macOS and Linux, and in Git Bash:

```sh
curl -fsSL https://raw.githubusercontent.com/Ogwenya/stak/main/install.sh | sh -s -- v0.1.0
curl -fsSL https://raw.githubusercontent.com/Ogwenya/stak/main/install.sh | STAK_INSTALL="$HOME/.local/bin" sh
```

In PowerShell, set either of these before running the install command:

```powershell
$env:STAK_VERSION = "v0.1.0"
$env:STAK_INSTALL = "C:\tools\stak"
```

### Build from source

This needs Rust 1.85 or newer, and installs `stak` into `~/.cargo/bin`:

```sh
git clone https://github.com/Ogwenya/stak.git
cd stak
cargo install --locked --path crates/stak-tui
```

## Usage

Run it inside a repository:

```sh
stak
```

Or give it the path to one:

```sh
stak ~/code/payments-service
```

If the repository has no stacks yet, stak offers to detect them from your
branches, start one from the current branch, or import one from GitHub.

If someone opens a PR on GitHub on top of your stack's top branch, press `f` to
fetch and stak adds it to the stack. If you then take it out with `x` or `z`,
stak leaves it out until you add it with `i` or restart stak and fetch.

`stak --version` prints the version, the config folder and the log file.

### Keys

Press `?` on any screen to see every key for that screen. The main ones are:

| Key | Stack view | Sync |
|---|---|---|
| `s` | sync the stack | |
| `p` | push and update PRs (Finish) | push |
| `f` | fetch | |
| `b` | change the stack's base | |
| `r` | reorder branches | |
| `x` | remove a branch | |
| `a` | add a branch | |
| `n` | new stack | |
| `z` | undo the last edit | |
| `i` | add new PRs from GitHub, or import a stack | |
| `u` | update stak | |
| `l` | land the bottom PR | |
| `o` | check out the branch | |
| `t` | open a shell in the repository | open a shell in the repository |
| `e` | | open the file in `$EDITOR` |
| `c` | | check the conflicts again |
| `⏎` | open the PR | continue |
| `a` | | abort the sync |
| `↑` `↓` / `j` `k` | move | move between files |
| `tab` | switch pane | switch pane |
| `[` `]` | previous / next stack | |
| `q` | quit | quit |

The mouse works too: click a stack, a branch, a file or a button.

## Configuration

### Key bindings

Put a `config.json5` file in the config folder to change keys. Bindings are
grouped by screen, and only the keys you list change:

```json5
{
  keybindings: {
    Stack: {
      "<S>": "Sync",       // shift+s syncs
      "<s>": "Unbound",    // and plain s does nothing
    },
  },
}
```

The screens are `Global`, `NoRepo`, `NoStacks`, `Stack`, `Sync`, `Commit`,
`Reorder`, `EditBase`, `Remove`, `Picker` and `Message`. See
[`crates/stak-tui/.config/config.json5`](crates/stak-tui/.config/config.json5)
for the defaults and every action's name. The key hints at the bottom of the
screen follow your bindings.

### Environment variables

| Variable | Effect |
|---|---|
| `STAK_CONFIG` | Folder for `config.json5`. Defaults to the system's config folder. |
| `STAK_DATA` | Folder for recent repositories, settings and the log. Defaults to the system's data folder. |
| `STAK_LOG` | Log detail, such as `debug` or `stak_core=trace`. |
| `STAK_COLOR` | Force a colour mode: `truecolor`, `256`, `16` or `none`. |
| `NO_COLOR` | Turn colour off. |
| `STAK_GITHUB_TOKEN` | GitHub token. Checked before `GH_TOKEN`, `GITHUB_TOKEN` and `gh auth token`. |
| `$VISUAL` / `$EDITOR` | Editor for conflicts and merge messages. |

### Where stak keeps things

- Stacks are saved in `.git/stak/stacks.json` inside each repository, so they
  stay with the repository and never get committed.
- A sync in progress is saved in `.git/stak/sync.json`, so it survives a quit.
- Each run writes `stak.log` in the data folder. Attach it to bug reports.

## Development

The project is a Cargo workspace:

| Crate | What's in it |
|---|---|
| `crates/stak-core` | All the git, GitHub and stack logic: the git runner, the stack model and store, the sync engine, edits, Finish and detection. |
| `crates/stak-tui` | The terminal UI, built with [Ratatui](https://ratatui.rs). It builds the `stak` binary. |
| `crates/stak-testkit` | Test helpers, including `TestRepo`, which builds throwaway git repositories. |

```sh
cargo build
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo fmt --all
```

The tests run against real git repositories in temporary folders and never
contact GitHub.

### Releasing

Every push to `main`, including a merged pull request, runs
[a workflow](.github/workflows/release.yml) that tests stak and builds it for
macOS, Linux and Windows. If the version in `Cargo.toml` has no release yet, the
workflow publishes one, which the install scripts and `stak update` then use.

To release a new version, raise `version` in `Cargo.toml`, run `cargo build` to
update `Cargo.lock`, and merge both into `main`. Nothing is published if a test
or a build fails.

## License

[MIT](LICENSE)

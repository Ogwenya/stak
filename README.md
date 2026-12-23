# stak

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

## Requirements

- git 2.30 or newer
- Rust 1.85 or newer, to build it
- For GitHub features, one of these:
  - the [GitHub CLI](https://cli.github.com/), signed in with `gh auth login`
  - a token in `STAK_GITHUB_TOKEN`, `GH_TOKEN` or `GITHUB_TOKEN`

stak runs on Linux, macOS and Windows.

## Install

```sh
git clone git@github.com:Ogwenya/stak.git
cd stak
cargo install --path crates/stak-tui
```

This installs the `stak` binary into `~/.cargo/bin`.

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
| `u` | undo the last edit | |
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
contact GitHub. CI runs formatting, clippy and the tests on Linux, macOS and
Windows for every pull request.

## License

[MIT](LICENSE)

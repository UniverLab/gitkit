---
title: CLI Reference
description: Every gitkit command and flag.
order: 8
---

# CLI Reference

```
gitkit [command] [options]
```

Running `gitkit` with no command starts the interactive wizard.

## Core

| Command | Description |
|---|---|
| `gitkit` / `gitkit init` | Interactive wizard to configure the repo |
| `gitkit status` | Show current configuration status, including per-hook health |
| `gitkit status --repair` | Set the executable bit on every dormant hook |
| `gitkit status --strict` | Exit non-zero if any hook is dormant (for CI) |
| `gitkit status --global` | Machine-wide: every repo gitkit has touched, health read from disk |
| `gitkit status --global --prune` | Also remove registry entries whose repo no longer exists |
| `gitkit status --json` | Same status as machine-readable JSON on stdout (see below) |
| `gitkit status --global --json` | Same machine-wide view as machine-readable JSON on stdout |
| `gitkit status --scan <DIR>` | Discover repos with gitkit hooks under DIR and register them |

With `--json`, stdout carries exactly one JSON object and nothing else — no
banners, no status lines, no update notice — so another program can parse it
directly. The repo payload has `in_repo`, `repo_root` (`null` outside a
repo), `hooks` (one row per hook, or per dispatcher part with `part` set and
`part: null` for standalone hooks; each row is `hook`, `part`, `name`,
`health` where health is `active`, `dormant`, `modified`, or
`modified_dormant`), `lock` (the exact `lock status --json` schema), and
`signing` (`format`, `signing_key`, `key_exists`, `commit_gpgsign`,
`tag_gpgsign`, `allowed_signers_file`, all read from local git config and
disk — never `gh`, never the network). With `--repair`, dormant hooks are
fixed first so the JSON reflects post-repair health. With `--strict`, the
JSON is still printed first and the process then exits `1` when a hook is
dormant. The `--global --json` payload has `repos` (one row per registry
path: `path`, `exists`, `healthy`, `hooks` with `name`, `hook`, `health`
where health adds `absent`, and `lock` which is `null` for gone repos) plus
`summary` (`total`, `healthy`, `gone`, `dormant`, `pruned`; `pruned` is `0`
unless `--prune` removed gone entries). A bare `--global` never modifies the
registry; only `--prune` removes entries. Combined with `--scan`,
`--json` ignores the scan and emits the repo JSON payload instead.
| `gitkit clone <repo> [dir]` | Clone a repository and run the wizard |
| `gitkit clone -b <branch> <repo>` | Clone a specific branch |

## Hooks

| Command | Description |
|---|---|
| `gitkit hooks add <builtin>` | Install a built-in hook (hook type inferred) |
| `gitkit hooks add <hook> <command>` | Install a custom shell command as a hook |
| `gitkit hooks list` | List installed hooks |
| `gitkit hooks list --available` | Show all built-in hooks with descriptions |
| `gitkit hooks remove <hook>` | Remove an installed hook |
| `gitkit hooks show <hook>` | Print hook content |

Built-ins include `conventional-commits` (`commit-msg`) and
`conventional-commits-push` (`pre-push`), which validates Conventional
Commits subjects across the pushed range — see [Hooks](hooks.md).

## Lock

| Command | Description |
|---|---|
| `gitkit lock` | Block commits until `gitkit unlock` |
| `gitkit lock --reason <msg>` | Set the message shown on a blocked commit |
| `gitkit lock --timeout <duration>` | Auto-expire the lock, e.g. `30m`, `2h` |
| `gitkit lock --push` | Also block pushes (in addition to commits) |
| `gitkit lock --all` | Block both commits and pushes |
| `gitkit lock status` | Show whether a lock is active, its reason and expiry |
| `gitkit lock status --json` | Show lock status as machine-readable JSON with exit code signal |
| `gitkit unlock` | Remove the lock and restore any backed-up hook |

`git commit --no-verify` and `git push --no-verify` bypass the lock — see [Lock](lock.md) for why
that is accepted rather than defended against.

## Uninstall

| Command | Description |
|---|---|
| `gitkit uninstall` | Remove gitkit hooks from every repository it has touched |
| `gitkit uninstall --data` | Also remove local state under `~/.gitkit` (builds, registry) |
| `gitkit uninstall --yes` | Skip the confirmation prompt |
| `gitkit uninstall --dry-run` | Print what would be done without changing anything |

By default, `gitkit uninstall` lists every repository in the registry, shows what hooks are
installed, and asks for confirmation before removing anything. It restores any hand-written hook
that gitkit had absorbed when it first installed its dispatcher. The gitkit binary itself is never
removed — see [Installation](installation.md#uninstall) for how to remove it.

## Ignore

| Command | Description |
|---|---|
| `gitkit ignore add <templates>` | Generate/merge `.gitignore` via gitignore.io |
| `gitkit ignore list [filter]` | List available templates |

## Attributes

| Command | Description |
|---|---|
| `gitkit attributes init` | Apply line-endings preset to `.gitattributes` |

## Config

| Command | Description |
|---|---|
| `gitkit config apply defaults` | `push.autoSetupRemote`, `help.autocorrect`, `diff.algorithm` |
| `gitkit config apply advanced` | `merge.conflictstyle zdiff3`, `rerere.enabled` |
| `gitkit config apply delta` | `core.pager delta` |
| `gitkit config show` | Show current git config values |

Scope: `--global` (all repos) or `--local` (current repo). Default is
`--local` inside a repo, `--global` otherwise.

## Signing

| Command | Description |
|---|---|
| `gitkit sign setup` | Set up SSH commit signing and verify it — see [Signing](signing.md) |
| `gitkit sign setup --dry-run` | Print planned signing actions without changing anything |
| `gitkit sign setup --no-upload` | Set up signing without uploading the key to GitHub |

## Builds

| Command | Description |
|---|---|
| `gitkit build list` | List saved builds |
| `gitkit build save <name>` | Save current repo config as a build |
| `gitkit build apply <name>` | Apply a saved build |
| `gitkit build delete <name>` | Delete a saved build |

## Update

| Command | Description |
|---|---|
| `gitkit update` | Fetch the latest stable release and ask before replacing the running binary |
| `gitkit update --check` | Report only: exit `0` current, `1` update available, `2` check could not complete; changes nothing |
| `gitkit update --yes` | Skip the confirmation prompt |

**Exit codes** (both forms): `0` up to date or nothing installed, `1` an
update is available (`--check` only), and `2` the update check could not
complete — network, DNS, TLS, an HTTP error (≥ 400) or an unparsable
response — after one stderr line naming the cause.

`gitkit update` is explicit: it always asks first and the answer defaults to
**No**, so gitkit never rewrites itself behind your back. Drafts, prereleases
and non-semver tags are skipped, the downloaded asset is SHA256-verified
against the release's `SHA256SUMS.txt` when one ships, and the binary is
swapped atomically (same-directory temporary file plus rename; on Windows the
running `.exe` is moved aside to `<exe>.old` first, since a running executable
cannot be replaced in place). Windows x86_64 self-updates from the published
`.zip` asset (`gitkit-vX.Y.Z-x86_64-pc-windows-msvc.zip`); other platforms use
`.tar.gz`. On a platform with no published asset the command prints a notice
that self-update is unavailable there (naming the platform and pointing at
GitHub Releases or `cargo install --force gitkit`) and changes nothing.
A cargo-managed install is left alone — the command prints
`installed with cargo — run: cargo install --force gitkit`. Requests honour
`HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY` (upper and lower case), the same way
the other UniverLab tools do, and version lines print no `v` prefix
(`gitkit 0.0.1 → 0.6.0`). The background check (`GITKIT_NO_UPDATE_CHECK`) only
prints a one-line notice pointing at `gitkit update` and never installs.

## Global flags

| Flag | Description |
|---|---|
| `--yes`, `-y` | Skip confirmation prompts |
| `--force`, `-f` | Overwrite existing files |
| `--dry-run` | Preview changes without applying |
| `--help` | Show help for any command |
| `--version` | Show gitkit version |

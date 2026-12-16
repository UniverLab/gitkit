---
title: Hooks
description: Built-in hooks (conventional commits, push-range validation, no-body messages, AI trailer rejection, secret detection, branch naming, invisible Unicode detection, user-defined message rules) and custom shell commands.
order: 4
---

# Hooks

## Built-in hooks

Built-ins are embedded in the binary — no network required.

| Name | Hook | Description |
|---|---|---|
| `conventional-commits` | `commit-msg` | Validates Conventional Commits format |
| `conventional-commits-push` | `pre-push` | Validates Conventional Commits subjects across the pushed commit range |
| `no-body` | `commit-msg` | Rejects a commit message that has a body |
| `no-trailers` | `commit-msg` | Rejects commit messages carrying AI attribution trailers |
| `message-rules` | `commit-msg` | Validates commit messages against user-defined regex rules in `.gitmessage-rules.json` |
| `no-secrets` | `pre-commit` | Detects common secret patterns in staged changes |
| `branch-naming` | `pre-commit` | Validates branch name matches convention |
| `no-invisibles` | `pre-commit` | Rejects added lines carrying invisible Unicode characters |

```bash
gitkit hooks list --available   # see all built-ins with descriptions
gitkit hooks add no-secrets     # install one (hook type inferred)
```

### `conventional-commits`

Validates that the **subject line** (the first line only — a conventional-looking
line further down the message doesn't count) matches
`<type>(<scope>): <description>`, where `<type>` is one of `feat`, `fix`,
`docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore` or
`revert`, and `<scope>` is optional. A breaking change can be marked with a
`!` before the colon, with or without a scope: `feat!: drop the v1 endpoint`
or `feat(api)!: drop the v1 endpoint`.

### `conventional-commits-push`

Validates the **subjects** of every commit in the pushed range, so commits
created with `git commit --no-verify` — or by tools that never ran the local
hooks — are still checked before they leave the repository. Git hands the
`pre-push` hook one `<local_ref> <local_sha> <remote_ref> <remote_sha>` line
per pushed ref on stdin: deleting a remote branch pushes nothing and always
succeeds; pushing a brand-new branch (zero `remote_sha`) checks every commit
not on any remote; otherwise only the `remote_sha..local_sha` range is
checked. Each remaining subject must match
`<type>(<scope>): <description>` with the same types as
`conventional-commits`, including the `!` breaking-change form. Revert
(`Revert "..."`), merge (`Merge ...`), `fixup!` and `squash!` subjects are
auto-generated and exempt — but only skipped, so the rest of the range is
still checked. A failing push lists each offending commit as `<short_sha>
<subject>` with the expected format. Bodies and trailers are out of scope
here — `no-body` and `no-trailers` stay `commit-msg` hooks.

```bash
gitkit hooks add conventional-commits-push
```

### `no-body`

Rejects a commit message that has a body. A conforming message is one line,
with any number of trailing newlines. The subject line already says what
changed; a bulleted restatement of the diff adds nothing `git show` can't
show better, and it pushes the one thing prose is good at — *why* — out of
the message. That narrative belongs in the pull request description, not
the commit body.

The only body this hook accepts is a **breaking-change footer**: a blank
line followed by `BREAKING CHANGE:` or `BREAKING-CHANGE:` (uppercase, per
the Conventional Commits spec — a lowercase `breaking change:` is not
recognized) and nothing else. The footer's own description may wrap onto
continuation lines, but a paragraph before it or a bullet list after it is
rejected — the exception is for stating a breaking change, not a loophole
for arbitrary bodies. For a breaking change that fits in the subject, use
`conventional-commits`'s `!` form instead and skip the body entirely.

Revert (`Revert "..."`), merge (`Merge branch '...'`), `fixup!` and
`squash!` commit messages are auto-generated, not hand-authored, and are
always accepted regardless of body.

### `no-trailers`

Rejects a commit whose message contains any of the attribution trailer keys
`Co-Authored-By:`, `Signed-off-by:`, `Generated-with:`, `Assisted-By:`,
`AI-Assisted-By:` or `Claude-Session:` (matched case-insensitively, with
optional whitespace before the colon), or the phrase "Generated with". Every
line of the message is scanned — including the subject line, so a trailer
smuggled onto the subject after a semicolon is rejected too. Ordinary
subjects carrying a colon or an email address without a trailer key are
accepted. Revert (`Revert "..."`), merge (`Merge branch '...'`), `fixup!`
and `squash!` commit messages are auto-generated, not hand-authored, and are
always accepted. The commit is refused with the offending line and its line
number; it never rewrites your message.

### `message-rules`

Validates the commit message against **rules you define** in a committed
file at `.gitmessage-rules.json` in the repository root. Each rule is
a regex pattern with a direction (`must_match` or `must_not_match`), a
scope (`subject` or `whole_message`), and a message shown when the rule
fires. Because the rules file is tracked by git, it travels with the
repository and applies to everyone who clones it.

#### Configuring rules

Create `.gitmessage-rules.json` in the repository root with a JSON
array of rules:

```json
[
  {
    "name": "jira-prefix",
    "pattern": "^[A-Z]+-\\d+",
    "direction": "must_match",
    "scope": "subject",
    "message": "Subject must start with a JIRA ticket prefix (e.g. PROJ-123)"
  }
]
```

A negative rule — forbidding something — uses `must_not_match`:

```json
[
  {
    "name": "no-trailer-in-subject",
    "pattern": "Co-Authored-By:",
    "direction": "must_not_match",
    "scope": "subject",
    "message": "Subject must not contain trailer lines; move Co-Authored-By to the body"
  }
]
```

Commit this file to the repository so every contributor shares the same
rules.

#### Directions

- **`must_match`** — the pattern must match the scoped text. A JIRA prefix
  rule is a positive match: the subject must contain `^[A-Z]+-\d+`.
- **`must_not_match`** — the pattern must not match. A forbidden-trailer
  rule is a negative match: the subject must not contain `Co-Authored-By:`.
  This catches what `no-trailers` misses — a trailer smuggled into the
  subject line after a semicolon.

#### Scopes

- **`subject`** — only the first line of the commit message is checked.
- **`whole_message`** — the entire commit message (subject, body, trailers)
  is checked.

#### Installing

```bash
gitkit hooks add message-rules
```

If no rules are configured, the command refuses with a clear message rather
than installing a hook that always passes. Patterns are validated at install
time — a regex that does not compile is rejected immediately, naming the
rule and the compile error, not deferred to commit time.

#### Regex flavour

Patterns use **Rust's `regex` crate** syntax, which is ERE-like: character
classes, alternation, grouping, anchors, and quantifiers all work. **No
lookahead, lookbehind, or backreferences** — if a pattern uses these PCRE
features, it will be rejected at configuration time with a compile error.
When in doubt, test the pattern with `rg '<pattern>'` (ripgrep uses the
same engine).

The installed hook delegates to `gitkit` itself for regex evaluation, so
the same engine that validated the pattern at install time evaluates it at
commit time — no lossy conversion to POSIX ERE.

#### Multiple rules

All rules run on every commit. The hook reports **every** failing rule, not
just the first, then exits non-zero. Rules compose — a JIRA prefix rule and
a subject-length rule are separate rules that fire independently.

Revert (`Revert "..."`), merge (`Merge branch '...'`), `fixup!` and
`squash!` commit messages are auto-generated and are always accepted
regardless of rules.

### `branch-naming`

Validates that the current branch name matches
`main|master|develop|release/*|hotfix/*|feat/*|feature/*|fix/*|chore/*|canopy/*`.
The `canopy/*` prefix covers branches created by Canopy sandbox runs, so
commits inside a sandbox are not refused for their branch name.

Override the pattern per repository with `git config gitkit.branchPattern`:

```bash
git config gitkit.branchPattern '^(main|release/.+|PROJ-[0-9]+/.+)$'
```

When set and non-empty, the hook validates the branch name against that
extended regex instead of the default, and prints the override as the
expected pattern when the branch is refused.

### `no-invisibles`

Rejects a commit that **adds** a line containing an invisible Unicode
character: zero-width characters (ZWSP, ZWNJ, ZWJ, word joiner, a
mid-string BOM, Mongolian vowel separator), bidirectional control
characters (which also enable ["Trojan Source"](https://trojansource.codes/)
attacks, where displayed code order differs from compiled order), or
Unicode tag characters (U+E0000–U+E007F, which have no rendering at all).
This is the class of character used to carry provenance marks into pasted
text, and the class that survives copy-paste into a repository unnoticed.

This hook finds **invisible characters**, not watermarks in general. Some
text watermarks are carried in the *choice* of ordinary words rather than
in any extra character — those are undetectable by inspecting codepoints,
and this hook makes no claim about them.

**Scope: only lines this commit adds.** The staged diff is read directly
(via `git diff --cached`); lines the commit doesn't touch are never
scanned, even if they carry an invisible character from years ago. Touching
one line in a large file should not block your commit over someone else's
character on a line you didn't write. A repository-wide sweep for
pre-existing invisible characters is a deliberate, separate action, not
something a commit hook should ambush you with. Renamed files are handled
the same way: git's rename detection (`-M`) means a pure rename with no
content change produces no scannable lines, and a rename that also edits
content only exposes the lines that actually changed.

Two characters are deliberately **out of scope** even though they can look
invisible: variation selectors (e.g. U+FE0F, which selects the emoji
presentation of the preceding character — stripping it changes the
rendered glyph, and in something like `derive_key("🔑🛡️")` it would change
the derived key) and NBSP/soft hyphen (both have legitimate uses in prose
and typesetting). A byte-order mark as the very first character of a file
is not flagged either; a `U+FEFF` anywhere else in the file is.

U+200D ZERO WIDTH JOINER is flagged unconditionally, including inside
legitimate multi-person emoji sequences — telling a "load-bearing" ZWJ
apart from a smuggled one would need an emoji-sequence table this hook
doesn't carry, so it accepts that false positive rather than risk missing
a real one.

The commit is refused with each occurrence's file, line, column and
codepoint (e.g. `README.md:2:7: U+200B ZERO WIDTH SPACE`) — the character
can't be found by eye, so the report has to say exactly where it is. Like
`no-secrets`, it only ever rejects; it never rewrites your files.

Unlike the other built-ins, the installed hook execs back into `gitkit`
itself (`gitkit hooks scan-invisibles`) rather than doing the check in
`sh` — correct codepoint and column reporting needs real Unicode-aware
text handling.

## Custom hooks

Wire any shell command into a git hook:

```bash
gitkit hooks add pre-push "cargo test"
```

## Managing hooks

```bash
gitkit hooks list            # list installed hooks
gitkit hooks show <hook>     # print hook content
gitkit hooks remove <hook>   # remove an installed hook
gitkit hooks remove 00-preexisting   # drop a broken gitkit-owned copy (below)
```

The `gitkit` wizard also shows installed hooks, pre-selects them and
allows removal interactively.

Installing while a lock is active is safe: if `.git/hooks/<hook>` is
gitkit's own lock hook, gitkit leaves it in place instead of adopting it
as `00-preexisting`. Your real hook (from `<hook>.gitkit-orig`) is moved
into `gitkit.d/<hook>/00-preexisting`, and the dispatcher is staged where
the lock chains to — so the lock keeps running your hook, and `gitkit
unlock` later restores a working hook.

Installing over a hook that an older gitkit installed updates it in place:
a hook gitkit recognizes as its own (by marker or by its known script
text, including scripts from before markers existed) is replaced with the
current built-in, never kept as `00-preexisting`. Only a hook gitkit does
not recognize is preserved as `00-preexisting` and keeps running first.

## Hook health

A hook file that exists is not the same as a hook that runs. Git silently
ignores a hook file that isn't marked executable — it doesn't error, it just
never fires, and the only sign is a warning
(`hook was ignored because it's not set as executable`) that's easy to miss
in commit scrollback. `gitkit status` reports each installed hook's actual
health, not just its presence:

```bash
gitkit status
```

```
Hooks:
  ✓ conventional-commits (commit-msg) — active
  ✗ no-secrets (pre-commit) — dormant: not executable, so git ignores it and never runs it (fix with `gitkit status --repair`)
  ~ pre-push — modified: "cargo test"
```

- **active** — installed, executable, matches a built-in verbatim. Git runs it.
- **dormant** — installed and matches a built-in verbatim, but is not
  executable. **Git ignores it.** This is the state a broken install or a
  lost executable bit leaves behind.
- **modified** — installed, but its content doesn't match any built-in
  (a hand-edited built-in, or a custom command installed with
  `gitkit hooks add <hook> "<command>"`). Not an error — gitkit never
  touches it.
- **broken** — a `00-preexisting` part that is itself a gitkit-owned file
  (for example an adopted lock hook from before gitkit learned to tell its
  own hooks apart from yours). Running it would re-enter the hook chain, so
  the dispatcher and lock hooks carry a depth guard that stops the cycle
  with `gitkit: hook recursion detected` instead of fork-bombing. Both
  `gitkit status` and `gitkit hooks list` flag it and point at
  `gitkit hooks remove 00-preexisting`, which removes gitkit-owned copies
  only — a genuine hand-written `00-preexisting` hook is refused and kept.

A hook with no file at all simply doesn't appear in the list.

```bash
gitkit status --repair   # sets the executable bit on every dormant hook
gitkit status --strict   # exits non-zero if any hook is dormant (for CI)
```

`--repair` only sets the executable bit on hooks classified `dormant` — the
content already matches a built-in verbatim, so there's nothing to rewrite.
It never touches a `modified` hook (that might be a deliberate edit) and
never installs a hook that isn't there at all (that's what `hooks add` is
for). A bare `gitkit status` never modifies anything; `--repair` is always
opt-in.

On Windows the executable bit doesn't exist, so a hook there is never
reported `dormant`.

## Machine-wide status

`gitkit status` only looks at the current repository. If a hook goes dormant
in a repo you aren't currently sitting in, nothing tells you — that's how a
hook can silently stop running for months.

`gitkit status --global` answers "which repositories on this machine has
gitkit touched, and are they healthy?" in one screen:

```bash
gitkit status --global
```

Every time `hooks add`, `init`, `config`, `ignore`, `attributes` or
`build apply` touches a repository, gitkit records its absolute path in
`~/.gitkit/registry.toml` — alongside a timestamp and what was applied.
That registry only ever supplies *where to look*. `--global` re-reads every
hook's health straight from disk at query time, using the same
active/dormant/modified/absent states as a local `gitkit status`; it never
trusts the registry's own record of what was installed. Delete a hook by
hand, or delete the whole repository, and `--global` reports exactly that —
`absent` or `gone` — instead of repeating a stale claim.

```bash
gitkit status --global --prune   # also drop registry entries for repos that no longer exist
```

A bare `--global` never modifies anything; pruning is opt-in.

Repositories configured before the registry existed aren't in it yet.
Adopt them with an explicit scan:

```bash
gitkit status --scan ~/Projects   # find repos with gitkit hooks under a directory and register them
```

`--scan` never runs implicitly and never defaults to `$HOME` — you always
name the directory. It skips noisy directories (`node_modules`, `target`,
`.cargo`, ...) and never follows symlinks out of the directory you gave it.

## Machine-readable status

`gitkit status --json` exposes the same state as machine-readable JSON on
stdout for external tools (such as Mission Control), so they never have to
parse human prose or read gitkit's internal files. Stdout carries exactly
one JSON object and nothing else — no banners, no status lines, no update
notice — and no network calls are made (`gh` is never spawned).

```bash
gitkit status --json
```

```json
{"in_repo":true,"repo_root":"/home/you/myrepo","hooks":[{"hook":"pre-commit","part":null,"name":"no-secrets","health":"active"}],"lock":{"active":false,"operations":[],"locked_at":null,"expires_at":null,"reason":null,"expired":false},"signing":{"format":"ssh","signing_key":"/home/you/.ssh/id_ed25519.pub","key_exists":true,"commit_gpgsign":true,"tag_gpgsign":true,"allowed_signers_file":null}}
```

- `in_repo` / `repo_root` — whether the current directory is inside a
  repository (`repo_root` is `null`, `hooks` is empty, and `lock` is the
  inactive payload outside one).
- `hooks` — one row per installed hook: dispatcher-composed hooks list each
  part individually with `part` set, standalone hooks carry `part: null`.
  `health` is `active`, `dormant`, `modified`, or `modified_dormant`.
- `lock` — the exact `gitkit lock status --json` schema (see [Lock](lock.md));
  reuses the same reader, so the two can never drift.
- `signing` — `format`, `signing_key`, `key_exists`, `commit_gpgsign`,
  `tag_gpgsign`, and `allowed_signers_file`, read from local git config and
  disk only.

`--repair` and `--strict` compose with `--json`: repair runs first so the
emitted JSON reflects post-repair health, and `--strict --json` still prints
the JSON first, then exits `1` when a hook is dormant (for CI).

```bash
gitkit status --global --json
gitkit status --global --json --prune   # also drop registry entries for repos that no longer exist
```

The machine-wide payload has `repos` — one row per registry path with
`path`, `exists`, `healthy`, `hooks` (`name`, `hook`, and `health`, which
adds `absent` for a hook deleted by hand), and `lock` (the lock schema, or
`null` for gone repos) — plus `summary` with `total`, `healthy`, `gone`,
`dormant`, and `pruned` (`pruned` is `0` unless `--prune` removed gone
entries). As with the human-readable form, a bare `--global --json` never
modifies the registry.

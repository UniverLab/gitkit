---
title: SSH commit signing
description: Set up SSH commit signing with gitkit sign setup.
order: 9
---

# SSH commit signing

GitHub rulesets can require verified signatures on every commit.
`gitkit sign setup` configures SSH commit signing in one command: it finds
or generates an ed25519 key, writes the five git config keys, maintains
`allowed_signers`, uploads the key to GitHub, and proves the setup with a
throwaway signed commit.

```bash
gitkit sign setup
```

## What setup does

1. **Key** — uses `--key` when given; otherwise reuses
   `~/.ssh/id_ed25519_signing.pub` (or `~/.ssh/id_ed25519.pub`), or
   generates `~/.ssh/id_ed25519_signing` with
   `ssh-keygen -t ed25519 -N "" -C "<user.email>"`. Existing files are
   never overwritten.
2. **Git config** — sets `gpg.format = ssh`, `user.signingkey`,
   `commit.gpgsign = true`, `tag.gpgsign = true`, and
   `gpg.ssh.allowedSignersFile` (default
   `~/.config/git/allowed_signers`).
3. **allowed_signers** — appends
   `<email> namespaces="git" <type> <data>` when it is not already there.
   Requires `user.email` to be configured in git.
4. **GitHub upload** — registers the public key via
   `gh ssh-key add --type signing` when `gh` is installed and
   authenticated. Otherwise it prints the manual command and continues.
5. **Verification** — creates an empty signed commit in a throwaway repo
   and checks for a `Good "git" signature`.

## Flags

| Flag | Description |
|---|---|
| `--key <PATH>` | Explicit public or private key; skips discovery and generation |
| `--global` / `--local` | Git config scope (mutually exclusive; default is `--local` inside a repo, `--global` outside) |
| `--no-upload` | Skip the GitHub upload |
| `--yes`, `-y` | Skip confirmation prompts |
| `--dry-run` | Print planned actions without changing anything |

## Status report

`gitkit status` ends with a `Signing:` section showing `gpg.format`,
`commit.gpgsign`, `tag.gpgsign`, `user.signingkey` (and whether the file
exists), `gpg.ssh.allowedSignersFile` (and whether it exists), and the
GitHub signing-key registration when `gh` is available.

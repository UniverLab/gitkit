//! Shell hooks `gitkit lock` installs while a lock is active.
//! Kept here so `mod.rs` stays under the file-size gate.

/// The pre-commit hook gitkit installs. Pure POSIX `sh` — no dependency on the
/// `gitkit` binary or any JSON tooling, so it stays fast and has nothing new
/// to fail on the hot path. Reads `gitkit.lock` next to it, fails open on any
/// missing/malformed/expired lock, and chains to a backed-up user hook if any.
pub(super) const LOCK_HOOK_SCRIPT: &str = r#"#!/bin/sh
depth=${GITKIT_HOOK_DEPTH:-0}
if [ "$depth" -ge 4 ]; then echo "gitkit: hook recursion detected" >&2; exit 1; fi
export GITKIT_HOOK_DEPTH=$((depth + 1))
# Installed by `gitkit lock`. Blocks commits while a lock is active.
# See `gitkit lock status` / `gitkit unlock`. Bypass with `git commit --no-verify`.

git_dir=$(git rev-parse --git-dir 2>/dev/null) || exit 0
lock_file="$git_dir/gitkit.lock"
orig_hook="$(dirname "$0")/pre-commit.gitkit-orig"

if [ -f "$lock_file" ]; then
  ops=$(sed -n 's/.*"operations":\[\([^]]*\)\].*/\1/p' "$lock_file" 2>/dev/null)
  if printf '%s' "$ops" | grep -qF '"commit"'; then
    expires=$(sed -n 's/.*"expires_at":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)
    blocked=1
    if [ -n "$expires" ]; then
      now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
      if [ "$now" \> "$expires" ]; then
        blocked=0
      fi
    fi
    if [ "$blocked" -eq 1 ]; then
      reason=$(sed -n 's/.*"reason":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)
      echo "gitkit: commit blocked - ${reason:-Agent session active}" >&2
      echo "gitkit: run 'gitkit unlock' to remove the lock, or 'git commit --no-verify' to bypass it" >&2
      exit 1
    fi
  fi
fi

if [ -x "$orig_hook" ]; then
  exec "$orig_hook" "$@"
fi

exit 0
"#;

/// The pre-rebase hook gitkit installs. Same shape as the commit hook:
/// checks for `"rebase"` in `operations`, reads the lock file directly,
/// fails open on any missing/malformed/expired lock, and chains to a
/// backed-up user hook if any.
pub(super) const REBASE_HOOK_SCRIPT: &str = r#"#!/bin/sh
depth=${GITKIT_HOOK_DEPTH:-0}
if [ "$depth" -ge 4 ]; then echo "gitkit: hook recursion detected" >&2; exit 1; fi
export GITKIT_HOOK_DEPTH=$((depth + 1))
# Installed by `gitkit lock`. Blocks rebases while a lock is active.
# See `gitkit lock status` / `gitkit unlock`. Bypass with `git rebase --no-verify`.

git_dir=$(git rev-parse --git-dir 2>/dev/null) || exit 0
lock_file="$git_dir/gitkit.lock"
orig_hook="$(dirname "$0")/pre-rebase.gitkit-orig"

if [ -f "$lock_file" ]; then
  ops=$(sed -n 's/.*"operations":\[\([^]]*\)\].*/\1/p' "$lock_file" 2>/dev/null)
  if printf '%s' "$ops" | grep -qF '"rebase"'; then
    expires=$(sed -n 's/.*"expires_at":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)
    blocked=1
    if [ -n "$expires" ]; then
      now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
      if [ "$now" \> "$expires" ]; then
        blocked=0
      fi
    fi
    if [ "$blocked" -eq 1 ]; then
      reason=$(sed -n 's/.*"reason":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)
      echo "gitkit: rebase blocked - ${reason:-Agent session active}" >&2
      echo "gitkit: run 'gitkit unlock' to remove the lock, or 'git rebase --no-verify' to bypass it" >&2
      exit 1
    fi
  fi
fi

if [ -x "$orig_hook" ]; then
  exec "$orig_hook" "$@"
fi

exit 0
"#;

/// The reference-transaction hook gitkit installs with `--refs`. Pure POSIX
/// `sh`, no dependency on the `gitkit` binary — git calls this on its hot
/// ref-update path, several times per operation, so spawning a process here
/// would make ordinary git commands slow. Reads `gitkit.lock` directly.
///
/// Rejects updates to `HEAD`, `refs/heads/*`, and `refs/tags/*` on the
/// `prepared` phase while allowing `refs/remotes/*`, `refs/notes/*`, and
/// `refs/stash` so `git fetch` keeps working. This is the only lock that
/// cannot be bypassed. A backed-up user hook runs when the transaction is
/// allowed.
///
/// Git feeds ref updates on stdin as `<old> <new> <ref>` lines. We read them
/// all into a buffer, check each one, and reject the whole transaction if
/// any ref is protected — every line matters because a transaction can open
/// with an allowed ref (such as `ORIG_HEAD`) before the protected one.
pub(super) const REFERENCE_TRANSACTION_HOOK_SCRIPT: &str = r#"#!/bin/sh
depth=${GITKIT_HOOK_DEPTH:-0}
if [ "$depth" -ge 4 ]; then echo "gitkit: hook recursion detected" >&2; exit 1; fi
export GITKIT_HOOK_DEPTH=$((depth + 1))
# Installed by `gitkit lock --refs`. Blocks ref updates to HEAD,
# refs/heads/* and refs/tags/* while a lock is active. Only the prepared
# phase is enforced; committed/aborted phases only report the outcome.
# Allows refs/remotes/*, refs/notes/* and refs/stash so git fetch keeps
# working. This is the only lock that cannot be bypassed.
# See `gitkit lock status` / `gitkit unlock`.

orig_hook="$(dirname "$0")/reference-transaction.gitkit-orig"

# Only the prepared phase carries the transaction to approve. The
# committed/aborted phases only report its outcome, so never block them.
if [ "$1" != "prepared" ]; then
  if [ -x "$orig_hook" ]; then
    exec "$orig_hook" "$@"
  fi
  cat >/dev/null
  exit 0
fi

git_dir=$(git rev-parse --git-dir 2>/dev/null) || {
  if [ -x "$orig_hook" ]; then
    exec "$orig_hook" "$@"
  fi
  cat >/dev/null
  exit 0
}
lock_file="$git_dir/gitkit.lock"

if [ ! -f "$lock_file" ]; then
  if [ -x "$orig_hook" ]; then
    exec "$orig_hook" "$@"
  fi
  cat >/dev/null
  exit 0
fi

ops=$(sed -n 's/.*"operations":\[\([^]]*\)\].*/\1/p' "$lock_file" 2>/dev/null)
if ! printf '%s' "$ops" | grep -qF '"refs"'; then
  if [ -x "$orig_hook" ]; then
    exec "$orig_hook" "$@"
  fi
  cat >/dev/null
  exit 0
fi

expires=$(sed -n 's/.*"expires_at":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)
if [ -n "$expires" ]; then
  now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  if [ "$now" \> "$expires" ]; then
    if [ -x "$orig_hook" ]; then
      exec "$orig_hook" "$@"
    fi
    cat >/dev/null
    exit 0
  fi
fi

reason=$(sed -n 's/.*"reason":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)

stdin_buf=""
while read -r old new ref; do
  stdin_buf="${stdin_buf}${old} ${new} ${ref}
"
  case "$ref" in
    HEAD|refs/heads/*|refs/tags/*)
      echo "gitkit: ref update blocked - ${reason:-Agent session active}" >&2
      echo "gitkit: run 'gitkit unlock' to remove the lock" >&2
      exit 1
      ;;
  esac
done

if [ -x "$orig_hook" ]; then
  printf '%s' "$stdin_buf" | "$orig_hook" "$@"
  exit $?
fi

exit 0
"#;

/// The pre-push hook gitkit installs. Same shape as `LOCK_HOOK_SCRIPT`, but
/// checks for `"push"` in `operations` instead of `"commit"`. Git feeds ref
/// update lines on stdin; this hook never inspects them (decides purely from
/// the lock file) but still drains stdin itself on every exit path it owns,
/// so git never sees a broken pipe. When chaining to a backed-up user hook
/// via `exec`, stdin is left untouched so that hook can read the ref updates
/// itself.
pub(super) const PUSH_HOOK_SCRIPT: &str = r#"#!/bin/sh
depth=${GITKIT_HOOK_DEPTH:-0}
if [ "$depth" -ge 4 ]; then echo "gitkit: hook recursion detected" >&2; exit 1; fi
export GITKIT_HOOK_DEPTH=$((depth + 1))
# Installed by `gitkit lock --push`. Blocks pushes while a push lock is active.
# See `gitkit lock status` / `gitkit unlock`. Bypass with `git push --no-verify`.

git_dir=$(git rev-parse --git-dir 2>/dev/null) || { cat >/dev/null; exit 0; }
lock_file="$git_dir/gitkit.lock"
orig_hook="$(dirname "$0")/pre-push.gitkit-orig"

blocked=0
if [ -f "$lock_file" ]; then
  ops=$(sed -n 's/.*"operations":\[\([^]]*\)\].*/\1/p' "$lock_file" 2>/dev/null)
  if printf '%s' "$ops" | grep -qF '"push"'; then
    expires=$(sed -n 's/.*"expires_at":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)
    blocked=1
    if [ -n "$expires" ]; then
      now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
      if [ "$now" \> "$expires" ]; then
        blocked=0
      fi
    fi
  fi
fi

if [ "$blocked" -eq 1 ]; then
  cat >/dev/null
  reason=$(sed -n 's/.*"reason":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)
  echo "gitkit: push blocked - ${reason:-Agent session active}" >&2
  echo "gitkit: run 'gitkit unlock' to remove the lock, or 'git push --no-verify' to bypass it" >&2
  exit 1
fi

if [ -x "$orig_hook" ]; then
  exec "$orig_hook" "$@"
fi

cat >/dev/null
exit 0
"#;

/// Describes one of the hooks gitkit installs, so the install/backup/restore
/// logic below is written once and shared between the commit and push locks.
pub(super) struct HookSpec {
    pub(super) name: &'static str,
    pub(super) script: &'static str,
}

pub(super) const COMMIT_HOOK: HookSpec = HookSpec {
    name: "pre-commit",
    script: LOCK_HOOK_SCRIPT,
};

pub(super) const PUSH_HOOK: HookSpec = HookSpec {
    name: "pre-push",
    script: PUSH_HOOK_SCRIPT,
};

pub(super) const REBASE_HOOK: HookSpec = HookSpec {
    name: "pre-rebase",
    script: REBASE_HOOK_SCRIPT,
};

pub(super) const REFERENCE_TRANSACTION_HOOK: HookSpec = HookSpec {
    name: "reference-transaction",
    script: REFERENCE_TRANSACTION_HOOK_SCRIPT,
};

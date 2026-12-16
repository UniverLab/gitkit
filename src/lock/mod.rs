use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::hooks;
use crate::utils::{common_hooks_dir, find_repo_root, resolve_git_dir};

const LOCK_FILE_NAME: &str = "gitkit.lock";
const BACKUP_SUFFIX: &str = "gitkit-orig";
const DEFAULT_REASON: &str = "Agent session active";

/// The pre-commit hook gitkit installs. Pure POSIX `sh` — no dependency on the
/// `gitkit` binary or any JSON tooling, so it stays fast and has nothing new
/// to fail on the hot path. Reads `gitkit.lock` next to it, fails open on any
/// missing/malformed/expired lock, and chains to a backed-up user hook if any.
const LOCK_HOOK_SCRIPT: &str = r#"#!/bin/sh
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
const REBASE_HOOK_SCRIPT: &str = r#"#!/bin/sh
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
/// Rejects updates to `HEAD` and `refs/heads/*` while allowing `refs/remotes/*`
/// so `git fetch` keeps working. This is the only lock that `--no-verify`
/// cannot bypass.
///
/// Git feeds ref updates on stdin as `<old> <new> <ref>` lines. We read them
/// all, check each one, and reject the whole transaction if any ref is
/// protected.
const REFERENCE_TRANSACTION_HOOK_SCRIPT: &str = r#"#!/bin/sh
depth=${GITKIT_HOOK_DEPTH:-0}
if [ "$depth" -ge 4 ]; then echo "gitkit: hook recursion detected" >&2; exit 1; fi
export GITKIT_HOOK_DEPTH=$((depth + 1))
# Installed by `gitkit lock --refs`. Blocks ref updates to HEAD and
# refs/heads/* while a lock is active. Allows refs/remotes/* so git fetch
# keeps working. This is the only lock that --no-verify cannot bypass.
# See `gitkit lock status` / `gitkit unlock`.

git_dir=$(git rev-parse --git-dir 2>/dev/null) || exit 0
lock_file="$git_dir/gitkit.lock"

if [ ! -f "$lock_file" ]; then
  exit 0
fi

ops=$(sed -n 's/.*"operations":\[\([^]]*\)\].*/\1/p' "$lock_file" 2>/dev/null)
if ! printf '%s' "$ops" | grep -qF '"refs"'; then
  exit 0
fi

expires=$(sed -n 's/.*"expires_at":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)
if [ -n "$expires" ]; then
  now=$(date -u +%Y-%m-%dT%H:%M:%SZ)
  if [ "$now" \> "$expires" ]; then
    exit 0
  fi
fi

reason=$(sed -n 's/.*"reason":"\([^"]*\)".*/\1/p' "$lock_file" 2>/dev/null)

while read -r old new ref; do
  case "$ref" in
    HEAD|refs/heads/*)
      echo "gitkit: ref update blocked - ${reason:-Agent session active}" >&2
      echo "gitkit: run 'gitkit unlock' to remove the lock" >&2
      exit 1
      ;;
  esac
done

exit 0
"#;

/// The pre-push hook gitkit installs. Same shape as `LOCK_HOOK_SCRIPT`, but
/// checks for `"push"` in `operations` instead of `"commit"`. Git feeds ref
/// update lines on stdin; this hook never inspects them (decides purely from
/// the lock file) but still drains stdin itself on every exit path it owns,
/// so git never sees a broken pipe. When chaining to a backed-up user hook
/// via `exec`, stdin is left untouched so that hook can read the ref updates
/// itself.
const PUSH_HOOK_SCRIPT: &str = r#"#!/bin/sh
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
struct HookSpec {
    name: &'static str,
    script: &'static str,
}

const COMMIT_HOOK: HookSpec = HookSpec {
    name: "pre-commit",
    script: LOCK_HOOK_SCRIPT,
};

const PUSH_HOOK: HookSpec = HookSpec {
    name: "pre-push",
    script: PUSH_HOOK_SCRIPT,
};

const REBASE_HOOK: HookSpec = HookSpec {
    name: "pre-rebase",
    script: REBASE_HOOK_SCRIPT,
};

const REFERENCE_TRANSACTION_HOOK: HookSpec = HookSpec {
    name: "reference-transaction",
    script: REFERENCE_TRANSACTION_HOOK_SCRIPT,
};

#[derive(Args)]
pub struct LockArgs {
    #[command(subcommand)]
    action: Option<LockAction>,
    /// Auto-expire the lock after a duration, e.g. 30m, 2h, 1d
    #[arg(long)]
    timeout: Option<String>,
    /// Message shown when a blocked commit or push is attempted
    #[arg(long)]
    reason: Option<String>,
    /// Block pushes (in addition to commits, if already locked)
    #[arg(long)]
    push: bool,
    /// Block both commits and pushes
    #[arg(long)]
    all: bool,
    /// Block reference updates to HEAD and refs/heads/* (opt-in, never
    /// included in --all or the default). This is the only lock that
    /// --no-verify cannot bypass.
    #[arg(long)]
    refs: bool,
}

#[derive(Subcommand)]
enum LockAction {
    /// Show whether a lock is currently active
    Status {
        /// Emit machine-readable JSON instead of the human-readable summary.
        /// Exit code is 0 when no lock is in force, non-zero when one is.
        #[arg(long)]
        json: bool,
    },
}

pub fn run(args: LockArgs) -> Result<()> {
    match args.action {
        Some(LockAction::Status { json }) => status(json),
        None => {
            let ops = target_operations(args.push, args.all, args.refs);
            lock(args.timeout.as_deref(), args.reason.as_deref(), &ops)
        }
    }
}

fn target_operations(push: bool, all: bool, refs: bool) -> Vec<&'static str> {
    let mut ops = if all {
        vec!["commit", "push"]
    } else if push {
        vec!["push"]
    } else {
        vec!["commit"]
    };
    ops.push("rebase");
    if refs {
        ops.push("refs");
    }
    ops
}

pub fn unlock() -> Result<()> {
    let root = find_repo_root()?;
    let path = lock_file_path(&root);
    if path.exists() {
        fs::remove_file(&path).context("Failed to remove lock file")?;
    }
    uninstall_hook(&COMMIT_HOOK)?;
    uninstall_hook(&PUSH_HOOK)?;
    uninstall_hook(&REBASE_HOOK)?;
    uninstall_hook(&REFERENCE_TRANSACTION_HOOK)?;
    println!("Unlocked. Commits and pushes are no longer blocked by gitkit.");
    Ok(())
}

/// Adds `ops` to whatever lock is already on disk, creating one if none
/// exists. `locked_at` and `reason` carry over from an existing lock unless
/// a new `--reason` is given; `expires_at` follows `timeout` exactly as a
/// fresh lock would (omitting `--timeout` clears any prior expiry).
fn lock(timeout: Option<&str>, reason: Option<&str>, ops: &[&str]) -> Result<()> {
    let root = find_repo_root()?;
    let path = lock_file_path(&root);

    let existing = fs::read_to_string(&path)
        .ok()
        .and_then(|content| LockFile::parse(&content));

    let mut operations: Vec<String> = existing
        .as_ref()
        .map(|lf| lf.operations.clone())
        .unwrap_or_default();
    for op in ops {
        if !operations.iter().any(|o| o == op) {
            operations.push((*op).to_string());
        }
    }

    let expires_at = timeout
        .map(parse_duration)
        .transpose()?
        .map(|secs| format_rfc3339(unix_now() + secs));

    let locked_at = existing
        .as_ref()
        .map(|lf| lf.locked_at.clone())
        .unwrap_or_else(|| format_rfc3339(unix_now()));

    let reason = reason
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|lf| lf.reason.clone()))
        .unwrap_or_else(|| DEFAULT_REASON.to_string());

    let lf = LockFile {
        locked_at,
        expires_at,
        reason,
        operations,
    };

    fs::write(&path, lf.to_json()).context("Failed to write lock file")?;

    if lf.operations.iter().any(|op| op == "commit") {
        install_hook(&COMMIT_HOOK).context("Failed to install pre-commit hook")?;
    }
    if lf.operations.iter().any(|op| op == "push") {
        install_hook(&PUSH_HOOK).context("Failed to install pre-push hook")?;
    }
    if lf.operations.iter().any(|op| op == "rebase") {
        install_hook(&REBASE_HOOK).context("Failed to install pre-rebase hook")?;
    }
    if lf.operations.iter().any(|op| op == "refs") {
        install_hook(&REFERENCE_TRANSACTION_HOOK)
            .context("Failed to install reference-transaction hook")?;
    }

    println!("Locked: {}", lf.reason);
    println!("Locked operations: {}", lf.operations.join(", "));
    match &lf.expires_at {
        Some(exp) => println!("Expires at: {exp}"),
        None => println!("Expires at: never (until `gitkit unlock`)"),
    }
    Ok(())
}

/// The three states `.git/gitkit.lock` can resolve to on read: absent,
/// present but unparseable, or present and valid. Kept distinct from
/// `LockFile` itself so both the human-readable and `--json` status paths
/// share one read, one interpretation of "no lock" vs "malformed lock", and
/// one place to extend if a fourth state is ever needed.
enum LockState {
    None,
    Malformed,
    Present(LockFile),
}

fn read_lock_state(path: &Path) -> Result<LockState> {
    if !path.exists() {
        return Ok(LockState::None);
    }
    let content = fs::read_to_string(path).context("Failed to read lock file")?;
    match LockFile::parse(&content) {
        Some(lf) => Ok(LockState::Present(lf)),
        None => Ok(LockState::Malformed),
    }
}

fn status(json: bool) -> Result<()> {
    let root = find_repo_root()?;
    let path = lock_file_path(&root);
    let state = read_lock_state(&path)?;
    let now = format_rfc3339(unix_now());

    if json {
        let (payload, active) = status_json(&state, &now);
        println!("{payload}");
        std::process::exit(if active { 1 } else { 0 });
    }

    match state {
        LockState::None => println!("No lock active."),
        LockState::Malformed => {
            println!("Lock file is malformed - treated as unlocked (nothing is blocked).")
        }
        LockState::Present(lf) if lf.operations.is_empty() => println!("No lock active."),
        LockState::Present(lf) => {
            for line in status_report(&lf, &now) {
                println!("{line}");
            }
        }
    }
    Ok(())
}

/// Builds the `lock status --json` payload documented in `docs/lock.md`, and
/// whether the lock is currently in force (used for the exit code). Kept
/// separate from `status()` so the exact key set and values can be asserted
/// in tests without spawning a subprocess or triggering `process::exit`.
///
/// Key set is part of the documented contract — do not rename, add, or
/// remove keys without updating `docs/lock.md` and the consumers of it.
fn status_json(state: &LockState, now: &str) -> (String, bool) {
    match state {
        LockState::None | LockState::Malformed => (
            "{\"active\":false,\"operations\":[],\"locked_at\":null,\"expires_at\":null,\
             \"reason\":null,\"expired\":false}"
                .to_string(),
            false,
        ),
        LockState::Present(lf) => {
            let expired = matches!(&lf.expires_at, Some(exp) if now > exp.as_str());
            let active = !expired && !lf.operations.is_empty();
            let ops = lf
                .operations
                .iter()
                .map(|o| format!("\"{}\"", escape(o)))
                .collect::<Vec<_>>()
                .join(",");
            let expires_at = match &lf.expires_at {
                Some(e) => format!("\"{}\"", escape(e)),
                None => "null".to_string(),
            };
            let payload = format!(
                "{{\"active\":{active},\"operations\":[{ops}],\"locked_at\":\"{}\",\"expires_at\":{expires_at},\"reason\":\"{}\",\"expired\":{expired}}}",
                escape(&lf.locked_at),
                escape(&lf.reason),
            );
            (payload, active)
        }
    }
}

/// Builds the `lock status` report as plain lines, kept separate from
/// `status()` so the per-operation reporting can be exercised directly in
/// tests without spawning a subprocess to capture stdout.
fn status_report(lf: &LockFile, now: &str) -> Vec<String> {
    let expired = matches!(&lf.expires_at, Some(exp) if now > exp.as_str());

    let mut lines = vec![
        format!("Locked: {}", lf.reason),
        format!("Locked at: {}", lf.locked_at),
    ];
    match &lf.expires_at {
        Some(exp) if expired => {
            lines.push(format!("Expires at: {exp} (expired - nothing is blocked)"));
        }
        Some(exp) => lines.push(format!("Expires at: {exp}")),
        None => lines.push("Expires at: never".to_string()),
    }

    let commit_locked = !expired && lf.operations.iter().any(|op| op == "commit");
    let push_locked = !expired && lf.operations.iter().any(|op| op == "push");
    let rebase_locked = !expired && lf.operations.iter().any(|op| op == "rebase");
    let refs_locked = !expired && lf.operations.iter().any(|op| op == "refs");
    lines.push(format!(
        "Commit: {}",
        if commit_locked {
            "locked"
        } else {
            "not locked"
        }
    ));
    lines.push(format!(
        "Push: {}",
        if push_locked { "locked" } else { "not locked" }
    ));
    lines.push(format!(
        "Rebase: {}",
        if rebase_locked {
            "locked"
        } else {
            "not locked"
        }
    ));
    lines.push(format!(
        "Refs: {}",
        if refs_locked { "locked" } else { "not locked" }
    ));
    lines
}

fn lock_file_path(root: &Path) -> PathBuf {
    resolve_git_dir(root).join(LOCK_FILE_NAME)
}

fn install_hook(spec: &HookSpec) -> Result<()> {
    let dir = common_hooks_dir(&find_repo_root()?)?;
    fs::create_dir_all(&dir).context("Failed to create hooks directory")?;
    let hook_path = dir.join(spec.name);
    let backup_path = dir.join(format!("{}.{BACKUP_SUFFIX}", spec.name));

    if hook_path.exists() {
        let existing = fs::read_to_string(&hook_path).unwrap_or_default();
        if existing.trim() != spec.script.trim() {
            fs::copy(&hook_path, &backup_path)
                .with_context(|| format!("Failed to back up existing {} hook", spec.name))?;
        }
    }

    fs::write(&hook_path, spec.script)
        .with_context(|| format!("Failed to write {} hook", spec.name))?;
    hooks::set_executable(&hook_path)?;
    Ok(())
}

/// Only touches the hook file if it's still the one gitkit installed —
/// never clobbers a hook that was manually replaced after locking.
fn uninstall_hook(spec: &HookSpec) -> Result<()> {
    let dir = common_hooks_dir(&find_repo_root()?)?;
    let hook_path = dir.join(spec.name);
    let backup_path = dir.join(format!("{}.{BACKUP_SUFFIX}", spec.name));

    if !hook_path.exists() {
        return Ok(());
    }
    let existing = fs::read_to_string(&hook_path).unwrap_or_default();
    if existing.trim() != spec.script.trim() {
        return Ok(());
    }

    if backup_path.exists() {
        fs::rename(&backup_path, &hook_path)
            .with_context(|| format!("Failed to restore original {} hook", spec.name))?;
        hooks::set_executable(&hook_path)?;
    } else {
        fs::remove_file(&hook_path)
            .with_context(|| format!("Failed to remove {} hook", spec.name))?;
    }
    Ok(())
}

// ── lock file model ──────────────────────────────────────────────────────

#[derive(Debug, Clone, PartialEq)]
struct LockFile {
    locked_at: String,
    expires_at: Option<String>,
    reason: String,
    operations: Vec<String>,
}

impl LockFile {
    /// Compact single-line JSON by design: keeps the pre-commit hook's shell
    /// parsing (one `sed` pass per field) simple and fast.
    fn to_json(&self) -> String {
        let expires = match &self.expires_at {
            Some(e) => format!("\"{}\"", escape(e)),
            None => "null".to_string(),
        };
        let ops = self
            .operations
            .iter()
            .map(|o| format!("\"{}\"", escape(o)))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"locked_at\":\"{}\",\"expires_at\":{},\"reason\":\"{}\",\"operations\":[{}]}}\n",
            escape(&self.locked_at),
            expires,
            escape(&self.reason),
            ops
        )
    }

    fn parse(content: &str) -> Option<Self> {
        let locked_at = extract_string(content, "locked_at")?;
        let reason = extract_string(content, "reason").unwrap_or_default();
        let expires_at = extract_string(content, "expires_at");
        let operations = extract_array(content, "operations")?;
        Some(LockFile {
            locked_at,
            expires_at,
            reason,
            operations,
        })
    }
}

fn extract_string(content: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = content.find(&needle)? + needle.len();
    let rest = &content[start..];
    let mut end = None;
    let mut escaped = false;
    for (i, c) in rest.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        match c {
            '\\' => escaped = true,
            '"' => {
                end = Some(i);
                break;
            }
            _ => {}
        }
    }
    Some(unescape(&rest[..end?]))
}

fn extract_array(content: &str, key: &str) -> Option<Vec<String>> {
    let needle = format!("\"{key}\":[");
    let start = content.find(&needle)? + needle.len();
    let rest = &content[start..];
    let end = rest.find(']')?;
    let inner = &rest[..end];
    if inner.trim().is_empty() {
        return Some(Vec::new());
    }
    inner
        .split(',')
        .map(|s| {
            let s = s.trim();
            let s = s.strip_prefix('"')?.strip_suffix('"')?;
            Some(unescape(s))
        })
        .collect()
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push(other),
            None => {}
        }
    }
    out
}

// ── duration & time helpers ──────────────────────────────────────────────

fn parse_duration(s: &str) -> Result<u64> {
    let s = s.trim();
    anyhow::ensure!(!s.is_empty(), "Duration cannot be empty");

    let mut total: u64 = 0;
    let mut num = String::new();
    let mut any_unit = false;

    for c in s.chars() {
        if c.is_ascii_digit() {
            num.push(c);
            continue;
        }
        anyhow::ensure!(
            !num.is_empty(),
            "Invalid duration '{s}': expected a number before '{c}'"
        );
        let n: u64 = num
            .parse()
            .with_context(|| format!("Invalid duration '{s}'"))?;
        let mult: u64 = match c {
            's' => 1,
            'm' => 60,
            'h' => 3600,
            'd' => 86400,
            _ => anyhow::bail!("Invalid duration unit '{c}' in '{s}' (use s, m, h, or d)"),
        };
        total += n * mult;
        num.clear();
        any_unit = true;
    }

    anyhow::ensure!(
        num.is_empty(),
        "Invalid duration '{s}': trailing number with no unit"
    );
    anyhow::ensure!(
        any_unit,
        "Invalid duration '{s}': missing unit (use s, m, h, or d)"
    );
    Ok(total)
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Howard Hinnant's `civil_from_days`: converts days since 1970-01-01 into a
/// proleptic-Gregorian (year, month, day). See
/// http://howardhinnant.github.io/date_algorithms.html
fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

fn format_rfc3339(secs: u64) -> String {
    let secs = secs as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, mo, d) = civil_from_days(days);
    let (h, mi, s) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use tempfile::TempDir;

    // ── format_rfc3339 / civil_from_days ────────────────────────────────────

    #[test]
    fn format_rfc3339_epoch_zero() {
        assert_eq!(format_rfc3339(0), "1970-01-01T00:00:00Z");
    }

    #[test]
    fn format_rfc3339_known_timestamps() {
        assert_eq!(format_rfc3339(1_700_000_000), "2023-11-14T22:13:20Z");
        assert_eq!(format_rfc3339(1_754_812_800), "2025-08-10T08:00:00Z");
        assert_eq!(format_rfc3339(1_893_456_000), "2030-01-01T00:00:00Z");
    }

    #[test]
    fn format_rfc3339_leap_day() {
        assert_eq!(format_rfc3339(951_782_400), "2000-02-29T00:00:00Z");
    }

    // ── parse_duration ───────────────────────────────────────────────────────

    #[test]
    fn parse_duration_minutes() {
        assert_eq!(parse_duration("30m").unwrap(), 30 * 60);
    }

    #[test]
    fn parse_duration_hours() {
        assert_eq!(parse_duration("2h").unwrap(), 2 * 3600);
    }

    #[test]
    fn parse_duration_days() {
        assert_eq!(parse_duration("1d").unwrap(), 86400);
    }

    #[test]
    fn parse_duration_seconds() {
        assert_eq!(parse_duration("45s").unwrap(), 45);
    }

    #[test]
    fn parse_duration_combined_units() {
        assert_eq!(parse_duration("1h30m").unwrap(), 3600 + 30 * 60);
    }

    #[test]
    fn parse_duration_rejects_empty() {
        assert!(parse_duration("").is_err());
    }

    #[test]
    fn parse_duration_rejects_missing_unit() {
        assert!(parse_duration("30").is_err());
    }

    #[test]
    fn parse_duration_rejects_unknown_unit() {
        assert!(parse_duration("30x").is_err());
    }

    #[test]
    fn parse_duration_rejects_unit_without_number() {
        assert!(parse_duration("m").is_err());
    }

    #[test]
    fn parse_duration_rejects_trailing_number() {
        assert!(parse_duration("30m5").is_err());
    }

    // ── escape / unescape ────────────────────────────────────────────────────

    #[test]
    fn escape_unescape_round_trip() {
        let s = "quotes \" and \\ and\nnewlines\tand\rtabs";
        assert_eq!(unescape(&escape(s)), s);
    }

    #[test]
    fn escape_produces_single_line_output() {
        let s = "line one\nline two";
        assert!(!escape(s).contains('\n'));
    }

    // ── LockFile to_json / parse ─────────────────────────────────────────────

    #[test]
    fn lock_file_round_trips_through_json() {
        let lf = LockFile {
            locked_at: "2026-07-31T10:00:00Z".to_string(),
            expires_at: Some("2026-07-31T10:30:00Z".to_string()),
            reason: "Agent session active".to_string(),
            operations: vec!["commit".to_string()],
        };
        let json = lf.to_json();
        let parsed = LockFile::parse(&json).unwrap();
        assert_eq!(parsed, lf);
    }

    #[test]
    fn lock_file_round_trips_with_null_expiry() {
        let lf = LockFile {
            locked_at: "2026-07-31T10:00:00Z".to_string(),
            expires_at: None,
            reason: "no timeout".to_string(),
            operations: vec!["commit".to_string()],
        };
        let json = lf.to_json();
        assert!(json.contains("\"expires_at\":null"));
        let parsed = LockFile::parse(&json).unwrap();
        assert_eq!(parsed, lf);
    }

    #[test]
    fn lock_file_json_is_single_line() {
        let lf = LockFile {
            locked_at: "2026-07-31T10:00:00Z".to_string(),
            expires_at: None,
            reason: "multi\nline\nreason".to_string(),
            operations: vec!["commit".to_string()],
        };
        let json = lf.to_json();
        assert_eq!(json.trim().lines().count(), 1);
    }

    #[test]
    fn lock_file_reason_containing_word_commit_does_not_confuse_operations() {
        let lf = LockFile {
            locked_at: "2026-07-31T10:00:00Z".to_string(),
            expires_at: None,
            reason: "no commits during agent session".to_string(),
            operations: vec!["push".to_string()],
        };
        let json = lf.to_json();
        let parsed = LockFile::parse(&json).unwrap();
        assert_eq!(parsed.operations, vec!["push".to_string()]);
        assert!(!parsed.operations.iter().any(|o| o == "commit"));
    }

    #[test]
    fn lock_file_parse_rejects_malformed_content() {
        assert!(LockFile::parse("not json at all").is_none());
        assert!(LockFile::parse("").is_none());
        assert!(LockFile::parse("{{{garbage").is_none());
    }

    #[test]
    fn lock_file_parse_missing_locked_at_fails() {
        assert!(LockFile::parse(r#"{"reason":"x","operations":["commit"]}"#).is_none());
    }

    #[test]
    fn lock_file_parse_missing_operations_fails() {
        assert!(LockFile::parse(r#"{"locked_at":"2026-01-01T00:00:00Z","reason":"x"}"#).is_none());
    }

    #[test]
    fn lock_file_parse_empty_operations_array() {
        let parsed =
            LockFile::parse(r#"{"locked_at":"2026-01-01T00:00:00Z","reason":"x","operations":[]}"#)
                .unwrap();
        assert!(parsed.operations.is_empty());
    }

    // ── lock hook script sanity ──────────────────────────────────────────────

    #[test]
    fn lock_hook_script_is_valid_shell_shebang() {
        assert!(LOCK_HOOK_SCRIPT.starts_with("#!/bin/sh"));
    }

    #[test]
    fn lock_hook_script_references_lock_file_and_backup() {
        assert!(LOCK_HOOK_SCRIPT.contains("gitkit.lock"));
        assert!(LOCK_HOOK_SCRIPT.contains("pre-commit.gitkit-orig"));
        assert!(LOCK_HOOK_SCRIPT.contains("--no-verify"));
    }

    #[test]
    fn push_hook_script_is_valid_shell_shebang() {
        assert!(PUSH_HOOK_SCRIPT.starts_with("#!/bin/sh"));
    }

    #[test]
    fn push_hook_script_references_lock_file_and_backup() {
        assert!(PUSH_HOOK_SCRIPT.contains("gitkit.lock"));
        assert!(PUSH_HOOK_SCRIPT.contains("pre-push.gitkit-orig"));
        assert!(PUSH_HOOK_SCRIPT.contains("--no-verify"));
        assert!(PUSH_HOOK_SCRIPT.contains("\"push\""));
    }

    #[test]
    fn push_hook_script_drains_stdin_on_every_self_owned_exit() {
        // The chained-exec path deliberately leaves stdin untouched for the
        // downstream hook; every path where this hook decides the exit code
        // itself must drain stdin so git never sees a broken pipe.
        assert!(PUSH_HOOK_SCRIPT.contains("cat >/dev/null"));
    }

    // ── install_hook / uninstall_hook ────────────────────────────────────────

    #[serial]
    #[test]
    fn install_hook_writes_executable_pre_commit_hook() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        let result = install_hook(&COMMIT_HOOK);
        assert!(result.is_ok());
        let hook_path = dir.path().join(".git").join("hooks").join("pre-commit");
        assert!(hook_path.exists());
        let content = std::fs::read_to_string(&hook_path).unwrap();
        assert_eq!(content, LOCK_HOOK_SCRIPT);

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn install_hook_writes_executable_pre_push_hook() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        let result = install_hook(&PUSH_HOOK);
        assert!(result.is_ok());
        let hook_path = dir.path().join(".git").join("hooks").join("pre-push");
        assert!(hook_path.exists());
        let content = std::fs::read_to_string(&hook_path).unwrap();
        assert_eq!(content, PUSH_HOOK_SCRIPT);

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn install_hook_backs_up_existing_user_hook() {
        let dir = TempDir::new().unwrap();
        let hooks_dir = dir.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::write(hooks_dir.join("pre-commit"), "#!/bin/sh\necho user hook\n").unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        let result = install_hook(&COMMIT_HOOK);
        assert!(result.is_ok());
        let backup = hooks_dir.join("pre-commit.gitkit-orig");
        assert!(backup.exists());
        assert!(std::fs::read_to_string(&backup)
            .unwrap()
            .contains("echo user hook"));
        let content = std::fs::read_to_string(hooks_dir.join("pre-commit")).unwrap();
        assert_eq!(content, LOCK_HOOK_SCRIPT);

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn install_hook_twice_does_not_overwrite_backup_with_own_script() {
        let dir = TempDir::new().unwrap();
        let hooks_dir = dir.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::write(hooks_dir.join("pre-commit"), "#!/bin/sh\necho user hook\n").unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        install_hook(&COMMIT_HOOK).unwrap();
        install_hook(&COMMIT_HOOK).unwrap();

        let backup = std::fs::read_to_string(hooks_dir.join("pre-commit.gitkit-orig")).unwrap();
        assert!(backup.contains("echo user hook"));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn uninstall_hook_restores_backed_up_user_hook() {
        let dir = TempDir::new().unwrap();
        let hooks_dir = dir.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::write(hooks_dir.join("pre-commit"), "#!/bin/sh\necho user hook\n").unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        install_hook(&COMMIT_HOOK).unwrap();
        uninstall_hook(&COMMIT_HOOK).unwrap();

        let content = std::fs::read_to_string(hooks_dir.join("pre-commit")).unwrap();
        assert!(content.contains("echo user hook"));
        assert!(!hooks_dir.join("pre-commit.gitkit-orig").exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn uninstall_hook_removes_hook_when_no_backup_existed() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        install_hook(&COMMIT_HOOK).unwrap();
        uninstall_hook(&COMMIT_HOOK).unwrap();

        assert!(!dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-commit")
            .exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn uninstall_hook_leaves_non_gitkit_hook_untouched() {
        let dir = TempDir::new().unwrap();
        let hooks_dir = dir.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::write(
            hooks_dir.join("pre-commit"),
            "#!/bin/sh\necho someone else\n",
        )
        .unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        uninstall_hook(&COMMIT_HOOK).unwrap();

        let content = std::fs::read_to_string(hooks_dir.join("pre-commit")).unwrap();
        assert!(content.contains("echo someone else"));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn uninstall_hook_noop_when_nothing_installed() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        assert!(uninstall_hook(&COMMIT_HOOK).is_ok());
        assert!(uninstall_hook(&PUSH_HOOK).is_ok());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    // ── lock() / unlock() / status() integration ────────────────────────────

    #[serial]
    #[test]
    fn lock_then_status_reports_active_lock() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, Some("testing"), &["commit"]).unwrap();
        let lock_path = dir.path().join(".git").join(LOCK_FILE_NAME);
        assert!(lock_path.exists());
        let content = std::fs::read_to_string(&lock_path).unwrap();
        assert!(content.contains("\"reason\":\"testing\""));
        assert!(content.contains("\"operations\":[\"commit\"]"));
        assert!(status(false).is_ok());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_with_timeout_sets_expires_at() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(Some("30m"), None, &["commit"]).unwrap();
        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"expires_at\":\""));
        assert!(!content.contains("\"expires_at\":null"));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_rejects_invalid_timeout() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        let result = lock(Some("nonsense"), None, &["commit"]);
        assert!(result.is_err());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_twice_is_idempotent_and_updates_reason() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, Some("first"), &["commit"]).unwrap();
        lock(None, Some("second"), &["commit"]).unwrap();

        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"reason\":\"second\""));
        assert!(!content.contains("\"reason\":\"first\""));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_push_adds_push_operation_and_installs_pre_push_hook() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, Some("agent session"), &["push"]).unwrap();

        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"operations\":[\"push\"]"));
        assert!(dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-push")
            .exists());
        assert!(!dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-commit")
            .exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_all_locks_commit_and_push_together() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["commit", "push"]).unwrap();

        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"operations\":[\"commit\",\"push\"]"));
        assert!(dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-commit")
            .exists());
        assert!(dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-push")
            .exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_push_added_to_existing_commit_lock_preserves_locked_at_and_reason() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, Some("original reason"), &["commit"]).unwrap();
        let lock_path = dir.path().join(".git").join(LOCK_FILE_NAME);
        let first = LockFile::parse(&std::fs::read_to_string(&lock_path).unwrap()).unwrap();

        // Add the push lock without a new --reason.
        lock(None, None, &["push"]).unwrap();
        let second = LockFile::parse(&std::fs::read_to_string(&lock_path).unwrap()).unwrap();

        assert_eq!(second.locked_at, first.locked_at);
        assert_eq!(second.reason, "original reason");
        assert_eq!(
            second.operations,
            vec!["commit".to_string(), "push".to_string()]
        );

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_push_added_with_new_reason_overrides_it() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, Some("original reason"), &["commit"]).unwrap();
        lock(None, Some("new reason"), &["push"]).unwrap();

        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"reason\":\"new reason\""));
        assert!(!content.contains("original reason"));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn unlock_removes_lock_file_and_restores_hook() {
        let dir = TempDir::new().unwrap();
        let hooks_dir = dir.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::write(hooks_dir.join("pre-commit"), "#!/bin/sh\necho user hook\n").unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["commit"]).unwrap();
        assert!(dir.path().join(".git").join(LOCK_FILE_NAME).exists());

        unlock().unwrap();
        assert!(!dir.path().join(".git").join(LOCK_FILE_NAME).exists());
        let content = std::fs::read_to_string(hooks_dir.join("pre-commit")).unwrap();
        assert!(content.contains("echo user hook"));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn unlock_restores_both_backed_up_hooks() {
        let dir = TempDir::new().unwrap();
        let hooks_dir = dir.path().join(".git").join("hooks");
        std::fs::create_dir_all(&hooks_dir).unwrap();
        std::fs::write(
            hooks_dir.join("pre-commit"),
            "#!/bin/sh\necho commit user\n",
        )
        .unwrap();
        std::fs::write(hooks_dir.join("pre-push"), "#!/bin/sh\necho push user\n").unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["commit", "push"]).unwrap();
        assert!(hooks_dir.join("pre-commit.gitkit-orig").exists());
        assert!(hooks_dir.join("pre-push.gitkit-orig").exists());

        unlock().unwrap();

        assert!(std::fs::read_to_string(hooks_dir.join("pre-commit"))
            .unwrap()
            .contains("echo commit user"));
        assert!(std::fs::read_to_string(hooks_dir.join("pre-push"))
            .unwrap()
            .contains("echo push user"));
        assert!(!hooks_dir.join("pre-commit.gitkit-orig").exists());
        assert!(!hooks_dir.join("pre-push.gitkit-orig").exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn status_reports_no_lock_when_file_missing() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        assert!(status(false).is_ok());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn status_reports_malformed_lock_file_as_unlocked() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        std::fs::write(dir.path().join(".git").join(LOCK_FILE_NAME), "not json").unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        assert!(status(false).is_ok());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn status_reports_expired_lock() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let lf = LockFile {
            locked_at: "2000-01-01T00:00:00Z".to_string(),
            expires_at: Some("2000-01-01T00:01:00Z".to_string()),
            reason: "long expired".to_string(),
            operations: vec!["commit".to_string()],
        };
        std::fs::write(dir.path().join(".git").join(LOCK_FILE_NAME), lf.to_json()).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        assert!(status(false).is_ok());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn run_dispatches_status_action() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        let result = run(LockArgs {
            action: Some(LockAction::Status { json: false }),
            timeout: None,
            reason: None,
            push: false,
            all: false,
            refs: false,
        });
        assert!(result.is_ok());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn run_dispatches_lock_action() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        let result = run(LockArgs {
            action: None,
            timeout: Some("1h".to_string()),
            reason: Some("ci".to_string()),
            push: false,
            all: false,
            refs: false,
        });
        assert!(result.is_ok());
        assert!(dir.path().join(".git").join(LOCK_FILE_NAME).exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn run_dispatches_lock_push_action() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        let result = run(LockArgs {
            action: None,
            timeout: None,
            reason: None,
            push: true,
            all: false,
            refs: false,
        });
        assert!(result.is_ok());
        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"operations\":[\"push\",\"rebase\"]"));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn run_dispatches_lock_all_action() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        let result = run(LockArgs {
            action: None,
            timeout: None,
            reason: None,
            push: false,
            all: true,
            refs: false,
        });
        assert!(result.is_ok());
        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"operations\":[\"commit\",\"push\",\"rebase\"]"));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    // ── target_operations ────────────────────────────────────────────────────

    #[test]
    fn target_operations_defaults_to_commit_and_rebase() {
        assert_eq!(
            target_operations(false, false, false),
            vec!["commit", "rebase"]
        );
    }

    #[test]
    fn target_operations_push_flag_locks_push_and_rebase() {
        assert_eq!(
            target_operations(true, false, false),
            vec!["push", "rebase"]
        );
    }

    #[test]
    fn target_operations_all_flag_locks_commit_push_and_rebase() {
        assert_eq!(
            target_operations(false, true, false),
            vec!["commit", "push", "rebase"]
        );
    }

    #[test]
    fn target_operations_refs_flag_adds_refs() {
        assert_eq!(
            target_operations(false, false, true),
            vec!["commit", "rebase", "refs"]
        );
    }

    #[test]
    fn target_operations_all_with_refs_does_not_duplicate() {
        assert_eq!(
            target_operations(false, true, true),
            vec!["commit", "push", "rebase", "refs"]
        );
    }

    // ── status_report() per-operation reporting ──────────────────────────────

    #[test]
    fn status_report_shows_push_locked_commit_not_locked() {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            reason: "agent session".to_string(),
            operations: vec!["push".to_string()],
        };
        let lines = status_report(&lf, "2026-01-01T00:05:00Z").join("\n");
        assert!(lines.contains("Commit: not locked"), "status was: {lines}");
        assert!(lines.contains("Push: locked"), "status was: {lines}");
    }

    #[test]
    fn status_report_shows_both_locked_for_all() {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            reason: "agent session".to_string(),
            operations: vec!["commit".to_string(), "push".to_string()],
        };
        let lines = status_report(&lf, "2026-01-01T00:05:00Z").join("\n");
        assert!(lines.contains("Commit: locked"), "status was: {lines}");
        assert!(lines.contains("Push: locked"), "status was: {lines}");
    }

    #[test]
    fn status_report_expired_lock_shows_neither_operation_locked() {
        let lf = LockFile {
            locked_at: "2000-01-01T00:00:00Z".to_string(),
            expires_at: Some("2000-01-01T00:01:00Z".to_string()),
            reason: "long expired".to_string(),
            operations: vec!["commit".to_string(), "push".to_string()],
        };
        let lines = status_report(&lf, "2026-01-01T00:00:00Z").join("\n");
        assert!(lines.contains("expired"), "status was: {lines}");
        assert!(lines.contains("Commit: not locked"), "status was: {lines}");
        assert!(lines.contains("Push: not locked"), "status was: {lines}");
    }

    #[serial]
    #[test]
    fn status_reports_commit_and_push_independently_via_run() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["push"]).unwrap();
        assert!(status(false).is_ok());
        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"operations\":[\"push\"]"));

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    // ── status_json() ────────────────────────────────────────────────────────
    //
    // These exercise `status_json` directly (never `status(true)`, which
    // calls `process::exit` and would kill the test binary). Exit-code
    // behavior is covered by the subprocess-based integration tests instead.

    /// Extracts top-level `"key":` names from a flat (no nested objects)
    /// single-line JSON object, so tests can assert the exact key set
    /// without pulling in a JSON parsing dependency. A `"key"` is only
    /// counted if immediately followed by `:` — array elements like
    /// `"commit"` inside `"operations":[...]` are never followed by `:` and
    /// so are correctly excluded.
    fn json_object_keys(json: &str) -> Vec<String> {
        let mut keys = Vec::new();
        let mut i = 0;
        while i < json.len() {
            if json.as_bytes()[i] == b'"' {
                if let Some(end) = json[i + 1..].find('"') {
                    let candidate = &json[i + 1..i + 1 + end];
                    let after = i + 1 + end + 1;
                    if json[after..].starts_with(':') {
                        keys.push(candidate.to_string());
                        i = after + 1;
                        continue;
                    }
                }
            }
            i += 1;
        }
        keys
    }

    const EXPECTED_STATUS_JSON_KEYS: [&str; 6] = [
        "active",
        "operations",
        "locked_at",
        "expires_at",
        "reason",
        "expired",
    ];

    fn assert_exact_key_set(json: &str) {
        let mut keys = json_object_keys(json);
        keys.sort();
        let mut expected: Vec<String> = EXPECTED_STATUS_JSON_KEYS
            .iter()
            .map(|s| s.to_string())
            .collect();
        expected.sort();
        assert_eq!(keys, expected, "json was: {json}");
    }

    #[test]
    fn status_json_exact_key_set_when_no_lock() {
        let (json, active) = status_json(&LockState::None, "2026-01-01T00:00:00Z");
        assert!(!active);
        assert_exact_key_set(&json);
    }

    #[test]
    fn status_json_exact_key_set_when_malformed() {
        let (json, active) = status_json(&LockState::Malformed, "2026-01-01T00:00:00Z");
        assert!(!active);
        assert_exact_key_set(&json);
    }

    #[test]
    fn status_json_exact_key_set_when_locked() {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: Some("2026-01-01T01:00:00Z".to_string()),
            reason: "agent session".to_string(),
            operations: vec!["commit".to_string()],
        };
        let (json, active) = status_json(&LockState::Present(lf), "2026-01-01T00:05:00Z");
        assert!(active);
        assert_exact_key_set(&json);
    }

    #[test]
    fn status_json_no_lock_reports_inactive_and_null_fields() {
        let (json, active) = status_json(&LockState::None, "2026-01-01T00:00:00Z");
        assert!(!active);
        assert!(json.contains("\"active\":false"), "json was: {json}");
        assert!(json.contains("\"operations\":[]"), "json was: {json}");
        assert!(json.contains("\"locked_at\":null"), "json was: {json}");
        assert!(json.contains("\"expires_at\":null"), "json was: {json}");
        assert!(json.contains("\"reason\":null"), "json was: {json}");
        assert!(json.contains("\"expired\":false"), "json was: {json}");
    }

    #[test]
    fn status_json_malformed_reports_same_as_no_lock() {
        let (none_json, none_active) = status_json(&LockState::None, "2026-01-01T00:00:00Z");
        let (malformed_json, malformed_active) =
            status_json(&LockState::Malformed, "2026-01-01T00:00:00Z");
        assert_eq!(none_json, malformed_json);
        assert_eq!(none_active, malformed_active);
    }

    #[test]
    fn status_json_active_lock_reports_true_and_fields() {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: Some("2026-01-01T01:00:00Z".to_string()),
            reason: "agent session".to_string(),
            operations: vec!["commit".to_string(), "push".to_string()],
        };
        let (json, active) = status_json(&LockState::Present(lf), "2026-01-01T00:05:00Z");
        assert!(active);
        assert!(json.contains("\"active\":true"), "json was: {json}");
        assert!(
            json.contains("\"operations\":[\"commit\",\"push\"]"),
            "json was: {json}"
        );
        assert!(
            json.contains("\"locked_at\":\"2026-01-01T00:00:00Z\""),
            "json was: {json}"
        );
        assert!(
            json.contains("\"expires_at\":\"2026-01-01T01:00:00Z\""),
            "json was: {json}"
        );
        assert!(
            json.contains("\"reason\":\"agent session\""),
            "json was: {json}"
        );
        assert!(json.contains("\"expired\":false"), "json was: {json}");
    }

    #[test]
    fn status_json_never_expiring_lock_reports_null_expiry() {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            reason: "agent session".to_string(),
            operations: vec!["commit".to_string()],
        };
        let (json, active) = status_json(&LockState::Present(lf), "2026-01-01T00:05:00Z");
        assert!(active);
        assert!(json.contains("\"expires_at\":null"), "json was: {json}");
        assert!(json.contains("\"expired\":false"), "json was: {json}");
    }

    #[test]
    fn status_json_expired_lock_reports_inactive_but_keeps_operations() {
        let lf = LockFile {
            locked_at: "2000-01-01T00:00:00Z".to_string(),
            expires_at: Some("2000-01-01T00:01:00Z".to_string()),
            reason: "long expired".to_string(),
            operations: vec!["commit".to_string(), "push".to_string()],
        };
        let (json, active) = status_json(&LockState::Present(lf), "2026-01-01T00:00:00Z");
        assert!(!active);
        assert!(json.contains("\"active\":false"), "json was: {json}");
        assert!(json.contains("\"expired\":true"), "json was: {json}");
        assert!(
            json.contains("\"operations\":[\"commit\",\"push\"]"),
            "json was: {json}"
        );
    }

    #[test]
    fn status_json_empty_operations_reports_inactive() {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            reason: "x".to_string(),
            operations: vec![],
        };
        let (json, active) = status_json(&LockState::Present(lf), "2026-01-01T00:00:00Z");
        assert!(!active);
        assert!(json.contains("\"active\":false"), "json was: {json}");
    }

    // ── read_lock_state() ────────────────────────────────────────────────────

    #[serial]
    #[test]
    fn read_lock_state_none_when_file_missing() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();

        let state = read_lock_state(&dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(matches!(state, LockState::None));
    }

    #[serial]
    #[test]
    fn read_lock_state_malformed_when_content_unparseable() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let path = dir.path().join(".git").join(LOCK_FILE_NAME);
        std::fs::write(&path, "not json").unwrap();

        let state = read_lock_state(&path).unwrap();
        assert!(matches!(state, LockState::Malformed));
    }

    #[serial]
    #[test]
    fn read_lock_state_present_when_valid() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let path = dir.path().join(".git").join(LOCK_FILE_NAME);
        lock_write_fixture(&path, "commit");

        let state = read_lock_state(&path).unwrap();
        assert!(matches!(state, LockState::Present(_)));
    }

    fn lock_write_fixture(path: &Path, op: &str) {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            reason: "x".to_string(),
            operations: vec![op.to_string()],
        };
        std::fs::write(path, lf.to_json()).unwrap();
    }

    // ── rebase hook script sanity ────────────────────────────────────────────

    #[test]
    fn rebase_hook_script_is_valid_shell_shebang() {
        assert!(REBASE_HOOK_SCRIPT.starts_with("#!/bin/sh"));
    }

    #[test]
    fn rebase_hook_script_references_lock_file_and_backup() {
        assert!(REBASE_HOOK_SCRIPT.contains("gitkit.lock"));
        assert!(REBASE_HOOK_SCRIPT.contains("pre-rebase.gitkit-orig"));
        assert!(REBASE_HOOK_SCRIPT.contains("--no-verify"));
        assert!(REBASE_HOOK_SCRIPT.contains("\"rebase\""));
    }

    // ── reference-transaction hook script sanity ─────────────────────────────

    #[test]
    fn reference_transaction_hook_script_is_valid_shell_shebang() {
        assert!(REFERENCE_TRANSACTION_HOOK_SCRIPT.starts_with("#!/bin/sh"));
    }

    #[test]
    fn reference_transaction_hook_script_does_not_invoke_gitkit_binary() {
        assert!(
            !REFERENCE_TRANSACTION_HOOK_SCRIPT.contains("$(gitkit"),
            "reference-transaction hook must not spawn the gitkit binary"
        );
        assert!(
            !REFERENCE_TRANSACTION_HOOK_SCRIPT.contains("exec gitkit"),
            "reference-transaction hook must not exec the gitkit binary"
        );
    }

    #[test]
    fn reference_transaction_hook_script_rejects_head_and_refs_heads() {
        assert!(REFERENCE_TRANSACTION_HOOK_SCRIPT.contains("HEAD|refs/heads/*"));
    }

    #[test]
    fn reference_transaction_hook_script_mentions_gitkit_unlock() {
        assert!(REFERENCE_TRANSACTION_HOOK_SCRIPT.contains("gitkit unlock"));
    }

    // ── status_report with rebase and refs axes ──────────────────────────────

    #[test]
    fn status_report_shows_rebase_and_refs_axes() {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            reason: "agent session".to_string(),
            operations: vec![
                "commit".to_string(),
                "push".to_string(),
                "rebase".to_string(),
                "refs".to_string(),
            ],
        };
        let lines = status_report(&lf, "2026-01-01T00:05:00Z").join("\n");
        assert!(lines.contains("Commit: locked"), "status was: {lines}");
        assert!(lines.contains("Push: locked"), "status was: {lines}");
        assert!(lines.contains("Rebase: locked"), "status was: {lines}");
        assert!(lines.contains("Refs: locked"), "status was: {lines}");
    }

    #[test]
    fn status_report_shows_rebase_and_refs_not_locked_when_absent() {
        let lf = LockFile {
            locked_at: "2026-01-01T00:00:00Z".to_string(),
            expires_at: None,
            reason: "agent session".to_string(),
            operations: vec!["commit".to_string()],
        };
        let lines = status_report(&lf, "2026-01-01T00:05:00Z").join("\n");
        assert!(lines.contains("Rebase: not locked"), "status was: {lines}");
        assert!(lines.contains("Refs: not locked"), "status was: {lines}");
    }

    // ── lock with refs installs reference-transaction hook ───────────────────

    #[serial]
    #[test]
    fn lock_with_refs_installs_reference_transaction_hook() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["refs"]).unwrap();

        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"operations\":[\"refs\"]"));
        assert!(dir
            .path()
            .join(".git")
            .join("hooks")
            .join("reference-transaction")
            .exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_with_rebase_installs_pre_rebase_hook() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["rebase"]).unwrap();

        let content =
            std::fs::read_to_string(dir.path().join(".git").join(LOCK_FILE_NAME)).unwrap();
        assert!(content.contains("\"operations\":[\"rebase\"]"));
        assert!(dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-rebase")
            .exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn unlock_removes_reference_transaction_hook() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["refs"]).unwrap();
        assert!(dir
            .path()
            .join(".git")
            .join("hooks")
            .join("reference-transaction")
            .exists());

        unlock().unwrap();
        assert!(!dir
            .path()
            .join(".git")
            .join("hooks")
            .join("reference-transaction")
            .exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn unlock_removes_pre_rebase_hook() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["rebase"]).unwrap();
        assert!(dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-rebase")
            .exists());

        unlock().unwrap();
        assert!(!dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-rebase")
            .exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[serial]
    #[test]
    fn lock_with_commit_only_does_not_install_rebase_or_refs_hooks() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());

        lock(None, None, &["commit"]).unwrap();

        assert!(!dir
            .path()
            .join(".git")
            .join("hooks")
            .join("pre-rebase")
            .exists());
        assert!(!dir
            .path()
            .join(".git")
            .join("hooks")
            .join("reference-transaction")
            .exists());

        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }
}

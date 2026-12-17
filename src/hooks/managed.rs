//! Recognises gitkit-owned hook files and repairs the damage an older
//! install could leave behind.
//!
//! Background: running `gitkit init` (or `gitkit hooks add`) while a
//! `gitkit lock` was active used to adopt the active lock hook —
//! `.git/hooks/<hook>` — as `gitkit.d/<hook>/00-preexisting`. The adopted
//! copy chains back into the dispatcher, so later commits re-entered the
//! hook chain until forking failed (`Cannot fork`). These helpers tell a
//! lock hook apart from the user's real hook by header line (which
//! survives across versions, unlike a byte-for-byte comparison).

use anyhow::{Context, Result};
use std::path::Path;

use super::{
    dispatcher_script, is_dispatcher, parts_dir, remove_part, set_executable, PRESERVED_PART_NAME,
    VALID_HOOKS,
};

/// Whether `content` looks like a hook file gitkit installed: any line —
/// past leading whitespace — starting with `# Installed by gitkit` (the
/// dispatcher) or ``# Installed by `gitkit lock` `` (any lock hook).
/// Header matching (not byte equality) so older versions are recognised.
pub(crate) fn is_gitkit_managed_hook(content: &str) -> bool {
    content.lines().any(|line| {
        let trimmed = line.trim_start();
        trimmed.starts_with("# Installed by gitkit")
            || trimmed.starts_with("# Installed by `gitkit lock`")
    })
}

/// Whether `content` is one of the lock hooks. Every variant (`lock`,
/// `--push`, `--refs`) shares the same header prefix.
pub(crate) fn is_lock_hook(content: &str) -> bool {
    content.lines().any(|line| {
        line.trim_start()
            .starts_with("# Installed by `gitkit lock`")
    })
}

/// Handles an existing `.git/hooks/<hook_name>` that gitkit itself
/// installed. Returns `true` when the file was gitkit-owned:
/// - a lock hook is left in place (never overwritten with the dispatcher,
///   never adopted as `00-preexisting`); instead the user's real hook —
///   `<hook>.gitkit-orig`, when it is neither the dispatcher nor another
///   gitkit file — is moved into `gitkit.d/<hook>/00-preexisting`, and the
///   current dispatcher is written to `<hook>.gitkit-orig` so the active
///   lock keeps chaining lock -> dispatcher -> parts.
/// - any other gitkit file (e.g. an outdated dispatcher) is replaced with
///   the current dispatcher directly, with no `00-preexisting` adoption.
///
/// Returns `false` for anything else, leaving it for the normal migration.
pub(crate) fn handle_managed_hook(dir: &Path, hook_name: &str) -> Result<bool> {
    let hook_path = dir.join(hook_name);
    let content = std::fs::read_to_string(&hook_path).unwrap_or_default();
    if !is_gitkit_managed_hook(&content) {
        return Ok(false);
    }
    if !is_lock_hook(&content) {
        let script = dispatcher_script(hook_name);
        std::fs::write(&hook_path, &script)
            .with_context(|| format!("Failed to refresh dispatcher for hook '{hook_name}'"))?;
        set_executable(&hook_path)?;
        return Ok(true);
    }
    let backup_path = dir.join(format!("{hook_name}.gitkit-orig"));
    if backup_path.exists() {
        let orig = std::fs::read_to_string(&backup_path).unwrap_or_default();
        if !is_dispatcher(&orig, hook_name) && !is_gitkit_managed_hook(&orig) {
            let parts = parts_dir(dir, hook_name);
            std::fs::create_dir_all(&parts).context("Failed to create gitkit.d parts directory")?;
            let preserved = parts.join(PRESERVED_PART_NAME);
            if !preserved.exists() {
                std::fs::write(&preserved, &orig).with_context(|| {
                    format!("Failed to migrate existing '{hook_name}' hook into gitkit.d")
                })?;
                set_executable(&preserved)?;
            }
        }
    }
    let parts = parts_dir(dir, hook_name);
    std::fs::create_dir_all(&parts).context("Failed to create gitkit.d parts directory")?;
    let script = dispatcher_script(hook_name);
    std::fs::write(&backup_path, &script)
        .with_context(|| format!("Failed to stage dispatcher for locked hook '{hook_name}'"))?;
    set_executable(&backup_path)?;
    Ok(true)
}

/// Names of hooks whose `gitkit.d/<hook>/00-preexisting` part is a
/// gitkit-owned copy (a leftover of the adopt-the-lock-hook bug) rather
/// than the user's real hook.
pub(crate) fn broken_preserved_hooks(dir: &Path) -> Vec<String> {
    VALID_HOOKS
        .iter()
        .filter(|hook| {
            let part = parts_dir(dir, hook).join(PRESERVED_PART_NAME);
            std::fs::read_to_string(&part)
                .map(|content| is_gitkit_managed_hook(&content))
                .unwrap_or(false)
        })
        .map(|hook| (*hook).to_string())
        .collect()
}

/// Removes every gitkit-owned `00-preexisting` part, returning the hook
/// names cleaned. A genuine hand-written `00-preexisting` is never
/// touched: when one exists but nothing managed was found, this errors.
pub(crate) fn remove_broken_preserved(dir: &Path) -> Result<Vec<String>> {
    let mut removed = Vec::new();
    let mut genuine = Vec::new();
    for hook in VALID_HOOKS {
        let part = parts_dir(dir, hook).join(PRESERVED_PART_NAME);
        if !part.exists() {
            continue;
        }
        let content = std::fs::read_to_string(&part).unwrap_or_default();
        if is_gitkit_managed_hook(&content) {
            remove_part(dir, hook, PRESERVED_PART_NAME)?;
            removed.push((*hook).to_string());
        } else {
            genuine.push((*hook).to_string());
        }
    }
    if removed.is_empty() {
        if genuine.is_empty() {
            anyhow::bail!("Hook '00-preexisting' is not installed");
        }
        anyhow::bail!(
            "Refusing to remove genuine hand-written '00-preexisting' hook(s) ({})",
            genuine.join(", ")
        );
    }
    Ok(removed)
}

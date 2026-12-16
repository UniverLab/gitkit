//! Machine-readable `status --json` payloads.
//!
//! Everything here is read-only except the `--repair` pass, which only sets
//! executable bits (never rewrites content) before the payload is built, so
//! the emitted JSON reflects post-repair health. Nothing here touches the
//! network: signing state comes from local git config and the filesystem,
//! never `gh`. Callers print exactly one `println!` of the returned value —
//! no banners, no status lines — so stdout stays pure JSON.

use std::fs;
use std::path::Path;

use anyhow::Result;

use crate::hooks::{self, HookHealth};
use crate::utils::{find_repo_root, git_config_get};

/// One hook row of the repo payload: a standalone hook carries `part: None`,
/// while each part composed under a dispatcher hook gets its own row with
/// `part` set to the part's file name.
struct HookRow {
    hook: String,
    part: Option<String>,
    name: String,
    health: HookHealth,
}

/// Builds the `gitkit status --json` payload for the current repository,
/// repairing dormant hooks first when `repair` is set. Returns the payload
/// plus whether any hook is still dormant afterward (the `--strict` signal).
pub(super) fn repo_value(repair: bool) -> Result<(serde_json::Value, bool)> {
    let root = find_repo_root().ok();
    let mut hooks = Vec::new();
    let mut dormant_found = false;
    if let Some(root) = &root {
        let rows = collect_hooks(root, repair)?;
        dormant_found = rows.iter().any(|row| is_dormant(row.health));
        hooks = rows
            .into_iter()
            .map(|row| {
                serde_json::json!({
                    "hook": row.hook,
                    "part": row.part,
                    "name": row.name,
                    "health": health_label(row.health),
                })
            })
            .collect::<Vec<_>>();
    }
    let lock = match &root {
        Some(root) => crate::lock::read_lock_json_value(root),
        None => inactive_lock(),
    };
    let value = serde_json::json!({
        "in_repo": root.is_some(),
        "repo_root": root.as_ref().map(|r| r.to_string_lossy().to_string()),
        "hooks": hooks,
        "lock": lock,
        "signing": signing_value(),
    });
    Ok((value, dormant_found))
}

/// Builds the `gitkit status --global --json` payload: one row per registry
/// path, re-read from disk at query time, plus a summary. Never modifies
/// the registry unless `prune` is set, in which case gone entries are
/// removed and counted in `summary.pruned`.
pub(super) fn global_value(prune: bool) -> Result<serde_json::Value> {
    let mut registry = crate::registry::load();
    let entries: Vec<(String, Vec<String>)> = registry
        .repos
        .iter()
        .map(|(path, entry)| (path.clone(), entry.applied.clone()))
        .collect();
    let total = entries.len();
    let mut rows = Vec::new();
    let mut gone_paths = Vec::new();
    let mut healthy = 0usize;
    let mut gone = 0usize;
    let mut dormant = 0usize;
    for (path_str, applied) in &entries {
        let path = Path::new(path_str);
        // Same existence test as the human-readable `--global`: only a
        // definite `Ok(false)` counts as gone, so a permission error still
        // reads hooks from disk instead of silently dropping the repo.
        if let Ok(false) = path.try_exists() {
            gone += 1;
            gone_paths.push(path_str.clone());
            rows.push(serde_json::json!({
                "path": path_str,
                "exists": false,
                "healthy": false,
                "hooks": [],
                "lock": null,
            }));
            continue;
        }
        let (hook_rows, repo_healthy, repo_dormant) = global_repo_rows(path, applied)?;
        healthy += usize::from(repo_healthy);
        dormant += usize::from(repo_dormant);
        rows.push(serde_json::json!({
            "path": path_str,
            "exists": true,
            "healthy": repo_healthy,
            "hooks": hook_rows,
            "lock": crate::lock::read_lock_json_value(path),
        }));
    }
    let mut pruned = 0usize;
    if prune && !gone_paths.is_empty() {
        for path in &gone_paths {
            registry.repos.remove(path);
        }
        crate::registry::save(&registry)?;
        pruned = gone_paths.len();
    }
    Ok(serde_json::json!({
        "repos": rows,
        "summary": {
            "total": total,
            "healthy": healthy,
            "gone": gone,
            "dormant": dormant,
            "pruned": pruned,
        },
    }))
}

/// Reads one existing repository's hook rows for the global payload, plus
/// whether the repo is fully healthy and whether it has a dormant hook.
/// Mirrors the human-readable `--global` scan: composition parts are read
/// via `classify_part`, standalone hooks via `classify_hook`.
fn global_repo_rows(
    path: &Path,
    applied: &[String],
) -> Result<(Vec<serde_json::Value>, bool, bool)> {
    let hooks_dir = path.join(".git").join("hooks");
    let mut rows = Vec::new();
    let mut repo_healthy = true;
    let mut repo_dormant = false;
    for item in applied {
        let Some(name) = item.strip_prefix("hook:") else {
            continue;
        };
        let hook_file = hooks::builtins::get(name)
            .map(|b| b.hook.to_string())
            .unwrap_or_else(|| name.to_string());
        let health = global_hook_health(&hooks_dir, name, &hook_file)?;
        repo_healthy &= health == HookHealth::Active;
        repo_dormant |= is_dormant(health);
        rows.push(serde_json::json!({
            "name": name,
            "hook": hook_file,
            "health": health_label(health),
        }));
    }
    Ok((rows, repo_healthy, repo_dormant))
}

/// Health of one registry-recorded hook, read from disk. A builtin whose
/// part file still exists under `gitkit.d/` is classified as a part;
/// anything else falls back to the standalone hook file (which may be
/// `absent` when it was deleted by hand).
fn global_hook_health(hooks_dir: &Path, name: &str, hook_file: &str) -> Result<HookHealth> {
    if let Some(builtin) = hooks::builtins::get(name) {
        let part_path = hooks::parts_dir(hooks_dir, builtin.hook).join(builtin.name);
        if part_path.exists() {
            return hooks::classify_part(hooks_dir, builtin.hook, builtin.name);
        }
    }
    hooks::classify_hook(hook_file, &hooks_dir.join(hook_file))
}

/// Scans `.git/hooks` exactly like the human-readable report (dispatcher
/// hooks yield one row per part, standalone hooks one row each, `.bak` and
/// `.sample` files ignored). With `repair`, dormant executable bits are set
/// first — content is never rewritten — so the rows that follow already
/// reflect the repaired state.
fn collect_hooks(root: &Path, repair: bool) -> Result<Vec<HookRow>> {
    let hooks_dir = root.join(".git").join("hooks");
    let mut rows = Vec::new();
    if !hooks_dir.is_dir() {
        return Ok(rows);
    }
    let mut names: Vec<String> = fs::read_dir(&hooks_dir)?
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .filter(|name| !name.ends_with(".bak") && !name.ends_with(".sample"))
        .collect();
    names.sort();
    for hook_name in names {
        let path = hooks_dir.join(&hook_name);
        let content = fs::read_to_string(&path).unwrap_or_default();
        let composed = hooks::is_dispatcher(&content, &hook_name)
            || !hooks::list_parts(&hooks_dir, &hook_name).is_empty();
        if composed {
            repair_dispatcher(&hooks_dir, &hook_name, repair)?;
            for part in hooks::list_parts(&hooks_dir, &hook_name) {
                rows.push(HookRow {
                    hook: hook_name.clone(),
                    part: Some(part.clone()),
                    name: part.clone(),
                    health: hooks::classify_part(&hooks_dir, &hook_name, &part)?,
                });
            }
            continue;
        }
        if repair && is_dormant(hooks::classify_hook(&hook_name, &path)?) {
            hooks::set_executable(&path)?;
        }
        rows.push(HookRow {
            name: super::builtin_label(&hook_name, &path),
            hook: hook_name.clone(),
            part: None,
            health: hooks::classify_hook(&hook_name, &path)?,
        });
    }
    Ok(rows)
}

/// Sets the executable bit on a dormant dispatcher and its dormant parts —
/// the same repair the human-readable `--repair` path applies, minus the
/// prose. Modified hooks and absent files are never touched.
fn repair_dispatcher(hooks_dir: &Path, hook_name: &str, repair: bool) -> Result<()> {
    if !repair {
        return Ok(());
    }
    let dispatcher = hooks_dir.join(hook_name);
    if dispatcher.exists() && !hooks::is_executable(&dispatcher)? {
        hooks::set_executable(&dispatcher)?;
    }
    for part in hooks::list_parts(hooks_dir, hook_name) {
        if is_dormant(hooks::classify_part(hooks_dir, hook_name, &part)?) {
            hooks::set_executable(&hooks::parts_dir(hooks_dir, hook_name).join(&part))?;
        }
    }
    Ok(())
}

/// The `--json` spelling of a health state. `Broken` has no JSON spelling:
/// it is content gitkit cannot match to a builtin, so it reports as
/// `modified` — the human-readable commands keep the finer distinction.
fn health_label(health: HookHealth) -> &'static str {
    match health {
        HookHealth::Active => "active",
        HookHealth::Dormant => "dormant",
        HookHealth::Modified | HookHealth::Broken => "modified",
        HookHealth::ModifiedDormant => "modified_dormant",
        HookHealth::Absent => "absent",
    }
}

/// Whether git silently ignores the hook: the `--strict` signal.
fn is_dormant(health: HookHealth) -> bool {
    matches!(health, HookHealth::Dormant | HookHealth::ModifiedDormant)
}

/// The inactive lock payload shared by the outside-a-repo case, matching
/// the `lock status --json` no-lock contract key for key.
fn inactive_lock() -> serde_json::Value {
    serde_json::json!({
        "active": false,
        "operations": [],
        "locked_at": null,
        "expires_at": null,
        "reason": null,
        "expired": false,
    })
}

/// Signing state from local git config and the filesystem only — never `gh`,
/// never the network. Local scope wins; global scope fills in what the
/// repository does not set (and is all there is outside a repository).
fn signing_value() -> serde_json::Value {
    let signing_key = local_config("user.signingkey");
    let key_exists = signing_key
        .as_deref()
        .is_some_and(|path| Path::new(path).is_file());
    serde_json::json!({
        "format": local_config("gpg.format"),
        "signing_key": signing_key,
        "key_exists": key_exists,
        "commit_gpgsign": local_bool("commit.gpgsign"),
        "tag_gpgsign": local_bool("tag.gpgsign"),
        "allowed_signers_file": local_config("gpg.ssh.allowedSignersFile"),
    })
}

/// Local git config value with a global fallback, both read without leaving
/// the machine.
fn local_config(key: &str) -> Option<String> {
    git_config_get(key, "--local").or_else(|| git_config_get(key, "--global"))
}

/// Git boolean config: true for git's truthy spellings, false otherwise
/// (including unset).
fn local_bool(key: &str) -> bool {
    local_config(key).is_some_and(|value| {
        matches!(
            value.trim().to_ascii_lowercase().as_str(),
            "true" | "yes" | "on" | "1"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use tempfile::TempDir;

    /// Points HOME/GITKIT_HOME at a fresh temp dir and CWD at a fresh temp
    /// repo (with `.git/hooks`) for `f`, restoring both afterward. Never
    /// touches the real `~/.gitkit` or the caller's working directory.
    fn with_env<F: FnOnce(&Path, &Path)>(f: F) {
        let home = TempDir::new().unwrap();
        let repo = TempDir::new().unwrap();
        fs::create_dir_all(repo.path().join(".git").join("hooks")).unwrap();
        let orig_home = std::env::var_os("HOME");
        let orig_gitkit_home = std::env::var_os("GITKIT_HOME");
        let orig_cwd = std::env::current_dir().ok();
        unsafe {
            std::env::set_var("HOME", home.path());
            std::env::set_var("GITKIT_HOME", home.path().join(".gitkit"));
        }
        let _ = std::env::set_current_dir(repo.path());
        f(home.path(), repo.path());
        if let Some(cwd) = orig_cwd {
            let _ = std::env::set_current_dir(cwd);
        }
        restore_var("HOME", orig_home);
        restore_var("GITKIT_HOME", orig_gitkit_home);
    }

    /// Same as [`with_env`] but CWD is a directory with no `.git` anywhere
    /// above it, so the payload must report `in_repo: false`.
    fn with_env_outside_repo<F: FnOnce(&Path)>(f: F) {
        let home = TempDir::new().unwrap();
        let plain = TempDir::new().unwrap();
        let orig_home = std::env::var_os("HOME");
        let orig_gitkit_home = std::env::var_os("GITKIT_HOME");
        let orig_cwd = std::env::current_dir().ok();
        unsafe {
            std::env::set_var("HOME", home.path());
            std::env::set_var("GITKIT_HOME", home.path().join(".gitkit"));
        }
        let _ = std::env::set_current_dir(plain.path());
        f(home.path());
        if let Some(cwd) = orig_cwd {
            let _ = std::env::set_current_dir(cwd);
        }
        restore_var("HOME", orig_home);
        restore_var("GITKIT_HOME", orig_gitkit_home);
    }

    fn restore_var(key: &str, value: Option<std::ffi::OsString>) {
        match value {
            Some(value) => std::env::set_var(key, value),
            None => std::env::remove_var(key),
        }
    }

    #[cfg(unix)]
    fn strip_executable(path: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o644);
        fs::set_permissions(path, perms).unwrap();
    }

    #[serial]
    #[test]
    fn repo_value_outside_repo_reports_not_in_repo() {
        with_env_outside_repo(|_home| {
            let (value, dormant) = repo_value(false).unwrap();
            assert_eq!(value["in_repo"], false);
            assert!(value["repo_root"].is_null());
            assert_eq!(value["hooks"].as_array().unwrap().len(), 0);
            assert_eq!(value["lock"]["active"], false);
            assert!(value["lock"]["operations"].as_array().unwrap().is_empty());
            assert_eq!(value["lock"]["expired"], false);
            assert!(!dormant);
        });
    }

    #[serial]
    #[test]
    fn repo_value_active_standalone_hook_exact_row() {
        with_env(|_home, repo| {
            // A directly-written builtin script (not a dispatcher part) is
            // the standalone case: one row with `part: null`.
            let builtin = crate::hooks::builtins::get("no-secrets").unwrap();
            let path = repo.join(".git").join("hooks").join("pre-commit");
            fs::write(&path, builtin.script).unwrap();
            crate::hooks::set_executable(&path).unwrap();
            let (value, dormant) = repo_value(false).unwrap();
            assert_eq!(value["in_repo"], true);
            assert_eq!(
                value["repo_root"].as_str().unwrap(),
                repo.to_string_lossy().as_ref()
            );
            let hooks = value["hooks"].as_array().unwrap();
            assert_eq!(hooks.len(), 1);
            assert_eq!(hooks[0]["hook"], "pre-commit");
            assert!(hooks[0]["part"].is_null());
            assert_eq!(hooks[0]["name"], "no-secrets");
            assert_eq!(hooks[0]["health"], "active");
            assert!(!dormant);
        });
    }

    #[serial]
    #[test]
    fn repo_value_dormant_hook_then_repair_flips_it_active() {
        with_env(|_home, repo| {
            let builtin = crate::hooks::builtins::get("no-secrets").unwrap();
            let path = repo.join(".git").join("hooks").join("pre-commit");
            fs::write(&path, builtin.script).unwrap();
            crate::hooks::set_executable(&path).unwrap();
            #[cfg(unix)]
            strip_executable(&path);
            let (before, dormant_before) = repo_value(false).unwrap();
            // The strict signal is exactly `dormant_found`: still dormant
            // after the repair pass means `--strict --json` must exit 1.
            #[cfg(unix)]
            assert_eq!(before["hooks"][0]["health"], "dormant");
            #[cfg(unix)]
            assert!(dormant_before);
            #[cfg(not(unix))]
            assert!(!dormant_before);
            #[cfg(not(unix))]
            assert_eq!(before["hooks"][0]["health"], "active");
            let (after, dormant_after) = repo_value(true).unwrap();
            assert_eq!(after["hooks"][0]["health"], "active");
            assert!(!dormant_after);
        });
    }

    #[serial]
    #[test]
    fn repo_value_dispatcher_hook_lists_one_row_per_part() {
        with_env(|_home, _repo| {
            crate::hooks::install_builtin("conventional-commits", true).unwrap();
            crate::hooks::install_builtin("no-body", true).unwrap();
            let (value, dormant) = repo_value(false).unwrap();
            let hooks = value["hooks"].as_array().unwrap();
            assert_eq!(hooks.len(), 2);
            for row in hooks {
                assert_eq!(row["hook"], "commit-msg");
                assert!(row["part"].is_string());
                assert_eq!(row["health"], "active");
            }
            let names: Vec<&str> = hooks
                .iter()
                .map(|row| row["name"].as_str().unwrap())
                .collect();
            assert!(names.contains(&"conventional-commits"));
            assert!(names.contains(&"no-body"));
            assert!(!dormant);
        });
    }

    #[serial]
    #[test]
    fn repo_value_modified_hook_reports_modified() {
        with_env(|_home, repo| {
            let path = repo.join(".git").join("hooks").join("pre-push");
            fs::write(&path, "#!/bin/sh\ncargo test\n").unwrap();
            crate::hooks::set_executable(&path).unwrap();
            let (value, dormant) = repo_value(false).unwrap();
            let hooks = value["hooks"].as_array().unwrap();
            assert_eq!(hooks.len(), 1);
            assert_eq!(hooks[0]["hook"], "pre-push");
            assert!(hooks[0]["part"].is_null());
            assert_eq!(hooks[0]["health"], "modified");
            assert!(!dormant);
        });
    }

    #[serial]
    #[test]
    fn repo_value_active_lock_and_signing_config_exact_values() {
        with_env(|home, repo| {
            fs::write(
                repo.join(".git").join("gitkit.lock"),
                "{\"locked_at\":\"2026-01-01T00:00:00Z\",\"expires_at\":null,\
                 \"reason\":\"Agent session\",\"operations\":[\"commit\"]}\n",
            )
            .unwrap();
            let key_path = home.join("id_ed25519.pub");
            fs::write(&key_path, "ssh-ed25519 AAAAfake user@host").unwrap();
            let signers_path = home.join("allowed_signers");
            fs::write(
                &signers_path,
                "user@host namespaces=\"git\" ssh-ed25519 AAAAfake",
            )
            .unwrap();
            fs::write(
                home.join(".gitconfig"),
                format!(
                    "[gpg]\n\tformat = ssh\n[user]\n\tsigningkey = {}\n\
                     [commit]\n\tgpgsign = true\n[tag]\n\tgpgsign = true\n\
                     [gpg \"ssh\"]\n\tallowedSignersFile = {}\n",
                    key_path.display(),
                    signers_path.display()
                ),
            )
            .unwrap();
            let (value, _) = repo_value(false).unwrap();
            assert_eq!(value["lock"]["active"], true);
            assert_eq!(value["lock"]["operations"], serde_json::json!(["commit"]));
            assert_eq!(value["lock"]["locked_at"], "2026-01-01T00:00:00Z");
            assert!(value["lock"]["expires_at"].is_null());
            assert_eq!(value["lock"]["reason"], "Agent session");
            assert_eq!(value["lock"]["expired"], false);
            assert_eq!(value["signing"]["format"], "ssh");
            assert_eq!(
                value["signing"]["signing_key"].as_str().unwrap(),
                key_path.to_string_lossy().as_ref()
            );
            assert_eq!(value["signing"]["key_exists"], true);
            assert_eq!(value["signing"]["commit_gpgsign"], true);
            assert_eq!(value["signing"]["tag_gpgsign"], true);
            assert_eq!(
                value["signing"]["allowed_signers_file"].as_str().unwrap(),
                signers_path.to_string_lossy().as_ref()
            );
        });
    }

    #[serial]
    #[test]
    fn global_value_reports_healthy_dormant_absent_and_gone() {
        with_env(|_home, repo| {
            let healthy = repo.join("healthy");
            let dormant = repo.join("dormant");
            let absent = repo.join("absent");
            for dir in [&healthy, &dormant, &absent] {
                fs::create_dir_all(dir.join(".git").join("hooks")).unwrap();
            }
            crate::registry::record(&healthy, &["hook:no-secrets".to_string()]).unwrap();
            crate::registry::record(&dormant, &["hook:no-secrets".to_string()]).unwrap();
            crate::registry::record(&absent, &["hook:no-secrets".to_string()]).unwrap();
            let builtin = crate::hooks::builtins::get("no-secrets").unwrap();
            let healthy_hook = healthy.join(".git").join("hooks").join("pre-commit");
            fs::write(&healthy_hook, builtin.script).unwrap();
            crate::hooks::set_executable(&healthy_hook).unwrap();
            let dormant_hook = dormant.join(".git").join("hooks").join("pre-commit");
            fs::write(&dormant_hook, builtin.script).unwrap();
            #[cfg(unix)]
            strip_executable(&dormant_hook);
            let gone = repo.join("gone");
            crate::registry::record(&gone, &["hook:no-secrets".to_string()]).unwrap();

            let value = global_value(false).unwrap();
            let repos = value["repos"].as_array().unwrap();
            assert_eq!(repos.len(), 4);
            let row = |path: &Path| {
                repos
                    .iter()
                    .find(|row| row["path"].as_str() == Some(path.to_string_lossy().as_ref()))
                    .unwrap()
                    .clone()
            };
            let healthy_row = row(&healthy);
            assert_eq!(healthy_row["exists"], true);
            assert_eq!(healthy_row["healthy"], true);
            assert_eq!(healthy_row["hooks"][0]["health"], "active");
            assert_eq!(healthy_row["lock"]["active"], false);
            let dormant_row = row(&dormant);
            assert_eq!(dormant_row["healthy"], false);
            #[cfg(unix)]
            assert_eq!(dormant_row["hooks"][0]["health"], "dormant");
            let absent_row = row(&absent);
            assert_eq!(absent_row["healthy"], false);
            assert_eq!(absent_row["hooks"][0]["health"], "absent");
            let gone_row = row(&gone);
            assert_eq!(gone_row["exists"], false);
            assert_eq!(gone_row["healthy"], false);
            assert!(gone_row["lock"].is_null());
            assert_eq!(value["summary"]["total"], 4);
            assert_eq!(value["summary"]["gone"], 1);
            #[cfg(unix)]
            assert_eq!(value["summary"]["healthy"], 1);
            #[cfg(unix)]
            assert_eq!(value["summary"]["dormant"], 1);
            // Without an executable bit there is no dormancy, so the
            // would-be dormant repo counts as healthy there instead.
            #[cfg(not(unix))]
            assert_eq!(value["summary"]["healthy"], 2);
            #[cfg(not(unix))]
            assert_eq!(value["summary"]["dormant"], 0);
            assert_eq!(value["summary"]["pruned"], 0);
        });
    }

    #[serial]
    #[test]
    fn global_value_prune_removes_gone_entries_only_with_flag() {
        with_env(|_home, repo| {
            let gone = repo.join("gone");
            crate::registry::record(&gone, &["hook:no-secrets".to_string()]).unwrap();
            let kept = global_value(false).unwrap();
            assert_eq!(kept["summary"]["pruned"], 0);
            let key = gone.to_string_lossy().to_string();
            assert!(crate::registry::load().repos.contains_key(&key));
            let pruned = global_value(true).unwrap();
            assert_eq!(pruned["summary"]["pruned"], 1);
            assert_eq!(pruned["summary"]["total"], 1);
            assert!(!crate::registry::load().repos.contains_key(&key));
        });
    }
}

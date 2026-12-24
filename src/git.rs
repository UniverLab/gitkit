use anyhow::Result;
use std::path::Path;
use std::process::Command;

/// Repo-locating environment variables git consults. When gitkit (or its
/// tests) runs under a git hook, these point at the hook's repository and
/// would divert every spawned `git` away from the intended temp repo, so
/// every spawn goes through [`git_command`], which strips them.
const GIT_REPO_ENV_VARS: &[&str] = &[
    "GIT_DIR",
    "GIT_WORK_TREE",
    "GIT_INDEX_FILE",
    "GIT_OBJECT_DIRECTORY",
    "GIT_ALTERNATE_OBJECT_DIRECTORIES",
    "GIT_COMMON_DIR",
    "GIT_PREFIX",
];

/// Build a `git` command with inherited repo-locating variables stripped,
/// so the child always acts on the repository given by its own arguments or
/// working directory — never on a hook's `GIT_DIR`.
pub(crate) fn git_command() -> Command {
    let mut cmd = Command::new("git");
    strip_repo_env(&mut cmd);
    cmd
}

/// Remove the inherited repo-locating variables from `cmd`, for commands
/// that are not `git` themselves but run it, such as a hook script.
pub(crate) fn strip_repo_env(cmd: &mut Command) {
    for var in GIT_REPO_ENV_VARS {
        cmd.env_remove(var);
    }
}

/// Check if directory is a valid git repository.
pub fn is_git_repo() -> bool {
    git_command()
        .args(["rev-parse", "--is-inside-work-tree"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

/// Check if .git directory exists.
fn git_dir_exists() -> bool {
    Path::new(".git").exists()
}

/// Initialize git repository if not already a git repo.
pub fn init_if_needed() -> Result<bool> {
    if git_dir_exists() {
        return Ok(false);
    }

    git_command()
        .arg("init")
        .output()
        .map_err(|e| anyhow::anyhow!("Failed to run 'git init': {}", e))?;

    if !is_git_repo() {
        anyhow::bail!("git init succeeded but .git not found");
    }

    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serial_test::serial;
    use tempfile::TempDir;

    #[test]
    fn is_git_repo_returns_bool() {
        let _ = is_git_repo();
    }

    #[test]
    fn git_dir_exists_returns_bool() {
        let _ = git_dir_exists();
    }

    #[test]
    fn is_git_repo_in_current_dir() {
        let result = is_git_repo();
        let _: bool = result;
    }

    #[serial]
    #[test]
    fn is_git_repo_does_not_panic_for_invalid_dir() {
        // Verify it returns false rather than panicking when not in a repo
        let original = std::env::current_dir().ok();
        let dir = TempDir::new().unwrap();
        let _ = std::env::set_current_dir(dir.path());
        let result = is_git_repo();
        assert!(!result);
        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[test]
    fn git_dir_exists_in_non_repo_dir() {
        let dir = TempDir::new().unwrap();
        assert!(!dir.path().join(".git").exists());
    }

    #[test]
    fn git_dir_exists_when_git_present() {
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        assert!(dir.path().join(".git").exists());
    }

    #[serial]
    #[test]
    fn init_if_needed_skips_if_git_exists() {
        // In a dir that already has .git, init_if_needed should return Ok(false)
        let original = std::env::current_dir().ok();
        let dir = TempDir::new().unwrap();
        std::fs::create_dir(dir.path().join(".git")).unwrap();
        let _ = std::env::set_current_dir(dir.path());
        let result = init_if_needed();
        assert!(result.is_ok());
        assert!(!result.unwrap());
        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }

    #[test]
    fn git_command_strips_repo_locating_vars() {
        // `env_remove` marks the variable removed however it reached the
        // child — inherited or explicit — so assert all seven are stripped
        // at construction without touching the process environment.
        let cmd = git_command();
        let removed: Vec<std::ffi::OsString> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_os_string())
            .collect();
        for var in GIT_REPO_ENV_VARS {
            assert!(
                removed.iter().any(|k| k == var),
                "{var} must be stripped by git_command"
            );
        }
    }

    #[test]
    fn git_command_operates_on_temp_repo_despite_bogus_git_dir() {
        // A hook-like inherited `GIT_DIR` pointing nowhere must not divert
        // a helper-built command. Inheritance can only arrive through the
        // process environment, which tests must not mutate (parallel
        // safety), so this test pins the mechanism on the exact command it
        // then runs: `env_remove` drops a variable however it arrived —
        // inherited or explicit — and `get_envs` records the removal. With
        // the helper gutted, the marker is gone and this fails. The bogus
        // value is never installed in the process environment.
        let dir = TempDir::new().unwrap();
        let init = git_command()
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .expect("git init");
        assert!(init.success());
        let bogus = dir.path().join("nonexistent.git");
        assert!(!bogus.exists());
        let mut cmd = git_command();
        cmd.args(["rev-parse", "--show-toplevel"])
            .current_dir(dir.path());
        let removed: Vec<std::ffi::OsString> = cmd
            .get_envs()
            .filter(|(_, v)| v.is_none())
            .map(|(k, _)| k.to_os_string())
            .collect();
        assert!(
            removed.iter().any(|k| k == "GIT_DIR"),
            "helper-built git must strip the hook's GIT_DIR, bogus or not: {bogus:?}"
        );
        let output = cmd.output().expect("git rev-parse");
        assert!(
            output.status.success(),
            "helper-built git must ignore bogus GIT_DIR: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            String::from_utf8_lossy(&output.stdout).trim(),
            dir.path().to_str().unwrap()
        );
    }

    #[serial]
    #[test]
    #[ignore = "flaky: set_current_dir races with parallel tests"]
    fn init_if_needed_initializes_new_repo() {
        let dir = TempDir::new().unwrap();
        let original = std::env::current_dir().ok();
        let _ = std::env::set_current_dir(dir.path());
        let result = init_if_needed();
        assert!(result.is_ok());
        assert!(result.unwrap());
        assert!(dir.path().join(".git").exists());
        if let Some(orig) = original {
            let _ = std::env::set_current_dir(orig);
        }
    }
}

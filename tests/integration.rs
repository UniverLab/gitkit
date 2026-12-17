use std::process::Command;
use tempfile::TempDir;

/// Build a `git` fixture command with hook-inherited repo-locating
/// variables stripped, mirroring `src/git.rs::git_command` (this
/// integration crate cannot use the binary's private modules).
fn git() -> Command {
    let mut cmd = Command::new("git");
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
    ] {
        cmd.env_remove(var);
    }
    cmd
}

fn gitkit_binary() -> std::path::PathBuf {
    // Build the binary first, then return its path
    let output = Command::new("cargo")
        .args(["build", "--message-format=json"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("Failed to build");
    assert!(output.status.success(), "Failed to build gitkit binary");

    // Find the binary in target/debug
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let binary = manifest_dir.join("target/debug/gitkit");
    assert!(binary.exists(), "Binary not found at {binary:?}");
    binary
}

fn run_gitkit(args: &[&str]) -> (bool, String) {
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .args(args)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("Failed to run gitkit");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (output.status.success(), format!("{stdout}{stderr}"))
}

// ═══════════════════════════════════════════════════════════════════════════
// CLI integration tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn cli_no_args_shows_banner() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let (success, output) = run_gitkit(&["--help"]);
    assert!(success, "gitkit --help should succeed");
    assert!(output.contains("gitkit"));
}

#[test]
fn cli_version_flag() {
    let (success, output) = run_gitkit(&["--version"]);
    assert!(success);
    assert!(output.contains("gitkit"));
}

#[test]
fn cli_help_flag() {
    let (success, output) = run_gitkit(&["--help"]);
    assert!(success);
    assert!(output.contains("init"));
    assert!(output.contains("status"));
    assert!(output.contains("clone"));
    assert!(output.contains("hooks"));
    assert!(output.contains("ignore"));
    assert!(output.contains("attributes"));
    assert!(output.contains("config"));
    assert!(output.contains("build"));
}

#[test]
fn cli_hooks_help() {
    let (success, output) = run_gitkit(&["hooks", "--help"]);
    assert!(success);
    assert!(output.contains("add"));
    assert!(output.contains("list"));
    assert!(output.contains("remove"));
    assert!(output.contains("show"));
}

#[test]
fn cli_ignore_help() {
    let (success, output) = run_gitkit(&["ignore", "--help"]);
    assert!(success);
    assert!(output.contains("add"));
    assert!(output.contains("list"));
}

#[test]
fn cli_attributes_help() {
    let (success, output) = run_gitkit(&["attributes", "--help"]);
    assert!(success);
    assert!(output.contains("init"));
}

#[test]
fn cli_config_help() {
    let (success, output) = run_gitkit(&["config", "--help"]);
    assert!(success);
    assert!(output.contains("apply"));
    assert!(output.contains("show"));
}

#[test]
fn cli_build_help() {
    let (success, output) = run_gitkit(&["build", "--help"]);
    assert!(success);
    assert!(output.contains("list"));
    assert!(output.contains("apply"));
    assert!(output.contains("save"));
    assert!(output.contains("delete"));
}

#[test]
fn update_help_documents_exit_codes() {
    let (success, output) = run_gitkit(&["update", "--help"]);
    assert!(success, "gitkit update --help should succeed");
    // clap wraps help lines, so compare against one flattened line.
    let flat = output.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("0 = up to date or nothing installed"),
        "exit 0 undocumented: {flat}"
    );
    assert!(
        flat.contains("1 = update available"),
        "exit 1 undocumented: {flat}"
    );
    assert!(
        flat.contains("2 = the update check could not complete"),
        "exit 2 undocumented: {flat}"
    );
    assert!(flat.contains("exit 0"), "--check help: {flat}");
    assert!(flat.contains("exit 1"), "--check help: {flat}");
    assert!(flat.contains("exit 2"), "--check help: {flat}");
}

/// The spec's guideline command: behind a dead proxy the check must fail —
/// not hang, not pretend an update exists — with exit 2 and one stderr line
/// naming the cause. Loopback only, so it is deterministic offline.
#[test]
fn update_check_through_dead_proxy_exits_2() {
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("NO_PROXY", "")
        .args(["update", "--check"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("Failed to run gitkit");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert_eq!(
        output.status.code(),
        Some(2),
        "expected exit 2, stderr: {stderr}"
    );
    assert!(
        stderr.starts_with("update check failed:"),
        "unexpected stderr: {stderr}"
    );
}

#[test]
fn cli_status_outside_repo() {
    let dir = TempDir::new().unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["status"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    // status outside a repo should not panic (just print global config)
    assert!(output.status.success());
}

#[test]
fn cli_hooks_list_outside_repo() {
    let dir = TempDir::new().unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "list"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    // hooks list outside repo should fail gracefully (no hooks dir)
    let stderr = String::from_utf8_lossy(&output.stderr);
    // Should indicate error about not being in a repo
    assert!(!output.status.success() || stderr.contains("error") || !output.status.success());
}

#[test]
fn cli_build_list_empty() {
    let dir = TempDir::new().unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["build", "list"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("No builds") || stdout.contains("Saved builds") || !output.status.success(),
        "Should show 'No builds', 'Saved builds', or fail gracefully"
    );
}

#[test]
fn cli_hooks_add_invalid_builtin() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "--yes", "nonexistent-builtin"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Should fail — not a builtin and no command provided
    assert!(
        !output.status.success()
            || stderr.contains("not a built-in")
            || stdout.contains("not a built-in"),
        "Should reject unknown builtin without command"
    );
}

#[test]
fn cli_hooks_add_custom_hook() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "--yes", "pre-push", "echo test"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(
        output.status.success(),
        "Adding custom hook should succeed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // Verify the hook file was created
    let hook_path = dir.path().join(".git").join("hooks").join("pre-push");
    assert!(hook_path.exists());
    let content = std::fs::read_to_string(&hook_path).unwrap();
    assert!(content.contains("#!/bin/sh"));
    assert!(content.contains("echo test"));
}

#[test]
fn cli_hooks_add_builtin_conventional_commits() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "--yes", "conventional-commits"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(
        output.status.success(),
        "Installing builtin should succeed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let hook_path = dir.path().join(".git").join("hooks").join("commit-msg");
    assert!(hook_path.exists());
}

#[test]
fn cli_hooks_remove_installed_hook() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let hooks_dir = dir.path().join(".git").join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    // Create a dummy hook
    std::fs::write(hooks_dir.join("pre-push"), "#!/bin/sh\necho test\n").unwrap();

    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "remove", "--yes", "pre-push"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(
        output.status.success(),
        "Removing hook should succeed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(!hooks_dir.join("pre-push").exists());
}

#[test]
fn cli_hooks_remove_nonexistent_hook() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let hooks_dir = dir.path().join(".git").join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();

    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "remove", "--yes", "nonexistent-hook"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(
        !output.status.success(),
        "Removing nonexistent hook should fail"
    );
}

#[test]
fn cli_hooks_show_installed_hook() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let hooks_dir = dir.path().join(".git").join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    let hook_content = "#!/bin/sh\necho hello\n";
    std::fs::write(hooks_dir.join("pre-push"), hook_content).unwrap();

    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "show", "pre-push"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("echo hello"));
}

#[test]
fn cli_hooks_show_nonexistent_hook() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();

    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "show", "nonexistent"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(!output.status.success());
}

#[test]
fn cli_hooks_add_invalid_hook_name() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "--yes", "not-a-real-hook", "echo hi"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success() || stderr.contains("not a valid git hook"),
        "Should reject invalid hook name"
    );
}

#[test]
fn cli_hooks_add_custom_hook_creates_executable() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "--yes", "pre-commit", "echo hello"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(output.status.success());
    let hook_path = dir.path().join(".git").join("hooks").join("pre-commit");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::metadata(&hook_path).unwrap().permissions();
        assert!(perms.mode() & 0o111 != 0, "Hook should be executable");
    }
}

#[test]
fn cli_hooks_add_with_dry_run() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args([
            "hooks",
            "add",
            "--yes",
            "--dry-run",
            "pre-push",
            "echo test",
        ])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("[dry-run]"));
    // Hook file should NOT exist
    assert!(!dir
        .path()
        .join(".git")
        .join("hooks")
        .join("pre-push")
        .exists());
}

#[test]
fn cli_ignore_add_dry_run() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["ignore", "add", "--yes", "--dry-run", "rust"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("[dry-run]"));
}

/// The `agentic` template goes through the production registry HTTP adapter.
/// Behind a dead loopback proxy the fetch must fail and the fallback notice
/// must name that real failure — never a fabricated body — while the command
/// still renders the embedded snapshot. Loopback only, so it is deterministic
/// offline and online alike.
#[test]
fn cli_ignore_add_agentic_behind_dead_proxy_names_the_fetch_failure() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        // A fresh HOME/GITKIT_HOME: no cached registry may short-circuit the fetch.
        .env("HOME", dir.path())
        .env("GITKIT_HOME", dir.path())
        // Loopback-only dead proxy: the fetch fails with a refused connection.
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("NO_PROXY", "")
        .args(["ignore", "add", "--yes", "--dry-run", "agentic"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "stderr: {stderr}");
    assert!(stdout.contains("[dry-run]"), "stdout: {stdout}");
    assert!(
        stderr.contains("canopy registry fetch failed (Failed to fetch agent registry"),
        "the notice must name the real fetch failure, not a fabricated body: {stderr}"
    );
    assert!(
        stderr.contains("using the embedded registry snapshot"),
        "the embedded snapshot fallback must still engage: {stderr}"
    );
}

/// `cache_path` is what ties the registry cache to `$GITKIT_HOME`. With a
/// fresh cache on disk the fetch must be skipped entirely (so no failure
/// notice) and the cached platform must drive the rendered template — both
/// hold only when the cache location resolves to the real file.
#[test]
fn cli_ignore_add_agentic_fresh_cache_is_used_without_any_fetch() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let fetched_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("system clock is before the unix epoch")
        .as_secs() as i64;
    std::fs::write(
        dir.path().join("agent-registry.toml"),
        format!(
            "fetched_at = {fetched_at}\n\n[[platforms]]\nname = \"cached\"\nproject_paths = [\".cached-probe/\"]\n"
        ),
    )
    .expect("cache file must be writable");
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .env("GITKIT_HOME", dir.path())
        // Loopback-only dead proxy: were the cache missed, the fetch would
        // fail and the notice plus the embedded snapshot would show up.
        .env("HTTPS_PROXY", "http://127.0.0.1:9")
        .env("HTTP_PROXY", "http://127.0.0.1:9")
        .env("NO_PROXY", "")
        .args(["ignore", "add", "--yes", "--dry-run", "agentic"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "stderr: {stderr}");
    assert!(
        stdout.contains(".cached-probe/*"),
        "the fresh $GITKIT_HOME cache must drive the template: {stdout}"
    );
    assert!(
        !stderr.contains("canopy registry fetch failed"),
        "a fresh cache must short-circuit the network fetch: {stderr}"
    );
}

#[test]
fn cli_attributes_init_dry_run() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["attributes", "init", "--yes", "--dry-run"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(output.status.success());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("[dry-run]"));
    assert!(!dir.path().join(".gitattributes").exists());
}

#[test]
fn cli_config_show_does_not_panic() {
    let (success, _) = run_gitkit(&["config", "show"]);
    assert!(success);
}

#[test]
fn cli_config_apply_dry_run() {
    let (success, output) = run_gitkit(&["config", "apply", "defaults", "--dry-run"]);
    assert!(success);
    assert!(output.contains("[dry-run]") || output.contains("already set"));
}

// ═══════════════════════════════════════════════════════════════════════════
// Lock / commit-blocking integration tests (real git repo, real git commit)
// ═══════════════════════════════════════════════════════════════════════════

fn init_git_repo(dir: &std::path::Path) {
    let run = |args: &[&str]| {
        let status = git()
            .args(args)
            .current_dir(dir)
            .status()
            .expect("Failed to run git");
        assert!(status.success(), "git {args:?} failed");
    };
    run(&["init", "-q"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test User"]);
    std::fs::write(dir.join("README.md"), "hello\n").unwrap();
    run(&["add", "README.md"]);
}

fn git_commit_allow_empty(dir: &std::path::Path, msg: &str) -> (bool, String) {
    let output = git()
        .args(["commit", "--allow-empty", "-m", msg])
        .current_dir(dir)
        .output()
        .expect("Failed to run git commit");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    (output.status.success(), format!("{stdout}{stderr}"))
}

#[test]
fn lock_fixture_commit_succeeds_unlocked_fails_locked_succeeds_after_unlock() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    // Unlocked: commit succeeds.
    let (ok, _) = git_commit_allow_empty(dir.path(), "initial commit");
    assert!(ok, "commit should succeed with no lock active");

    // Lock: commit fails and names the reason + how to unlock.
    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--reason", "Agent session active"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    let (ok, msg) = git_commit_allow_empty(dir.path(), "blocked commit");
    assert!(!ok, "commit should fail while locked");
    assert!(msg.contains("Agent session active"), "message was: {msg}");
    assert!(msg.contains("gitkit unlock"), "message was: {msg}");

    // Unlock: commit succeeds again.
    let unlock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["unlock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit unlock");
    assert!(unlock_out.status.success());

    let (ok, _) = git_commit_allow_empty(dir.path(), "commit after unlock");
    assert!(ok, "commit should succeed after unlock");
}

#[test]
fn lock_fixture_expired_lock_does_not_block_commit() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--timeout", "30m"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    // Confirm it blocks before expiry.
    let (ok, _) = git_commit_allow_empty(dir.path(), "blocked commit");
    assert!(!ok, "commit should fail while lock has not expired");

    // Rewrite the lock file with an expiry far in the past.
    let lock_path = dir.path().join(".git").join("gitkit.lock");
    std::fs::write(
        &lock_path,
        r#"{"locked_at":"2000-01-01T00:00:00Z","expires_at":"2000-01-01T00:01:00Z","reason":"stale","operations":["commit"]}"#,
    )
    .unwrap();

    let (ok, _) = git_commit_allow_empty(dir.path(), "commit after expiry");
    assert!(ok, "commit should succeed once the lock has expired");

    // status should report the lock as expired.
    let status_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "status"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock status");
    let status_msg = String::from_utf8_lossy(&status_out.stdout);
    assert!(status_msg.contains("expired"), "status was: {status_msg}");
}

#[test]
fn lock_fixture_malformed_lock_file_fails_open() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    // Install the hook via a real lock, then corrupt the lock file.
    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    let lock_path = dir.path().join(".git").join("gitkit.lock");
    std::fs::write(&lock_path, "not json at all {{{").unwrap();

    let (ok, _) = git_commit_allow_empty(dir.path(), "commit with malformed lock");
    assert!(ok, "a malformed lock file must never block a commit");
}

#[test]
fn lock_fixture_locking_twice_is_idempotent() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let run_lock = |reason: &str| {
        let out = Command::new(&binary)
            // Never let a test hit the network via the update check.
            .env("GITKIT_NO_UPDATE_CHECK", "1")
            .env("HOME", dir.path())
            .args(["lock", "--reason", reason])
            .current_dir(dir.path())
            .output()
            .expect("Failed to run gitkit lock");
        assert!(out.status.success());
    };
    run_lock("first reason");
    run_lock("second reason");

    let (ok, msg) = git_commit_allow_empty(dir.path(), "blocked commit");
    assert!(!ok);
    assert!(msg.contains("second reason"), "message was: {msg}");
    assert!(!msg.contains("first reason"), "message was: {msg}");

    let hooks_dir = dir.path().join(".git").join("hooks");
    assert!(
        !hooks_dir.join("pre-commit.gitkit-orig").exists(),
        "locking twice with no prior user hook must not fabricate a backup"
    );
}

#[test]
fn lock_fixture_preserves_existing_user_pre_commit_hook() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let hooks_dir = dir.path().join(".git").join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    let user_hook = "#!/bin/sh\necho user-hook-ran >&2\nexit 0\n";
    std::fs::write(hooks_dir.join("pre-commit"), user_hook).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(hooks_dir.join("pre-commit"))
            .unwrap()
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(hooks_dir.join("pre-commit"), perms).unwrap();
    }
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());
    assert!(hooks_dir.join("pre-commit.gitkit-orig").exists());

    let unlock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["unlock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit unlock");
    assert!(unlock_out.status.success());

    let restored = std::fs::read_to_string(hooks_dir.join("pre-commit")).unwrap();
    assert_eq!(restored, user_hook);
    assert!(!hooks_dir.join("pre-commit.gitkit-orig").exists());

    // The restored user hook still runs on commit.
    let (ok, msg) = git_commit_allow_empty(dir.path(), "commit runs user hook");
    assert!(ok);
    assert!(msg.contains("user-hook-ran"), "message was: {msg}");
}

// ═══════════════════════════════════════════════════════════════════════════
// Lock / push-blocking integration tests (real git repo, real git push)
// ═══════════════════════════════════════════════════════════════════════════

/// Sets up `dir` as a git repo with an initial commit and a local bare
/// remote named `origin`, so `git push` can be exercised without touching
/// the network. Returns the bare remote's `TempDir` - keep it alive for the
/// duration of the test.
fn init_git_repo_with_remote(dir: &std::path::Path) -> TempDir {
    let remote_dir = TempDir::new().unwrap();
    let status = git()
        .args(["init", "--bare", "-q"])
        .current_dir(remote_dir.path())
        .status()
        .expect("Failed to init bare remote");
    assert!(status.success());

    init_git_repo(dir);
    let (ok, _) = git_commit_allow_empty(dir, "initial commit");
    assert!(ok, "initial commit should succeed");

    let status = git()
        .args([
            "remote",
            "add",
            "origin",
            remote_dir.path().to_str().unwrap(),
        ])
        .current_dir(dir)
        .status()
        .expect("Failed to add remote");
    assert!(status.success());

    remote_dir
}

fn git_push_head(dir: &std::path::Path) -> (bool, String) {
    let output = git()
        .args(["push", "origin", "HEAD:refs/heads/main"])
        .current_dir(dir)
        .output()
        .expect("Failed to run git push");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    (output.status.success(), format!("{stdout}{stderr}"))
}

#[test]
fn push_fixture_push_succeeds_unlocked_fails_locked_succeeds_after_unlock() {
    let dir = TempDir::new().unwrap();
    let _remote = init_git_repo_with_remote(dir.path());
    let binary = gitkit_binary();

    // Unlocked: push succeeds.
    let (ok, msg) = git_push_head(dir.path());
    assert!(ok, "push should succeed with no lock active: {msg}");

    // Lock --push: push fails and names the reason + how to unlock.
    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--push", "--reason", "Agent session active"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --push");
    assert!(lock_out.status.success());

    let (ok, _) = git_commit_allow_empty(dir.path(), "another commit");
    assert!(ok, "commit should still succeed - only push is locked");

    let (ok, msg) = git_push_head(dir.path());
    assert!(!ok, "push should fail while push-locked");
    assert!(msg.contains("Agent session active"), "message was: {msg}");
    assert!(msg.contains("gitkit unlock"), "message was: {msg}");

    // Unlock: push succeeds again.
    let unlock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["unlock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit unlock");
    assert!(unlock_out.status.success());

    let (ok, _) = git_push_head(dir.path());
    assert!(ok, "push should succeed after unlock");
}

#[test]
fn push_fixture_expired_lock_does_not_block_push() {
    let dir = TempDir::new().unwrap();
    let _remote = init_git_repo_with_remote(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--push", "--timeout", "30m"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --push");
    assert!(lock_out.status.success());

    // Confirm it blocks before expiry.
    let (ok, _) = git_push_head(dir.path());
    assert!(!ok, "push should fail while lock has not expired");

    // Rewrite the lock file with an expiry far in the past.
    let lock_path = dir.path().join(".git").join("gitkit.lock");
    std::fs::write(
        &lock_path,
        r#"{"locked_at":"2000-01-01T00:00:00Z","expires_at":"2000-01-01T00:01:00Z","reason":"stale","operations":["push"]}"#,
    )
    .unwrap();

    let (ok, _) = git_push_head(dir.path());
    assert!(ok, "push should succeed once the lock has expired");

    let status_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "status"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock status");
    let status_msg = String::from_utf8_lossy(&status_out.stdout);
    assert!(status_msg.contains("expired"), "status was: {status_msg}");
}

#[test]
fn push_fixture_malformed_lock_file_fails_open() {
    let dir = TempDir::new().unwrap();
    let _remote = init_git_repo_with_remote(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--push"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --push");
    assert!(lock_out.status.success());

    let lock_path = dir.path().join(".git").join("gitkit.lock");
    std::fs::write(&lock_path, "not json at all {{{").unwrap();

    let (ok, _) = git_push_head(dir.path());
    assert!(ok, "a malformed lock file must never block a push");
}

#[test]
fn push_fixture_commit_lock_alone_does_not_block_push() {
    let dir = TempDir::new().unwrap();
    let _remote = init_git_repo_with_remote(dir.path());
    let binary = gitkit_binary();

    // Only the commit lock is active - push must remain unblocked.
    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    let (ok, msg) = git_push_head(dir.path());
    assert!(ok, "push should succeed while only commit is locked: {msg}");

    let (ok, _) = git_commit_allow_empty(dir.path(), "blocked commit");
    assert!(!ok, "commit should still fail while commit-locked");
}

#[test]
fn push_fixture_all_locks_both_commit_and_push() {
    let dir = TempDir::new().unwrap();
    let _remote = init_git_repo_with_remote(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--all", "--reason", "full lockdown"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --all");
    assert!(lock_out.status.success());

    let (ok, _) = git_commit_allow_empty(dir.path(), "blocked commit");
    assert!(!ok, "commit should fail under --all");

    let (ok, msg) = git_push_head(dir.path());
    assert!(!ok, "push should fail under --all: {msg}");
    assert!(msg.contains("full lockdown"), "message was: {msg}");
}

#[test]
fn push_fixture_adding_push_lock_preserves_commit_lock_reason() {
    let dir = TempDir::new().unwrap();
    let _remote = init_git_repo_with_remote(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--reason", "original session"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    // Extend to push without a new --reason.
    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--push"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --push");
    assert!(lock_out.status.success());

    let (ok, msg) = git_push_head(dir.path());
    assert!(!ok, "push should fail once push is locked");
    assert!(msg.contains("original session"), "message was: {msg}");

    let (ok, msg) = git_commit_allow_empty(dir.path(), "blocked commit");
    assert!(!ok, "commit should still fail too");
    assert!(msg.contains("original session"), "message was: {msg}");
}

// ═══════════════════════════════════════════════════════════════════════════
// conventional-commits-push integration tests (real git repo, real git push)
// ═══════════════════════════════════════════════════════════════════════════

/// Like `init_git_repo_with_remote`, but every commit is conventional, so the
/// pre-push hook starts from a clean baseline.
fn init_conventional_repo_with_remote(dir: &std::path::Path) -> TempDir {
    let remote_dir = TempDir::new().unwrap();
    let status = git()
        .args(["init", "--bare", "-q"])
        .current_dir(remote_dir.path())
        .status()
        .expect("Failed to init bare remote");
    assert!(status.success());

    init_git_repo(dir);
    let (ok, _) = git_commit_allow_empty(dir, "feat: initial commit");
    assert!(ok, "initial commit should succeed");

    let status = git()
        .args([
            "remote",
            "add",
            "origin",
            remote_dir.path().to_str().unwrap(),
        ])
        .current_dir(dir)
        .status()
        .expect("Failed to add remote");
    assert!(status.success());

    remote_dir
}

/// Installs the `conventional-commits-push` builtin and asserts it lands as a
/// `pre-push` dispatcher part.
fn install_conventional_commits_push(dir: &std::path::Path) {
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir)
        .args(["hooks", "add", "--yes", "conventional-commits-push"])
        .current_dir(dir)
        .output()
        .expect("Failed to run gitkit hooks add");
    assert!(
        output.status.success(),
        "hooks add should succeed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let part = dir
        .join(".git")
        .join("hooks")
        .join("gitkit.d")
        .join("pre-push")
        .join("conventional-commits-push");
    assert!(part.exists(), "dispatcher part should be installed");
}

fn git_commit_no_verify(dir: &std::path::Path, msg: &str) -> (bool, String) {
    let output = git()
        .args(["commit", "--allow-empty", "--no-verify", "-m", msg])
        .current_dir(dir)
        .output()
        .expect("Failed to run git commit --no-verify");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    (output.status.success(), format!("{stdout}{stderr}"))
}

fn git_push_ref(dir: &std::path::Path, refspec: &str) -> (bool, String) {
    git_push_args(dir, &[refspec])
}

fn git_push_args(dir: &std::path::Path, args: &[&str]) -> (bool, String) {
    let output = git()
        .args(["push", "origin"])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("Failed to run git push");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    (output.status.success(), format!("{stdout}{stderr}"))
}

fn git_rev_parse_short(dir: &std::path::Path, rev: &str) -> String {
    let output = git()
        .args(["rev-parse", "--short", rev])
        .current_dir(dir)
        .output()
        .expect("Failed to run git rev-parse");
    assert!(output.status.success());
    String::from_utf8(output.stdout).unwrap().trim().to_string()
}

#[test]
fn push_hook_valid_range_succeeds() {
    let dir = TempDir::new().unwrap();
    let _remote = init_conventional_repo_with_remote(dir.path());
    install_conventional_commits_push(dir.path());

    let (ok, _) = git_commit_allow_empty(dir.path(), "feat(api)!: drop v1");
    assert!(ok);
    let (ok, _) = git_commit_allow_empty(dir.path(), "Revert \"feat(x): add thing\"");
    assert!(ok);

    let (ok, msg) = git_push_head(dir.path());
    assert!(
        ok,
        "push of an all-conventional range should succeed: {msg}"
    );
}

#[test]
fn push_hook_invalid_commit_in_range_is_refused() {
    let dir = TempDir::new().unwrap();
    let _remote = init_conventional_repo_with_remote(dir.path());
    install_conventional_commits_push(dir.path());

    // Baseline push so the bad commit lands in an incremental range.
    let (ok, msg) = git_push_head(dir.path());
    assert!(ok, "baseline push should succeed: {msg}");

    let (ok, _) = git_commit_no_verify(dir.path(), "wip");
    assert!(ok, "setup commit should succeed");
    let wip_short = git_rev_parse_short(dir.path(), "HEAD");
    let (ok, _) = git_commit_allow_empty(dir.path(), "feat: ok");
    assert!(ok);

    let (ok, msg) = git_push_head(dir.path());
    assert!(!ok, "push containing 'wip' should be refused");
    assert!(
        msg.contains(&format!("{wip_short} wip")),
        "refusal should name the offending commit: {msg}"
    );
}

#[test]
fn push_hook_new_branch_checks_commits_not_on_any_remote() {
    let dir = TempDir::new().unwrap();
    let _remote = init_conventional_repo_with_remote(dir.path());
    install_conventional_commits_push(dir.path());

    let status = git()
        .args(["checkout", "-qb", "feature"])
        .current_dir(dir.path())
        .status()
        .expect("Failed to create feature branch");
    assert!(status.success());

    let (ok, _) = git_commit_allow_empty(dir.path(), "feat: new thing");
    assert!(ok);
    let (ok, _) = git_commit_no_verify(dir.path(), "wip");
    assert!(ok, "setup commit should succeed");

    // The remote has no `feature` branch, so `remote_sha` is zero and the
    // hook checks every commit not on any remote - including the 'wip'.
    let (ok, msg) = git_push_ref(dir.path(), "HEAD:refs/heads/feature");
    assert!(!ok, "new branch containing 'wip' should be refused");
    assert!(msg.contains("wip"), "refusal should name the commit: {msg}");
}

#[test]
fn push_hook_delete_branch_succeeds() {
    let dir = TempDir::new().unwrap();
    let _remote = init_conventional_repo_with_remote(dir.path());
    install_conventional_commits_push(dir.path());

    let (ok, msg) = git_push_head(dir.path());
    assert!(ok, "baseline push should succeed: {msg}");

    let status = git()
        .args(["checkout", "-qb", "feature"])
        .current_dir(dir.path())
        .status()
        .expect("Failed to create feature branch");
    assert!(status.success());
    let (ok, _) = git_commit_allow_empty(dir.path(), "feat: new thing");
    assert!(ok);
    let (ok, msg) = git_push_ref(dir.path(), "HEAD:refs/heads/feature");
    assert!(ok, "feature push should succeed: {msg}");

    let (ok, msg) = git_push_args(dir.path(), &["--delete", "feature"]);
    assert!(ok, "deleting a remote branch should succeed: {msg}");
}

#[test]
fn push_fixture_preserves_existing_user_pre_push_hook() {
    let dir = TempDir::new().unwrap();
    let _remote = init_git_repo_with_remote(dir.path());
    let hooks_dir = dir.path().join(".git").join("hooks");
    let user_hook = "#!/bin/sh\ncat >/dev/null\necho user-push-hook-ran >&2\nexit 0\n";
    std::fs::write(hooks_dir.join("pre-push"), user_hook).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(hooks_dir.join("pre-push"))
            .unwrap()
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(hooks_dir.join("pre-push"), perms).unwrap();
    }
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--push"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --push");
    assert!(lock_out.status.success());
    assert!(hooks_dir.join("pre-push.gitkit-orig").exists());

    let unlock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["unlock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit unlock");
    assert!(unlock_out.status.success());

    let restored = std::fs::read_to_string(hooks_dir.join("pre-push")).unwrap();
    assert_eq!(restored, user_hook);
    assert!(!hooks_dir.join("pre-push.gitkit-orig").exists());

    // The restored user hook still runs on push.
    let (ok, msg) = git_push_head(dir.path());
    assert!(ok);
    assert!(msg.contains("user-push-hook-ran"), "message was: {msg}");
}

// ═══════════════════════════════════════════════════════════════════════════
// `lock status --json` integration tests
// ═══════════════════════════════════════════════════════════════════════════
//
// Exit-code assertions live here (real subprocess) rather than in the crate's
// unit tests, since `lock status --json` calls `process::exit` and running
// that in-process would kill the test binary.

#[test]
fn lock_status_json_exit_code_zero_when_unlocked() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "status", "--json"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock status --json");

    assert!(
        out.status.success(),
        "expected exit 0 when no lock is active"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"active\":false"), "stdout was: {stdout}");
    assert!(stdout.contains("\"expired\":false"), "stdout was: {stdout}");
    assert!(stdout.contains("\"operations\":[]"), "stdout was: {stdout}");
}

#[test]
fn lock_status_json_exit_code_nonzero_when_locked() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--reason", "agent session"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    let out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "status", "--json"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock status --json");

    assert!(
        !out.status.success(),
        "expected non-zero exit when a lock is active"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"active\":true"), "stdout was: {stdout}");
    assert!(
        stdout.contains("\"reason\":\"agent session\""),
        "stdout was: {stdout}"
    );
    assert!(
        stdout.contains("\"operations\":[\"commit\",\"rebase\"]"),
        "stdout was: {stdout}"
    );
}

#[test]
fn lock_status_json_exit_code_zero_when_expired() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let lock_path = dir.path().join(".git").join("gitkit.lock");
    std::fs::write(
        &lock_path,
        r#"{"locked_at":"2000-01-01T00:00:00Z","expires_at":"2000-01-01T00:01:00Z","reason":"stale","operations":["commit"]}"#,
    )
    .unwrap();

    let out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "status", "--json"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock status --json");

    assert!(
        out.status.success(),
        "expected exit 0 when the lock has expired"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"active\":false"), "stdout was: {stdout}");
    assert!(stdout.contains("\"expired\":true"), "stdout was: {stdout}");
    assert!(
        stdout.contains("\"operations\":[\"commit\"]"),
        "stdout was: {stdout}"
    );
}

#[test]
fn lock_status_json_exit_code_zero_when_malformed() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let lock_path = dir.path().join(".git").join("gitkit.lock");
    std::fs::write(&lock_path, "not json at all {{{").unwrap();

    let out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "status", "--json"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock status --json");

    assert!(
        out.status.success(),
        "a malformed lock file must report unlocked, not fail the caller"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"active\":false"), "stdout was: {stdout}");
}

#[test]
fn lock_status_json_works_from_a_subdirectory() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    let subdir = dir.path().join("nested").join("deeper");
    std::fs::create_dir_all(&subdir).unwrap();

    let out = Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "status", "--json"])
        .current_dir(&subdir)
        .output()
        .expect("Failed to run gitkit lock status --json from a subdirectory");

    assert!(!out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\"active\":true"), "stdout was: {stdout}");
}

// ═══════════════════════════════════════════════════════════════════════════
// no-invisibles integration tests (real git repo, real git commit, hook
// script execs back into the built `gitkit` binary — unlike the other
// builtins, which are pure `sh`)
// ═══════════════════════════════════════════════════════════════════════════

/// Prepends the directory holding the built `gitkit` binary to `PATH`, so
/// the installed `no-invisibles` hook's `exec gitkit hooks scan-invisibles`
/// can find it when git runs the hook as a subprocess.
fn path_with_gitkit_dir(binary: &std::path::Path) -> std::ffi::OsString {
    let bin_dir = binary.parent().unwrap();
    let existing = std::env::var_os("PATH").unwrap_or_default();
    let mut paths = vec![bin_dir.to_path_buf()];
    paths.extend(std::env::split_paths(&existing));
    std::env::join_paths(paths).unwrap()
}

fn git_commit_with_path(
    dir: &std::path::Path,
    msg: &str,
    path: &std::ffi::OsStr,
) -> (bool, String) {
    let output = git()
        .args(["commit", "-m", msg])
        .env("PATH", path)
        .current_dir(dir)
        .output()
        .expect("Failed to run git commit");
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    (output.status.success(), format!("{stdout}{stderr}"))
}

// ═══════════════════════════════════════════════════════════════════════════
// `status --strict` / `status --repair` integration tests (real subprocess)
// ═══════════════════════════════════════════════════════════════════════════
//
// Exit-code assertions live here rather than in the crate's unit tests, since
// `status --strict` calls `process::exit` when a dormant hook is found, and
// running that in-process would kill the test binary (same rationale as the
// `lock status --json` tests above).

#[test]
fn status_strict_exits_nonzero_when_a_hook_is_dormant() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let hooks_dir = dir.path().join(".git").join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();

    let binary = gitkit_binary();
    let install_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "no-secrets", "--yes", "--force"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit hooks add");
    assert!(install_out.status.success());

    // Simulate the exact regression this spec exists to catch: a hook file
    // that is present and correct but was never marked executable.
    let hook_path = hooks_dir.join("pre-commit");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o644);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["status", "--strict"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit status --strict");

    #[cfg(unix)]
    assert!(
        !out.status.success(),
        "expected non-zero exit when a hook is dormant"
    );
    #[cfg(not(unix))]
    assert!(
        out.status.success(),
        "the executable bit does not apply on non-Unix targets"
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("dormant"), "stdout was: {stdout}");
}

#[test]
fn status_strict_exits_zero_with_no_dormant_hooks() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();

    let out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["status", "--strict"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit status --strict");

    assert!(
        out.status.success(),
        "expected exit 0 when nothing is dormant"
    );
}

#[test]
fn status_repair_sets_executable_bit_and_strict_then_passes() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    let hooks_dir = dir.path().join(".git").join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    let binary = gitkit_binary();

    let install_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "no-secrets", "--yes", "--force"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit hooks add");
    assert!(install_out.status.success());

    let hook_path = hooks_dir.join("pre-commit");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&hook_path).unwrap().permissions();
        perms.set_mode(0o644);
        std::fs::set_permissions(&hook_path, perms).unwrap();
    }

    let repair_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["status", "--repair"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit status --repair");
    assert!(repair_out.status.success());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = std::fs::metadata(&hook_path).unwrap().permissions();
        assert!(
            perms.mode() & 0o111 != 0,
            "repair should have set the executable bit"
        );
    }

    let strict_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["status", "--strict"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit status --strict after repair");
    assert!(
        strict_out.status.success(),
        "repaired hook must no longer be dormant"
    );
}

#[test]
fn no_invisibles_fixture_blocks_zero_width_space_then_accepts_clean_commit() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();
    let path = path_with_gitkit_dir(&binary);

    // Baseline commit (README.md staged by init_git_repo) succeeds with no
    // hook installed yet.
    let (ok, _) = git_commit_with_path(dir.path(), "initial commit", &path);
    assert!(ok, "baseline commit should succeed");

    let install_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "no-invisibles", "--yes", "--force"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit hooks add no-invisibles");
    assert!(
        install_out.status.success(),
        "install failed: {}",
        String::from_utf8_lossy(&install_out.stderr)
    );

    // Stage a line carrying a zero-width space: the commit must be refused,
    // naming file, line, column and codepoint.
    std::fs::write(dir.path().join("README.md"), "hello\nhidden\u{200B}space\n").unwrap();
    git()
        .args(["add", "README.md"])
        .current_dir(dir.path())
        .status()
        .unwrap();

    let (ok, msg) = git_commit_with_path(dir.path(), "smuggled watermark", &path);
    assert!(!ok, "commit carrying a ZWSP should be refused: {msg}");
    assert!(msg.contains("README.md:2:7"), "message was: {msg}");
    assert!(msg.contains("U+200B"), "message was: {msg}");
    assert!(msg.contains("ZERO WIDTH SPACE"), "message was: {msg}");

    // Remove the character: the commit now succeeds.
    std::fs::write(dir.path().join("README.md"), "hello\nclean space\n").unwrap();
    git()
        .args(["add", "README.md"])
        .current_dir(dir.path())
        .status()
        .unwrap();

    let (ok, msg) = git_commit_with_path(dir.path(), "cleaned up", &path);
    assert!(ok, "clean commit should pass silently: {msg}");
}

// Regression: pushing from a git worktree runs `cargo test` from a
// `pre-push` hook with `GIT_DIR` pointing at the real repository. The gitkit
// binary inherits it exactly like a hook child would; production git spawns
// must strip it (see `src/git.rs::git_command`), so the scan still answers
// for the temp repo. The bogus value travels only on this child's
// environment — never the test process — keeping parallel tests
// independent. Gutting the helper makes `git diff --cached` fail on the
// nonexistent gitdir and this test goes red.
#[test]
fn hooks_scan_invisibles_ignores_inherited_bogus_git_dir() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    std::fs::write(dir.path().join("README.md"), "hello\n").unwrap();
    git()
        .args(["add", "README.md"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    let bogus = dir.path().join("nonexistent.git");
    assert!(!bogus.exists());
    let binary = gitkit_binary();
    let output = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .env("GIT_DIR", &bogus)
        .args(["hooks", "scan-invisibles"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit hooks scan-invisibles");
    assert!(
        output.status.success(),
        "scan must answer for the temp repo despite bogus inherited GIT_DIR: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

// ── GK-A: composition — `gitkit status` lists every composed builtin ───────

#[test]
fn status_lists_both_builtins_installed_for_one_git_hook() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir(dir.path().join(".git")).unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();

    for builtin in ["conventional-commits", "no-body"] {
        let install_out = Command::new(&binary)
            .env("GITKIT_NO_UPDATE_CHECK", "1")
            .env("HOME", dir.path())
            .args(["hooks", "add", builtin, "--yes", "--force"])
            .current_dir(dir.path())
            .output()
            .unwrap_or_else(|_| panic!("Failed to run gitkit hooks add {builtin}"));
        assert!(install_out.status.success());
    }

    let out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["status"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit status");
    assert!(out.status.success());

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("conventional-commits"),
        "status output was:\n{stdout}"
    );
    assert!(stdout.contains("no-body"), "status output was:\n{stdout}");
}

// ═══════════════════════════════════════════════════════════════════════════
// Lock / pre-rebase integration tests
// ═══════════════════════════════════════════════════════════════════════════

fn git_rebase(dir: &std::path::Path, onto: &str) -> (bool, String) {
    let output = git()
        .args(["rebase", onto])
        .current_dir(dir)
        .output()
        .expect("Failed to run git rebase");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let stdout = String::from_utf8_lossy(&output.stdout).to_string();
    (output.status.success(), format!("{stdout}{stderr}"))
}

#[test]
fn lock_fixture_pre_rebase_blocks_and_unlock_releases() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let (ok, _) = git_commit_allow_empty(dir.path(), "initial commit");
    assert!(ok);

    let status = git()
        .args(["checkout", "-b", "feature"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(status.success());

    let (ok, _) = git_commit_allow_empty(dir.path(), "feature commit");
    assert!(ok);

    let status = git()
        .args(["checkout", "master"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(status.success());

    let (ok, _) = git_commit_allow_empty(dir.path(), "master commit");
    assert!(ok);

    let status = git()
        .args(["checkout", "feature"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(status.success());

    // `gitkit lock` installs pre-rebase unconditionally alongside commit.
    let lock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--reason", "Agent session active"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    let hooks_dir = dir.path().join(".git").join("hooks");
    assert!(
        hooks_dir.join("pre-rebase").exists(),
        "pre-rebase hook should be installed by `gitkit lock`"
    );

    let (ok, msg) = git_rebase(dir.path(), "master");
    assert!(!ok, "rebase should fail while locked");
    assert!(msg.contains("rebase blocked"), "message was: {msg}");
    assert!(msg.contains("gitkit unlock"), "message was: {msg}");

    // Unlock: rebase succeeds.
    let unlock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["unlock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit unlock");
    assert!(unlock_out.status.success());

    let (ok, _) = git_rebase(dir.path(), "master");
    assert!(ok, "rebase should succeed after unlock");
}

// ═══════════════════════════════════════════════════════════════════════════
// Lock / reference-transaction integration tests
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn lock_fixture_reference_transaction_rejects_head_update() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let (ok, _) = git_commit_allow_empty(dir.path(), "initial commit");
    assert!(ok);
    let (ok, _) = git_commit_allow_empty(dir.path(), "second commit");
    assert!(ok);

    // Install the reference-transaction hook via --refs.
    let lock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--refs", "--reason", "Agent session active"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --refs");
    assert!(lock_out.status.success());

    let hooks_dir = dir.path().join(".git").join("hooks");
    assert!(
        hooks_dir.join("reference-transaction").exists(),
        "reference-transaction hook should be installed"
    );

    // Attempt to update HEAD to the previous commit (simulates a ref update).
    let output = git()
        .args(["update-ref", "HEAD", "HEAD~1"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git update-ref");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        !output.status.success(),
        "HEAD update should be rejected by reference-transaction hook"
    );
    assert!(stderr.contains("gitkit unlock"), "message was: {stderr}");
}

#[test]
fn lock_fixture_reference_transaction_permits_refs_remotes() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let (ok, _) = git_commit_allow_empty(dir.path(), "initial commit");
    assert!(ok);

    // Install the reference-transaction hook via --refs.
    let lock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--refs", "--reason", "Agent session active"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --refs");
    assert!(lock_out.status.success());

    // Updating a refs/remotes/* ref should succeed.
    let output = git()
        .args(["update-ref", "refs/remotes/origin/main", "HEAD"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git update-ref");
    assert!(
        output.status.success(),
        "refs/remotes update should be permitted: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn refs_fixture_blocks_reset_commit_no_verify_and_tag() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let (ok, _) = git_commit_allow_empty(dir.path(), "initial commit");
    assert!(ok);
    let (ok, _) = git_commit_allow_empty(dir.path(), "second commit");
    assert!(ok);

    let lock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--refs", "--reason", "Agent session active"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --refs");
    assert!(lock_out.status.success());

    // `git reset --hard` opens its prepared transaction with ORIG_HEAD before
    // the blocked HEAD/branch lines, so blocking it proves every stdin line
    // is inspected rather than just the first.
    let output = git()
        .args(["reset", "--hard", "HEAD~1"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git reset");
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "reset --hard should fail while refs-locked"
    );
    assert!(msg.contains("gitkit unlock"), "message was: {msg}");
    assert!(!msg.contains("--no-verify"), "message was: {msg}");

    // `--no-verify` bypasses the pre-commit hook but not reference-transaction.
    let output = git()
        .args([
            "commit",
            "--allow-empty",
            "--no-verify",
            "-m",
            "sneaky commit",
        ])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git commit --no-verify");
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "commit --no-verify should fail while refs-locked"
    );
    assert!(msg.contains("gitkit unlock"), "message was: {msg}");
    assert!(!msg.contains("--no-verify"), "message was: {msg}");

    // Tags live under refs/tags/* and must be blocked too.
    let output = git()
        .args(["tag", "v1.0"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git tag");
    let msg = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        !output.status.success(),
        "tag should fail while refs-locked"
    );
    assert!(msg.contains("gitkit unlock"), "message was: {msg}");
    assert!(!msg.contains("--no-verify"), "message was: {msg}");
}

#[test]
fn refs_fixture_allows_fetch_of_branch_updates_without_tags() {
    let dir = TempDir::new().unwrap();
    let remote_dir = TempDir::new().unwrap();
    let status = git()
        .args(["init", "--bare", "-q"])
        .current_dir(remote_dir.path())
        .status()
        .expect("Failed to init bare remote");
    assert!(status.success());
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let (ok, _) = git_commit_allow_empty(dir.path(), "initial commit");
    assert!(ok);
    let status = git()
        .args([
            "remote",
            "add",
            "origin",
            remote_dir.path().to_str().unwrap(),
        ])
        .current_dir(dir.path())
        .status()
        .expect("Failed to add remote");
    assert!(status.success());

    // Advance the remote twice so a later fetch has a real branch update.
    for msg in ["first push", "second push"] {
        let (ok, _) = git_commit_allow_empty(dir.path(), msg);
        assert!(ok);
        let output = git()
            .args(["push", "origin", "HEAD:refs/heads/main"])
            .current_dir(dir.path())
            .output()
            .expect("Failed to run git push");
        assert!(
            output.status.success(),
            "push should succeed while unlocked: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    // Fall behind the remote (unlocked, so allowed) and point the tracking
    // ref at the old commit so the fetch below carries a real update.
    let output = git()
        .args(["reset", "--hard", "HEAD~1"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git reset");
    assert!(output.status.success());
    let output = git()
        .args(["update-ref", "refs/remotes/origin/main", "HEAD"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git update-ref");
    assert!(output.status.success());

    let lock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--refs", "--reason", "Agent session active"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --refs");
    assert!(lock_out.status.success());

    let head_before = git()
        .args(["rev-parse", "HEAD"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git rev-parse");
    assert!(head_before.status.success());

    // No new tags exist on the remote: fetching branch updates must succeed.
    let output = git()
        .args(["fetch", "origin"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git fetch");
    assert!(
        output.status.success(),
        "fetch should succeed while refs-locked: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // The tracking ref caught up to the remote, and the local branch did not move.
    let remote_main = git()
        .args(["rev-parse", "refs/heads/main"])
        .current_dir(remote_dir.path())
        .output()
        .expect("Failed to rev-parse remote main");
    assert!(remote_main.status.success());
    let tracking = git()
        .args(["rev-parse", "refs/remotes/origin/main"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to rev-parse tracking ref");
    assert!(tracking.status.success());
    assert_eq!(tracking.stdout, remote_main.stdout);
    let head_after = git()
        .args(["rev-parse", "HEAD"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git rev-parse");
    assert_eq!(head_after.stdout, head_before.stdout);
}

#[test]
fn refs_fixture_chains_to_existing_reference_transaction_hook() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let (ok, _) = git_commit_allow_empty(dir.path(), "initial commit");
    assert!(ok);

    let hooks_dir = dir.path().join(".git").join("hooks");
    std::fs::create_dir_all(&hooks_dir).unwrap();
    let user_hook = "#!/bin/sh\ngit_dir=$(git rev-parse --git-dir 2>/dev/null)\necho \"orig phase=$1\" >> \"$git_dir/orig-hook.log\"\ncat >> \"$git_dir/orig-hook-stdin.log\"\nexit 0\n";
    std::fs::write(hooks_dir.join("reference-transaction"), user_hook).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(hooks_dir.join("reference-transaction"))
            .unwrap()
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(hooks_dir.join("reference-transaction"), perms).unwrap();
    }

    let lock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--refs"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --refs");
    assert!(lock_out.status.success());
    assert!(
        hooks_dir.join("reference-transaction.gitkit-orig").exists(),
        "existing reference-transaction hook should be backed up"
    );
    assert_eq!(
        std::fs::read_to_string(hooks_dir.join("reference-transaction.gitkit-orig")).unwrap(),
        user_hook
    );

    // An allowed transaction reaches the backed-up hook with its stdin lines,
    // on both the prepared and the committed phases.
    let output = git()
        .args(["update-ref", "refs/remotes/origin/main", "HEAD"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git update-ref");
    assert!(
        output.status.success(),
        "refs/remotes update should be permitted: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let log = std::fs::read_to_string(dir.path().join(".git").join("orig-hook.log")).unwrap();
    assert!(log.contains("orig phase=prepared"), "log was: {log}");
    assert!(log.contains("orig phase=committed"), "log was: {log}");
    let stdin_log =
        std::fs::read_to_string(dir.path().join(".git").join("orig-hook-stdin.log")).unwrap();
    assert!(
        stdin_log.contains("refs/remotes/origin/main"),
        "stdin log was: {stdin_log}"
    );

    // A blocked transaction still reports the aborted phase to the hook chain.
    let output = git()
        .args(["update-ref", "refs/heads/sneaky", "HEAD"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run git update-ref");
    assert!(
        !output.status.success(),
        "refs/heads update should fail while refs-locked"
    );
    let log = std::fs::read_to_string(dir.path().join(".git").join("orig-hook.log")).unwrap();
    assert!(log.contains("orig phase=aborted"), "log was: {log}");

    let unlock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["unlock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit unlock");
    assert!(unlock_out.status.success());

    let restored = std::fs::read_to_string(hooks_dir.join("reference-transaction")).unwrap();
    assert_eq!(restored, user_hook);
    assert!(!hooks_dir.join("reference-transaction.gitkit-orig").exists());
}

#[test]
fn lock_fixture_refs_not_in_default_lock() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock");
    assert!(lock_out.status.success());

    let hooks_dir = dir.path().join(".git").join("hooks");
    assert!(
        !hooks_dir.join("reference-transaction").exists(),
        "reference-transaction hook should NOT be installed by default"
    );

    let lock_path = dir.path().join(".git").join("gitkit.lock");
    let content = std::fs::read_to_string(&lock_path).unwrap();
    assert!(
        !content.contains("\"refs\""),
        "refs should not be in default lock operations: {content}"
    );
}

#[test]
fn lock_fixture_status_reports_axes() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let binary = gitkit_binary();

    let lock_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "--refs", "--reason", "Agent session active"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock --refs");
    assert!(lock_out.status.success());

    let status_out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["lock", "status"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit lock status");
    assert!(status_out.status.success());

    let stdout = String::from_utf8_lossy(&status_out.stdout);
    assert!(stdout.contains("Commit:"), "status was: {stdout}");
    assert!(stdout.contains("Push:"), "status was: {stdout}");
    assert!(stdout.contains("Rebase:"), "status was: {stdout}");
    assert!(stdout.contains("Refs:"), "status was: {stdout}");
}

// ═══════════════════════════════════════════════════════════════════════════
// GK-I: `status --global` summarises gone entries instead of listing each
// ═══════════════════════════════════════════════════════════════════════════

#[test]
fn status_global_summarizes_gone_entries_in_one_line() {
    let home = TempDir::new().unwrap();
    let gitkit_dir = home.path().join(".gitkit");
    std::fs::create_dir_all(&gitkit_dir).unwrap();

    let mut registry_content = String::from("[repos]\n");
    for i in 0..5 {
        let fake_path = format!("/tmp/gone-repo-{i}");
        registry_content.push_str(&format!(
            "[repos.\"{fake_path}\"]\npath = \"{fake_path}\"\napplied_at = \"2026-01-01T00:00:00Z\"\napplied = [\"hook:no-secrets\"]\n"
        ));
    }
    std::fs::write(gitkit_dir.join("registry.toml"), &registry_content).unwrap();

    let binary = gitkit_binary();
    let out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", home.path())
        .args(["status", "--global"])
        .current_dir(home.path())
        .output()
        .expect("Failed to run gitkit status --global");
    assert!(out.status.success());

    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("5 repositories are gone"),
        "expected a single summary line for 5 gone entries, stdout was:\n{stdout}"
    );
    for i in 0..5 {
        let fake_path = format!("/tmp/gone-repo-{i}");
        assert!(
            !stdout.contains(&fake_path),
            "stdout must NOT list individual gone entry {fake_path}, stdout was:\n{stdout}"
        );
    }
}

/// `gitkit init` drives the interactive wizard, which cannot prompt without
/// a TTY: with stdin closed it must exit non-zero, never silently succeed.
#[test]
fn cli_init_without_a_terminal_exits_nonzero() {
    let dir = TempDir::new().unwrap();
    let binary = gitkit_binary();
    let output = std::process::Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["init"])
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit");
    assert!(
        !output.status.success(),
        "init without a terminal must fail, not silently succeed"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// Lock / linked-worktree integration tests (real git worktree, real commit)
// ═══════════════════════════════════════════════════════════════════════════

/// Sets up `dir` as a git repo with one commit, then adds a linked worktree
/// at `dir/<name>` and returns its path. Keeps the style of the lock
/// fixtures above: real `git`, real commits, no network.
fn init_repo_with_worktree(dir: &std::path::Path, name: &str) -> std::path::PathBuf {
    init_git_repo(dir);
    let (ok, _) = git_commit_allow_empty(dir, "initial commit");
    assert!(ok, "initial commit should succeed");
    let wt = dir.join(name);
    let status = git()
        .args(["worktree", "add", wt.to_str().unwrap()])
        .current_dir(dir)
        .status()
        .expect("Failed to run git worktree add");
    assert!(status.success(), "git worktree add {name} failed");
    // The linked worktree's `.git` is a file pointing at its per-worktree
    // gitdir — the exact layout this fix is about.
    let dot_git = std::fs::read_to_string(wt.join(".git")).unwrap();
    assert!(
        dot_git.trim_start().starts_with("gitdir:"),
        ".git in a linked worktree must be a gitdir file, was: {dot_git}"
    );
    wt
}

fn gitkit(args: &[&str], dir: &std::path::Path) -> std::process::Output {
    let binary = gitkit_binary();
    Command::new(&binary)
        // Never let a test hit the network via the update check.
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir)
        .args(args)
        .current_dir(dir)
        .output()
        .expect("Failed to run gitkit")
}

/// Resolve the worktree gitdir the same way `resolve_git_dir` does: read
/// the `gitdir:` line out of `<wt>/.git`, resolving relative paths against
/// the worktree root. Only touches temp dirs.
fn worktree_gitdir(wt: &std::path::Path) -> std::path::PathBuf {
    let dot_git = std::fs::read_to_string(wt.join(".git")).unwrap();
    let rel = dot_git
        .trim()
        .strip_prefix("gitdir:")
        .unwrap()
        .trim()
        .to_string();
    let base = std::path::PathBuf::from(&rel);
    if base.is_absolute() {
        base
    } else {
        wt.join(base)
    }
}

#[test]
fn lock_worktree_lock_blocks_only_that_worktree() {
    let dir = TempDir::new().unwrap();
    let wt = init_repo_with_worktree(dir.path(), "wt");
    let wt_gitdir = worktree_gitdir(&wt);
    assert!(wt_gitdir.is_dir(), "worktree gitdir must exist");

    // Lock from inside the linked worktree.
    let out = gitkit(&["lock", "--reason", "worktree session"], &wt);
    assert!(out.status.success());

    // The lock file lives in the worktree's gitdir, never in the main one.
    assert!(
        wt_gitdir.join("gitkit.lock").exists(),
        "lock file must be written to the worktree gitdir"
    );
    assert!(
        !dir.path().join(".git").join("gitkit.lock").exists(),
        "locking a worktree must not write the main checkout's lock file"
    );
    // Hooks still install into the shared common hooks directory.
    assert!(
        dir.path()
            .join(".git")
            .join("hooks")
            .join("pre-commit")
            .exists(),
        "pre-commit hook must install into the common hooks dir"
    );

    // The worktree's own commits block; the main checkout is unaffected.
    let (ok, msg) = git_commit_allow_empty(&wt, "blocked in worktree");
    assert!(!ok, "commit in the locked worktree should fail");
    assert!(msg.contains("worktree session"), "message was: {msg}");
    let (ok, _) = git_commit_allow_empty(dir.path(), "main stays free");
    assert!(ok, "commit in the main checkout should succeed");

    // `lock status --json` in the worktree reports its own lock only.
    let out = gitkit(&["lock", "status", "--json"], &wt);
    assert_eq!(out.status.code(), Some(1), "active lock must exit 1");
    let payload = String::from_utf8_lossy(&out.stdout);
    assert!(
        payload.contains("\"active\":true"),
        "payload was: {payload}"
    );
    assert!(
        payload.contains("worktree session"),
        "payload was: {payload}"
    );

    // ... while the main checkout reports no lock.
    let out = gitkit(&["lock", "status", "--json"], dir.path());
    assert_eq!(out.status.code(), Some(0), "no lock must exit 0");
    let payload = String::from_utf8_lossy(&out.stdout);
    assert!(
        payload.contains("\"active\":false"),
        "payload was: {payload}"
    );

    // Unlock from the worktree restores its commits; main is untouched.
    let out = gitkit(&["unlock"], &wt);
    assert!(out.status.success());
    assert!(
        !wt_gitdir.join("gitkit.lock").exists(),
        "unlock must remove the worktree lock file"
    );
    let (ok, _) = git_commit_allow_empty(&wt, "commit after unlock");
    assert!(ok, "commit in the worktree should succeed after unlock");
}

#[test]
fn lock_worktree_isolation_across_two_worktrees_and_main() {
    let dir = TempDir::new().unwrap();
    let wt_a = init_repo_with_worktree(dir.path(), "wt-a");
    let wt_b = {
        let wt = dir.path().join("wt-b");
        let status = git()
            .args(["worktree", "add", wt.to_str().unwrap()])
            .current_dir(dir.path())
            .status()
            .expect("Failed to run git worktree add");
        assert!(status.success());
        wt
    };

    // Lock worktree A: B and the main checkout keep committing.
    let out = gitkit(&["lock", "--reason", "A locked"], &wt_a);
    assert!(out.status.success());
    let (ok, _) = git_commit_allow_empty(&wt_a, "blocked in A");
    assert!(!ok, "commit in locked worktree A should fail");
    let (ok, _) = git_commit_allow_empty(&wt_b, "B stays free");
    assert!(ok, "commit in worktree B should succeed while A is locked");
    let (ok, _) = git_commit_allow_empty(dir.path(), "main stays free");
    assert!(ok, "commit in main should succeed while A is locked");

    // Lock the main checkout too: B still commits, A and main block.
    let out = gitkit(&["lock", "--reason", "main locked"], dir.path());
    assert!(out.status.success());
    let (ok, msg) = git_commit_allow_empty(dir.path(), "blocked in main");
    assert!(!ok, "commit in locked main should fail");
    assert!(msg.contains("main locked"), "message was: {msg}");
    let (ok, msg) = git_commit_allow_empty(&wt_a, "still blocked in A");
    assert!(!ok, "commit in A should still fail");
    assert!(msg.contains("A locked"), "message was: {msg}");
    let (ok, _) = git_commit_allow_empty(&wt_b, "B still free");
    assert!(
        ok,
        "commit in worktree B should succeed while A and main are locked"
    );

    // Unlock everywhere: every checkout commits again.
    let out = gitkit(&["unlock"], &wt_a);
    assert!(out.status.success());
    let out = gitkit(&["unlock"], dir.path());
    assert!(out.status.success());
    let (ok, _) = git_commit_allow_empty(&wt_a, "A free again");
    assert!(ok, "commit in A should succeed after unlock");
    let (ok, _) = git_commit_allow_empty(dir.path(), "main free again");
    assert!(ok, "commit in main should succeed after unlock");
}

#[test]
fn lock_worktree_backup_hook_chains_from_common_hooks_dir() {
    let dir = TempDir::new().unwrap();
    let wt = init_repo_with_worktree(dir.path(), "wt");
    // A pre-existing user hook lives in the shared common hooks dir.
    let common_hooks = dir.path().join(".git").join("hooks");
    std::fs::create_dir_all(&common_hooks).unwrap();
    let user_hook = "#!/bin/sh\necho user-hook-ran >&2\nexit 0\n";
    std::fs::write(common_hooks.join("pre-commit"), user_hook).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(common_hooks.join("pre-commit"))
            .unwrap()
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(common_hooks.join("pre-commit"), perms).unwrap();
    }

    // Lock commits so the user hook is backed up, then clear the lock's
    // operations (same rewrite trick as the expired-lock fixture): the
    // installed hook stays in place and fails open, so the worktree commit
    // must chain into the backed-up user hook from the common hooks dir.
    let out = gitkit(&["lock"], &wt);
    assert!(out.status.success());
    assert!(
        common_hooks.join("pre-commit.gitkit-orig").exists(),
        "user hook must be backed up next to the installed hook"
    );
    std::fs::write(
        worktree_gitdir(&wt).join("gitkit.lock"),
        r#"{"locked_at":"2000-01-01T00:00:00Z","expires_at":null,"reason":"cleared","operations":[]}"#,
    )
    .unwrap();

    let (ok, msg) = git_commit_allow_empty(&wt, "commit chains to user hook");
    assert!(ok, "commit should succeed - no operation is locked");
    assert!(
        msg.contains("user-hook-ran"),
        "backed-up user hook must run via script-relative orig path, message was: {msg}"
    );

    let out = gitkit(&["unlock"], &wt);
    assert!(out.status.success());
    let restored = std::fs::read_to_string(common_hooks.join("pre-commit")).unwrap();
    assert_eq!(restored, user_hook);
    assert!(!common_hooks.join("pre-commit.gitkit-orig").exists());
}
// ═══════════════════════════════════════════════════════════════════════════
// Lock/init hook-adoption regression tests: `gitkit init` (the hooks step)
// must never adopt gitkit's own lock hook as `00-preexisting`.
// ═══════════════════════════════════════════════════════════════════════════

/// Runs `git commit` bounded by `timeout 20` so a hook-chain cycle fails
/// the test in seconds instead of fork-bombing the machine. Mirrors
/// `git()`'s repo-locating variable stripping.
fn bounded_commit(dir: &std::path::Path, msg: &str) -> (bool, String) {
    let mut cmd = Command::new("timeout");
    cmd.args(["20", "git", "commit", "--allow-empty", "-m", msg]);
    for var in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
    ] {
        cmd.env_remove(var);
    }
    let output = cmd
        .current_dir(dir)
        .output()
        .expect("Failed to run timeout git commit");
    let merged = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    (output.status.success(), merged)
}

fn make_executable(path: &std::path::Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(path).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(path, perms).unwrap();
    }
}

fn gitkit_output(args: &[&str], dir: &std::path::Path) -> (bool, String) {
    let out = gitkit(args, dir);
    let merged = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    (out.status.success(), merged)
}

#[test]
fn lock_then_init_then_unlock_commit_succeeds() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let hooks = dir.path().join(".git").join("hooks");

    let (ok, msg) = gitkit_output(&["lock", "--reason", "test lock"], dir.path());
    assert!(ok, "lock failed: {msg}");

    let (ok, msg) = gitkit_output(&["hooks", "add", "--yes", "no-secrets"], dir.path());
    assert!(ok, "hooks add while locked failed: {msg}");

    // The active lock hook must still be in place — never adopted as a part.
    let hook = std::fs::read_to_string(hooks.join("pre-commit")).unwrap();
    assert!(
        hook.contains("gitkit lock"),
        "lock hook must stay installed while locked: {hook}"
    );
    assert!(
        !hooks
            .join("gitkit.d")
            .join("pre-commit")
            .join("00-preexisting")
            .exists(),
        "lock hook must never be adopted as 00-preexisting"
    );
    // The dispatcher is staged where the lock hook chains to.
    let staged = std::fs::read_to_string(hooks.join("pre-commit.gitkit-orig")).unwrap();
    assert!(
        staged.contains("gitkit.d/pre-commit"),
        "dispatcher must be staged at pre-commit.gitkit-orig: {staged}"
    );

    let (ok, msg) = gitkit_output(&["unlock"], dir.path());
    assert!(ok, "unlock failed: {msg}");

    let (ok, msg) = bounded_commit(dir.path(), "commit after unlock");
    assert!(ok, "commit should succeed after unlock: {msg}");
}

#[test]
fn init_then_lock_then_unlock_commit_succeeds() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let hooks = dir.path().join(".git").join("hooks");

    let (ok, msg) = gitkit_output(&["hooks", "add", "--yes", "no-secrets"], dir.path());
    assert!(ok, "hooks add failed: {msg}");

    let (ok, msg) = gitkit_output(&["lock", "--reason", "test lock"], dir.path());
    assert!(ok, "lock failed: {msg}");

    let (ok, msg) = gitkit_output(&["unlock"], dir.path());
    assert!(ok, "unlock failed: {msg}");

    // Unlock restores the dispatcher, so the builtin keeps running.
    let hook = std::fs::read_to_string(hooks.join("pre-commit")).unwrap();
    assert!(
        hook.contains("gitkit.d/pre-commit"),
        "dispatcher must be restored after unlock: {hook}"
    );

    let (ok, msg) = bounded_commit(dir.path(), "commit after unlock");
    assert!(ok, "commit should succeed after unlock: {msg}");
}

#[test]
fn lock_then_init_commit_refused_while_locked() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());

    let (ok, msg) = gitkit_output(&["lock", "--reason", "test lock"], dir.path());
    assert!(ok, "lock failed: {msg}");

    let (ok, msg) = gitkit_output(&["hooks", "add", "--yes", "no-secrets"], dir.path());
    assert!(ok, "hooks add while locked failed: {msg}");

    let (ok, msg) = bounded_commit(dir.path(), "blocked commit");
    assert!(!ok, "commit must be refused while locked");
    assert!(msg.contains("blocked"), "message was: {msg}");
    assert!(
        !msg.contains("recursion detected"),
        "must be a clean lock refusal, not a cycle: {msg}"
    );
}

#[test]
fn init_twice_succeeds() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());

    let (ok, msg) = gitkit_output(&["hooks", "add", "--yes", "no-secrets"], dir.path());
    assert!(ok, "first hooks add failed: {msg}");
    let (ok, msg) = gitkit_output(&["hooks", "add", "--yes", "no-secrets"], dir.path());
    assert!(ok, "second hooks add failed: {msg}");

    let (ok, msg) = bounded_commit(dir.path(), "commit after double init");
    assert!(ok, "commit should succeed after double init: {msg}");
}

#[test]
fn broken_preexisting_lock_copy_guarded_flagged_and_removed() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    let hooks = dir.path().join(".git").join("hooks");

    let (ok, msg) = gitkit_output(&["hooks", "add", "--yes", "no-secrets"], dir.path());
    assert!(ok, "hooks add failed: {msg}");

    // Capture a real lock hook, then unlock so the repo is otherwise clean.
    let (ok, msg) = gitkit_output(&["lock"], dir.path());
    assert!(ok, "lock failed: {msg}");
    let lock_hook = std::fs::read_to_string(hooks.join("pre-commit")).unwrap();
    assert!(lock_hook.contains("gitkit lock"));
    let (ok, msg) = gitkit_output(&["unlock"], dir.path());
    assert!(ok, "unlock failed: {msg}");

    // Seed the broken state left by the old adopter: a lock-hook copy as
    // 00-preexisting. A lock copy execs `<its own dir>/pre-commit.gitkit-orig`,
    // so close the loop the way the historical bug did — with that target
    // re-entering the canonical dispatcher (the "orig is now the dispatcher"
    // state), which runs 00-preexisting again. Without the depth guard this
    // grows a process per pass until forking fails.
    let parts = hooks.join("gitkit.d").join("pre-commit");
    let broken = parts.join("00-preexisting");
    std::fs::write(&broken, &lock_hook).unwrap();
    make_executable(&broken);
    let forwarder = format!(
        "#!/bin/sh\nexec \"{}\" \"$@\"\n",
        hooks.join("pre-commit").display()
    );
    std::fs::write(parts.join("pre-commit.gitkit-orig"), &forwarder).unwrap();
    make_executable(&parts.join("pre-commit.gitkit-orig"));

    // The commit dies fast at the depth guard instead of fork-bombing.
    let (ok, msg) = bounded_commit(dir.path(), "cycled commit");
    assert!(!ok, "cycled commit must fail");
    assert!(
        msg.contains("gitkit: hook recursion detected"),
        "message was: {msg}"
    );

    // Both status and hooks list flag the broken part with the fix command.
    let (ok, msg) = gitkit_output(&["status"], dir.path());
    assert!(ok, "status failed: {msg}");
    assert!(msg.contains("broken"), "status was: {msg}");
    assert!(
        msg.contains("gitkit hooks remove 00-preexisting"),
        "status was: {msg}"
    );
    let (ok, msg) = gitkit_output(&["hooks", "list"], dir.path());
    assert!(ok, "hooks list failed: {msg}");
    assert!(msg.contains("00-preexisting"), "list was: {msg}");
    assert!(msg.contains("broken"), "list was: {msg}");
    assert!(
        msg.contains("gitkit hooks remove 00-preexisting"),
        "list was: {msg}"
    );

    // The broken copy is removed; the builtin part survives.
    let (ok, msg) = gitkit_output(&["hooks", "remove", "00-preexisting"], dir.path());
    assert!(ok, "remove failed: {msg}");
    assert!(!broken.exists(), "broken 00-preexisting must be gone");
    assert!(
        parts.join("no-secrets").exists(),
        "builtin part must survive the removal"
    );

    // A genuine hand-written 00-preexisting is refused and kept.
    let genuine = "#!/bin/sh\nexit 0\n";
    std::fs::write(&broken, genuine).unwrap();
    make_executable(&broken);
    let (ok, msg) = gitkit_output(&["hooks", "remove", "00-preexisting"], dir.path());
    assert!(!ok, "removing a genuine 00-preexisting must fail");
    assert!(
        msg.contains("Refusing") || msg.contains("genuine"),
        "message was: {msg}"
    );
    assert_eq!(
        std::fs::read_to_string(&broken).unwrap(),
        genuine,
        "genuine 00-preexisting must be kept"
    );

    let (ok, msg) = bounded_commit(dir.path(), "commit after cleanup");
    assert!(ok, "commit should succeed after cleanup: {msg}");
}

// ═══════════════════════════════════════════════════════════════════════════
// `branch-naming` builtin: canopy/* default + gitkit.branchPattern override
// ═══════════════════════════════════════════════════════════════════════════

fn checkout_branch(dir: &std::path::Path, name: &str) {
    let status = git()
        .args(["checkout", "-b", name])
        .current_dir(dir)
        .status()
        .expect("Failed to run git checkout -b");
    assert!(status.success(), "git checkout -b {name} failed");
}

fn install_branch_naming(dir: &std::path::Path) {
    let (ok, msg) = gitkit_output(&["hooks", "add", "--yes", "--force", "branch-naming"], dir);
    assert!(ok, "hooks add branch-naming failed: {msg}");
}

#[test]
fn branch_naming_accepts_canopy_sandbox_branch_by_default() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    install_branch_naming(dir.path());

    checkout_branch(dir.path(), "canopy/sandbox-abc");
    let (ok, msg) = bounded_commit(dir.path(), "sandbox commit");
    assert!(ok, "commit on canopy/sandbox-abc should succeed: {msg}");
}

#[test]
fn branch_naming_refuses_wip_and_prints_default_pattern() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    install_branch_naming(dir.path());

    checkout_branch(dir.path(), "wip");
    let (ok, msg) = bounded_commit(dir.path(), "wip commit");
    assert!(!ok, "commit on wip should fail");
    assert!(
        msg.contains("does not match naming convention"),
        "message was: {msg}"
    );
    assert!(
        msg.contains(
            "main|master|develop|release/*|hotfix/*|feat/*|feature/*|fix/*|chore/*|canopy/*"
        ),
        "message was: {msg}"
    );
}

#[test]
fn branch_naming_override_accepts_custom_and_refuses_default_accepted() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    install_branch_naming(dir.path());

    let status = git()
        .args(["config", "gitkit.branchPattern", "^(main|custom/.+)$"])
        .current_dir(dir.path())
        .status()
        .expect("Failed to set gitkit.branchPattern");
    assert!(status.success());

    checkout_branch(dir.path(), "custom/thing");
    let (ok, msg) = bounded_commit(dir.path(), "custom commit");
    assert!(ok, "override should accept custom/thing: {msg}");

    checkout_branch(dir.path(), "feat/x");
    let (ok, msg) = bounded_commit(dir.path(), "feat commit");
    assert!(
        !ok,
        "override should refuse feat/x even though the default accepts it"
    );
    assert!(
        msg.contains("^(main|custom/.+)$"),
        "error must name the active override pattern, message was: {msg}"
    );
}

#[test]
fn branch_naming_reinstall_over_older_marked_script_updates_it() {
    let dir = TempDir::new().unwrap();
    init_git_repo(dir.path());
    install_branch_naming(dir.path());

    let part = dir
        .path()
        .join(".git")
        .join("hooks")
        .join("gitkit.d")
        .join("pre-commit")
        .join("branch-naming");
    let current = std::fs::read_to_string(&part).unwrap();
    assert!(
        current.contains("canopy/"),
        "installed script should carry the canopy prefix, was: {current}"
    );

    // Simulate a hook installed by an older gitkit: same marker, old pattern.
    let outdated = "#!/bin/sh\n# gitkit-builtin: branch-naming\nbranch=$(git symbolic-ref --short HEAD)\npattern='^(main|master|develop|release/.+|hotfix/.+|feat/.+|feature/.+|fix/.+|chore/.+)$'\nif ! echo \"$branch\" | grep -qE \"$pattern\"; then\n  echo \"ERROR: Branch name '$branch' does not match naming convention.\"\n  echo \"Expected pattern: main|master|develop|release/*|hotfix/*|feat/*|feature/*|fix/*|chore/*\"\n  exit 1\nfi\n";
    std::fs::write(&part, outdated).unwrap();
    make_executable(&part);

    // Reinstall with no flags and a closed stdin: a marked gitkit-owned part
    // refreshes silently instead of prompting, so this can never block.
    let binary = gitkit_binary();
    let out = Command::new(&binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", dir.path())
        .args(["hooks", "add", "branch-naming"])
        .stdin(std::process::Stdio::null())
        .current_dir(dir.path())
        .output()
        .expect("Failed to run gitkit hooks add");
    assert!(
        out.status.success(),
        "reinstall over a marked outdated script should succeed"
    );

    let refreshed = std::fs::read_to_string(&part).unwrap();
    assert_eq!(
        refreshed, current,
        "reinstall must rewrite the outdated marked script to the current builtin"
    );
}

// ═══════════════════════════════════════════════════════════════════════════
// `status --json` / `status --global --json`
// ═══════════════════════════════════════════════════════════════════════════

/// Runs the built binary with an isolated HOME/GITKIT_HOME and returns
/// success, stdout, and stderr separately — JSON tests must assert stdout
/// parses on its own (a banner merged in from stderr would hide a leak).
fn gitkit_json(
    binary: &std::path::Path,
    home: &std::path::Path,
    cwd: &std::path::Path,
    args: &[&str],
) -> (bool, String, String) {
    let out = Command::new(binary)
        .env("GITKIT_NO_UPDATE_CHECK", "1")
        .env("HOME", home)
        .env("GITKIT_HOME", home.join(".gitkit"))
        .args(args)
        .current_dir(cwd)
        .output()
        .expect("Failed to run gitkit");
    (
        out.status.success(),
        String::from_utf8_lossy(&out.stdout).to_string(),
        String::from_utf8_lossy(&out.stderr).to_string(),
    )
}

fn parse_stdout_json(stdout: &str) -> serde_json::Value {
    serde_json::from_str(stdout)
        .unwrap_or_else(|_| panic!("stdout must be exactly one JSON object, was: {stdout}"))
}

#[test]
fn status_json_repo_reports_active_hook_lock_and_signing() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();

    let (ok, _, _) = gitkit_json(
        &binary,
        dir.path(),
        dir.path(),
        &["hooks", "add", "--yes", "no-secrets"],
    );
    assert!(ok, "hooks add should succeed");

    let key_path = dir.path().join("id_ed25519.pub");
    std::fs::write(&key_path, "ssh-ed25519 AAAAfake user@host").unwrap();
    std::fs::write(
        dir.path().join(".gitconfig"),
        format!(
            "[gpg]\n\tformat = ssh\n[user]\n\tsigningkey = {}\n\
             [commit]\n\tgpgsign = true\n[tag]\n\tgpgsign = false\n",
            key_path.display()
        ),
    )
    .unwrap();

    let (ok, stdout, stderr) = gitkit_json(&binary, dir.path(), dir.path(), &["status", "--json"]);
    assert!(ok, "status --json should succeed: {stderr}");
    assert!(
        stderr.is_empty(),
        "nothing may leak beside the JSON: {stderr}"
    );
    let value = parse_stdout_json(&stdout);
    assert_eq!(value["in_repo"], true);
    assert_eq!(
        value["repo_root"].as_str().unwrap(),
        dir.path().to_string_lossy().as_ref()
    );
    let hooks = value["hooks"].as_array().unwrap();
    assert_eq!(hooks.len(), 1);
    assert_eq!(hooks[0]["hook"], "pre-commit");
    assert_eq!(hooks[0]["part"], "no-secrets");
    assert_eq!(hooks[0]["name"], "no-secrets");
    assert_eq!(hooks[0]["health"], "active");
    assert_eq!(value["lock"]["active"], false);
    assert_eq!(value["signing"]["format"], "ssh");
    assert_eq!(value["signing"]["key_exists"], true);
    assert_eq!(value["signing"]["commit_gpgsign"], true);
    assert_eq!(value["signing"]["tag_gpgsign"], false);
}

#[test]
fn status_json_reports_active_lock() {
    let dir = TempDir::new().unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();

    let (ok, _, stderr) = gitkit_json(&binary, dir.path(), dir.path(), &["lock"]);
    assert!(ok, "lock should succeed: {stderr}");

    let (ok, stdout, _) = gitkit_json(&binary, dir.path(), dir.path(), &["status", "--json"]);
    assert!(ok, "status --json should succeed");
    let value = parse_stdout_json(&stdout);
    assert_eq!(value["lock"]["active"], true);
    assert!(value["lock"]["operations"]
        .as_array()
        .unwrap()
        .iter()
        .any(|op| op == "commit"));
    assert_eq!(value["lock"]["expired"], false);
}

#[test]
fn status_json_outside_repo_reports_not_in_repo() {
    let dir = TempDir::new().unwrap();
    let binary = gitkit_binary();
    let (ok, stdout, _) = gitkit_json(&binary, dir.path(), dir.path(), &["status", "--json"]);
    assert!(ok, "status --json outside a repo should succeed");
    let value = parse_stdout_json(&stdout);
    assert_eq!(value["in_repo"], false);
    assert!(value["repo_root"].is_null());
    assert_eq!(value["hooks"].as_array().unwrap().len(), 0);
    assert_eq!(value["lock"]["active"], false);
}

#[cfg(unix)]
#[test]
fn status_strict_json_prints_json_then_exits_1_on_dormant() {
    use std::os::unix::fs::PermissionsExt;
    let dir = TempDir::new().unwrap();
    std::fs::create_dir_all(dir.path().join(".git").join("hooks")).unwrap();
    let binary = gitkit_binary();

    let (ok, _, _) = gitkit_json(
        &binary,
        dir.path(),
        dir.path(),
        &["hooks", "add", "--yes", "no-secrets"],
    );
    assert!(ok, "hooks add should succeed");
    let hook = dir.path().join(".git").join("hooks").join("pre-commit");
    let mut perms = std::fs::metadata(&hook).unwrap().permissions();
    perms.set_mode(0o644);
    std::fs::set_permissions(&hook, perms).unwrap();

    let (ok, stdout, _) = gitkit_json(
        &binary,
        dir.path(),
        dir.path(),
        &["status", "--strict", "--json"],
    );
    assert!(!ok, "--strict --json must exit 1 while a hook is dormant");
    let value = parse_stdout_json(&stdout);
    assert_eq!(value["hooks"][0]["health"], "dormant");

    let (ok, stdout, _) = gitkit_json(
        &binary,
        dir.path(),
        dir.path(),
        &["status", "--strict", "--json", "--repair"],
    );
    assert!(ok, "--repair should fix dormancy so --strict passes");
    let value = parse_stdout_json(&stdout);
    assert_eq!(value["hooks"][0]["health"], "active");
}

#[test]
fn status_global_json_reports_healthy_dormant_absent_gone_and_prune() {
    let home = TempDir::new().unwrap();
    let binary = gitkit_binary();
    let repo = |name: &str| {
        let dir = home.path().join(name);
        std::fs::create_dir_all(dir.join(".git").join("hooks")).unwrap();
        dir
    };
    let healthy = repo("healthy");
    let dormant = repo("dormant");
    let absent = repo("absent");
    let gone = repo("gone");

    for dir in [&healthy, &dormant, &absent, &gone] {
        let (ok, _, stderr) = gitkit_json(
            &binary,
            home.path(),
            dir,
            &["hooks", "add", "--yes", "no-secrets"],
        );
        assert!(
            ok,
            "hooks add should succeed in {}: {stderr}",
            dir.display()
        );
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let hook = dormant.join(".git").join("hooks").join("pre-commit");
        let mut perms = std::fs::metadata(&hook).unwrap().permissions();
        perms.set_mode(0o644);
        std::fs::set_permissions(&hook, perms).unwrap();
    }
    // Removing the whole hooks tree leaves the registered builtin with no
    // file at all — the `absent` state (deleting only the dispatcher would
    // orphan its part and read back `dormant` instead).
    std::fs::remove_dir_all(absent.join(".git").join("hooks")).unwrap();
    std::fs::remove_dir_all(&gone).unwrap();

    let (ok, stdout, _) = gitkit_json(
        &binary,
        home.path(),
        home.path(),
        &["status", "--global", "--json"],
    );
    assert!(ok, "status --global --json should succeed");
    let value = parse_stdout_json(&stdout);
    let repos = value["repos"].as_array().unwrap();
    assert_eq!(repos.len(), 4);
    let row = |path: &std::path::Path| {
        repos
            .iter()
            .find(|row| row["path"].as_str() == Some(path.to_string_lossy().as_ref()))
            .unwrap()
            .clone()
    };
    assert_eq!(row(&healthy)["healthy"], true);
    assert_eq!(row(&healthy)["hooks"][0]["health"], "active");
    #[cfg(unix)]
    assert_eq!(row(&dormant)["hooks"][0]["health"], "dormant");
    assert_eq!(row(&absent)["hooks"][0]["health"], "absent");
    assert_eq!(row(&gone)["exists"], false);
    assert!(row(&gone)["lock"].is_null());
    assert_eq!(value["summary"]["total"], 4);
    assert_eq!(value["summary"]["gone"], 1);
    #[cfg(unix)]
    assert_eq!(value["summary"]["dormant"], 1);
    assert_eq!(value["summary"]["pruned"], 0);

    let (ok, stdout, _) = gitkit_json(
        &binary,
        home.path(),
        home.path(),
        &["status", "--global", "--json", "--prune"],
    );
    assert!(ok, "prune should succeed");
    let value = parse_stdout_json(&stdout);
    assert_eq!(value["summary"]["pruned"], 1);

    let (ok, stdout, _) = gitkit_json(
        &binary,
        home.path(),
        home.path(),
        &["status", "--global", "--json"],
    );
    assert!(ok, "second global run should succeed");
    let value = parse_stdout_json(&stdout);
    assert_eq!(value["summary"]["total"], 3);
    assert_eq!(value["summary"]["gone"], 0);
}

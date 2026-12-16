use anyhow::{Context, Result};
use clap::{Args, Subcommand};
use std::path::{Path, PathBuf};

pub mod keys;
pub mod verify;

use verify::VerifyInputs;

/// Output of one spawned command, captured for inspection.
pub struct CmdOutput {
    pub success: bool,
    pub stdout: String,
    pub stderr: String,
}

/// Injectable command execution. Production uses [`RealRunner`]; tests use a
/// fake that records calls and simulates `ssh-keygen`/`gh`/`git`.
pub trait Runner {
    fn run(&self, prog: &str, args: &[&str]) -> Result<CmdOutput>;
    fn run_in(&self, prog: &str, args: &[&str], dir: &Path) -> Result<CmdOutput>;
}

/// Production runner: `git` goes through the crate helper (which clears
/// hook-inherited repo env vars); everything else spawns directly.
pub struct RealRunner;

impl Runner for RealRunner {
    fn run(&self, prog: &str, args: &[&str]) -> Result<CmdOutput> {
        run_command(build_command(prog, args))
    }

    fn run_in(&self, prog: &str, args: &[&str], dir: &Path) -> Result<CmdOutput> {
        let mut cmd = build_command(prog, args);
        cmd.current_dir(dir);
        run_command(cmd)
    }
}

fn build_command(prog: &str, args: &[&str]) -> std::process::Command {
    if prog == "git" {
        let mut cmd = crate::git::git_command();
        cmd.args(args);
        cmd
    } else {
        let mut cmd = std::process::Command::new(prog);
        cmd.args(args);
        cmd
    }
}

fn run_command(mut cmd: std::process::Command) -> Result<CmdOutput> {
    let out = cmd.output().context("failed to spawn command")?;
    Ok(CmdOutput {
        success: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    })
}

#[derive(Subcommand)]
pub enum SignCommand {
    /// Set up SSH commit signing and verify it with a test commit
    Setup(SignSetupArgs),
}

#[derive(Args)]
pub struct SignSetupArgs {
    /// Explicit SSH key to use (public or private path); skips discovery
    #[arg(long, value_name = "PATH")]
    pub key: Option<PathBuf>,
    /// Write git config globally (default outside a repo)
    #[arg(long, conflicts_with = "local")]
    pub global: bool,
    /// Write git config in the current repo (default inside a repo)
    #[arg(long, conflicts_with = "global")]
    pub local: bool,
    /// Skip uploading the signing key to GitHub
    #[arg(long)]
    pub no_upload: bool,
    /// Skip confirmation prompts
    #[arg(long, short = 'y')]
    pub yes: bool,
    /// Print planned actions without changing anything
    #[arg(long)]
    pub dry_run: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum SignScope {
    Global,
    Local,
}

impl SignScope {
    fn flag(self) -> &'static str {
        match self {
            SignScope::Global => "--global",
            SignScope::Local => "--local",
        }
    }
}

/// Default scope mirrors `config::determine_scope`: `--local` inside a repo,
/// `--global` outside one. `in_repo` is a parameter so tests stay hermetic.
fn resolve_scope(global: bool, local: bool, in_repo: bool) -> SignScope {
    if global {
        SignScope::Global
    } else if local || in_repo {
        SignScope::Local
    } else {
        SignScope::Global
    }
}

struct ResolvedKey {
    public: PathBuf,
}

pub fn run(cmd: SignCommand) -> Result<()> {
    match cmd {
        SignCommand::Setup(args) => {
            let home = std::env::var("HOME").context("HOME is not set")?;
            let in_repo = crate::utils::find_repo_root().is_ok();
            let runner = RealRunner;
            run_setup_with(&args, &runner, Path::new(&home), in_repo)
        }
    }
}

/// Orchestrate `sign setup` against an injected runner and home directory.
pub fn run_setup_with(
    args: &SignSetupArgs,
    runner: &dyn Runner,
    home: &Path,
    in_repo: bool,
) -> Result<()> {
    let scope = resolve_scope(args.global, args.local, in_repo);
    if args.dry_run {
        print_dry_run(args, scope, home);
        return Ok(());
    }
    let email = keys::user_email(runner)?;
    let key = resolve_key(args, runner, home, &email)?;
    keys::apply_git_config(runner, scope.flag(), &key.public, &signers_path(home))?;
    println!("git config updated ({})", scope.flag());
    let (key_type, key_data) = keys::public_key_parts(&key.public)?;
    let added = keys::ensure_allowed_signers(&signers_path(home), &email, &key_type, &key_data)?;
    report_signers(&signers_path(home), added);
    if args.no_upload {
        println!("skipping GitHub upload (--no-upload)");
    } else {
        upload_to_github(runner, &key.public, &key_data)?;
    }
    verify_signing(runner, &email, &key.public, home)
}

fn signers_path(home: &Path) -> PathBuf {
    keys::default_allowed_signers_path(home)
}

fn report_signers(path: &Path, added: bool) {
    if added {
        println!("added signing entry to {}", path.display());
    } else {
        println!("allowed_signers entry already present ({})", path.display());
    }
}

/// Pick the key: explicit `--key` wins; otherwise reuse a discovered key
/// (asking first unless `--yes`) or generate a fresh signing key.
fn resolve_key(
    args: &SignSetupArgs,
    runner: &dyn Runner,
    home: &Path,
    email: &str,
) -> Result<ResolvedKey> {
    if let Some(given) = &args.key {
        return use_explicit_key(given);
    }
    if let Some(found) = keys::discover_key(home) {
        if args.yes
            || crate::utils::confirm(&format!("use existing key {}?", found.display()), args.yes)
        {
            return Ok(ResolvedKey { public: found });
        }
    }
    generate_new_key(runner, home, email, args.yes)
}

fn use_explicit_key(given: &Path) -> Result<ResolvedKey> {
    let (_private, public) = keys::split_key_arg(given);
    if !public.is_file() {
        anyhow::bail!("key not found: {} does not exist", public.display());
    }
    println!("using key {}", public.display());
    Ok(ResolvedKey { public })
}

fn generate_new_key(
    runner: &dyn Runner,
    home: &Path,
    email: &str,
    yes: bool,
) -> Result<ResolvedKey> {
    let private = keys::ssh_dir(home).join("id_ed25519_signing");
    if !yes
        && !crate::utils::confirm(
            &format!("generate a new signing key at {}?", private.display()),
            yes,
        )
    {
        println!("aborted.");
        anyhow::bail!("no key selected — re-run with --key or --yes");
    }
    keys::generate_key(runner, email, &private)?;
    let mut public = private.as_os_str().to_owned();
    public.push(".pub");
    let public = PathBuf::from(public);
    println!("generated {} (private key alongside it)", public.display());
    Ok(ResolvedKey { public })
}

fn print_dry_run(args: &SignSetupArgs, scope: SignScope, home: &Path) {
    println!("dry-run: gitkit sign setup would:");
    report_key_plan(args, home);
    println!(
        "  - set gpg.format=ssh, user.signingkey, commit/tag.gpgsign, allowedSignersFile ({})",
        scope.flag()
    );
    println!(
        "  - append signing entry to {}",
        signers_path(home).display()
    );
    if args.no_upload {
        println!("  - skip GitHub upload (--no-upload)");
    } else {
        println!("  - upload public key via `gh ssh-key add --type signing`");
    }
    println!("  - verify with a throwaway signed commit");
}

fn report_key_plan(args: &SignSetupArgs, home: &Path) {
    if let Some(given) = &args.key {
        println!("  - use key {}", given.display());
    } else if let Some(found) = keys::discover_key(home) {
        println!("  - use existing key {}", found.display());
    } else {
        println!(
            "  - generate {}",
            keys::ssh_dir(home).join("id_ed25519_signing").display()
        );
    }
}

/// Upload the public key to GitHub when `gh` is present and authenticated.
/// A missing or unauthenticated `gh` prints the manual command and succeeds.
fn upload_to_github(runner: &dyn Runner, pub_path: &Path, key_data: &str) -> Result<()> {
    if gh_missing(runner) {
        print_manual_upload(pub_path, "gh is not installed");
        return Ok(());
    }
    if !gh_authenticated(runner) {
        print_manual_upload(pub_path, "gh is not authenticated (run `gh auth login`)");
        return Ok(());
    }
    if key_registered(runner, key_data)? {
        println!("signing key is already registered on GitHub");
        return Ok(());
    }
    let title = format!("gitkit-signing ({})", host_name(runner));
    let path = pub_path.to_string_lossy().to_string();
    let out = runner.run(
        "gh",
        &[
            "ssh-key", "add", &path, "--type", "signing", "--title", &title,
        ],
    )?;
    if !out.success {
        print_manual_upload(pub_path, out.stderr.trim());
        return Ok(());
    }
    println!("uploaded signing key to GitHub");
    Ok(())
}

fn print_manual_upload(pub_path: &Path, reason: &str) {
    println!("note: {reason} — skipping GitHub upload");
    println!(
        "  to register the key manually, run: gh ssh-key add {} --type signing",
        pub_path.display()
    );
}

fn gh_missing(runner: &dyn Runner) -> bool {
    runner.run("gh", &["--version"]).is_err()
}

fn gh_authenticated(runner: &dyn Runner) -> bool {
    runner
        .run("gh", &["auth", "status"])
        .map(|o| o.success)
        .unwrap_or(false)
}

/// True when `user/ssh_signing_keys` already contains our key data.
fn key_registered(runner: &dyn Runner, key_data: &str) -> Result<bool> {
    let out = runner.run("gh", &["api", "user/ssh_signing_keys"])?;
    if !out.success {
        return Ok(false);
    }
    let keys: Vec<serde_json::Value> = serde_json::from_str(out.stdout.trim()).unwrap_or_default();
    Ok(keys.iter().any(|k| {
        k.get("key")
            .and_then(|v| v.as_str())
            .is_some_and(|s| s.contains(key_data))
    }))
}

fn host_name(runner: &dyn Runner) -> String {
    let name = runner
        .run("hostname", &[])
        .map(|o| o.stdout.trim().to_string())
        .unwrap_or_default();
    if name.is_empty() {
        "localhost".to_string()
    } else {
        name
    }
}

fn verify_signing(runner: &dyn Runner, email: &str, pub_key: &Path, home: &Path) -> Result<()> {
    let inputs = VerifyInputs {
        email,
        pub_key,
        signers: &signers_path(home),
    };
    match verify::verify_in_tempdir(runner, &inputs) {
        Ok(true) => println!("verified: throwaway signed commit has a Good signature"),
        Ok(false) => println!("warning: verification commit did not show a Good signature"),
        Err(e) => println!("warning: verification failed: {e:#}"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use tempfile::TempDir;

    struct FakeRunner {
        calls: RefCell<Vec<(String, Vec<String>)>>,
        email: String,
        gh_present: bool,
        gh_authed: bool,
        registered: RefCell<Vec<String>>,
    }

    impl FakeRunner {
        fn new(email: &str) -> Self {
            FakeRunner {
                calls: RefCell::new(Vec::new()),
                email: email.to_string(),
                gh_present: true,
                gh_authed: true,
                registered: RefCell::new(Vec::new()),
            }
        }

        fn recorded(&self, prog: &str) -> Vec<Vec<String>> {
            self.calls
                .borrow()
                .iter()
                .filter(|(p, _)| p == prog)
                .map(|(_, a)| a.clone())
                .collect()
        }
    }

    impl Runner for FakeRunner {
        fn run(&self, prog: &str, args: &[&str]) -> Result<CmdOutput> {
            match prog {
                "git" => Ok(fake_git(&self.calls, &self.email, args)),
                "ssh-keygen" => fake_keygen(&self.calls, args),
                "gh" => fake_gh(self, args),
                "hostname" => Ok(success_out("testhost")),
                _ => anyhow::bail!("unexpected prog {prog}"),
            }
        }

        fn run_in(&self, prog: &str, args: &[&str], _dir: &Path) -> Result<CmdOutput> {
            self.calls.borrow_mut().push((
                prog.to_string(),
                args.iter().map(|s| s.to_string()).collect(),
            ));
            if args.contains(&"log") {
                return Ok(success_out("gpg: Good \"git\" signature for test"));
            }
            Ok(success_out(""))
        }
    }

    fn success_out(stdout: &str) -> CmdOutput {
        CmdOutput {
            success: true,
            stdout: stdout.to_string(),
            stderr: String::new(),
        }
    }

    fn fail_out(stderr: &str) -> CmdOutput {
        CmdOutput {
            success: false,
            stdout: String::new(),
            stderr: stderr.to_string(),
        }
    }

    fn fake_git(
        calls: &RefCell<Vec<(String, Vec<String>)>>,
        email: &str,
        args: &[&str],
    ) -> CmdOutput {
        calls.borrow_mut().push((
            "git".to_string(),
            args.iter().map(|s| s.to_string()).collect(),
        ));
        if args.contains(&"--get") {
            if args.contains(&"user.email") {
                return success_out(email);
            }
            return fail_out("not found");
        }
        success_out("")
    }

    fn fake_keygen(
        calls: &RefCell<Vec<(String, Vec<String>)>>,
        args: &[&str],
    ) -> Result<CmdOutput> {
        calls.borrow_mut().push((
            "ssh-keygen".to_string(),
            args.iter().map(|s| s.to_string()).collect(),
        ));
        let pos = args.iter().position(|a| *a == "-f").unwrap_or(usize::MAX);
        let file = args.get(pos + 1).copied().unwrap_or("");
        if let Some(parent) = Path::new(file).parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(file, "private")?;
        std::fs::write(
            format!("{file}.pub"),
            "ssh-ed25519 AAAAfake test@example.com",
        )?;
        Ok(success_out(""))
    }

    fn fake_gh(runner: &FakeRunner, args: &[&str]) -> Result<CmdOutput> {
        if !runner.gh_present {
            anyhow::bail!("gh not installed");
        }
        runner.calls.borrow_mut().push((
            "gh".to_string(),
            args.iter().map(|s| s.to_string()).collect(),
        ));
        if args == ["auth", "status"] {
            return Ok(CmdOutput {
                success: runner.gh_authed,
                stdout: String::new(),
                stderr: String::new(),
            });
        }
        if args == ["api", "user/ssh_signing_keys"] {
            let items: Vec<serde_json::Value> = runner
                .registered
                .borrow()
                .iter()
                .map(|k| serde_json::json!({"key": k}))
                .collect();
            return Ok(success_out(&serde_json::to_string(&items)?));
        }
        if args.first() == Some(&"ssh-key") {
            runner.registered.borrow_mut().push("uploaded".to_string());
            return Ok(success_out(""));
        }
        Ok(success_out(""))
    }

    fn base_args() -> SignSetupArgs {
        SignSetupArgs {
            key: None,
            global: false,
            local: false,
            no_upload: true,
            yes: true,
            dry_run: false,
        }
    }

    fn seed_key(home: &Path, name: &str, data: &str) {
        let dir = keys::ssh_dir(home);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), format!("ssh-ed25519 {data} seed@host")).unwrap();
    }

    #[test]
    fn existing_key_skips_keygen() {
        let home = TempDir::new().unwrap();
        seed_key(home.path(), "id_ed25519.pub", "AAAAexisting");
        let runner = FakeRunner::new("me@example.com");
        run_setup_with(&base_args(), &runner, home.path(), false).unwrap();
        assert!(runner.recorded("ssh-keygen").is_empty());
        let signers =
            std::fs::read_to_string(keys::default_allowed_signers_path(home.path())).unwrap();
        assert!(signers.contains("AAAAexisting"));
    }

    #[test]
    fn missing_key_generates_and_stays_idempotent() {
        let home = TempDir::new().unwrap();
        let runner = FakeRunner::new("me@example.com");
        run_setup_with(&base_args(), &runner, home.path(), false).unwrap();
        run_setup_with(&base_args(), &runner, home.path(), false).unwrap();
        assert_eq!(runner.recorded("ssh-keygen").len(), 1);
        let signers =
            std::fs::read_to_string(keys::default_allowed_signers_path(home.path())).unwrap();
        let hits = signers
            .lines()
            .filter(|l| l.contains("me@example.com"))
            .count();
        assert_eq!(hits, 1);
    }

    #[test]
    fn dry_run_changes_nothing() {
        let home = TempDir::new().unwrap();
        let runner = FakeRunner::new("me@example.com");
        let args = SignSetupArgs {
            dry_run: true,
            ..base_args()
        };
        run_setup_with(&args, &runner, home.path(), false).unwrap();
        assert!(runner.calls.borrow().is_empty());
        assert!(!keys::ssh_dir(home.path())
            .join("id_ed25519_signing.pub")
            .exists());
        assert!(!keys::default_allowed_signers_path(home.path()).exists());
    }

    #[test]
    fn missing_gh_prints_guidance_without_failing() {
        let home = TempDir::new().unwrap();
        seed_key(home.path(), "id_ed25519_signing.pub", "AAAApresent");
        let runner = FakeRunner {
            gh_present: false,
            ..FakeRunner::new("me@example.com")
        };
        let args = SignSetupArgs {
            no_upload: false,
            ..base_args()
        };
        run_setup_with(&args, &runner, home.path(), false).unwrap();
        assert!(runner.recorded("gh").is_empty());
    }

    #[test]
    fn unauthenticated_gh_prints_guidance_without_failing() {
        let home = TempDir::new().unwrap();
        seed_key(home.path(), "id_ed25519_signing.pub", "AAAApresent");
        let runner = FakeRunner {
            gh_authed: false,
            ..FakeRunner::new("me@example.com")
        };
        let args = SignSetupArgs {
            no_upload: false,
            ..base_args()
        };
        run_setup_with(&args, &runner, home.path(), false).unwrap();
        assert!(runner
            .recorded("gh")
            .iter()
            .all(|a| a.is_empty() || a[0] != "ssh-key"));
    }

    #[test]
    fn empty_email_fails_with_guidance() {
        let home = TempDir::new().unwrap();
        let runner = FakeRunner::new("");
        let err = run_setup_with(&base_args(), &runner, home.path(), false).unwrap_err();
        assert!(err.to_string().contains("user.email"));
    }

    #[test]
    fn scope_defaults_match_config_rules() {
        assert_eq!(resolve_scope(false, false, false), SignScope::Global);
        assert_eq!(resolve_scope(false, false, true), SignScope::Local);
        assert_eq!(resolve_scope(true, false, true), SignScope::Global);
        assert_eq!(resolve_scope(false, true, false), SignScope::Local);
        assert_eq!(SignScope::Global.flag(), "--global");
        assert_eq!(SignScope::Local.flag(), "--local");
    }

    #[test]
    fn key_arg_splitting_handles_pub_suffix() {
        let (priv_p, pub_p) = keys::split_key_arg(Path::new("/tmp/mykey"));
        assert_eq!(pub_p, PathBuf::from("/tmp/mykey.pub"));
        assert_eq!(priv_p, PathBuf::from("/tmp/mykey"));
        let (priv_q, pub_q) = keys::split_key_arg(Path::new("/tmp/mykey.pub"));
        assert_eq!(pub_q, PathBuf::from("/tmp/mykey.pub"));
        assert_eq!(priv_q, PathBuf::from("/tmp/mykey"));
    }

    #[test]
    fn invalid_public_key_rejected() {
        let dir = TempDir::new().unwrap();
        let bad = dir.path().join("bad.pub");
        std::fs::write(&bad, "not-a-key").unwrap();
        assert!(keys::public_key_parts(&bad).is_err());
    }
}

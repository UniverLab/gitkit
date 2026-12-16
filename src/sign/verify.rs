use anyhow::{Context, Result};
use std::path::Path;
use tempfile::TempDir;

use super::Runner;

/// Inputs the temp-repo verification needs: they mirror the real config so
/// the throwaway commit proves the real setup would verify.
pub struct VerifyInputs<'a> {
    pub email: &'a str,
    pub pub_key: &'a Path,
    pub signers: &'a Path,
}

/// True when git's `--show-signature` output reports a good signature.
pub fn is_good_signature(output: &str) -> bool {
    output.contains("Good \"git\" signature")
}

/// Verify SSH signing end to end in a throwaway repo: init, configure the
/// same SSH signing settings locally, create an empty signed commit, and
/// check `git log --show-signature`. Returns `true` on a good signature.
pub fn verify_in_tempdir(runner: &dyn Runner, inputs: &VerifyInputs<'_>) -> Result<bool> {
    let dir = TempDir::new().context("failed to create temp dir for verification")?;
    init_repo(runner, dir.path())?;
    configure_repo(runner, dir.path(), inputs)?;
    make_signed_commit(runner, dir.path())?;
    read_signature(runner, dir.path())
}

fn init_repo(runner: &dyn Runner, dir: &Path) -> Result<()> {
    let out = runner.run_in("git", &["init"], dir)?;
    if !out.success {
        anyhow::bail!("verification: git init failed: {}", out.stderr.trim());
    }
    Ok(())
}

fn configure_repo(runner: &dyn Runner, dir: &Path, inputs: &VerifyInputs<'_>) -> Result<()> {
    let pub_key = inputs.pub_key.to_string_lossy().to_string();
    let signers = inputs.signers.to_string_lossy().to_string();
    let pairs = [
        ("user.name", "gitkit-verify"),
        ("user.email", inputs.email),
        ("gpg.format", "ssh"),
        ("user.signingkey", pub_key.as_str()),
        ("commit.gpgsign", "true"),
        ("gpg.ssh.allowedSignersFile", signers.as_str()),
    ];
    for (key, value) in pairs {
        let out = runner.run_in("git", &["config", "--local", key, value], dir)?;
        if !out.success {
            anyhow::bail!(
                "verification: git config {key} failed: {}",
                out.stderr.trim()
            );
        }
    }
    Ok(())
}

fn make_signed_commit(runner: &dyn Runner, dir: &Path) -> Result<()> {
    let out = runner.run_in(
        "git",
        &[
            "commit",
            "--allow-empty",
            "-S",
            "-m",
            "chore: verify ssh signing",
        ],
        dir,
    )?;
    if !out.success {
        anyhow::bail!(
            "verification: signed commit failed: {}",
            combined(&out.stdout, &out.stderr)
        );
    }
    Ok(())
}

fn read_signature(runner: &dyn Runner, dir: &Path) -> Result<bool> {
    let out = runner.run_in("git", &["log", "-1", "--show-signature"], dir)?;
    Ok(is_good_signature(&combined(&out.stdout, &out.stderr)))
}

fn combined(stdout: &str, stderr: &str) -> String {
    format!("{stdout}\n{stderr}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn good_signature_detected() {
        let out = "commit abc123\ngpg: Good \"git\" signature for user@example.com\nAuthor: test";
        assert!(is_good_signature(out));
    }

    #[test]
    fn bad_signature_rejected() {
        assert!(!is_good_signature("commit abc123\ngpg: BAD signature\n"));
        assert!(!is_good_signature(""));
        assert!(!is_good_signature("Good \"openpgp\" signature"));
    }
}

use anyhow::{Context, Result};
use std::path::{Path, PathBuf};

use super::{CmdOutput, Runner};

/// `~/.ssh` under the given home directory.
pub fn ssh_dir(home: &Path) -> PathBuf {
    home.join(".ssh")
}

/// Preferred public keys in order: the gitkit signing key first, then the
/// default ed25519 identity as a reusable fallback.
pub fn candidate_key_paths(home: &Path) -> Vec<PathBuf> {
    let dir = ssh_dir(home);
    vec![
        dir.join("id_ed25519_signing.pub"),
        dir.join("id_ed25519.pub"),
    ]
}

/// First existing public key from [`candidate_key_paths`], if any.
pub fn discover_key(home: &Path) -> Option<PathBuf> {
    candidate_key_paths(home).into_iter().find(|p| p.is_file())
}

/// Split a `--key` argument into `(private, public)` paths. A `.pub` path
/// names the public key directly; anything else names the private key and
/// the public key is the same path with `.pub` appended.
pub fn split_key_arg(key: &Path) -> (PathBuf, PathBuf) {
    if key.extension().is_some_and(|e| e == "pub") {
        let stem = key.with_extension("");
        (stem, key.to_path_buf())
    } else {
        let mut public = key.as_os_str().to_owned();
        public.push(".pub");
        (key.to_path_buf(), PathBuf::from(public))
    }
}

/// Read `user.email` from effective git config.
pub fn user_email(runner: &dyn Runner) -> Result<String> {
    let out = runner.run("git", &["config", "--get", "user.email"])?;
    let email = out.stdout.trim().to_string();
    if email.is_empty() {
        anyhow::bail!(
            "user.email is not configured in git — set it first with: \
             git config user.email \"you@example.com\""
        );
    }
    Ok(email)
}

/// Parse a public key file into `(key_type, key_data)`, e.g.
/// `("ssh-ed25519", "AAAA...")`. The trailing comment is ignored.
pub fn public_key_parts(pub_path: &Path) -> Result<(String, String)> {
    let content = std::fs::read_to_string(pub_path)
        .with_context(|| format!("failed to read public key {}", pub_path.display()))?;
    let mut words = content.split_whitespace();
    let key_type = words.next().unwrap_or("").to_string();
    let key_data = words.next().unwrap_or("").to_string();
    if key_type.is_empty() || key_data.is_empty() {
        anyhow::bail!(
            "public key {} is not a valid SSH public key",
            pub_path.display()
        );
    }
    Ok((key_type, key_data))
}

/// Generate a new ed25519 key with `ssh-keygen`. Refuses to overwrite an
/// existing key file — that is never the right default.
pub fn generate_key(runner: &dyn Runner, email: &str, private_path: &Path) -> Result<()> {
    let pub_path = {
        let mut s = private_path.as_os_str().to_owned();
        s.push(".pub");
        PathBuf::from(s)
    };
    if private_path.exists() || pub_path.exists() {
        anyhow::bail!(
            "refusing to overwrite existing key at {} (pass --key to use it)",
            private_path.display()
        );
    }
    if let Some(dir) = private_path.parent() {
        create_private_dir(dir)?;
    }
    let file = private_path.to_string_lossy().to_string();
    let out: CmdOutput = runner
        .run(
            "ssh-keygen",
            &["-t", "ed25519", "-N", "", "-C", email, "-f", &file],
        )
        .context("failed to run ssh-keygen")?;
    if !out.success {
        anyhow::bail!("ssh-keygen failed: {}", out.stderr.trim());
    }
    Ok(())
}

/// Create the key's folder when it is missing: `ssh-keygen` does not, so a
/// machine that never used SSH would fail. Only its owner may enter it, as
/// OpenSSH expects; an existing folder keeps its permissions.
fn create_private_dir(dir: &Path) -> Result<()> {
    if dir.is_dir() {
        return Ok(());
    }
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .with_context(|| format!("failed to create {}", dir.display()))
}

/// Default `allowedSignersFile` location: `~/.config/git/allowed_signers`.
pub fn default_allowed_signers_path(home: &Path) -> PathBuf {
    home.join(".config").join("git").join("allowed_signers")
}

/// Idempotently append `<email> namespaces="git" <type> <data>` to the
/// `allowed_signers` file. Returns `true` when a line was added.
pub fn ensure_allowed_signers(
    signers_path: &Path,
    email: &str,
    key_type: &str,
    key_data: &str,
) -> Result<bool> {
    if let Some(parent) = signers_path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
    }
    let entry = format!("{email} namespaces=\"git\" {key_type} {key_data}");
    let existing = std::fs::read_to_string(signers_path).unwrap_or_default();
    if existing.lines().any(|l| l.trim() == entry) {
        return Ok(false);
    }
    let mut content = existing;
    if !content.is_empty() && !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(&entry);
    content.push('\n');
    std::fs::write(signers_path, content)
        .with_context(|| format!("failed to write {}", signers_path.display()))?;
    Ok(true)
}

/// Write one git config key in the given scope (`--global`/`--local`).
pub fn git_config_set(runner: &dyn Runner, scope_flag: &str, key: &str, value: &str) -> Result<()> {
    let out = runner.run("git", &["config", scope_flag, key, value])?;
    if !out.success {
        anyhow::bail!(
            "git config {scope_flag} {key} failed: {}",
            out.stderr.trim()
        );
    }
    Ok(())
}

/// Write the five signing keys in the given scope.
pub fn apply_git_config(
    runner: &dyn Runner,
    scope_flag: &str,
    pub_key: &Path,
    signers: &Path,
) -> Result<()> {
    let pub_str = pub_key.to_string_lossy().to_string();
    let signers_str = signers.to_string_lossy().to_string();
    let pairs = [
        ("gpg.format", "ssh"),
        ("user.signingkey", pub_str.as_str()),
        ("commit.gpgsign", "true"),
        ("tag.gpgsign", "true"),
        ("gpg.ssh.allowedSignersFile", signers_str.as_str()),
    ];
    for (key, value) in pairs {
        git_config_set(runner, scope_flag, key, value)?;
    }
    Ok(())
}

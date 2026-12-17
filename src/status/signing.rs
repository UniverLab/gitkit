use std::path::{Path, PathBuf};

/// Best-effort GitHub signing-key registration state.
pub enum GithubSigning {
    Registered,
    NotRegistered,
    Unavailable(String),
}

/// Everything `gitkit status` reports about commit signing.
pub struct SigningStatus {
    pub gpg_format: Option<String>,
    pub commit_gpgsign: Option<String>,
    pub tag_gpgsign: Option<String>,
    pub signing_key: Option<String>,
    pub signing_key_exists: bool,
    pub allowed_signers: Option<String>,
    pub allowed_signers_exists: bool,
    pub github: GithubSigning,
}

/// Build the signing summary from live git config and `gh`.
pub fn signing_summary() -> SigningStatus {
    let github = github_status(&effective_config("user.signingkey"));
    signing_summary_with(&effective_config, github)
}

/// Build the summary from an injected config lookup and GitHub state, so
/// tests can assert the mapping without touching git or `gh`.
pub fn signing_summary_with(
    get: &dyn Fn(&str) -> Option<String>,
    github: GithubSigning,
) -> SigningStatus {
    let signing_key = get("user.signingkey");
    let allowed_signers = get("gpg.ssh.allowedSignersFile");
    SigningStatus {
        gpg_format: get("gpg.format"),
        commit_gpgsign: get("commit.gpgsign"),
        tag_gpgsign: get("tag.gpgsign"),
        signing_key_exists: exists_as_file(signing_key.as_deref()),
        allowed_signers_exists: exists_as_file(allowed_signers.as_deref()),
        signing_key,
        allowed_signers,
        github,
    }
}

/// Print the `Signing:` section of `gitkit status`.
pub fn print_signing() {
    let s = signing_summary();
    println!("Signing:");
    println!(
        "  gpg.format = {}",
        s.gpg_format.as_deref().unwrap_or("(unset)")
    );
    println!(
        "  commit.gpgsign = {}",
        s.commit_gpgsign.as_deref().unwrap_or("(unset)")
    );
    println!(
        "  tag.gpgsign = {}",
        s.tag_gpgsign.as_deref().unwrap_or("(unset)")
    );
    print_path_state("user.signingkey", &s.signing_key, s.signing_key_exists);
    print_path_state(
        "gpg.ssh.allowedSignersFile",
        &s.allowed_signers,
        s.allowed_signers_exists,
    );
    print_github(&s.github);
}

fn print_path_state(label: &str, value: &Option<String>, exists: bool) {
    match value {
        None => println!("  {label} = (unset)"),
        Some(v) if exists => println!("  {label} = {v} (exists)"),
        Some(v) => println!("  {label} = {v} (missing)"),
    }
}

fn print_github(github: &GithubSigning) {
    match github {
        GithubSigning::Registered => println!("  github signing keys: registered"),
        GithubSigning::NotRegistered => println!("  github signing keys: not registered"),
        GithubSigning::Unavailable(reason) => {
            println!("  github signing keys: unavailable ({reason})");
        }
    }
}

fn exists_as_file(value: Option<&str>) -> bool {
    value.is_some_and(|v| Path::new(v).is_file())
}

/// Effective (`--get`, no scope) git config value.
fn effective_config(key: &str) -> Option<String> {
    let out = crate::git::git_command()
        .args(["config", "--get", key])
        .output()
        .ok()?;
    if out.status.success() {
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    } else {
        None
    }
}

/// Best-effort GitHub registration check. Missing/unauthenticated `gh`
/// yields `Unavailable` instead of failing the status report.
fn github_status(signing_key: &Option<String>) -> GithubSigning {
    if gh_run(&["auth", "status"]).is_none() {
        return GithubSigning::Unavailable("gh not installed or not authenticated".to_string());
    }
    let Some(body) = gh_run(&["api", "user/ssh_signing_keys"]) else {
        return GithubSigning::Unavailable("could not list signing keys".to_string());
    };
    let ours = signing_key_data(signing_key.as_deref());
    let keys: Vec<serde_json::Value> = serde_json::from_str(&body).unwrap_or_default();
    let found = match ours {
        Some(data) => keys.iter().any(|k| {
            k.get("key")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s.contains(&data))
        }),
        None => false,
    };
    if found {
        GithubSigning::Registered
    } else {
        GithubSigning::NotRegistered
    }
}

fn signing_key_data(signing_key: Option<&str>) -> Option<String> {
    let path = PathBuf::from(signing_key?);
    let content = std::fs::read_to_string(path).ok()?;
    content.split_whitespace().nth(1).map(str::to_string)
}

fn gh_run(args: &[&str]) -> Option<String> {
    let out = std::process::Command::new("gh").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn getter<'a>(pairs: Vec<(&'a str, &'a str)>) -> impl Fn(&str) -> Option<String> + use<'a> {
        move |k: &str| {
            pairs
                .iter()
                .find(|(key, _)| *key == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn summary_reflects_config_values() {
        let dir = TempDir::new().unwrap();
        let key_path = dir.path().join("id_ed25519.pub");
        std::fs::write(&key_path, "ssh-ed25519 AAAAfake user@host").unwrap();
        let key_str = key_path.to_string_lossy().to_string();
        let get = getter(vec![
            ("gpg.format", "ssh"),
            ("commit.gpgsign", "true"),
            ("tag.gpgsign", "true"),
            ("user.signingkey", &key_str),
        ]);
        let s = signing_summary_with(&get, GithubSigning::Registered);
        assert_eq!(s.gpg_format.as_deref(), Some("ssh"));
        assert_eq!(s.commit_gpgsign.as_deref(), Some("true"));
        assert_eq!(s.tag_gpgsign.as_deref(), Some("true"));
        assert!(s.signing_key_exists);
        assert!(!s.allowed_signers_exists);
        assert!(s.allowed_signers.is_none());
        assert!(matches!(s.github, GithubSigning::Registered));
    }

    #[test]
    fn summary_marks_missing_key_file() {
        let get = getter(vec![("user.signingkey", "/nonexistent/key.pub")]);
        let s = signing_summary_with(&get, GithubSigning::NotRegistered);
        assert!(!s.signing_key_exists);
        assert!(s.gpg_format.is_none());
        assert!(matches!(s.github, GithubSigning::NotRegistered));
    }

    #[test]
    fn summary_passes_through_unavailable_github() {
        let get = getter(vec![]);
        let s = signing_summary_with(
            &get,
            GithubSigning::Unavailable("gh not installed".to_string()),
        );
        assert!(matches!(s.github, GithubSigning::Unavailable(_)));
    }
}

pub(crate) struct Builtin {
    pub name: &'static str,
    pub hook: &'static str,
    pub description: &'static str,
    pub script: &'static str,
}

pub(crate) const ALL: &[Builtin] = &[
    Builtin {
        name: "conventional-commits",
        hook: "commit-msg",
        description: "Validates Conventional Commits format",
        script: CONVENTIONAL_COMMITS,
    },
    Builtin {
        name: "conventional-commits-push",
        hook: "pre-push",
        description: "Validates Conventional Commits subjects across the pushed commit range",
        script: CONVENTIONAL_COMMITS_PUSH,
    },
    Builtin {
        name: "no-trailers",
        hook: "commit-msg",
        description: "Rejects commit messages carrying AI attribution trailers",
        script: NO_TRAILERS,
    },
    Builtin {
        name: "no-secrets",
        hook: "pre-commit",
        description: "Detects common secret patterns in staged changes",
        script: NO_SECRETS,
    },
    Builtin {
        name: "branch-naming",
        hook: "pre-commit",
        description: "Validates branch name matches convention",
        script: BRANCH_NAMING,
    },
    Builtin {
        name: "no-invisibles",
        hook: "pre-commit",
        description: "Rejects added lines carrying invisible Unicode characters",
        script: NO_INVISIBLES,
    },
    Builtin {
        name: "no-body",
        hook: "commit-msg",
        description: "Rejects a commit message that has a body",
        script: NO_BODY,
    },
    Builtin {
        name: "message-rules",
        hook: "commit-msg",
        description:
            "Validates commit messages against user-defined regex rules in .gitmessage-rules.json",
        script: MESSAGE_RULES_PLACEHOLDER,
    },
];

pub(crate) fn get(name: &str) -> Option<&'static Builtin> {
    ALL.iter().find(|b| b.name == name)
}

pub(crate) use super::historical::HISTORICAL_SCRIPTS;

/// The four message prefixes git writes itself, never a human: `git revert`,
/// a `git merge` conflict message, `git commit --fixup` and `git commit
/// --squash`. A convention meant for hand-authored subjects must not reject
/// them. This is the single source of truth — the shell macro below and the
/// Rust evaluation in `message_rules` both derive from this list, so the set
/// can only drift if someone edits this constant without updating its users.
pub(crate) const AUTO_GENERATED_MESSAGE_PREFIXES: &[&str] =
    &["Revert \"", "Merge ", "fixup! ", "squash! "];

/// Returns true if `subject` starts with one of the auto-generated prefixes.
pub(crate) fn is_auto_generated_message(subject: &str) -> bool {
    AUTO_GENERATED_MESSAGE_PREFIXES
        .iter()
        .any(|prefix| subject.starts_with(prefix))
}

/// The four message shapes git writes itself, never a human: `git revert`,
/// a `git merge` conflict message, `git commit --fixup` and `git commit
/// --squash`. A convention meant for hand-authored subjects must not reject
/// them. Shared by every commit-msg builtin that needs the exemption
/// (currently `conventional-commits` and `no-body`) so the set can only be
/// defined once — a builtin that needs it embeds this macro rather than
/// copying the `case` block.
macro_rules! auto_generated_message_exemption {
    () => {
        r#"case "$subject" in
  'Revert "'*) exit 0 ;;
  'Merge '*) exit 0 ;;
  'fixup! '*) exit 0 ;;
  'squash! '*) exit 0 ;;
esac
"#
    };
}

const CONVENTIONAL_COMMITS: &str = concat!(
    r#"#!/bin/sh
# gitkit-builtin: conventional-commits
# Validates only the first line (the subject). grep matches line-by-line, so
# without this the whole message would pass if ANY line looked conventional,
# not just the first.
subject=$(sed -n '1p' "$1")

# Revert, merge, fixup! and squash! commits are auto-generated, not
# hand-authored, so this convention -- meant for human-written subjects --
# does not apply to them.
"#,
    auto_generated_message_exemption!(),
    r#"
pattern='^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(\(.+\))?!?: .{1,}'
if ! echo "$subject" | grep -qE "$pattern"; then
  echo "ERROR: Commit message does not follow Conventional Commits format."
  echo "Expected: <type>(<scope>): <description>"
  echo "Types: feat, fix, docs, style, refactor, perf, test, build, ci, chore, revert"
  echo "Breaking change: <type>(<scope>)!: <description>"
  exit 1
fi
"#
);

const CONVENTIONAL_COMMITS_PUSH: &str = r#"#!/bin/sh
# gitkit-builtin: conventional-commits-push
# Validates Conventional Commits subjects across the full pushed range.
# Git runs pre-push hooks with one "<local_ref> <local_sha> <remote_ref>
# <remote_sha>" line per pushed ref on stdin. Unlike commit-msg, this sees
# every commit about to leave the repository, so commits created with
# --no-verify (or by tools that never ran the local hooks) are still
# checked before they are pushed.
zero=0000000000000000000000000000000000000000
pattern='^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(\(.+\))?!?: .{1,}'
all=""
failed=0
report=""
# Read every stdin line first so git never writes into a closed pipe
# (SIGPIPE) while it is still listing the pushed refs.
while read -r local_ref local_sha remote_ref remote_sha || [ -n "$local_ref" ]; do
  if [ -z "$local_ref" ]; then
    continue
  fi
  # Deleting a remote branch pushes nothing; there is nothing to validate.
  if [ "$local_sha" = "$zero" ]; then
    continue
  fi
  if [ "$remote_sha" = "$zero" ]; then
    range=$(git rev-list "$local_sha" --not --remotes)
  else
    range=$(git rev-list "$remote_sha..$local_sha")
  fi
  for sha in $range; do
    all="$all $sha"
  done
done
# The same commit can appear under several pushed refs; check it once.
unique=""
for sha in $all; do
  case " $unique " in
    *" $sha "*) ;;
    *) unique="$unique $sha" ;;
  esac
done
for sha in $unique; do
  subject=$(git log -n 1 --format=%s "$sha")
  # Revert, merge, fixup! and squash! commits are auto-generated, not
  # hand-authored: exempt this commit and keep checking the rest of the
  # range instead of exiting early.
  case "$subject" in
    'Revert "'*|'Merge '*|'fixup! '*|'squash! '*) continue ;;
  esac
  if ! printf '%s' "$subject" | grep -qE "$pattern"; then
    short=$(git rev-parse --short "$sha")
    report="$report$short $subject
"
    failed=1
  fi
done
if [ "$failed" -eq 1 ]; then
  echo "ERROR: Push contains commits that do not follow Conventional Commits format:"
  printf '%s' "$report"
  echo "Expected: <type>(<scope>): <description>"
  echo "Types: feat, fix, docs, style, refactor, perf, test, build, ci, chore, revert"
  echo "Breaking change: <type>(<scope>)!: <description>"
  exit 1
fi
"#;

const NO_TRAILERS: &str = concat!(
    r#"#!/bin/sh
# gitkit-builtin: no-trailers
# Rejects known attribution trailer keys anywhere in the message, not only in
# trailer position: a trailer can be smuggled onto the subject line after a
# semicolon, and a single-line message has no body for no-body to catch, so
# the whole message file is scanned line by line instead of only the body.
msg_file="$1"
subject=$(sed -n '1p' "$msg_file")

"#,
    auto_generated_message_exemption!(),
    r#"
matches=$(grep -niE "(Co-authored-by|Signed-off-by|Generated-with|Assisted-By|AI-Assisted-By|Claude-Session)[[:space:]]*:|Generated with" "$msg_file")
if [ -n "$matches" ]; then
  echo "ERROR: commit message contains an attribution trailer:"
  echo "$matches" | sed 's/^/  /'
  echo ""
  echo "Attribution does not belong in the commit message; remove the line(s) above and commit again."
  exit 1
fi
"#,
);

const NO_SECRETS: &str = r#"#!/bin/sh
# gitkit-builtin: no-secrets
# Detects common secret patterns. Not exhaustive — use dedicated tools for production.
patterns='(AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{35}|ghp_[0-9A-Za-z]{36}|sk-[0-9A-Za-z]{48}|password\s*=\s*["'"'"'][^"'"'"']{8,})'
if git diff --cached --diff-filter=ACM | grep -qE "$patterns"; then
  echo "ERROR: Possible secret detected in staged changes."
  echo "Review your changes and remove any credentials before committing."
  exit 1
fi
"#;

const BRANCH_NAMING: &str = r#"#!/bin/sh
# gitkit-builtin: branch-naming
branch=$(git symbolic-ref --short HEAD)
default_pattern='^(main|master|develop|release/.+|hotfix/.+|feat/.+|feature/.+|fix/.+|chore/.+|canopy/.+)$'
default_display='main|master|develop|release/*|hotfix/*|feat/*|feature/*|fix/*|chore/*|canopy/*'
override_pattern=$(git config --get gitkit.branchPattern 2>/dev/null || true)
if [ -n "$override_pattern" ]; then
  pattern="$override_pattern"
  display="$override_pattern"
else
  pattern="$default_pattern"
  display="$default_display"
fi
if ! echo "$branch" | grep -qE "$pattern"; then
  echo "ERROR: Branch name '$branch' does not match naming convention."
  echo "Expected pattern: $display"
  exit 1
fi
"#;

// Unlike the other builtins above, this one execs back into gitkit rather
// than doing its own detection in `sh`. Finding invisible characters by file,
// line, column and codepoint needs real Unicode-aware text handling (decoding
// UTF-8, counting scalar values, distinguishing a leading BOM from one added
// mid-file) that POSIX sh's text tools cannot do reliably or portably. The
// actual scan lives in `no_invisibles.rs`, is pure Rust std library, and is
// unit-tested directly there.
const NO_INVISIBLES: &str = r#"#!/bin/sh
# gitkit-builtin: no-invisibles
# Rejects added lines carrying invisible Unicode: zero-width characters,
# bidi controls (also the "Trojan Source" vector) and Unicode tag
# characters. Only lines this commit adds are scanned, not the whole file —
# see docs/hooks.md. Delegates to gitkit itself for the actual scan.
exec gitkit hooks scan-invisibles
"#;

const NO_BODY: &str = concat!(
    r#"#!/bin/sh
# gitkit-builtin: no-body
# Rejects a commit message with a body. A conforming message is one line,
# with any number of trailing newlines. The only body this hook allows is a
# blank line followed by a BREAKING CHANGE:/BREAKING-CHANGE: footer (case
# matters, per the Conventional Commits spec) with nothing before or after
# it besides the footer's own wrapped continuation lines. Revert, merge,
# fixup! and squash! commits are auto-generated, not hand-authored, and are
# always accepted.
msg_file="$1"
subject=$(sed -n '1p' "$msg_file")

reject() {
  echo "ERROR: commit message has a body; this hook only allows a single-line subject."
  echo ""
  echo "A bulleted restatement of the diff doesn't belong here -- 'git show' already tells that story better. If the change needs explaining, put the why in the pull request description, not the commit body."
  echo ""
  echo "The only exception is a breaking change, and either form is fine:"
  echo "  1) mark it in the subject:  feat(api)!: drop the v1 endpoint"
  echo "  2) or state it in a footer, and nothing else in the body:"
  echo "       BREAKING CHANGE: <what breaks, and what to do about it>"
  echo "     (a blank line before the footer; BREAKING-CHANGE: also works)"
  exit 1
}

"#,
    auto_generated_message_exemption!(),
    r#"
msg=$(cat "$msg_file")
total=$(printf '%s\n' "$msg" | wc -l)
if [ "$total" -le 1 ]; then
  exit 0
fi

second_line=$(printf '%s\n' "$msg" | sed -n '2p')
if [ -n "$second_line" ]; then
  reject
fi

third_line=$(printf '%s\n' "$msg" | sed -n '3p')
if ! printf '%s\n' "$third_line" | grep -qE '^(BREAKING CHANGE|BREAKING-CHANGE): .+'; then
  reject
fi

seen_blank=0
i=4
while [ "$i" -le "$total" ]; do
  line=$(printf '%s\n' "$msg" | sed -n "${i}p")
  if [ -z "$line" ]; then
    seen_blank=1
  elif [ "$seen_blank" -eq 1 ]; then
    reject
  fi
  i=$((i + 1))
done
"#
);

/// Placeholder script for the `message-rules` builtin. The actual script is
/// generated dynamically at install time (see `message_rules::generate_script`).
/// This placeholder is only used for registration in `ALL` and for health-check
/// matching — the installed script always starts with the same marker comment,
/// so `detect_builtin` identifies it by marker, not by exact content match.
const MESSAGE_RULES_PLACEHOLDER: &str = r#"#!/bin/sh
# gitkit-builtin: message-rules
# This is a placeholder. The real script is generated by gitkit from rules
# configured in .gitmessage-rules.json.
exit 0
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::Command;

    /// Runs the `no-trailers` script exactly as git's commit-msg hook would:
    /// `sh <script> <commit-msg-file>`. Returns (accepted, combined stdout+stderr).
    fn run_no_trailers(message: &str) -> (bool, String) {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(message.as_bytes()).unwrap();
        file.flush().unwrap();

        let output = Command::new("sh")
            // Another test may remove the process's current directory, and `sh`
            // then complains on stderr.
            .current_dir(file.path().parent().expect("the file has a folder"))
            .arg("-c")
            .arg(NO_TRAILERS)
            .arg("no-trailers")
            .arg(file.path())
            .output()
            .expect("failed to run no-trailers script");

        let mut combined = String::from_utf8_lossy(&output.stdout).to_string();
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.success(), combined)
    }

    /// Runs a commit-msg builtin script exactly as git would: `sh <script>
    /// <commit-msg-file>`. Returns (accepted, combined stdout+stderr).
    fn run_commit_msg_script(script: &str, message: &str) -> (bool, String) {
        let mut file = tempfile::NamedTempFile::new().unwrap();
        file.write_all(message.as_bytes()).unwrap();
        file.flush().unwrap();

        let output = Command::new("sh")
            // Another test may remove the process's current directory, and `sh`
            // then complains on stderr.
            .current_dir(file.path().parent().expect("the file has a folder"))
            .arg("-c")
            .arg(script)
            .arg("script")
            .arg(file.path())
            .output()
            .expect("failed to run commit-msg script");

        let mut combined = String::from_utf8_lossy(&output.stdout).to_string();
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.success(), combined)
    }

    fn run_conventional_commits(message: &str) -> (bool, String) {
        run_commit_msg_script(CONVENTIONAL_COMMITS, message)
    }

    fn run_no_body(message: &str) -> (bool, String) {
        run_commit_msg_script(NO_BODY, message)
    }

    #[test]
    fn conventional_commits_accepts_bang_breaking_change_no_scope() {
        let (accepted, output) = run_conventional_commits("feat!: drop v1\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn conventional_commits_accepts_bang_breaking_change_with_scope() {
        let (accepted, output) = run_conventional_commits("feat(api)!: drop v1\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn conventional_commits_rejects_conventional_subject_only_on_a_later_line() {
        // Regression test: grep matches line-by-line, so without anchoring to
        // the first line, a "wip" subject followed by a conventional-looking
        // third line used to pass.
        let (accepted, output) = run_conventional_commits("wip\n\nfix: something\n");
        assert!(
            !accepted,
            "a conventional-looking line beyond the subject must not pass: {output}"
        );
    }

    #[test]
    fn conventional_commits_still_accepts_plain_conventional_subject() {
        let (accepted, output) = run_conventional_commits("feat(x): add thing\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn conventional_commits_still_rejects_non_conventional_subject() {
        let (accepted, _) = run_conventional_commits("just a message\n");
        assert!(!accepted);
    }

    #[test]
    fn conventional_commits_rejects_hand_written_non_conventional_subject() {
        let (accepted, _) = run_conventional_commits("arreglé cosas\n");
        assert!(!accepted);
    }

    #[test]
    fn conventional_commits_rejects_invented_type() {
        let (accepted, _) = run_conventional_commits("GK-A: add thing\n");
        assert!(!accepted);
    }

    #[test]
    fn conventional_commits_accepts_breaking_change_footer_form() {
        let (accepted, output) = run_conventional_commits(
            "feat(api): drop v1\n\nBREAKING CHANGE: the v1 endpoint is gone\n",
        );
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn conventional_commits_accepts_revert_commit() {
        let (accepted, output) = run_conventional_commits(
            "Revert \"feat(x): add thing\"\n\nThis reverts commit abc123.\n",
        );
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn conventional_commits_accepts_merge_commit() {
        let (accepted, output) = run_conventional_commits("Merge branch 'develop' into main\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn conventional_commits_accepts_fixup_commit() {
        let (accepted, output) = run_conventional_commits("fixup! feat(x): add thing\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn conventional_commits_accepts_squash_commit() {
        let (accepted, output) = run_conventional_commits("squash! feat(x): add thing\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn conventional_commits_and_no_body_share_the_identical_exemption_set() {
        let exemption = auto_generated_message_exemption!();
        assert!(
            CONVENTIONAL_COMMITS.contains(exemption),
            "conventional-commits must embed the exact shared exemption block"
        );
        assert!(
            NO_BODY.contains(exemption),
            "no-body must embed the exact shared exemption block"
        );
    }

    #[test]
    fn shell_exemption_macro_covers_every_shared_prefix() {
        let exemption = auto_generated_message_exemption!();
        for prefix in AUTO_GENERATED_MESSAGE_PREFIXES {
            assert!(
                exemption.contains(prefix),
                "the shell exemption macro must contain every prefix from \
                 AUTO_GENERATED_MESSAGE_PREFIXES — missing '{prefix}'"
            );
        }
    }

    #[test]
    fn is_auto_generated_message_matches_the_shared_prefixes() {
        for prefix in AUTO_GENERATED_MESSAGE_PREFIXES {
            let subject = format!("{prefix}something");
            assert!(
                is_auto_generated_message(&subject),
                "is_auto_generated_message must return true for prefix '{prefix}'"
            );
        }
        assert!(!is_auto_generated_message("feat: hand-authored"));
        assert!(!is_auto_generated_message("fix: also hand-authored"));
    }

    #[test]
    fn no_body_is_registered_as_commit_msg_builtin() {
        let builtin = get("no-body").unwrap();
        assert_eq!(builtin.hook, "commit-msg");
        assert!(!builtin.description.is_empty());
        assert!(builtin.script.starts_with("#!/bin/sh"));
    }

    #[test]
    fn no_body_accepts_one_line_message() {
        let (accepted, output) = run_no_body("fix: correct the slug\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_body_rejects_bulleted_diff_inventory_and_names_both_breaking_change_forms() {
        // Verbatim fixture from the WHY section of the spec: a correct
        // conventional subject followed by a bulleted restatement of the diff.
        let message = "feat(spell): add texforge spell CLI for managing personal dictionary\n\n\
- Added spell add/list/remove subcommands\n\
- Added --global flag\n\
- Updated load_project_whitelist to union both scopes\n\
- Added 8 tests\n\
- Updated docs/cli-reference.md\n";
        let (accepted, output) = run_no_body(message);
        assert!(!accepted, "a bulleted diff inventory must be rejected");
        assert!(
            output.contains("!:"),
            "rejection must name the `!` breaking-change form: {output}"
        );
        assert!(
            output.contains("BREAKING CHANGE:"),
            "rejection must name the footer breaking-change form: {output}"
        );
    }

    #[test]
    fn no_body_accepts_breaking_change_footer() {
        let (accepted, output) =
            run_no_body("feat(api)!: drop v1\n\nBREAKING CHANGE: the v1 endpoint is gone\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_body_accepts_hyphenated_breaking_change_footer() {
        let (accepted, output) =
            run_no_body("feat(api)!: drop v1\n\nBREAKING-CHANGE: the v1 endpoint is gone\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_body_accepts_breaking_change_footer_wrapped_onto_continuation_line() {
        let (accepted, output) = run_no_body(
            "feat(api)!: drop v1\n\nBREAKING CHANGE: this is a long description that\n  continues on the next line\n",
        );
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_body_rejects_lowercase_breaking_change_footer() {
        let (accepted, _) =
            run_no_body("feat(api)!: drop v1\n\nbreaking change: the v1 endpoint is gone\n");
        assert!(
            !accepted,
            "lowercase breaking change is not a footer per the spec"
        );
    }

    #[test]
    fn no_body_rejects_breaking_change_footer_followed_by_bullet_list() {
        let message = "feat(api)!: drop v1\n\nBREAKING CHANGE: the v1 endpoint is gone\n\n- old clients must migrate\n- see migration guide\n";
        let (accepted, _) = run_no_body(message);
        assert!(
            !accepted,
            "content after the footer's blank-line separator must be rejected"
        );
    }

    #[test]
    fn no_body_rejects_paragraph_followed_by_breaking_change_footer() {
        let message = "feat(api)!: drop v1\n\nThis is some explanation paragraph.\n\nBREAKING CHANGE: the v1 endpoint is gone\n";
        let (accepted, _) = run_no_body(message);
        assert!(
            !accepted,
            "a paragraph before the footer disqualifies the exception"
        );
    }

    #[test]
    fn no_body_accepts_revert_commit() {
        let (accepted, output) =
            run_no_body("Revert \"fix: something\"\n\nThis reverts commit abc123.\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_body_accepts_merge_commit() {
        let (accepted, output) = run_no_body("Merge branch 'develop'\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_body_accepts_fixup_commit() {
        let (accepted, output) = run_no_body("fixup! fix: something\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_body_accepts_squash_commit() {
        let (accepted, output) = run_no_body("squash! fix: something\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_body_accepts_subject_with_trailing_newlines() {
        let (accepted, output) = run_no_body("fix: correct the slug\n\n\n");
        assert!(accepted, "expected acceptance: {output}");
    }

    #[test]
    fn no_trailers_is_registered_as_commit_msg_builtin() {
        let builtin = get("no-trailers").unwrap();
        assert_eq!(builtin.hook, "commit-msg");
        assert!(!builtin.description.is_empty());
        assert!(builtin.script.starts_with("#!/bin/sh"));
    }

    #[test]
    fn no_trailers_embeds_shared_auto_generated_exemption() {
        let exemption = auto_generated_message_exemption!();
        assert!(
            NO_TRAILERS.contains(exemption),
            "no-trailers must embed the exact shared exemption block"
        );
    }

    #[test]
    fn rejects_co_authored_by_anthropic_noreply() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nCo-Authored-By: Claude Opus 5 <noreply@anthropic.com>\n",
        );
        assert!(!accepted);
        assert!(output.contains("Co-Authored-By: Claude Opus 5 <noreply@anthropic.com>"));
        assert!(
            output.contains('3'),
            "expected the line number in: {output}"
        );
    }

    #[test]
    fn rejects_assisted_by_anthropic_noreply() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nAssisted-By: Claude Opus 5 <noreply@anthropic.com>\n",
        );
        assert!(!accepted);
        assert!(output.contains("Assisted-By: Claude Opus 5 <noreply@anthropic.com>"));
    }

    #[test]
    fn rejects_ai_assisted_by_anthropic_noreply() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nAI-Assisted-By: Claude Opus 5 <noreply@anthropic.com>\n",
        );
        assert!(!accepted);
        assert!(output.contains("AI-Assisted-By: Claude Opus 5 <noreply@anthropic.com>"));
    }

    #[test]
    fn rejects_claude_session_line() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nClaude-Session: https://claude.ai/code/session_abc123\n",
        );
        assert!(!accepted);
        assert!(output.contains("Claude-Session: https://claude.ai/code/session_abc123"));
    }

    #[test]
    fn rejects_generated_with_line() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)\n",
        );
        assert!(!accepted);
        assert!(output.contains("Generated with [Claude Code]"));
    }

    #[test]
    fn rejects_trailer_smuggled_into_subject_after_semicolon() {
        let (accepted, output) = run_no_trailers(
            "refactor: improve local posting; Co-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>\n",
        );
        assert!(!accepted, "subject-line trailer must be rejected: {output}");
        assert!(output.contains("Co-authored-by: Copilot"));
        assert!(
            output.to_lowercase().contains("attribution"),
            "refusal must state attribution does not belong in the commit message: {output}"
        );
    }

    #[test]
    fn rejects_two_m_form_copilot_trailer() {
        let (accepted, output) = run_no_trailers(
            "fix: x\n\nCo-authored-by: Copilot <223556219+Copilot@users.noreply.github.com>\n",
        );
        assert!(!accepted, "expected rejection: {output}");
        assert!(output.contains("Co-authored-by: Copilot"));
    }

    #[test]
    fn rejects_human_co_authored_by() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nCo-Authored-By: Jane Doe <jane@example.com>\n",
        );
        assert!(
            !accepted,
            "all Co-Authored-By trailers are rejected: {output}"
        );
        assert!(output.contains("Co-Authored-By: Jane Doe <jane@example.com>"));
    }

    #[test]
    fn rejects_signed_off_by_in_subject() {
        let (accepted, output) =
            run_no_trailers("fix: handle edge case; Signed-off-by: Jane Doe <jane@example.com>\n");
        assert!(!accepted, "expected rejection: {output}");
        assert!(output.contains("Signed-off-by:"));
    }

    #[test]
    fn rejects_generated_with_key_in_subject() {
        let (accepted, output) =
            run_no_trailers("fix: handle edge case; Generated-with: Claude Code\n");
        assert!(!accepted, "expected rejection: {output}");
        assert!(output.contains("Generated-with:"));
    }

    #[test]
    fn rejects_uppercase_co_authored_by() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nCO-AUTHORED-BY: Jane Doe <jane@example.com>\n",
        );
        assert!(!accepted, "matching must be case-insensitive: {output}");
        assert!(output.contains("CO-AUTHORED-BY:"));
    }

    #[test]
    fn rejects_co_authored_by_with_space_before_colon() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nCo-Authored-By : Jane Doe <jane@example.com>\n",
        );
        assert!(
            !accepted,
            "whitespace before the colon must be rejected: {output}"
        );
        assert!(output.contains("Co-Authored-By :"));
    }

    #[test]
    fn rejects_each_remaining_attribution_key() {
        for trailer in [
            "Assisted-By: Claude <claude@example.com>",
            "AI-Assisted-By: Claude <claude@example.com>",
            "Claude-Session: https://claude.ai/code/session_abc123",
            "Generated with Claude Code",
        ] {
            let message = format!("fix: adjust retry backoff\n\n{trailer}\n");
            let (accepted, output) = run_no_trailers(&message);
            assert!(!accepted, "expected rejection of '{trailer}': {output}");
            assert!(output.contains(trailer));
        }
    }

    #[test]
    fn accepts_ordinary_subject_with_email() {
        let (accepted, output) = run_no_trailers("fix: handle user@example.com in the parser\n");
        assert!(
            accepted,
            "an email without a trailer key must be accepted: {output}"
        );
        assert_eq!(output, "");
    }

    #[test]
    fn accepts_subject_mentioning_trailers_without_key() {
        let (accepted, output) =
            run_no_trailers("feat(api): add trailer support to the log formatter\n");
        assert!(
            accepted,
            "a bare word without a trailer key must be accepted: {output}"
        );
        assert_eq!(output, "");
    }

    #[test]
    fn accepts_revert_mentioning_trailer_key() {
        let (accepted, output) = run_no_trailers("Revert \"chore: add Co-authored-by handling\"\n");
        assert!(accepted, "auto-generated messages stay exempt: {output}");
        assert_eq!(output, "");
    }

    #[test]
    fn accepts_revert_carrying_trailer_in_body() {
        let (accepted, output) = run_no_trailers(
            "Revert \"fix: something\"\n\nCo-Authored-By: Jane Doe <jane@example.com>\n",
        );
        assert!(accepted, "auto-generated messages stay exempt: {output}");
        assert_eq!(output, "");
    }

    #[test]
    fn accepts_merge_fixup_and_squash_subjects() {
        for subject in [
            "Merge branch 'main'\n",
            "fixup! fix: something\n",
            "squash! fix: something\n",
        ] {
            let (accepted, output) = run_no_trailers(subject);
            assert!(accepted, "expected acceptance of '{subject}': {output}");
            assert_eq!(output, "");
        }
    }

    #[test]
    fn accepts_clean_message_silently() {
        let (accepted, output) =
            run_no_trailers("fix: adjust retry backoff\n\nNo trailers here at all.\n");
        assert!(accepted);
        assert_eq!(output, "");
    }

    #[test]
    fn case_insensitive_co_authored_by_is_rejected() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nco-authored-by: claude opus 5 <noreply@anthropic.com>\n",
        );
        assert!(!accepted);
        assert!(output.to_lowercase().contains("noreply@anthropic.com"));
    }

    #[test]
    fn trailer_in_middle_of_body_is_rejected() {
        let (accepted, output) = run_no_trailers(
            "fix: adjust retry backoff\n\nCo-Authored-By: Claude Opus 5 <noreply@anthropic.com>\n\nMore context added after the trailer.\n",
        );
        assert!(!accepted);
        assert!(output.contains("Co-Authored-By: Claude Opus 5 <noreply@anthropic.com>"));
    }

    #[test]
    fn rejects_real_fixture_self_update_docs_commit() {
        let message = "docs: Add self-update documentation and update feature summary\n\n\
Document the automatic version check and self-update mechanism shipped in\n\
commit 6a48cc2. Includes:\n\
- Self-update section in Installation guide\n\
- GITKIT_NO_UPDATE_CHECK environment variable to opt out\n\
- Cargo-managed install handling (points to cargo install --force)\n\
- Binary-in-place update behavior\n\n\
Also update index.md to reflect current capabilities:\n\
- Agent lock now blocks commits and/or pushes (not just commits)\n\
- Add self-update to the feature list\n\
- Update documentation guide to mention automatic self-updates\n\n\
Co-Authored-By: Claude Opus 5 <noreply@anthropic.com>\n";
        let (accepted, output) = run_no_trailers(message);
        assert!(!accepted);
        assert!(output.contains("Co-Authored-By: Claude Opus 5 <noreply@anthropic.com>"));
    }

    const PUSH_ZERO_SHA: &str = "0000000000000000000000000000000000000000";

    /// Creates a git repo with one `--allow-empty` commit per subject,
    /// oldest first. Returns the directory and the commit SHAs oldest-first.
    fn init_push_repo(subjects: &[&str]) -> (tempfile::TempDir, Vec<String>) {
        let dir = tempfile::TempDir::new().unwrap();
        let run = |args: &[&str]| {
            let status = crate::git::git_command()
                .args(args)
                .current_dir(dir.path())
                .status()
                .expect("failed to run git");
            assert!(status.success(), "git {args:?} failed");
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test User"]);
        for subject in subjects {
            run(&["commit", "--allow-empty", "-m", subject]);
        }
        let output = crate::git::git_command()
            .args(["rev-list", "--reverse", "HEAD"])
            .current_dir(dir.path())
            .output()
            .expect("failed to list commits");
        assert!(output.status.success());
        let shas: Vec<String> = String::from_utf8(output.stdout)
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect();
        assert_eq!(shas.len(), subjects.len());
        (dir, shas)
    }

    /// Runs the pre-push builtin exactly as git would: `sh <script>` with
    /// the ref lines on stdin. Returns (accepted, combined stdout+stderr).
    fn run_pre_push_script(dir: &tempfile::TempDir, stdin_lines: &str) -> (bool, String) {
        use std::io::Write as _;
        use std::process::Stdio;
        let mut script = Command::new("sh");
        // The script runs git: under a real hook it must not see that hook's
        // repository.
        crate::git::strip_repo_env(&mut script);
        let mut child = script
            .arg("-c")
            .arg(CONVENTIONAL_COMMITS_PUSH)
            .arg("pre-push")
            .current_dir(dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("failed to run pre-push script");
        child
            .stdin
            .as_mut()
            .unwrap()
            .write_all(stdin_lines.as_bytes())
            .unwrap();
        let output = child.wait_with_output().expect("failed to wait");
        let mut combined = String::from_utf8_lossy(&output.stdout).to_string();
        combined.push_str(&String::from_utf8_lossy(&output.stderr));
        (output.status.success(), combined)
    }

    fn push_stdin(local_sha: &str, remote_sha: &str) -> String {
        format!("refs/heads/main {local_sha} refs/heads/main {remote_sha}\n")
    }

    #[test]
    fn push_builtin_is_registered_as_pre_push() {
        let builtin = get("conventional-commits-push").unwrap();
        assert_eq!(builtin.hook, "pre-push");
        assert!(!builtin.description.is_empty());
        assert!(builtin.script.starts_with("#!/bin/sh"));
        assert!(builtin
            .script
            .contains("# gitkit-builtin: conventional-commits-push"));
    }

    #[test]
    fn push_accepts_valid_range_including_bang_and_revert() {
        let (dir, shas) = init_push_repo(&[
            "feat: ok",
            "feat(api)!: drop v1",
            "Revert \"feat(x): add thing\"",
        ]);
        let head = shas.last().unwrap();
        let (accepted, output) = run_pre_push_script(&dir, &push_stdin(head, PUSH_ZERO_SHA));
        assert!(accepted, "all-conventional range must pass: {output}");
    }

    #[test]
    fn push_refuses_range_with_invalid_commit_and_names_it() {
        let (dir, shas) = init_push_repo(&["feat: ok", "wip"]);
        let head = shas.last().unwrap();
        let (accepted, output) = run_pre_push_script(&dir, &push_stdin(head, PUSH_ZERO_SHA));
        assert!(!accepted, "range containing 'wip' must be refused");
        let short = crate::git::git_command()
            .args(["rev-parse", "--short", &shas[1]])
            .current_dir(dir.path())
            .output()
            .expect("failed to shorten sha");
        let short = String::from_utf8(short.stdout).unwrap();
        let short = short.trim();
        assert!(
            output.contains(&format!("{short} wip")),
            "refusal must name the offending commit: {output}"
        );
        assert!(output.contains("Expected:"), "output was: {output}");
    }

    #[test]
    fn push_exempt_subjects_continue_scanning_rest_of_range() {
        // The exempt commit must `continue` to the rest of the range, not
        // `exit 0` past it: the 'wip' below still has to fail the push.
        let (dir, shas) = init_push_repo(&["fixup! feat: ok", "wip"]);
        let head = shas.last().unwrap();
        let (accepted, output) = run_pre_push_script(&dir, &push_stdin(head, PUSH_ZERO_SHA));
        assert!(
            !accepted,
            "an exempt subject must not excuse later commits: {output}"
        );
        assert!(output.contains("wip"), "output was: {output}");
    }

    #[test]
    fn push_explicit_range_skips_commits_outside_it() {
        let (dir, shas) = init_push_repo(&["feat: base", "wip", "feat: ok"]);
        let head = shas.last().unwrap();
        // Range starts after the 'wip' commit, so only 'feat: ok' is checked.
        let (accepted, output) = run_pre_push_script(&dir, &push_stdin(head, &shas[1]));
        assert!(
            accepted,
            "commits outside the range must be ignored: {output}"
        );
    }

    #[test]
    fn push_delete_branch_succeeds_without_checking() {
        let (dir, shas) = init_push_repo(&["wip"]);
        let (accepted, output) = run_pre_push_script(&dir, &push_stdin(PUSH_ZERO_SHA, &shas[0]));
        assert!(accepted, "branch deletion must succeed: {output}");
    }

    #[test]
    fn push_hook_shares_prefixes_and_pattern_with_commit_msg_hook() {
        for prefix in AUTO_GENERATED_MESSAGE_PREFIXES {
            assert!(
                CONVENTIONAL_COMMITS_PUSH.contains(prefix),
                "push hook must exempt every shared prefix — missing '{prefix}'"
            );
        }
        let pattern_line = CONVENTIONAL_COMMITS
            .lines()
            .find(|line| line.starts_with("pattern="))
            .expect("commit-msg hook must define a pattern line");
        assert!(
            CONVENTIONAL_COMMITS_PUSH.contains(pattern_line),
            "push hook must validate with the exact commit-msg regex"
        );
    }

    #[test]
    fn no_invisibles_is_registered_as_pre_commit_builtin() {
        let builtin = get("no-invisibles").unwrap();
        assert_eq!(builtin.hook, "pre-commit");
        assert!(!builtin.description.is_empty());
        assert!(!builtin.description.to_lowercase().contains("watermark"));
        assert!(builtin.script.starts_with("#!/bin/sh"));
        assert!(builtin.script.contains("gitkit hooks scan-invisibles"));
    }

    #[test]
    fn rejects_real_fixture_lock_docs_commit() {
        let message = "docs(lock): Document push-blocking with --push and --all flags\n\n\
Add comprehensive documentation for push-blocking feature shipped in\n\
commit 6a48cc2. Includes:\n\
- Examples for --push and --all flags\n\
- Explanation of pre-push hook mechanics\n\
- Per-operation status output (commit/push locked separately)\n\
- Updated bypass documentation for git push --no-verify\n\n\
Previously, docs/lock.md only covered commit-blocking, leaving half the\n\
feature undocumented.\n\n\
Co-Authored-By: Claude Opus 5 <noreply@anthropic.com>\n\
Claude-Session: https://claude.ai/code/session_0171qBHfy9pJJMMchisoq1nN\n";
        let (accepted, output) = run_no_trailers(message);
        assert!(!accepted);
        assert!(output.contains("Co-Authored-By: Claude Opus 5 <noreply@anthropic.com>"));
        assert!(output
            .contains("Claude-Session: https://claude.ai/code/session_0171qBHfy9pJJMMchisoq1nN"));
    }
}

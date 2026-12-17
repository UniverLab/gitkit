/// A builtin script text shipped before `# gitkit-builtin:` markers existed,
/// mapped to the current builtin it installs as. Closed list: covers only
/// the exact scripts shipped by gitkit v0.1.1 through v0.5.0, frozen
/// byte-for-byte. Anything with neither a marker, an exact current-script
/// match, nor an entry here is a hand-written hook and must never be
/// discarded.
pub(crate) struct HistoricalScript {
    pub name: &'static str,
    pub hook: &'static str,
    pub script: &'static str,
}

pub(crate) const HISTORICAL_SCRIPTS: &[HistoricalScript] = &[
    HistoricalScript {
        name: "conventional-commits",
        hook: "commit-msg",
        // Exact script text shipped by gitkit v0.1.1 (pre-marker).
        script: r#"#!/bin/sh
commit_msg=$(cat "$1")
pattern='^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(\(.+\))?: .{1,}'
if ! echo "$commit_msg" | grep -qE "$pattern"; then
  echo "ERROR: Commit message does not follow Conventional Commits format."
  echo "Expected: <type>(<scope>): <description>"
  echo "Types: feat, fix, docs, style, refactor, perf, test, build, ci, chore, revert"
  exit 1
fi
"#,
    },
    HistoricalScript {
        name: "conventional-commits",
        hook: "commit-msg",
        // Exact script text shipped by gitkit v0.5.0 (pre-marker).
        script: r#"#!/bin/sh
# Validates only the first line (the subject). grep matches line-by-line, so
# without this the whole message would pass if ANY line looked conventional,
# not just the first.
subject=$(sed -n '1p' "$1")

# Revert, merge, fixup! and squash! commits are auto-generated, not
# hand-authored, so this convention -- meant for human-written subjects --
# does not apply to them.
case "$subject" in
  'Revert "'*) exit 0 ;;
  'Merge '*) exit 0 ;;
  'fixup! '*) exit 0 ;;
  'squash! '*) exit 0 ;;
esac

pattern='^(feat|fix|docs|style|refactor|perf|test|build|ci|chore|revert)(\(.+\))?!?: .{1,}'
if ! echo "$subject" | grep -qE "$pattern"; then
  echo "ERROR: Commit message does not follow Conventional Commits format."
  echo "Expected: <type>(<scope>): <description>"
  echo "Types: feat, fix, docs, style, refactor, perf, test, build, ci, chore, revert"
  echo "Breaking change: <type>(<scope>)!: <description>"
  exit 1
fi
"#,
    },
    HistoricalScript {
        name: "no-trailers",
        hook: "commit-msg",
        // Exact script text shipped by gitkit v0.5.0 (pre-marker).
        script: r#"#!/bin/sh
# Rejects commit messages carrying AI attribution trailers: a Co-Authored-By,
# Assisted-By or AI-Assisted-By line naming a known AI vendor no-reply
# address, a Claude-Session line, or a "Generated with" line. Genuine human
# Co-Authored-By trailers are left alone.
msg_file="$1"
vendor_addresses='noreply@anthropic\.com'
pattern="^(Co-Authored-By|Assisted-By|AI-Assisted-By):.*(${vendor_addresses})|^Claude-Session:|Generated with"

matches=$(grep -niE "$pattern" "$msg_file")
if [ -n "$matches" ]; then
  echo "ERROR: commit message contains an AI attribution trailer:"
  echo "$matches" | sed 's/^/  /'
  echo ""
  echo "Remove the line(s) above and commit again."
  echo "Human co-authorship is fine: only known AI vendor no-reply addresses (e.g. noreply@anthropic.com) are rejected."
  exit 1
fi
"#,
    },
    HistoricalScript {
        name: "no-secrets",
        hook: "pre-commit",
        // Exact script text shipped by gitkit v0.5.0 (pre-marker).
        script: r#"#!/bin/sh
# Detects common secret patterns. Not exhaustive — use dedicated tools for production.
patterns='(AKIA[0-9A-Z]{16}|AIza[0-9A-Za-z_-]{35}|ghp_[0-9A-Za-z]{36}|sk-[0-9A-Za-z]{48}|password\s*=\s*["'"'"'][^"'"'"']{8,})'
if git diff --cached --diff-filter=ACM | grep -qE "$patterns"; then
  echo "ERROR: Possible secret detected in staged changes."
  echo "Review your changes and remove any credentials before committing."
  exit 1
fi
"#,
    },
    HistoricalScript {
        name: "branch-naming",
        hook: "pre-commit",
        // Exact script text shipped by gitkit v0.5.0 (pre-marker).
        script: r#"#!/bin/sh
branch=$(git symbolic-ref --short HEAD)
pattern='^(main|master|develop|release/.+|hotfix/.+|feat/.+|feature/.+|fix/.+|chore/.+)$'
if ! echo "$branch" | grep -qE "$pattern"; then
  echo "ERROR: Branch name '$branch' does not match naming convention."
  echo "Expected pattern: main|master|develop|release/*|hotfix/*|feat/*|feature/*|fix/*|chore/*"
  exit 1
fi
"#,
    },
    HistoricalScript {
        name: "no-invisibles",
        hook: "pre-commit",
        // Exact script text shipped by gitkit v0.5.0 (pre-marker).
        script: r#"#!/bin/sh
# Rejects added lines carrying invisible Unicode: zero-width characters,
# bidi controls (also the "Trojan Source" vector) and Unicode tag
# characters. Only lines this commit adds are scanned, not the whole file —
# see docs/hooks.md. Delegates to gitkit itself for the actual scan.
exec gitkit hooks scan-invisibles
"#,
    },
    HistoricalScript {
        name: "no-body",
        hook: "commit-msg",
        // Exact script text shipped by gitkit v0.5.0 (pre-marker).
        script: r#"#!/bin/sh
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

case "$subject" in
  'Revert "'*) exit 0 ;;
  'Merge '*) exit 0 ;;
  'fixup! '*) exit 0 ;;
  'squash! '*) exit 0 ;;
esac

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
"#,
    },
];

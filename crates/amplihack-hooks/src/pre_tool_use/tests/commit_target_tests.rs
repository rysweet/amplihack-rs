//! Issue #3535: the commits a command line runs, and where each one runs.
//! These cases need no repository: they check the targets the reading
//! returns. `pre_tool_use_tests.rs` checks the hook's decisions against
//! real repositories.

use super::*;

/// The targets of `text` read from a base directory holding the existing
/// directories `feat`, `feat/sub` and `home`, written relative to the base
/// (`.` is the base itself), and the fallback flag. `@` in `text` stands for
/// the base directory's absolute path.
fn read(text: &str) -> (Vec<String>, bool) {
    let base = tempfile::tempdir().unwrap();
    for dir in ["feat", "feat/sub", "home"] {
        std::fs::create_dir(base.path().join(dir)).unwrap();
    }
    let home = base.path().join("home");
    let text = text.replace('@', &base.path().display().to_string());
    let found = find(&text, Some(base.path()), Some(&home));
    let shown = |path: &Path| match path.strip_prefix(base.path()) {
        Ok(rel) if rel.as_os_str().is_empty() => ".".to_string(),
        Ok(rel) => rel.display().to_string(),
        Err(_) => path.display().to_string(),
    };
    let targets = found
        .targets
        .iter()
        .map(|t| match t {
            Target::WorkDir(dir) => format!("dir {}", shown(dir)),
            Target::GitDir(dir) => format!("git {}", shown(dir)),
            Target::Base => "base".to_string(),
        })
        .collect();
    (targets, found.fallback)
}

/// (command line, targets, fallback)
const CASES: &[(&str, &[&str], bool)] = &[
    ("git commit -m m", &["dir ."], false),
    ("timeout 5 git commit -m m", &["dir ."], false),
    ("bash -c 'git commit -m m'", &["dir ."], false),
    ("git -C /srv/x commit -m m", &["dir /srv/x"], false),
    ("git -C feat commit -m m", &["dir feat"], false),
    ("git -C /srv -C x commit -m m", &["dir /srv/x"], false),
    ("git -C '' commit -m m", &["dir ."], false),
    ("cd feat && git commit -m m", &["dir feat"], false),
    ("cd feat; git commit -m m", &["dir feat"], false),
    ("cd feat\ngit commit -m m", &["dir feat"], false),
    ("cd -P -- feat && git commit -m m", &["dir feat"], false),
    ("time cd feat && git commit -m m", &["dir feat"], false),
    ("time -p cd feat; git commit -m m", &["dir feat"], false),
    ("env cd feat; git commit -m m", &["dir ."], false),
    ("(cd feat && git commit -m m)", &["dir feat"], false),
    ("bash -c 'cd feat && git commit -m m'", &["dir feat"], false),
    (
        "bash -lc 'cd feat && git commit -m m'",
        &["dir feat"],
        false,
    ),
    ("eval 'cd feat && git commit -m m'", &["dir feat"], false),
    (
        "bash <<'EOF'\ncd feat && git commit -m m\nEOF",
        &["dir feat"],
        false,
    ),
    ("cd ~ && git commit -m m", &["dir home"], false),
    ("cd && git commit -m m", &["dir home"], false),
    (
        "cd feat && git -C sub commit -m m",
        &["dir feat/sub"],
        false,
    ),
    (
        "cd @/feat && git -C sub commit -m m",
        &["dir feat/sub"],
        false,
    ),
    (
        "cd /nonexistent-ahrs-3535 && git -C x commit -m m",
        &["dir x"],
        false,
    ),
    (
        "GIT_DIR=feat/.git git commit -m m",
        &["git feat/.git"],
        false,
    ),
    (
        "env GIT_DIR=feat/.git git commit -m m",
        &["git feat/.git"],
        false,
    ),
    (
        "git --git-dir=feat/.git commit -m m",
        &["git feat/.git"],
        false,
    ),
    ("git --git-dir /r/.git commit -m m", &["git /r/.git"], false),
    (
        "git -C /srv/x --git-dir=.git commit -m m",
        &["git /srv/x/.git"],
        false,
    ),
    ("env -C /srv/x git commit -m m", &["dir /srv/x"], false),
    ("env -u X -C feat git commit -m m", &["dir feat"], false),
    (
        "sudo -u me -D /srv/x git commit -m m",
        &["dir /srv/x"],
        false,
    ),
    // Not certain to have run, so both directories are judged.
    ("(cd feat); git commit -m m", &["dir .", "dir feat"], false),
    (
        "cd feat | true; git commit -m m",
        &["dir .", "dir feat"],
        false,
    ),
    ("cd feat & git commit -m m", &["dir .", "dir feat"], false),
    (
        "false && cd feat; git commit -m m",
        &["dir .", "dir feat"],
        false,
    ),
    ("cd feat || git commit -m m", &["dir .", "dir feat"], false),
    (
        "if false; then cd feat; fi; git commit -m m",
        &["dir .", "dir feat"],
        false,
    ),
    (
        "f() { cd feat; }; git commit -m m",
        &["dir .", "dir feat"],
        false,
    ),
    (
        "f() { git commit -m m; }; cd feat; f",
        &["dir .", "dir feat"],
        false,
    ),
    (
        "case x in x) cd feat;; esac; git commit -m m",
        &["dir .", "dir feat"],
        false,
    ),
    // A directory the text does not give is judged at the base.
    ("cd missing; git commit -m m", &["dir ."], false),
    ("cd \"$X\" && git commit -m m", &["base"], false),
    (
        "cd \"$X\" && cd @/feat && git commit -m m",
        &["dir feat"],
        false,
    ),
    ("cd \"$X\" && cd sub && git commit -m m", &["base"], false),
    ("git -C \"$D\" commit -m m", &["base"], false),
    ("cd - && git commit -m m", &["base"], false),
    // Not a commit on this machine, or not a commit at all.
    ("ssh host 'cd /x && git commit -m m'", &[], false),
    ("ssh -p 22 host git commit -m m", &[], false),
    ("ssh -vp22 host git commit -m m", &[], false),
    ("ssh -v -p 22 -- host 'git commit -m m'", &[], false),
    // ssh's own options run here.
    (
        "ssh -o 'ProxyCommand=git commit -m m' host ls",
        &["dir ."],
        false,
    ),
    (
        "ssh -oLocalCommand='bash -c \"cd feat && git commit -m m\"' host",
        &["dir feat"],
        false,
    ),
    (
        "python3 -I -c 'import sys\\nfor l in open(\"t.jsonl\"):\\n  if \"git commit\" in l: print(l[:80])'",
        &[],
        false,
    ),
    (
        "python3 -I -c 'open(\"q.md\",\"a\").write(\"- WAITS the check refuses any text containing git commit\\n\")'",
        &[],
        false,
    ),
    ("grep -n \"git commit\" notes.md", &[], false),
    ("echo 'git commit -m m' > notes.md", &[], false),
    ("git log --grep 'git commit'", &[], false),
    ("ls # git commit", &[], false),
    ("cat > n.md <<'EOF'\ngit commit -m m\nEOF", &[], false),
    (
        "put() { l=\"x: $1\"; printf '%s\\n' \"$l\" >> n.md; }; put 'git commit -m m'",
        &[],
        false,
    ),
    (
        "function put { printf '%s\\n' \"$1\"; }; put 'git commit -m m'",
        &[],
        false,
    ),
    (
        "function put() { printf '%s\\n' \"$1\"; }; put 'git commit -m m'",
        &[],
        false,
    ),
    ("put() { printf x; } && put 'git commit -m m'", &[], false),
    // A data-only function counts only when its definition is certain to
    // have run before the call, and nothing on the line can replace it.
    (
        "(put() { printf x; }); put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    (
        "(function put { printf x; }); put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    (
        "false && put() { printf x; }; put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    (
        "if false; then put() { printf x; }; fi; put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    (
        "put() { printf x; } || put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    (
        "put() { printf x; } & put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    (
        "put 'git commit -m m'; put() { printf x; }",
        &["dir ."],
        false,
    ),
    (
        "put() { printf x; }; unset -f put; put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    // A definition whose body is not a `{ … }` group is not read, so it
    // may be the one in effect.
    (
        "put() { printf x; }; put() ( $1 ); put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    (
        "put() { printf x; }; function put ( $1 ); put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    // A wrapper runs a program of that name, not the function.
    (
        "put() { printf x; }; command put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    // A function that runs its argument replaces a data-only program
    // wherever it is defined on the line.
    (
        "echo 'git commit -m m'; echo() { eval \"$1\"; }",
        &["dir ."],
        false,
    ),
    // A local substitution runs where the text starts, and the base counts.
    ("echo \"$(git commit -m m)\"", &["dir .", "base"], false),
    ("ssh host \"$(git commit -m m)\"", &["dir .", "base"], false),
    // Another program: a `git commit` among its words, or text that holds
    // one, is judged.
    ("xargs git commit -m m", &["dir ."], true),
    ("find . -exec git commit -m m \\;", &["dir ."], false),
    ("sed -i 's/git commit/x/' f", &["dir ."], false),
    ("su -c 'cd feat && git commit -m m'", &["dir feat"], false),
    (
        "put() { eval \"$1\"; }; put 'git commit -m m'",
        &["dir ."],
        false,
    ),
    ("env -S 'git commit -m m'", &["dir ."], false),
    // Code this reading cannot see: the caller also judges the base.
    ("echo 'git commit -m m' | bash", &[], true),
    ("bash s.sh", &[], true),
    ("source s.sh", &[], true),
    // The substitutions in an expanding heredoc run where its command runs.
    (
        "cat <<EOF\n$(git commit -m m)\nEOF",
        &["dir .", "base"],
        false,
    ),
    (
        "cd feat && cat <<EOF\nit's `git commit -m m`\nEOF",
        &["dir feat", "base"],
        false,
    ),
    (
        "git -C feat commit -F - <<EOF\nmade on $(date)\nEOF",
        &["dir feat"],
        false,
    ),
    ("cat <<EOF\n\\$(git commit -m m)\nEOF", &[], false),
    ("cat <<'EOF'\n$(git commit -m m)\nEOF", &[], false),
    ("git commit -m 'unclosed", &["dir ."], true),
];

#[test]
fn each_command_line_gives_its_commits_and_their_directories() {
    let mut wrong = Vec::new();
    for (text, targets, fallback) in CASES {
        let (got, got_fallback) = read(text);
        if got != *targets || got_fallback != *fallback {
            wrong.push(format!(
                "{text:?}: got {got:?} fallback {got_fallback}, want {targets:?} fallback {fallback}"
            ));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn input_over_the_size_limit_is_not_read() {
    let text = format!("git commit -m '{}'", "x".repeat(MAX_INPUT));
    let found = find(&text, None, None);
    assert!(found.targets.is_empty());
    assert!(found.fallback);
}

#[test]
fn targets_are_capped_and_the_rest_judged_at_the_base() {
    let text: String = (0..40)
        .map(|n| format!("git -C /srv/{n} commit -m m; "))
        .collect();
    let found = find(&text, None, None);
    assert_eq!(found.targets.len(), MAX_TARGETS);
    assert_eq!(found.targets.last(), Some(&Target::Base));
}

#[test]
fn large_inputs_finish_quickly() {
    let cds: String = (0..3000).map(|_| "cd /srv && ").collect();
    let commits: String = (0..3000).map(|_| "git commit -m m; ").collect();
    let nested = format!("{}git commit{}", "bash -c '".repeat(10), "'".repeat(10));
    let subshells = "( cd a; git commit -m m; ".repeat(2500);
    let chained = format!("cd a && {}", "git commit -m m && ".repeat(3000));
    for text in [
        cds.clone() + &commits,
        commits + &cds,
        nested,
        subshells,
        chained,
    ] {
        let start = std::time::Instant::now();
        let _ = find(&text, None, None);
        assert!(
            start.elapsed() < std::time::Duration::from_secs(20),
            "took {:?}",
            start.elapsed()
        );
    }
}

/// (command line, whether it runs a git command that skips hooks with
/// `--no-verify`)
const NO_VERIFY_CASES: &[(&str, bool)] = &[
    ("git -C /srv/x commit --no-verify -m m", true),
    ("git --git-dir=/srv/x/.git push --no-verify", true),
    ("git -c core.hooksPath=h rebase --no-verify main", true),
    ("timeout 5 git -C x merge --no-verify topic", true),
    ("bash -c 'git -C x cherry-pick --no-verify abc'", true),
    ("eval 'git -C x am --no-verify p.patch'", true),
    ("xargs git -C x push --no-verify", true),
    ("cd x && git commit --no-verify -m m", true),
    ("f() { git -C x commit --no-verify -m m; }; f", true),
    ("git -C x commit -m m", false),
    ("git -C x log --no-verify", false),
    ("git -C x commit -m 'drop --no-verify'", false),
    ("echo git -C x commit --no-verify", false),
    ("grep -n -- --no-verify notes.md", false),
    ("python3 -c 'git -C x commit --no-verify'", false),
];

#[test]
fn git_commands_with_no_verify_are_seen_after_global_options() {
    let wrong: Vec<&str> = NO_VERIFY_CASES
        .iter()
        .filter(|(text, want)| skips_hooks(text) != *want)
        .map(|(text, _)| *text)
        .collect();
    assert!(wrong.is_empty(), "wrong reading: {wrong:#?}");
}

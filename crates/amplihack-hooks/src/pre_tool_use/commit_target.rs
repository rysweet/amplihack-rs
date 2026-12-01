//! Issue #3535: the `git commit` commands a command line runs, and the
//! repository each one runs in.
//!
//! The main-branch check ([`super::git`]) used to refuse any command whose
//! text held `git commit`, and judged it by the branch of the session's own
//! directory. This module reads the command line with the shared tokeniser in
//! [`super::shell`] instead, and returns one [`Target`] for each place a
//! commit can run. It is a pure function of the text, the base directory and
//! the home directory: it reads no environment, and it touches the file
//! system only to ask whether a `cd` target is an existing directory.
//!
//! # What counts as a commit
//!
//! A simple command whose program word (after assignments, reserved words
//! and the wrappers [`shell::WRAPPERS`] lists, so `timeout 5 git commit`
//! counts) is `git` and whose subcommand, after git's global options, is
//! `commit`. Other programs are read by their program word:
//!
//! - `sh`, `bash`, `zsh`, `dash`, `ksh` and `fish` with `-c` (also in a
//!   cluster such as `-lc`): the operand is read again as a command line,
//!   from the directory in effect. With no `-c` and no script, a heredoc of
//!   the shell's own is read again the same way. `eval` reads its arguments
//!   joined with spaces.
//! - `ssh`: the remote command runs on another machine, and no local branch
//!   says where. It is not judged. ssh's own options before the destination
//!   run here (`-o ProxyCommand=…`, `-o LocalCommand=…`), so they are read
//!   as another program's words are, below.
//! - `python`, `node`, `perl` and `ruby`: a commit started from inside them,
//!   for example through Python's `subprocess`, is not judged, in line with
//!   the check's fail-open handling.
//! - The data-only programs ([`shell::DATA_PROGRAMS`]: `echo`, `printf`,
//!   `grep`, git with a data subcommand, …), and a function defined on the
//!   line whose body keeps its arguments as data, when a definition of it
//!   is certain to have run before the call and the call has no assignment
//!   or wrapper before it ([`shell::data_function`]): their arguments are
//!   text and are not judged.
//! - Any other program (`xargs`, `find`, `su`, `docker`, an unknown one): a
//!   later word `git` followed by the subcommand `commit` is a commit, and a
//!   later word holding the text `git commit` is read again as a command
//!   line. When that finds no commit, the word itself is judged as one, as
//!   the check did before.
//!
//! The bodies of the command substitutions the local shell runs (`$(…)` and
//! backticks outside single quotes) are read as command lines wherever they
//! stand, including inside a double-quoted `ssh` argument. They are judged
//! from the directory the text around them starts in, and from the base. In
//! the body of a heredoc whose delimiter is unquoted, the substitutions are
//! judged from the directory in effect at the command that receives it, and
//! from the base.
//!
//! # Where a commit runs
//!
//! Each commit is judged at the directory in effect where it stands. That
//! starts at the base directory and moves with each `cd` (or `pushd`, also
//! after `time`) to a literal path. A `cd` moves it only when it is certain
//! to have run in the same shell every time the commit runs
//! ([`shell::Flow::certain`]): `cd x && git commit`, `cd x; git commit` and
//! `(cd x && git commit)` move it, while `(cd x); git commit`, `cd x | true;
//! git commit`, `false && cd x; git commit` and `if …; then cd x; fi; git
//! commit` do not. A `cd` that is
//! not certain adds its directory: the commit is judged at both. A commit
//! inside a function body is judged at every directory the line reaches.
//!
//! The commit's own options then apply: `env -C`/`--chdir` and
//! `sudo -D`/`--chdir` before `git`, and git's `-C` options in order, each
//! relative to the last. Then `--git-dir` (or a `GIT_DIR=` assignment on the
//! command) names the repository, relative to that directory.
//!
//! A directory the text does not give (`cd "$X"`, `git -C "$dir"`, `cd -`,
//! `popd`, a glob, `~user`) leaves the directory unresolved until a later
//! absolute path replaces it, and an unresolved commit is judged at the base
//! directory ([`Target::Base`]). A `cd` to a literal path that is not an
//! existing directory fails, so it leaves the directory as it was. `~` and a
//! `cd` with no operand use the home directory given.
//!
//! # Fallback
//!
//! [`Finding::fallback`] is set where the line may run a commit that this
//! reading cannot see, and the caller then also judges the base directory
//! when the text holds `git commit`, as the check did before: an incomplete
//! parse; a shell with no `-c` and no heredoc of its own (`echo 'git commit'
//! | bash`, `bash s.sh`); `source`, `.`, `xargs` and `parallel`; a heredoc
//! whose delimiter is unquoted and whose body has a substitution that is
//! not closed; input over [`MAX_INPUT`]; and reaching [`MAX_DEPTH`],
//! [`MAX_REREADS`] or [`MAX_COMMITS`].
//!
//! # Limits
//!
//! - `export GIT_DIR=…` or a bare `GIT_DIR=…;` before the commit is not read;
//!   the commit is judged at its working directory.
//! - A `cd` inside `eval`, `source` or a function call moves the directory
//!   for later commands, and this reading does not follow it.
//! - `CDPATH` is not read.
//! - Remote runners other than `ssh` (`mosh`, `docker exec`, `kubectl exec`)
//!   are judged by the local directory.
//! - A `ProxyCommand` or `LocalCommand` that ssh reads from a configuration
//!   file (`-F`, `~/.ssh/config`) runs here and is not seen.
//! - A word holding `git commit` given to a program this module does not
//!   know (`sed`, `awk`, `tee`) is still judged as a commit.
//!
//! # `--no-verify`
//!
//! The same reading tells the `--no-verify` check (in `super`) whether the
//! line runs a git command that `--no-verify` would let skip git's hooks
//! ([`skips_hooks`]): `git` as a program word, or as a later word of another
//! program, whose subcommand after git's global options is one of
//! [`super::NO_VERIFY_SUBCOMMANDS`] and whose own words include
//! `--no-verify`. So `git -C <dir> commit --no-verify` and `bash -c 'git
//! --git-dir=<dir> push --no-verify'` are seen. The check keeps its text test
//! alongside this reading, so a line it refused before is still refused,
//! including a remote command given to `ssh`.
//!
//! # Scope
//!
//! Each part of this reading answers a requirement of issue #3535 or keeps
//! the check from allowing a commit that its text test used to refuse. A
//! part removed would either drop a requirement or let such a commit
//! through:
//!
//! - `cd`, `pushd`, `git -C`, `--git-dir` and `GIT_DIR`, with the base
//!   directory from the hook input's `cwd`: items 1 and 3 of the issue.
//! - Leaving the remote command of `ssh` unjudged: item 2. Reading ssh's
//!   own options keeps `ssh -o ProxyCommand='git commit …' host`, which
//!   runs here, refused, as the text test refused it.
//! - The program word, `sh -c`, `bash -c`, `eval`, the data-only programs
//!   and the non-shell programs: item 6.
//! - Functions whose bodies keep their arguments as data
//!   ([`shell::data_function`]): item 8, which also needs
//!   [`shell::Flow`] to tell whether a definition is certain to have run
//!   before the call.
//! - [`shell::Flow::certain`] for `cd`: without it, `(cd x); git commit`
//!   and `false && cd x; git commit` would be judged in `x` only, and a
//!   commit into a `main` checkout would be allowed.
//! - The substitutions in the body of a heredoc whose delimiter is
//!   unquoted: without them, `cat <<EOF` around `$(git commit …)` would run
//!   a commit that the reading does not see, where the text test refused
//!   it. A shell's own heredoc is read as its `-c` operand is, so a `cd`
//!   inside `bash <<'EOF'` moves the commit after it (item 1).
//! - [`MAX_INPUT`], [`MAX_DEPTH`], [`MAX_REREADS`], [`MAX_COMMITS`],
//!   [`MAX_CDS`] and [`MAX_TARGETS`]: the reading re-reads text it finds
//!   inside the line and runs `git` once for each target, on every Bash
//!   call. The limits keep that cost bounded for any input. Past each one
//!   the line is judged at the base directory, or by the text test, rather
//!   than allowed.
//!
//! The tmux guard's readings in [`super::shell`] (variables in the
//! subcommand position, item 7) are shared with this module only through
//! the tokeniser and [`shell::Flow`].

use super::shell::{
    self, DATA_PROGRAMS, Flow, GIT_DATA_SUBCOMMANDS, GIT_VALUE_OPTS, SimpleCommand, basename,
    git_subcommand, program_start,
};
use super::tail_follow_guard::substitution_bodies;
use std::path::{Path, PathBuf};

/// Deepest re-read of an embedded command line.
const MAX_DEPTH: usize = 4;

/// Most re-reads of embedded command lines for one check.
const MAX_REREADS: usize = 256;

/// Larger input is not read; it gets the fallback.
pub(super) const MAX_INPUT: usize = 64 * 1024;

/// Most commits read for one check. Each one walks the `cd` commands of its
/// line, so the cap keeps the cost linear in the input.
const MAX_COMMITS: usize = 64;

/// Most `cd` commands followed on one line; a line with more is judged at
/// its starting directories.
const MAX_CDS: usize = 64;

/// Most directories followed at once, and most targets returned. A target
/// beyond this is judged at the base directory, as the check did before.
pub(super) const MAX_TARGETS: usize = 16;

/// Where a commit runs.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) enum Target {
    /// The commit runs in this working directory.
    WorkDir(PathBuf),
    /// The commit uses this git directory (`--git-dir`, `GIT_DIR`).
    GitDir(PathBuf),
    /// The text does not say: the check's base directory.
    Base,
}

/// What [`find`] read from one command line.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Finding {
    /// Each place a commit on the line runs, without repeats.
    pub(super) targets: Vec<Target>,
    /// The line may run a commit this reading cannot see.
    pub(super) fallback: bool,
    /// The line runs a git command that skips git's hooks with
    /// `--no-verify` ([`skips_hooks`]).
    pub(super) no_verify: bool,
}

/// Whether `text` runs a git command whose subcommand is one of
/// [`super::NO_VERIFY_SUBCOMMANDS`] with `--no-verify` among its own words,
/// read as [`find`] reads commits: after git's global options and wrappers,
/// inside `bash -c`, `eval` and the other readings this module makes.
pub(super) fn skips_hooks(text: &str) -> bool {
    find(text, None, None).no_verify
}

/// A directory in effect: a path, or `None` when the text does not give it,
/// which is judged at the base directory.
type Dir = Option<PathBuf>;

/// The commits `text` runs and where each one runs, reading from `base`
/// (`None` when no base directory is known) and with `home` for `~`.
pub(super) fn find(text: &str, base: Option<&Path>, home: Option<&Path>) -> Finding {
    let mut reader = Reader {
        home,
        rereads: MAX_REREADS,
        commits: 0,
        found: Finding::default(),
    };
    if text.len() > MAX_INPUT {
        reader.found.fallback = true;
    } else {
        reader.line(text, &[base.map(Path::to_path_buf)], 0);
    }
    reader.found
}

struct Reader<'a> {
    home: Option<&'a Path>,
    /// Re-reads left.
    rereads: usize,
    /// Commits read so far.
    commits: usize,
    found: Finding,
}

impl Reader<'_> {
    /// Reads one command line that starts in any of `start`.
    fn line(&mut self, text: &str, start: &[Dir], depth: usize) {
        let parsed = shell::tokenise(text);
        if !parsed.complete {
            self.found.fallback = true;
        }
        let cmds = &parsed.commands;
        let flow = Flow::new(cmds);

        // Substitutions the local shell runs, from where the text starts and
        // from the base.
        for body in substitution_bodies(text) {
            let mut dirs = start.to_vec();
            push_dir(&mut dirs, None);
            self.reread(&body, &dirs, depth);
        }

        let cds: Vec<usize> = (0..cmds.len())
            .filter(|&c| !flow.is_header(c) && dir_change(own_words(cmds, &flow, c)).is_some())
            .collect();
        let at = |reader: &Self, c: usize| reader.dirs_at(cmds, &flow, &cds, c, start);

        for (c, cmd) in cmds.iter().enumerate() {
            if flow.is_header(c) {
                continue;
            }
            // An unquoted heredoc delimiter: the shell runs the body's
            // substitutions when the command runs.
            for (n, body) in cmd.heredocs.iter().enumerate() {
                let expands = cmd.heredoc_expands.get(n).copied().unwrap_or(true);
                if !expands || !(body.contains("$(") || body.contains('`')) {
                    continue;
                }
                match heredoc_substitutions(body) {
                    Some(subs) => {
                        let mut dirs = at(self, c);
                        push_dir(&mut dirs, None);
                        for sub in subs {
                            self.reread(&sub, &dirs, depth);
                        }
                    }
                    None => self.found.fallback = true,
                }
            }
            let words = own_words(cmds, &flow, c);
            let p = program_start(words);
            let Some(prog) = words.get(p) else {
                // No program word: assignments only, or a wrapper whose
                // options hold the command (`env -S 'git commit …'`).
                if words.iter().any(|w| of_interest(w)) {
                    let dirs = at(self, c);
                    self.other(words, &dirs, depth);
                }
                continue;
            };
            let before = words.get(..p).unwrap_or_default();
            let args = words.get(p + 1..).unwrap_or_default();
            let name = basename(prog).to_ascii_lowercase();
            if name == "git" && runs_without_hooks(args) {
                self.found.no_verify = true;
            }
            match name.as_str() {
                "git" if git_subcommand(args) == Some("commit") => {
                    let dirs = at(self, c);
                    self.commit(before, args, &dirs);
                }
                "sh" | "bash" | "zsh" | "dash" | "ksh" | "fish" => {
                    let dirs = at(self, c);
                    self.shell(cmd, args, &dirs, depth);
                }
                "eval" => {
                    let dirs = at(self, c);
                    self.reread(&args.join(" "), &dirs, depth);
                }
                "source" | "." => self.found.fallback = true,
                "ssh" => {
                    // The remote command is not judged, but ssh's own
                    // options run here: `-o ProxyCommand=…`.
                    let options = ssh_options(args);
                    if options.iter().any(|w| w.contains("commit")) {
                        let dirs = at(self, c);
                        self.other(options, &dirs, depth);
                    }
                }
                "python" | "python2" | "python3" | "node" | "perl" | "ruby" => {}
                _ if is_python(&name) => {}
                _ => {
                    let data = match shell::data_function(&flow, words, c) {
                        Some(data) => data,
                        None => {
                            DATA_PROGRAMS.contains(&name.as_str())
                                && (name != "git"
                                    || git_subcommand(args)
                                        .is_some_and(|s| GIT_DATA_SUBCOMMANDS.contains(&s)))
                        }
                    };
                    if data {
                        continue;
                    }
                    if matches!(name.as_str(), "xargs" | "parallel") {
                        self.found.fallback = true;
                    }
                    if args.iter().any(|w| of_interest(w)) {
                        let dirs = at(self, c);
                        self.other(args, &dirs, depth);
                    }
                }
            }
        }
    }

    /// A shell: its `-c` operand, or its own heredocs, read again.
    fn shell(&mut self, cmd: &SimpleCommand, args: &[String], dirs: &[Dir], depth: usize) {
        let mut has_c = false;
        let mut i = 0usize;
        let operand = loop {
            let Some(word) = args.get(i) else {
                break None;
            };
            if word == "--" {
                break args.get(i + 1);
            }
            if matches!(word.as_str(), "--rcfile" | "--init-file") {
                i += 2;
                continue;
            }
            if word.starts_with("--") {
                i += 1;
                continue;
            }
            if let Some(flags) = word.strip_prefix('+').filter(|f| !f.is_empty()) {
                i += if flags.ends_with(['o', 'O']) { 2 } else { 1 };
                continue;
            }
            match word.strip_prefix('-') {
                Some("") => break None,
                Some(flags) => {
                    has_c |= flags.contains('c');
                    i += if flags.ends_with(['o', 'O']) { 2 } else { 1 };
                }
                None => break Some(word),
            }
        };
        match (has_c, operand) {
            (true, Some(script)) => self.reread(script, dirs, depth),
            (true, None) => {}
            (false, Some(_)) => self.found.fallback = true,
            (false, None) if cmd.heredocs.is_empty() => self.found.fallback = true,
            (false, None) => {
                for body in &cmd.heredocs {
                    self.reread(body, dirs, depth);
                }
            }
        }
    }

    /// The words after another program's program word.
    fn other(&mut self, args: &[String], dirs: &[Dir], depth: usize) {
        for (k, word) in args.iter().enumerate() {
            let rest = args.get(k + 1..).unwrap_or_default();
            if basename(word) == "git" && runs_without_hooks(rest) {
                self.found.no_verify = true;
            }
            if basename(word) == "git" && git_subcommand(rest) == Some("commit") {
                self.commit(&[], rest, dirs);
            } else if word.contains("git commit") {
                let before = self.commits;
                self.reread(word, dirs, depth);
                if self.commits == before {
                    self.commit(&[], &[], dirs);
                }
            }
        }
    }

    /// One level deeper, within the limits; reaching one sets the fallback.
    fn reread(&mut self, text: &str, dirs: &[Dir], depth: usize) {
        if depth >= MAX_DEPTH || self.rereads == 0 {
            self.found.fallback = true;
            return;
        }
        self.rereads -= 1;
        self.line(text, dirs, depth + 1);
    }

    /// Records a commit whose words before `git` are `before` and whose
    /// arguments after `git` are `args`, run from each of `dirs`.
    fn commit(&mut self, before: &[String], args: &[String], dirs: &[Dir]) {
        self.commits += 1;
        if self.commits > MAX_COMMITS {
            self.found.fallback = true;
            return;
        }
        for dir in dirs {
            let target = self.target(before, args, dir.clone());
            push_target(&mut self.found.targets, target);
        }
    }

    /// Where one commit runs from `dir`.
    fn target(&self, before: &[String], args: &[String], mut dir: Dir) -> Target {
        let mut git_dir: Option<&str> = None;
        // The wrapper whose options are being read: (name, value options).
        let mut wrapper: Option<(&str, &[&str])> = None;
        let mut i = 0usize;
        while let Some(word) = before.get(i) {
            i += 1;
            if let Some(value) = word.strip_prefix("GIT_DIR=") {
                git_dir = Some(value);
                continue;
            }
            let chdir = match wrapper.map(|(name, _)| name) {
                Some("env") => "-C",
                Some("sudo") => "-D",
                _ => "",
            };
            if !chdir.is_empty() {
                if word == chdir || word == "--chdir" {
                    dir = before.get(i).and_then(|v| self.join(&dir, v));
                    i += 1;
                    continue;
                }
                let joined = word
                    .strip_prefix("--chdir=")
                    .or_else(|| word.strip_prefix(chdir).filter(|v| !v.is_empty()));
                if let Some(value) = joined {
                    dir = self.join(&dir, value);
                    continue;
                }
            }
            if wrapper.is_some_and(|(_, opts)| opts.contains(&word.as_str())) {
                i += 1;
                continue;
            }
            if let Some((name, opts, _)) = shell::WRAPPERS
                .iter()
                .find(|(name, _, _)| *name == basename(word))
            {
                wrapper = Some((name, opts));
            }
        }
        let mut i = 0usize;
        while let Some(word) = args.get(i) {
            match word.as_str() {
                "-C" => {
                    dir = match args.get(i + 1) {
                        Some(v) if v.is_empty() => dir,
                        Some(v) => self.join(&dir, v),
                        None => dir,
                    };
                    i += 2;
                    continue;
                }
                "--git-dir" => {
                    git_dir = args.get(i + 1).map(String::as_str);
                    i += 2;
                    continue;
                }
                w if w.starts_with("--git-dir=") => git_dir = w.get("--git-dir=".len()..),
                w if GIT_VALUE_OPTS.contains(&w) => {
                    i += 2;
                    continue;
                }
                w if w.starts_with('-') => {}
                _ => break,
            }
            i += 1;
        }
        match git_dir {
            Some(git_dir) => self
                .join(&dir, git_dir)
                .map_or(Target::Base, Target::GitDir),
            None => dir.map_or(Target::Base, Target::WorkDir),
        }
    }

    /// `operand` resolved against `dir`, or `None` when the text does not
    /// give it.
    fn join(&self, dir: &Dir, operand: &str) -> Dir {
        if operand.is_empty() || operand.contains(['$', '`', '*', '?', '[']) {
            return None;
        }
        let path = if operand == "~" {
            self.home?.to_path_buf()
        } else if let Some(rest) = operand.strip_prefix("~/") {
            self.home?.join(rest)
        } else if operand.starts_with('~') {
            return None;
        } else {
            PathBuf::from(operand)
        };
        if path.is_absolute() {
            Some(path)
        } else {
            dir.as_ref().map(|d| d.join(path))
        }
    }

    /// The directory after the `cd`, `pushd` or `popd` whose words are
    /// `words`, run from `dir`.
    fn after_cd(&self, words: &[String], dir: &Dir) -> Dir {
        let Some(change) = dir_change(words) else {
            return dir.clone();
        };
        let new = match change {
            DirChange::To(operand) => self.join(dir, operand),
            DirChange::Home => self.home.map(Path::to_path_buf),
            DirChange::Unknown => None,
        };
        match new {
            // A `cd` to a directory that does not exist fails.
            Some(path) if !path.is_dir() => dir.clone(),
            new => new,
        }
    }

    /// The directories in effect at command `c` of a line that starts in
    /// `start`.
    fn dirs_at(
        &self,
        cmds: &[SimpleCommand],
        flow: &Flow,
        cds: &[usize],
        c: usize,
        start: &[Dir],
    ) -> Vec<Dir> {
        let mut dirs = start.to_vec();
        if cds.len() > MAX_CDS {
            push_dir(&mut dirs, None);
            return dirs;
        }
        // A function body runs where it is called, so every `cd` counts,
        // before or after it, and none replaces a directory. The same holds
        // when the line's structure could not be followed.
        let anywhere = flow.confused || flow.in_function(c);
        for &i in cds {
            if i == c || (i > c && !anywhere) {
                continue;
            }
            let words = own_words(cmds, flow, i);
            let moved: Vec<Dir> = dirs.iter().map(|d| self.after_cd(words, d)).collect();
            if !anywhere && flow.certain(i, c) {
                dirs.clear();
            }
            for dir in moved {
                push_dir(&mut dirs, dir);
            }
        }
        dirs
    }
}

/// The words of command `c` without its leading keywords.
fn own_words<'a>(cmds: &'a [SimpleCommand], flow: &Flow, c: usize) -> &'a [String] {
    cmds.get(c)
        .and_then(|cmd| cmd.words.get(flow.skip(c)..))
        .unwrap_or_default()
}

/// The bodies of the substitutions (`$(…)` and backticks) in the body of a
/// heredoc whose delimiter is unquoted, or `None` when one is not closed.
/// Quotes do not quote there, and a backslash escapes `$` and the backtick.
fn heredoc_substitutions(body: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = body.chars().collect();
    let mut subs = Vec::new();
    let mut i = 0usize;
    while let Some(&c) = chars.get(i) {
        match c {
            '\\' => i += 1,
            '$' if chars.get(i + 1) == Some(&'(') => {
                let end = shell::subst_close(&chars, i)?;
                subs.push(chars.get(i + 2..end)?.iter().collect());
                i = end;
            }
            '`' => {
                let mut end = i + 1;
                while chars.get(end).is_some_and(|&ch| ch != '`') {
                    end += if chars[end] == '\\' { 2 } else { 1 };
                }
                chars.get(end)?;
                subs.push(chars.get(i + 1..end)?.iter().collect());
                i = end;
            }
            _ => {}
        }
        i += 1;
    }
    Some(subs)
}

/// ssh's own options: the words before its destination. They run on this
/// machine (`-o ProxyCommand=…`, `-o LocalCommand=…`); the words after the
/// destination are the remote command.
fn ssh_options(args: &[String]) -> &[String] {
    /// Options that take a value, from ssh(1).
    const VALUE_FLAGS: &str = "BbcDEeFIiJLlmOoPpQRSWw";
    let mut i = 0usize;
    while let Some(word) = args.get(i) {
        if word == "--" {
            break;
        }
        let Some(flags) = word.strip_prefix('-').filter(|f| !f.is_empty()) else {
            break;
        };
        i += 1;
        // In a cluster such as `-vp 22`, the first flag that takes a value
        // takes the rest of the word, or the next word when none is left.
        if let Some(at) = flags.find(|ch| VALUE_FLAGS.contains(ch))
            && at + 1 == flags.len()
        {
            i += 1;
        }
    }
    args.get(..i).unwrap_or(args)
}

/// Whether the words after `git` run a subcommand from
/// [`super::NO_VERIFY_SUBCOMMANDS`] with `--no-verify` among them.
fn runs_without_hooks(args: &[String]) -> bool {
    git_subcommand(args).is_some_and(|s| super::NO_VERIFY_SUBCOMMANDS.contains(&s))
        && args.iter().any(|w| w == "--no-verify")
}

/// Whether another program's word may lead to a commit or to a git command
/// with `--no-verify`, so that its words are read further.
fn of_interest(word: &str) -> bool {
    word.contains("commit") || word.contains("--no-verify")
}

/// Whether `name` is a versioned Python, such as `python3.12`.
fn is_python(name: &str) -> bool {
    name.strip_prefix("python")
        .is_some_and(|v| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.'))
}

/// How a `cd`, `pushd` or `popd` moves the directory.
enum DirChange<'a> {
    To(&'a str),
    Home,
    Unknown,
}

/// The directory change made by a command whose words are `words`, or
/// `None` when it is not `cd`, `pushd` or `popd` (after assignments,
/// reserved words, `time` with its `-p`, `command` and `builtin`, and no
/// other wrapper: `cd` after `env` or `sudo` runs in another process).
fn dir_change(words: &[String]) -> Option<DirChange<'_>> {
    let mut i = 0usize;
    let mut after_time = false;
    while let Some(word) = words.get(i) {
        let timed = after_time && word == "-p";
        after_time = word == "time";
        if shell::RESERVED.contains(&word.as_str())
            || shell::is_assignment(word)
            || word == "command"
            || word == "builtin"
            || after_time
            || timed
        {
            i += 1;
        } else {
            break;
        }
    }
    let prog = words.get(i)?.as_str();
    if !matches!(prog, "cd" | "pushd" | "popd") {
        return None;
    }
    if prog == "popd" {
        return Some(DirChange::Unknown);
    }
    let mut operands = Vec::new();
    let mut options = true;
    for word in words.get(i + 1..).unwrap_or_default() {
        if options && word == "--" {
            options = false;
        } else if options && matches!(word.as_str(), "-L" | "-P" | "-e" | "-@" | "-LP" | "-PL") {
        } else if options && word.len() > 1 && (word.starts_with('-') || word.starts_with('+')) {
            // `cd -`, `pushd +1` and options not known here.
            return Some(DirChange::Unknown);
        } else {
            operands.push(word.as_str());
        }
    }
    match operands.as_slice() {
        [] if prog == "cd" => Some(DirChange::Home),
        ["-"] => Some(DirChange::Unknown),
        [operand] => Some(DirChange::To(operand)),
        _ => Some(DirChange::Unknown),
    }
}

/// Adds `dir` unless it is there already; past [`MAX_TARGETS`] the base
/// takes the place of the rest.
fn push_dir(dirs: &mut Vec<Dir>, dir: Dir) {
    if dirs.contains(&dir) {
        return;
    }
    if dirs.len() + 1 >= MAX_TARGETS {
        if !dirs.contains(&None) {
            dirs.push(None);
        }
        return;
    }
    dirs.push(dir);
}

/// [`push_dir`] for targets.
fn push_target(targets: &mut Vec<Target>, target: Target) {
    if targets.contains(&target) {
        return;
    }
    if targets.len() + 1 >= MAX_TARGETS {
        if !targets.contains(&Target::Base) {
            targets.push(Target::Base);
        }
        return;
    }
    targets.push(target);
}

#[cfg(test)]
#[path = "tests/commit_target_tests.rs"]
mod tests;

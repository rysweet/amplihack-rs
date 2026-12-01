//! The small shell tokeniser shared by the PreToolUse command guards: the
//! tmux server guard (#1733) and the tail-follow guard (#1794). The
//! auto-drive merge guard (#1551) that also used it was removed in #2340.
//!
//! This is not a shell parser and does not try to be one. It splits a command
//! line into simple commands of unquoted words, finds each command's program
//! word, and keeps the heredoc bodies each command receives so a guard can
//! decide whether they are data or code. Redirections and their targets are
//! kept apart from the words, and `$'…'` escapes are decoded as bash does.
//! Named-fd redirections (`{fd}>file`) are not recognised.
//!
//! Every unquoted `<<` outside a `$(…)` is read as a heredoc, including the
//! shift operator in `(( x = 1 << 2 ))`, `(( n <<= 1 ))` and `$[1<<2]`,
//! which bash reads as arithmetic. The "delimiter" (`2`, `=`) then seldom
//! appears on a line of its own, so the body runs to the end of the input
//! and [`Parsed::complete`] is false: the following lines are not taken as
//! data. When a line equal to the operand does follow, the lines before it
//! are read as the body; the tmux guard lists this among its limits. A
//! `$((…))` that closes on the line of its `<<` does no harm, because the
//! substitution ends before the line does.

use std::collections::HashMap;

/// Programs that run the command after them: `(name, options that take a
/// value, positional arguments before the command)`.
pub(super) const WRAPPERS: &[(&str, &[&str], usize)] = &[
    (
        "env",
        &["-u", "--unset", "-C", "--chdir", "-S", "--split-string"],
        0,
    ),
    ("exec", &["-a"], 0),
    ("command", &[], 0),
    ("nohup", &[], 0),
    ("time", &[], 0),
    ("nice", &["-n", "--adjustment"], 0),
    ("timeout", &["-s", "--signal", "-k", "--kill-after"], 1),
    (
        "sudo",
        &["-u", "-g", "-C", "-D", "-h", "-p", "-r", "-t", "-U"],
        0,
    ),
];

/// Tool names the command guards check, compared case-insensitively: Claude Code's
/// `Bash`, `PowerShell` and `Monitor`, Copilot's `bash` and `powershell`, and
/// Codex's shell tools in case a host skips the Codex normalisation.
///
/// Claude Code's `Monitor` takes a `command` that is a shell command or
/// script, run in the same shell environment as `Bash`, so it is a shell
/// tool; its other form, a WebSocket `ws` with no `command`, is not checked.
/// In Claude Code 2.1.314 the tools that run code and take a `command` are
/// `Bash`, `PowerShell` and `Monitor`. Check this list against each new
/// Claude Code release: a shell tool missing from it skips the guard.
pub(super) const SHELL_TOOLS: &[&str] = &[
    "bash",
    "powershell",
    "monitor",
    "shell",
    "exec_command",
    "shell_command",
];

/// Whether the command guards check a tool named `tool_name`.
pub(super) fn is_shell_tool(tool_name: &str) -> bool {
    SHELL_TOOLS
        .iter()
        .any(|t| t.eq_ignore_ascii_case(tool_name))
}

/// Shell reserved words that can precede a command's program word.
pub(super) const RESERVED: &[&str] = &[
    "!", "{", "}", "if", "then", "elif", "else", "while", "until", "do",
];

/// A control operator between two simple commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Op {
    /// `;`
    Semi,
    /// A newline that ends a command.
    Newline,
    /// `&`, which runs the list before it in the background.
    Background,
    /// `&&`
    And,
    /// `||`
    Or,
    /// `|`
    Pipe,
    /// `|&`
    PipeAll,
    /// `(`
    Open,
    /// `)`
    Close,
}

/// One simple command: its unquoted words, its redirections, the heredoc
/// bodies it receives and the pipeline it belongs to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct SimpleCommand {
    /// The control operators between the previous command and this one, in
    /// text order, including those of the empty commands the tokeniser
    /// drops (`a && b` gives `b` the list `[And]`, and `(a) || b` gives `b`
    /// `[Close, Or]`). Empty for the first command unless text such as `(`
    /// comes before it.
    pub(super) ops: Vec<Op>,
    pub(super) words: Vec<String>,
    /// Redirection operators and their target words (`>`, `/dev/null`,
    /// `>&`, `1`), in order. An fd number before the operator (`2>`) is
    /// dropped. None of these is ever in `words`.
    pub(super) redirects: Vec<String>,
    /// Bodies of the heredocs whose `<<` appeared in this command, in order.
    pub(super) heredocs: Vec<String>,
    /// For each body in `heredocs`, whether its delimiter was unquoted, so
    /// the shell expands `$(…)` and backticks inside it.
    pub(super) heredoc_expands: Vec<bool>,
    /// Commands joined by a lone `|` (or `|&`) share an index, also when
    /// newlines, comments or blank lines follow the `|`; every other
    /// separator starts a new one.
    pub(super) pipeline: usize,
}

/// The result of tokenising a command line.
#[derive(Debug, Default)]
pub(super) struct Parsed {
    pub(super) commands: Vec<SimpleCommand>,
    /// False when the text has an unclosed quote, `$'…'`, `$(…)` or
    /// backtick, a `<<` with no delimiter, a heredoc whose delimiter line
    /// never appears, or a redirection with no target: the words are a
    /// guess.
    pub(super) complete: bool,
}

/// The words from the program being run onward: reserved words, `VAR=value`
/// assignments and [`WRAPPERS`] (with their options) are skipped.
pub(super) fn program(words: &[String]) -> Option<&[String]> {
    let mut i = 0;
    while i < words.len() {
        let w = words[i].as_str();
        if RESERVED.contains(&w) || is_assignment(w) {
            i += 1;
            continue;
        }
        let Some((_, value_opts, positionals)) =
            WRAPPERS.iter().find(|(name, _, _)| *name == basename(w))
        else {
            return Some(&words[i..]);
        };
        i += 1;
        let mut skip = *positionals;
        while i < words.len() {
            let w = words[i].as_str();
            if value_opts.contains(&w) {
                i += 2;
            } else if w.starts_with('-') || is_assignment(w) {
                i += 1;
            } else if skip > 0 {
                skip -= 1;
                i += 1;
            } else {
                break;
            }
        }
    }
    None
}

/// Programs whose arguments are data: a tmux command or a `git commit` in
/// them is text, as long as no stage of the command line evaluates text as
/// code.
pub(super) const DATA_PROGRAMS: &[&str] = &[
    "git", "gh", "echo", "printf", "grep", "egrep", "fgrep", "rg", "cat", "head", "tail", "wc",
    "jq", "test", "[", "true", ":",
];

/// Programs that run text, or another command, as code.
pub(super) const SHELL_EVALUATORS: &[&str] = &[
    "sh", "bash", "zsh", "dash", "ksh", "fish", "eval", "source", ".", "xargs", "nohup", "exec",
    "parallel", "watch", "script", "su", "sudo", "ssh", "docker", "kubectl", "find", "tmux",
    "setsid", "python", "python3", "node", "perl", "ruby",
];

/// The only git subcommands whose arguments are data. None of them runs shell
/// text given as an argument. A git command with any other subcommand is not
/// data-only (`fetch`, `pull`, `push`, `ls-remote` and `archive` take
/// `--upload-pack`, `--receive-pack` or `--exec`; `grep -O` runs a pager).
/// This list fails closed: a subcommand missing from it only loses the
/// exemption.
pub(super) const GIT_DATA_SUBCOMMANDS: &[&str] = &[
    "add", "commit", "diff", "log", "notes", "show", "stash", "status", "tag",
];

/// git subcommands that run their arguments as a command, or store shell text
/// for a later git command on the same line to run (`rebase -x`,
/// `bisect run`, `submodule foreach`, `difftool --extcmd`,
/// `config alias.x '!…'`, `clone -c core.pager=…`, …). Any of them makes the
/// whole line an evaluator. Shell text in a single argument of any other
/// non-data subcommand is already judged as a script, so this list is not
/// meant to grow with every option that runs a program.
pub(super) const GIT_COMMAND_RUNNERS: &[&str] = &[
    "config",
    "clone",
    "rebase",
    "bisect",
    "submodule",
    "difftool",
    "mergetool",
    "filter-branch",
    "for-each-repo",
];

/// git global options that take a separate value.
pub(super) const GIT_VALUE_OPTS: &[&str] = &[
    "-C",
    "-c",
    "--git-dir",
    "--work-tree",
    "--namespace",
    "--config-env",
    "--super-prefix",
];

/// The index of the program word in `words` (or `words.len()` if none).
pub(super) fn program_start(words: &[String]) -> usize {
    words.len() - program(words).map_or(0, <[String]>::len)
}

/// Whether the command runs text, or another command, as code.
pub(super) fn is_evaluator(cmd: &SimpleCommand) -> bool {
    words_evaluate(&cmd.words)
}

/// [`is_evaluator`] for a command's words.
pub(super) fn words_evaluate(words: &[String]) -> bool {
    let start = program_start(words);
    let named = words
        .iter()
        .take(start.saturating_add(1))
        .any(|w| SHELL_EVALUATORS.contains(&basename(w).to_ascii_lowercase().as_str()));
    let env_split = words.first().is_some_and(|w| basename(w) == "env")
        && words
            .iter()
            .any(|w| w.starts_with("-S") || w.starts_with("--split-string"));
    let prog = words.get(start).map(|w| basename(w));
    let git_runner =
        prog == Some("git") && git_runs_commands(words.get(start + 1..).unwrap_or_default());
    let gh_alias = prog == Some("gh") && words.get(start + 1).is_some_and(|w| w == "alias");
    // `GIT_EXTERNAL_DIFF=…`, `GIT_SSH_COMMAND=…` and the like run their value.
    let assigned =
        matches!(prog, Some("git" | "gh")) && words.iter().take(start).any(|w| is_assignment(w));
    named || env_split || git_runner || gh_alias || assigned
}

/// git's subcommand: the first word after git's global options.
pub(super) fn git_subcommand(args: &[String]) -> Option<&str> {
    let mut i = 0usize;
    while let Some(word) = args.get(i) {
        if GIT_VALUE_OPTS.contains(&word.as_str()) {
            i = i.saturating_add(2);
        } else if word.starts_with('-') {
            i += 1;
        } else {
            return Some(word);
        }
    }
    None
}

/// Whether the arguments after `git` name one of [`GIT_COMMAND_RUNNERS`]
/// as the subcommand.
pub(super) fn git_runs_commands(args: &[String]) -> bool {
    git_subcommand(args).is_some_and(|s| GIT_COMMAND_RUNNERS.contains(&s))
}

/// Shell-quotes each argument and joins them with spaces.
pub(super) fn join_argv(args: &[&str]) -> String {
    let safe = |c: char| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c);
    args.iter()
        .map(|a| {
            if !a.is_empty() && a.chars().all(safe) {
                (*a).to_string()
            } else {
                format!("'{}'", a.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
            && !name.starts_with(|c: char| c.is_ascii_digit())
    })
}

pub(super) fn basename(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

/// Splits `text` into simple commands, each a list of unquoted words.
///
/// Commands end at `;`, `&`, `|`, `(`, `)` and newlines outside quotes; the
/// `&` of a redirection (`2>&1`, `&>`) does not end one, and a newline with
/// no command before it (as after `a |`) ends nothing. Quotes are removed
/// from words, and backslashes as the shell removes them: inside double
/// quotes only before `$`, a backtick, `"`, `\` or a newline. `$'…'` escapes
/// are decoded.
/// Comments and redirections are dropped, and heredoc bodies are skipped:
/// they are data, never a command's words.
/// `$(…)` and backticks stay inside the word they appear in, including a
/// `$(…)` inside double quotes, whose own quotes do not end the string.
#[cfg(test)]
pub(super) fn commands(text: &str) -> Vec<Vec<String>> {
    parse(text)
        .into_iter()
        .map(|c| c.words)
        .filter(|w| !w.is_empty())
        .collect()
}

/// [`commands`] with each command's heredoc bodies and pipeline index.
#[cfg(test)]
pub(super) fn parse(text: &str) -> Vec<SimpleCommand> {
    tokenise(text).commands
}

/// Parsed commands and whether the text was well formed.
pub(super) fn tokenise(text: &str) -> Parsed {
    let chars: Vec<char> = text.chars().collect();
    let mut out = vec![SimpleCommand::default()];
    let mut pipeline = 0usize;
    let mut complete = true;
    let mut word = String::new();
    let mut in_word = false;
    // Pending heredocs on this line: (delimiter, strip tabs, expands, owner).
    let mut heredocs: Vec<(String, bool, bool, usize)> = Vec::new();
    // An unquoted redirection operator is waiting for its target word.
    let mut target = false;
    // The index of the second `&` of a `&&`, which records no operator of
    // its own.
    let mut and_second: Option<usize> = None;
    let mut i = 0;
    fn end_word(
        word: &mut String,
        in_word: &mut bool,
        target: &mut bool,
        out: &mut [SimpleCommand],
    ) {
        if std::mem::take(in_word)
            && let Some(last) = out.last_mut()
        {
            let word = std::mem::take(word);
            if std::mem::take(target) {
                last.redirects.push(word);
            } else {
                last.words.push(word);
            }
        }
    }
    // A redirection still waiting for its target when its command ends.
    fn end_command(target: &mut bool, complete: &mut bool) {
        if std::mem::take(target) {
            *complete = false;
        }
    }
    // Records the operator that started the newest command.
    fn push_op(out: &mut [SimpleCommand], op: Op) {
        if let Some(last) = out.last_mut() {
            last.ops.push(op);
        }
    }
    let new_command = |out: &mut Vec<SimpleCommand>, pipeline: usize| {
        out.push(SimpleCommand {
            pipeline,
            ..SimpleCommand::default()
        });
    };
    while i < chars.len() {
        let c = chars[i];
        match c {
            '\'' => {
                in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    word.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    complete = false;
                }
            }
            '$' if chars.get(i + 1) == Some(&'\'') => {
                // `$'…'` (ANSI-C quoting): `\'` inside is an escaped quote,
                // not the end of the string (bash manual, ANSI-C Quoting).
                in_word = true;
                let close = ansi_c_close(&chars, i + 1);
                complete &= close.is_some();
                let end = close.unwrap_or(chars.len().saturating_sub(1));
                word.push_str(&ansi_c_decode(chars.get(i + 2..end).unwrap_or_default()));
                i = end;
            }
            '"' => {
                in_word = true;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    if chars[i] == '$' && chars.get(i + 1) == Some(&'(') {
                        // `"$(…)"`: quotes inside the substitution are its
                        // own, not the end of this string (bash manual,
                        // Command Substitution).
                        let close = subst_close(&chars, i);
                        complete &= close.is_some();
                        let end = close.unwrap_or(chars.len() - 1);
                        word.extend(&chars[i..=end]);
                        i = end + 1;
                        continue;
                    }
                    // Inside double quotes a backslash is removed only
                    // before `$`, a backtick, `"`, `\` or a newline; before
                    // anything else it stays (bash manual, Double Quotes),
                    // so `"ls\nkill-server"` keeps its `\n` for printf.
                    if chars[i] == '\\'
                        && chars
                            .get(i + 1)
                            .is_some_and(|n| matches!(n, '$' | '`' | '"' | '\\' | '\n'))
                    {
                        i += 1;
                    }
                    word.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    complete = false;
                }
            }
            '\\' => {
                // A backslash-newline is removed before the line is split
                // into words, so it neither starts nor ends a word: `a | \`
                // and a blank line still leave the pipeline open.
                if let Some(&next) = chars.get(i + 1) {
                    if next != '\n' {
                        in_word = true;
                        word.push(next);
                    }
                    i += 1;
                } else {
                    in_word = true;
                }
            }
            '$' if chars.get(i + 1) == Some(&'(') => {
                in_word = true;
                let close = subst_close(&chars, i);
                complete &= close.is_some();
                let end = close.unwrap_or(chars.len() - 1);
                word.extend(&chars[i..=end]);
                i = end;
            }
            '`' => {
                in_word = true;
                word.push(c);
                i += 1;
                while i < chars.len() && chars[i] != '`' {
                    word.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    complete = false;
                }
                word.push('`');
            }
            '#' if !in_word => {
                while i + 1 < chars.len() && chars[i + 1] != '\n' {
                    i += 1;
                }
            }
            '<' if chars.get(i + 1) == Some(&'<') && chars.get(i + 2) == Some(&'<') => {
                // A here-string: its word follows as an ordinary word.
                end_word(&mut word, &mut in_word, &mut target, &mut out);
                i += 2;
            }
            '<' if chars.get(i + 1) == Some(&'<') => {
                // `<<WORD` / `<<-WORD`: remember the delimiter and the
                // command it belongs to; the body is read at the end of
                // this line.
                end_word(&mut word, &mut in_word, &mut target, &mut out);
                let expands = !delim_quoted(&chars, i);
                let (delim, strip_tabs) = heredoc_delim(&chars, &mut i);
                if delim.is_empty() {
                    complete = false;
                }
                heredocs.push((delim, strip_tabs, expands, out.len() - 1));
                continue;
            }
            '&' if chars.get(i + 1) == Some(&'>') => {
                // `&>` / `&>>`: stdout and stderr to the target word.
                end_word(&mut word, &mut in_word, &mut target, &mut out);
                i += 1;
                if chars.get(i + 1) == Some(&'>') {
                    i += 1;
                }
                complete &= !target;
                target = true;
            }
            '<' | '>' if chars.get(i + 1) != Some(&'(') => {
                // `[n]<`, `[n]>`, `>>`, `>|`, `<>`, `>&`, `<&`. `<(` and `>(`
                // (process substitution) fall through to the default arm.
                // A word of digits right before the operator is its fd.
                let fd = !target
                    && in_word
                    && !word.is_empty()
                    && word.chars().all(|d| d.is_ascii_digit());
                if fd {
                    word.clear();
                    in_word = false;
                } else {
                    end_word(&mut word, &mut in_word, &mut target, &mut out);
                }
                let second: &[char] = if c == '>' {
                    &['>', '|', '&']
                } else {
                    &['>', '&']
                };
                if chars.get(i + 1).is_some_and(|n| second.contains(n)) {
                    i += 1;
                }
                complete &= !target;
                target = true;
            }
            '\n' => {
                end_word(&mut word, &mut in_word, &mut target, &mut out);
                // A newline ends the command in progress only when there is
                // one. When nothing has been read since the last separator
                // (no word, no redirection, no heredoc of its own), the next
                // line continues what that separator began. After a lone `|`
                // or `|&` that keeps the next command in the same pipeline,
                // as POSIX's `pipe_sequence '|' linebreak command` and bash
                // do, through comments and blank lines. After any other
                // separator the empty command already has a pipeline of its
                // own, so nothing changes.
                let owner = out.len() - 1;
                let empty = !target
                    && out[owner].words.is_empty()
                    && out[owner].redirects.is_empty()
                    && !heredocs.iter().any(|h| h.3 == owner);
                if !empty {
                    end_command(&mut target, &mut complete);
                    pipeline += 1;
                    new_command(&mut out, pipeline);
                    push_op(&mut out, Op::Newline);
                }
                let pending = std::mem::take(&mut heredocs);
                let specs = pending.iter().map(|(d, s, _, _)| (d.clone(), *s)).collect();
                let (bodies, terminated) = read_heredoc_bodies(&chars, &mut i, specs);
                // A body that reached the end of the input without its
                // delimiter line may have taken commands the shell runs.
                complete &= terminated;
                for ((_, _, expands, owner), body) in pending.into_iter().zip(bodies) {
                    if let Some(cmd) = out.get_mut(owner) {
                        cmd.heredocs.push(body);
                        cmd.heredoc_expands.push(expands);
                    }
                }
            }
            '|' if chars.get(i + 1) != Some(&'|') => {
                // A lone `|` (or `|&`) joins the next command to this
                // pipeline.
                end_word(&mut word, &mut in_word, &mut target, &mut out);
                end_command(&mut target, &mut complete);
                let op = if chars.get(i + 1) == Some(&'&') {
                    i += 1;
                    Op::PipeAll
                } else {
                    Op::Pipe
                };
                new_command(&mut out, pipeline);
                push_op(&mut out, op);
            }
            '|' => {
                end_word(&mut word, &mut in_word, &mut target, &mut out);
                end_command(&mut target, &mut complete);
                i += 1;
                pipeline += 1;
                new_command(&mut out, pipeline);
                push_op(&mut out, Op::Or);
            }
            ';' | '&' | '(' | ')' => {
                end_word(&mut word, &mut in_word, &mut target, &mut out);
                end_command(&mut target, &mut complete);
                pipeline += 1;
                new_command(&mut out, pipeline);
                let op = match c {
                    ';' => Some(Op::Semi),
                    '(' => Some(Op::Open),
                    ')' => Some(Op::Close),
                    _ if and_second == Some(i) => None,
                    _ if chars.get(i + 1) == Some(&'&') => {
                        and_second = Some(i + 1);
                        Some(Op::And)
                    }
                    _ => Some(Op::Background),
                };
                if let Some(op) = op {
                    push_op(&mut out, op);
                }
            }
            c if c.is_whitespace() => end_word(&mut word, &mut in_word, &mut target, &mut out),
            _ => {
                in_word = true;
                word.push(c);
            }
        }
        i += 1;
    }
    end_word(&mut word, &mut in_word, &mut target, &mut out);
    end_command(&mut target, &mut complete);
    // A heredoc whose line never ended has no body and no delimiter line.
    if !heredocs.is_empty() {
        complete = false;
    }
    for (_, _, expands, owner) in heredocs {
        if let Some(cmd) = out.get_mut(owner) {
            cmd.heredocs.push(String::new());
            cmd.heredoc_expands.push(expands);
        }
    }
    // The operators of a command that is dropped belong to the next one
    // that is kept.
    let mut carried: Vec<Op> = Vec::new();
    for cmd in &mut out {
        if cmd.words.is_empty() && cmd.heredocs.is_empty() {
            carried.append(&mut cmd.ops);
        } else if !carried.is_empty() {
            carried.append(&mut cmd.ops);
            cmd.ops = std::mem::take(&mut carried);
        }
    }
    out.retain(|c| !c.words.is_empty() || !c.heredocs.is_empty());
    Parsed {
        commands: out,
        complete,
    }
}

/// The index of the `)` closing the `$(` at `start`, or `None` when it is
/// unclosed. Everything inside is data to the tokeniser; the scan only keeps
/// quoted text and heredoc bodies from ending it early, so a `)` or `"` in a
/// commit message body does not close the substitution.
///
/// Iterative, with an explicit stack of open substitutions and double-quoted
/// strings, so deeply nested input cannot overflow the thread's stack.
pub(super) fn subst_close(chars: &[char], start: usize) -> Option<usize> {
    enum Frame {
        Subst {
            depth: usize,
            heredocs: Vec<(String, bool)>,
        },
        Quote,
    }
    let mut stack = vec![Frame::Subst {
        depth: 0,
        heredocs: Vec::new(),
    }];
    let mut i = start + 1;
    while i < chars.len() {
        let c = chars[i];
        match stack.last_mut() {
            None => return None,
            Some(Frame::Quote) => match c {
                '"' => {
                    stack.pop();
                }
                '\\' => i += 1,
                '$' if chars.get(i + 1) == Some(&'(') => stack.push(Frame::Subst {
                    depth: 0,
                    heredocs: Vec::new(),
                }),
                _ => {}
            },
            Some(Frame::Subst { depth, heredocs }) => match c {
                '(' => *depth += 1,
                ')' => {
                    *depth = depth.saturating_sub(1);
                    if *depth == 0 {
                        stack.pop();
                        if stack.is_empty() {
                            return Some(i);
                        }
                    }
                }
                '\\' => i += 1,
                '$' if chars.get(i + 1) == Some(&'\'') => {
                    i = ansi_c_close(chars, i + 1)?;
                }
                '\'' => {
                    i += 1;
                    while i < chars.len() && chars[i] != '\'' {
                        i += 1;
                    }
                }
                '"' => stack.push(Frame::Quote),
                '<' if chars.get(i + 1) == Some(&'<') && chars.get(i + 2) == Some(&'<') => i += 2,
                '<' if chars.get(i + 1) == Some(&'<') => {
                    heredocs.push(heredoc_delim(chars, &mut i));
                    continue;
                }
                '\n' => skip_heredoc_bodies(chars, &mut i, std::mem::take(heredocs)),
                _ => {}
            },
        }
        i += 1;
    }
    None
}

/// The index of the `'` closing the `$'…'` string whose opening `'` is at
/// `open`, or `None` when it is unclosed. A backslash escapes the next
/// character, so `\'` does not close it.
pub(super) fn ansi_c_close(chars: &[char], open: usize) -> Option<usize> {
    let mut i = open + 1;
    while i < chars.len() {
        match chars[i] {
            '\\' => i += 1,
            '\'' => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Decodes the body of a `$'…'` string as bash does: the single-character
/// escapes, `\xHH`, octal `\NNN`, `\uHHHH`, `\UHHHHHHHH` and `\cX`. An
/// unknown escape keeps its backslash, and a code point that is not a `char`
/// becomes U+FFFD.
pub(super) fn ansi_c_decode(body: &[char]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while let Some(&c) = body.get(i) {
        i += 1;
        if c != '\\' {
            out.push(c);
            continue;
        }
        let Some(&e) = body.get(i) else {
            out.push('\\');
            break;
        };
        i += 1;
        let simple = match e {
            'a' => Some('\u{7}'),
            'b' => Some('\u{8}'),
            'e' | 'E' => Some('\u{1b}'),
            'f' => Some('\u{c}'),
            'n' => Some('\n'),
            'r' => Some('\r'),
            't' => Some('\t'),
            'v' => Some('\u{b}'),
            '\\' | '\'' | '"' | '?' => Some(e),
            _ => None,
        };
        if let Some(decoded) = simple {
            out.push(decoded);
            continue;
        }
        let code = match e {
            'x' => radix_digits(body, &mut i, 16, 2),
            'u' => radix_digits(body, &mut i, 16, 4),
            'U' => radix_digits(body, &mut i, 16, 8),
            '0'..='7' => {
                i -= 1;
                radix_digits(body, &mut i, 8, 3)
            }
            'c' => body.get(i).map(|&x| {
                i += 1;
                u32::from(x) & 0x1f
            }),
            _ => None,
        };
        match code {
            Some(code) => out.push(char::from_u32(code).unwrap_or('\u{fffd}')),
            None => {
                out.push('\\');
                out.push(e);
            }
        }
    }
    out
}

/// Reads up to `max` digits in `radix` from `body[*i..]`, or `None` when
/// there are none.
fn radix_digits(body: &[char], i: &mut usize, radix: u32, max: usize) -> Option<u32> {
    let mut value: Option<u32> = None;
    for _ in 0..max {
        let Some(d) = body.get(*i).and_then(|c| c.to_digit(radix)) else {
            break;
        };
        value = Some(value.unwrap_or(0).saturating_mul(radix).saturating_add(d));
        *i += 1;
    }
    value
}

/// Whether the delimiter of the `<<` at `at` is quoted or escaped, which
/// stops the shell expanding the body.
fn delim_quoted(chars: &[char], at: usize) -> bool {
    let mut i = at + 2;
    if chars.get(i) == Some(&'-') {
        i += 1;
    }
    while chars.get(i).is_some_and(|c| *c == ' ' || *c == '\t') {
        i += 1;
    }
    chars
        .get(i..)
        .unwrap_or_default()
        .iter()
        .take_while(|d| !d.is_whitespace() && !";&|()<>".contains(**d))
        .any(|d| "'\"\\".contains(*d))
}

/// Reads the delimiter of the `<<WORD` / `<<-WORD` at `*i`, leaving `*i` just
/// past it. Returns the delimiter (quotes removed) and whether `-` strips tabs.
pub(super) fn heredoc_delim(chars: &[char], i: &mut usize) -> (String, bool) {
    *i += 2;
    let strip_tabs = chars.get(*i) == Some(&'-');
    if strip_tabs {
        *i += 1;
    }
    while chars.get(*i).is_some_and(|c| *c == ' ' || *c == '\t') {
        *i += 1;
    }
    let mut delim = String::new();
    while let Some(&d) = chars.get(*i) {
        if d.is_whitespace() || ";&|()<>".contains(d) {
            break;
        }
        if !"'\"\\".contains(d) {
            delim.push(d);
        }
        *i += 1;
    }
    (delim, strip_tabs)
}

/// With `*i` at a newline, skips the bodies of `heredocs` in order, leaving
/// `*i` at the newline that ends the last delimiter line. An unterminated
/// body runs to the end of the input, so a `$(…)` holding one is unclosed.
pub(super) fn skip_heredoc_bodies(chars: &[char], i: &mut usize, heredocs: Vec<(String, bool)>) {
    read_heredoc_bodies(chars, i, heredocs);
}

/// [`skip_heredoc_bodies`], returning each body (lines joined by `\n`, with
/// leading tabs stripped for `<<-`) and whether every body ended at its
/// delimiter line. An unterminated body runs to the end of the input, as
/// bash reads it (with a warning).
pub(super) fn read_heredoc_bodies(
    chars: &[char],
    i: &mut usize,
    heredocs: Vec<(String, bool)>,
) -> (Vec<String>, bool) {
    let mut bodies = Vec::with_capacity(heredocs.len());
    let mut terminated = true;
    for (delim, strip_tabs) in heredocs {
        let mut body: Vec<String> = Vec::new();
        let mut found = false;
        loop {
            let start = *i + 1;
            if start >= chars.len() {
                break;
            }
            let stop = (start..chars.len())
                .find(|&j| chars[j] == '\n')
                .unwrap_or(chars.len());
            let line: String = chars[start..stop].iter().collect();
            *i = stop;
            let line = if strip_tabs {
                line.trim_start_matches('\t').to_string()
            } else {
                line
            };
            if line == delim {
                found = true;
                break;
            }
            body.push(line);
        }
        terminated &= found;
        bodies.push(body.join("\n"));
    }
    (bodies, terminated)
}

/// The variable and word list of a `for NAME in WORDS` (or `select`) loop.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LoopVar {
    pub(super) name: String,
    /// The words after `in`, or `None` when there is no `in` (the loop
    /// reads `"$@"`).
    pub(super) values: Option<Vec<String>>,
}

/// What opened a frame of [`Flow`].
#[derive(Debug, Clone, PartialEq, Eq)]
enum FrameKind {
    Subshell,
    Group,
    /// The body of `NAME() { …; }` or `function NAME { …; }`.
    Function(String),
    /// The condition or one branch of an `if`.
    If,
    /// The condition of a `while` or `until` loop.
    Loop,
    /// The header of a `for` or `select` loop.
    ForHeader(Option<LoopVar>),
    /// A loop body, after `do`, with the `for` variable when there is one.
    Body(Option<LoopVar>),
}

#[derive(Debug, Clone)]
struct Frame {
    kind: FrameKind,
}

#[derive(Debug, Clone, Default)]
struct Node {
    /// Where the command stands.
    place: Place,
    /// Index into [`Flow`]'s operators of the first operator before it.
    first_op: usize,
    /// Leading words that are keywords (`then`, `do`, `{`, …), not words of
    /// the command.
    skip: usize,
    /// A loop header or a function's name: nothing runs.
    header: bool,
}

/// Where a command, or a function definition, stands in the line's
/// structure.
#[derive(Debug, Clone, Default)]
struct Place {
    /// The frames it is inside, outermost first.
    frames: Vec<usize>,
    /// Nothing in its frame before it can stop it running: it follows `;`,
    /// a newline, `&` or `(`, or it is the first command of its frame.
    fresh: bool,
    /// It follows `|` or `|&`.
    piped: bool,
}

/// The definitions of one function name on the line.
#[derive(Debug, Clone)]
struct Function {
    /// Each definition: the command that makes it (`NAME` before `() {`, or
    /// the command that opens `function NAME {`) and where it stands.
    defs: Vec<(usize, Place)>,
    /// Whether every body keeps its arguments as data ([`data_function`]).
    data: bool,
}

/// Programs that can define, remove or replace a function in the shell that
/// runs them. A line that runs one keeps no function's arguments as data
/// ([`Flow::redefines`]).
const REDEFINERS: &[&str] = &[
    "eval", "source", ".", "unset", "alias", "unalias", "trap", "builtin", "enable",
];

/// The control structure of one command line, read from each simple
/// command's [`SimpleCommand::ops`] and its leading reserved words:
/// subshells, `{ …; }` groups, function bodies, `if` branches, loops and the
/// and-or lists that join commands. The command guards use it to tell
/// whether one command, such as a `cd` or an assignment, is certain to have
/// run in the same shell before another ([`Flow::certain`]).
///
/// It is not a parser. Where the structure cannot be followed (a `case`, a
/// `coproc`, or a closing keyword or bracket with nothing open to close),
/// [`Flow::confused`] is set and no command is certain to run before another.
#[derive(Debug, Default)]
pub(super) struct Flow {
    nodes: Vec<Node>,
    /// Every operator other than `(` and `)`, in text order, with the number
    /// of frames open where it stands.
    ops: Vec<(Op, usize)>,
    frames: Vec<Frame>,
    /// Each function defined on the line.
    functions: HashMap<String, Function>,
    /// How many definitions [`Flow::functions`] records.
    definitions: usize,
    /// The last command read was `function NAME` with nothing after the
    /// name, so the next command should open its body.
    function_header: bool,
    /// The line may define, remove or replace a function in a way this
    /// reading does not follow: a command runs one of [`REDEFINERS`], or a
    /// definition's body is not a `{ …; }` group that opens on the same line
    /// (`NAME() ( … )`, `NAME() if …; fi`, `function NAME ( … )`, or `()`
    /// and `{` on separate lines).
    redefines: bool,
    pub(super) confused: bool,
}

/// Most frames open at once. Deeper nesting is not followed: the line counts
/// as one whose structure could not be followed, which keeps the cost of
/// reading it linear in its length.
const MAX_NESTING: usize = 64;

impl Flow {
    pub(super) fn new(cmds: &[SimpleCommand]) -> Self {
        let mut flow = Flow::default();
        let mut stack: Vec<usize> = Vec::new();
        for (c, cmd) in cmds.iter().enumerate() {
            let first_op = flow.ops.len();
            let mut last_op = None;
            for &op in &cmd.ops {
                last_op = Some(op);
                match op {
                    Op::Open => flow.open(&mut stack, FrameKind::Subshell),
                    Op::Close => {
                        flow.close(&mut stack, |k| *k == FrameKind::Subshell);
                    }
                    _ => flow.ops.push((op, stack.len())),
                }
            }
            let fresh = matches!(
                last_op,
                None | Some(Op::Semi | Op::Newline | Op::Background | Op::Open)
            );
            let piped = matches!(last_op, Some(Op::Pipe | Op::PipeAll));
            let definitions = flow.definitions;
            let after_header = std::mem::take(&mut flow.function_header);
            let (skip, header, opened) = flow.keywords(cmds, c, &mut stack, fresh, piped);
            flow.redefines |= runs_redefiner(cmd.words.get(skip..).unwrap_or_default());
            // `()` is only ever a function definition. One that was not
            // recorded has a body this reading does not follow.
            let parens = cmd.ops.windows(2).any(|w| w == [Op::Open, Op::Close]);
            if (parens || after_header) && flow.definitions == definitions {
                flow.redefines = true;
            }
            flow.nodes.push(Node {
                place: Place {
                    frames: stack.clone(),
                    fresh: fresh || opened,
                    piped,
                },
                first_op,
                skip,
                header,
            });
        }
        // Frames still open at the end are not a reason for doubt: the
        // operators after the last command (a closing `)`) are dropped with
        // the empty command that held them, and no command follows to judge.
        flow.read_functions(cmds);
        flow
    }

    /// Records a definition of `name` made by command `at`, standing at
    /// `place`.
    fn define(&mut self, name: String, at: usize, place: Place) {
        self.definitions += 1;
        self.functions
            .entry(name)
            .or_insert_with(|| Function {
                defs: Vec::new(),
                data: true,
            })
            .defs
            .push((at, place));
    }

    /// Marks each function whose body is not data-only: each body command
    /// is read once.
    fn read_functions(&mut self, cmds: &[SimpleCommand]) {
        if self.functions.is_empty() {
            return;
        }
        let mut functions = std::mem::take(&mut self.functions);
        for (c, node) in self.nodes.iter().enumerate() {
            let names: Vec<&String> = node
                .place
                .frames
                .iter()
                .filter_map(|&f| match self.frames.get(f).map(|frame| &frame.kind) {
                    Some(FrameKind::Function(name)) => Some(name),
                    _ => None,
                })
                .collect();
            if names.is_empty() {
                continue;
            }
            // The keywords are skipped, so the command that opens a
            // `function NAME { …` body is read as its first body command.
            let data = cmds
                .get(c)
                .is_some_and(|cmd| data_body_command(cmd, node.skip));
            if !data {
                for name in names {
                    if let Some(function) = functions.get_mut(name) {
                        function.data = false;
                    }
                }
            }
        }
        self.functions = functions;
    }

    fn open(&mut self, stack: &mut Vec<usize>, kind: FrameKind) {
        if stack.len() >= MAX_NESTING {
            self.confused = true;
            return;
        }
        stack.push(self.frames.len());
        self.frames.push(Frame { kind });
    }

    fn close(&mut self, stack: &mut Vec<usize>, matches: impl Fn(&FrameKind) -> bool) -> bool {
        match stack.last().and_then(|&f| self.frames.get(f)) {
            Some(frame) if matches(&frame.kind) => {
                stack.pop();
                true
            }
            _ => {
                self.confused = true;
                false
            }
        }
    }

    /// Reads the leading keywords of command `c`, opening and closing
    /// frames, and records the functions it defines. `fresh` and `piped`
    /// say where the command stands before its keywords ([`Place`]).
    /// Returns how many words the keywords take, whether the command is a
    /// header that runs nothing, and whether a keyword opened a frame.
    fn keywords(
        &mut self,
        cmds: &[SimpleCommand],
        c: usize,
        stack: &mut Vec<usize>,
        fresh: bool,
        piped: bool,
    ) -> (usize, bool, bool) {
        let words = &cmds[c].words;
        let mut k = 0usize;
        let mut opened = false;
        while let Some(word) = words.get(k) {
            match word.as_str() {
                "!" => {}
                "{" => {
                    let kind = match self.function_name(cmds, c, k) {
                        Some(name) => FrameKind::Function(name),
                        None => FrameKind::Group,
                    };
                    self.open(stack, kind);
                    opened = true;
                }
                "}" => {
                    self.close(stack, |k| {
                        matches!(k, FrameKind::Group | FrameKind::Function(_))
                    });
                }
                "if" => {
                    self.open(stack, FrameKind::If);
                    opened = true;
                }
                "while" | "until" => {
                    self.open(stack, FrameKind::Loop);
                    opened = true;
                }
                "then" | "elif" | "else" => {
                    if self.close(stack, |k| *k == FrameKind::If) {
                        self.open(stack, FrameKind::If);
                        opened = true;
                    }
                }
                "do" => {
                    let var = match stack.last().and_then(|&f| self.frames.get(f)) {
                        Some(Frame {
                            kind: FrameKind::ForHeader(var),
                            ..
                        }) => Some(var.clone()),
                        Some(Frame {
                            kind: FrameKind::Loop,
                            ..
                        }) => Some(None),
                        _ => None,
                    };
                    match var {
                        Some(var) => {
                            stack.pop();
                            self.open(stack, FrameKind::Body(var));
                            opened = true;
                        }
                        None => self.confused = true,
                    }
                }
                "fi" => {
                    self.close(stack, |k| *k == FrameKind::If);
                }
                "done" => {
                    self.close(stack, |k| matches!(k, FrameKind::Body(_)));
                }
                "for" | "select" => {
                    let var = loop_var(words.get(k + 1..).unwrap_or_default());
                    self.open(stack, FrameKind::ForHeader(var));
                    return (words.len(), true, true);
                }
                "function" => match (words.get(k + 1), words.get(k + 2)) {
                    (Some(name), Some(brace)) if brace == "{" => {
                        let place = Place {
                            frames: stack.clone(),
                            fresh: fresh || opened,
                            piped,
                        };
                        self.define(name.clone(), c, place);
                        self.open(stack, FrameKind::Function(name.clone()));
                        opened = true;
                        k += 3;
                        continue;
                    }
                    (Some(_), None) => {
                        self.function_header = true;
                        return (words.len(), true, opened);
                    }
                    _ => {
                        self.confused = true;
                        return (k, false, opened);
                    }
                },
                "case" | "esac" | "coproc" => {
                    self.confused = true;
                    return (k, false, opened);
                }
                _ => break,
            }
            k += 1;
        }
        (k, false, opened)
    }

    /// The function name when the `{` at word `k` of command `c` opens a
    /// function body: `k` is 0, the operators before it are exactly `(` and
    /// `)`, and the command before is `NAME` or `function NAME`. That
    /// command is then marked as a header, and recorded as the definition.
    fn function_name(&mut self, cmds: &[SimpleCommand], c: usize, k: usize) -> Option<String> {
        if k != 0 || cmds[c].ops != [Op::Open, Op::Close] {
            return None;
        }
        let prev = c.checked_sub(1)?;
        let node = self.nodes.get(prev)?;
        let all = cmds[prev].words.as_slice();
        // `function NAME` is a header whose keywords take every word.
        let name = match (all.get(node.skip..).unwrap_or_default(), all) {
            ([name], _) if name != "function" => name,
            ([], [.., function, name]) if function == "function" => name,
            _ => return None,
        };
        if name.contains(['$', '`', '=', '/']) {
            return None;
        }
        let name = name.clone();
        let place = node.place.clone();
        if let Some(node) = self.nodes.get_mut(prev) {
            node.header = true;
        }
        self.define(name.clone(), prev, place);
        Some(name)
    }

    /// Leading keyword words of command `c`, which are not its own words.
    pub(super) fn skip(&self, c: usize) -> usize {
        self.nodes.get(c).map_or(0, |n| n.skip)
    }

    /// Whether command `c` is a loop header or a function's name, which
    /// runs nothing.
    pub(super) fn is_header(&self, c: usize) -> bool {
        self.nodes.get(c).is_some_and(|n| n.header)
    }

    /// Whether command `c` is inside a function body, which runs where the
    /// function is called rather than where it is written.
    pub(super) fn in_function(&self, c: usize) -> bool {
        self.frames_of(c)
            .any(|f| matches!(f.kind, FrameKind::Function(_)))
    }

    /// The `for` variables whose loop body command `c` is inside.
    pub(super) fn loop_vars(&self, c: usize) -> impl Iterator<Item = &LoopVar> {
        self.frames_of(c).filter_map(|f| match &f.kind {
            FrameKind::Body(Some(var)) => Some(var),
            _ => None,
        })
    }

    fn frames_of(&self, c: usize) -> impl Iterator<Item = &Frame> {
        self.nodes
            .get(c)
            .map(|n| n.place.frames.as_slice())
            .unwrap_or_default()
            .iter()
            .filter_map(|&f| self.frames.get(f))
    }

    /// Whether command `i` is certain to have run, in the shell that runs
    /// command `j`, every time `j` runs. That needs all of these:
    ///
    /// - the structure could be followed ([`Flow::confused`] is false);
    /// - `i` comes before `j`, and every frame `i` is in still encloses `j`
    ///   (so `(cd x); …`, `if …; then cd x; fi; …` and a function body do
    ///   not count for a command outside them);
    /// - `i` is not a stage of a pipeline with several stages;
    /// - either every operator between them, in `i`'s frame, is `&&`, or
    ///   nothing before `i` in its frame can stop it running and the and-or
    ///   list holding `i` ends with `;` or a newline, not `&`.
    pub(super) fn certain(&self, i: usize, j: usize) -> bool {
        self.nodes
            .get(i)
            .is_some_and(|a| self.certain_from(&a.place, i, j))
    }

    /// [`Flow::certain`] for something made by command `i` that stands at
    /// `a`, such as a function definition, whose place can differ from the
    /// place of command `i`'s own words.
    fn certain_from(&self, a: &Place, i: usize, j: usize) -> bool {
        if self.confused || i >= j {
            return false;
        }
        let Some(b) = self.nodes.get(j) else {
            return false;
        };
        if a.piped || !b.place.frames.starts_with(&a.frames) {
            return false;
        }
        let depth = a.frames.len();
        let start = self.nodes.get(i + 1).map_or(self.ops.len(), |n| n.first_op);
        let end = self.nodes.get(j + 1).map_or(self.ops.len(), |n| n.first_op);
        let mut first = true;
        let mut all_and = true;
        for &(op, d) in self.ops.get(start..end).unwrap_or_default() {
            if d != depth {
                continue;
            }
            if first && matches!(op, Op::Pipe | Op::PipeAll) {
                return false;
            }
            first = false;
            match op {
                Op::Semi | Op::Newline => return a.fresh,
                Op::Background => return false,
                Op::And => {}
                _ => all_and = false,
            }
        }
        !first && all_and
    }
}

/// The variable and words of a `for` or `select` header, from the words
/// after the keyword.
fn loop_var(words: &[String]) -> Option<LoopVar> {
    let name = words.first()?;
    if name.is_empty()
        || name.starts_with(|c: char| c.is_ascii_digit())
        || !name.chars().all(|c| c == '_' || c.is_ascii_alphanumeric())
    {
        return None;
    }
    let values = (words.get(1).map(String::as_str) == Some("in"))
        .then(|| words.get(2..).unwrap_or_default().to_vec());
    Some(LoopVar {
        name: name.clone(),
        values,
    })
}

/// Whether command `at`, whose words are `words`, calls a function defined
/// on the line that keeps its arguments as data. The program word names the
/// function.
///
/// - `Some(false)` when any definition of the function on the line has a
///   body that is not data-only, wherever it stands: a body that runs an
///   argument (`eval "$1"`, `bash -c "$1"`, `"$1"` as a program word) may
///   be the one in effect, also for a program such as `echo` that is
///   otherwise data-only.
/// - `Some(true)` when every definition of the function on the line has a
///   body of nothing but assignments (also through `local`) and data-only
///   commands ([`DATA_PROGRAMS`], git only with a subcommand in
///   [`GIT_DATA_SUBCOMMANDS`], `printf` without `-v`), with no wrapper, no
///   `$(…)` or backtick, no evaluator and no expanding heredoc that
///   substitutes; one of them is certain to have run before the call
///   ([`Flow::certain`]), so `(f() { …; }); f x`, `false && f() { …; }; f
///   x` and a definition inside an `if` branch do not count; and only
///   reserved words stand before the program word.
/// - `None` otherwise: the function is not defined on the line, no
///   definition is certain to have run before the call, the line may
///   replace a function in a way this reading does not follow
///   ([`Flow::redefines`]), an assignment stands before the call (its value
///   goes into the environment of what the body runs, as in
///   `GIT_EDITOR=… f`), a wrapper runs a
///   program of that name instead (`command f`, `env f`), or the line's
///   structure could not be followed. The caller then judges the call as
///   before.
pub(super) fn data_function(flow: &Flow, words: &[String], at: usize) -> Option<bool> {
    if flow.confused {
        return None;
    }
    let start = program_start(words);
    let function = flow.functions.get(words.get(start)?)?;
    if !function.data {
        return Some(false);
    }
    let plain = words
        .get(..start)
        .unwrap_or_default()
        .iter()
        .all(|w| RESERVED.contains(&w.as_str()));
    if flow.redefines || !plain {
        return None;
    }
    function
        .defs
        .iter()
        .any(|(def, place)| flow.certain_from(place, *def, at))
        .then_some(true)
}

/// Whether a command whose words (after keywords) are `words` runs one of
/// [`REDEFINERS`] as its program (also after a wrapper such as `command`).
fn runs_redefiner(words: &[String]) -> bool {
    words
        .get(program_start(words))
        .is_some_and(|w| REDEFINERS.contains(&w.as_str()))
}

/// One command of a function body that keeps its arguments as data.
fn data_body_command(cmd: &SimpleCommand, skip: usize) -> bool {
    let words = cmd.words.get(skip..).unwrap_or_default();
    if words.is_empty() {
        return true;
    }
    if words.iter().any(|w| w.contains("$(") || w.contains('`')) {
        return false;
    }
    let substitutes = cmd
        .heredocs
        .iter()
        .zip(&cmd.heredoc_expands)
        .any(|(body, expands)| *expands && (body.contains("$(") || body.contains('`')));
    if substitutes || words_evaluate(words) {
        return false;
    }
    let start = program_start(words);
    let before = words.get(..start).unwrap_or_default();
    if before
        .iter()
        .any(|w| !RESERVED.contains(&w.as_str()) && !is_assignment(w))
    {
        return false;
    }
    let Some(prog) = words.get(start) else {
        return true;
    };
    let name = basename(prog).to_ascii_lowercase();
    let args = words.get(start + 1..).unwrap_or_default();
    match name.as_str() {
        "local" => args.iter().all(|a| {
            is_assignment(a)
                || (!a.is_empty() && a.chars().all(|c| c == '_' || c.is_ascii_alphanumeric()))
        }),
        "printf" => !args.iter().any(|a| a.starts_with("-v")),
        "git" => git_subcommand(args).is_some_and(|s| GIT_DATA_SUBCOMMANDS.contains(&s)),
        other => DATA_PROGRAMS.contains(&other),
    }
}

#[cfg(test)]
#[path = "tests/shell_tests.rs"]
mod tests;

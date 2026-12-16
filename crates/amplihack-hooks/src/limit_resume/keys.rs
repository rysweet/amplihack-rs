//! The keys `limit-resume` sends to a stopped session's tmux pane (issue
//! #2085, D6-D9), and the check that the pane is that session's own
//! terminal (issue #2695).
//!
//! Every resume has four steps, [`RESUME_KEYS`]: Escape (closes the limit menu or
//! timed wait), C-u (clears the input line), `continue` (sent literally, with
//! fixed affinity warning text when required) and
//! Enter. C-u deletes any text the user typed and did not submit: only a
//! submitted prompt counts as moving on, so an unsent draft does not stop
//! the resume (D8). Whether these keys end a real Claude Code timed wait,
//! and whether Escape alone clears the line, is checked in #2215. Each is one `tmux send-keys` run with a fixed argv, no shell and
//! null stdio, ended by its exit status. No digit and no slash command can
//! be expressed.
//!
//! The pane comes from one of two places (issue #3104). When `$TMUX` is set
//! and `$TMUX_PANE` is `%` and up to nine digits ([`Pane::parse`]), that is
//! the pane, and a pane that fails the proof is refused, never replaced.
//! When the environment names no pane, the hook walks its own ancestry once
//! to the terminal its session holds and runs one read-only
//! `tmux list-panes -a` ([`list_panes_argv`]); the single pane on that
//! terminal ([`pane_on_tty`]) is the pane. Either way the pane is used only
//! when [`check_pane_held`] proves it is the terminal of this hook's own
//! session, by the same proof and with the same refusal words. The listing
//! is matched in memory and dropped; no pane id or tty from it is logged.
//!
//! The ownership proof does not treat the hook's parent as Claude Code.
//! Claude Code runs the hook command through a process of its own, which
//! has a pipe on its standard input and a process group of its own (#3156),
//! so a check that read `/proc/<parent>/fd/0` and compared it with
//! `#{pane_tty}` could never match, and neither could a check that the
//! parent's group is the terminal's foreground group. Instead
//! [`tty_ancestor`] walks up the hook's own ancestry to the nearest process
//! whose standard input is a terminal, the holder, and the pane must be
//! that terminal and the holder must be its foreground process group (S3).
//! [`PaneCheck::Ready`] carries the holder's pid, and the check before each
//! key asks again whether that same process is still in the foreground. Both
//! of the old predicates, [`same_tty`] and [`ProcStat::foreground`], are
//! kept; only the process they are applied to changed.
//!
//! Every refusal names itself with one of [`UNVERIFIED_REASONS`], a closed
//! set of fixed words, so no `/proc`, tmux or environment text can reach the
//! log. The pane id never reaches a log either: only [`Pane::log_tag`] does.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::os::unix::fs::MetadataExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

/// A key the hook may send.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// `Escape`: leaves the limit menu or the timed wait.
    Escape,
    /// `C-u`: clears whatever is on the input line, an unsent draft included.
    ClearLine,
    /// `continue`, sent with `-l` so tmux types it as text.
    LiteralContinue,
    LiteralCrossing,
    LiteralUnresolved,
    /// `Enter`: submits the line.
    Enter,
    /// `Up`: moves a menu's cursor one option up (issue #3850).
    Up,
    /// `Down`: moves a menu's cursor one option down (issue #3852).
    Down,
}

/// What a resume sends, in order.
///
/// Escape and C-u must stay first. A commit released after a key failed
/// (issue #3104) lets another hook type the whole sequence again, and these
/// two clear whatever a partial earlier run left on the input line.
pub const RESUME_KEYS: [Key; 4] = [
    Key::Escape,
    Key::ClearLine,
    Key::LiteralContinue,
    Key::Enter,
];

/// Hash prefix length of a pane's log tag.
const TAG_CHARS: usize = 12;
/// Longest pane id: `%` and nine digits.
const MAX_PANE_DIGITS: usize = 9;
/// Longest accepted `#{pane_tty}` output, without its newline.
const MAX_TTY_BYTES: usize = 256;
/// Longest `tmux list-panes` output the pane lookup reads. A listing past
/// it is refused whole, never cut and matched.
const MAX_LISTING_BYTES: usize = 64 * 1024;

/// A tmux pane id (`%N`). Built only by [`Pane::parse`] and, for a pane
/// found on the session's terminal, by the crate's own `Pane::listed`.
/// `Debug` shows the log tag; there is no `Display`, so the id is never
/// formatted by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Pane(String);

/// Whether `id` is a pane id as a whole: `%` and 1 to 9 digits, nothing
/// else. The only statement of the rule: [`Pane::parse`] and `Pane::listed`
/// admit an id by it, and [`check_pane_with`] and [`find_pane_with`] apply
/// it again before any tmux call, so an id can never be an option such as
/// `-t` or carry a separator. One rule, so the uses cannot drift apart.
pub(crate) fn valid_pane_id(id: &str) -> bool {
    id.strip_prefix('%').is_some_and(|d| {
        !d.is_empty() && d.len() <= MAX_PANE_DIGITS && d.bytes().all(|b| b.is_ascii_digit())
    })
}

impl Pane {
    /// `$TMUX` and `$TMUX_PANE` to a pane: `$TMUX` set and non-empty (an
    /// inherited `$TMUX_PANE` alone is not a pane, D6), and `$TMUX_PANE`
    /// exactly `^%[0-9]{1,9}$`, by the one `valid_pane_id` rule.
    pub fn parse(tmux: Option<&str>, tmux_pane: Option<&str>) -> Option<Self> {
        tmux.filter(|t| !t.is_empty())?;
        let id = tmux_pane?;
        valid_pane_id(id).then(|| Self(id.to_string()))
    }

    /// A pane id read from tmux's own pane listing, by the one
    /// `valid_pane_id` rule. Private to the crate: only [`pane_on_tty`]
    /// builds a pane this way, and the pane is then proved like any other.
    pub(crate) fn listed(id: &str) -> Option<Self> {
        valid_pane_id(id).then(|| Self(id.to_string()))
    }

    /// The pane id, `%N`, for tmux's `-t`.
    pub fn id(&self) -> &str {
        &self.0
    }

    /// The first 12 hex digits of a SHA-256 of the id: what logs show. It is a
    /// correlation aid, not a secret: the salt is a fixed constant and the pane-id
    /// space is small, so the tag is enumerable by design. It keeps raw ids and
    /// tty paths out of the log; it does not hide them from someone who holds it.
    pub fn log_tag(&self) -> String {
        let mut h = Sha256::new();
        h.update(b"amplihack-limit-resume-pane-v1\0");
        h.update(self.0.as_bytes());
        let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
        hex[..TAG_CHARS].to_string()
    }
}

/// Issue #3852: the key that names a session's tmux pane across a copy to
/// a new conversation id, from the hook's own `$TMUX` and `$TMUX_PANE`:
/// SHA-256 of the server part of `$TMUX` (its socket and process id, not
/// the client's session index) and the pane id, as 64 lowercase hex
/// digits. `None` when [`Pane::parse`] finds no pane in them. Same pane on
/// the same server, same key; the id itself is never written.
pub fn copy_link(tmux: Option<&str>, tmux_pane: Option<&str>) -> Option<String> {
    let pane = Pane::parse(tmux, tmux_pane)?;
    let tmux = tmux.unwrap_or_default();
    let server = tmux.rsplit_once(',').map_or(tmux, |(server, _)| server);
    let mut h = Sha256::new();
    h.update(b"amplihack-limit-resume-copy-v1\0");
    h.update(server.as_bytes());
    h.update(b"\0");
    h.update(pane.0.as_bytes());
    Some(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

impl std::fmt::Debug for Pane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("Pane").field(&self.log_tag()).finish()
    }
}

/// The `tmux` argv that sends `key` to `pane`. Each key is one run.
pub fn argv(pane: &Pane, key: Key) -> Vec<String> {
    let mut a = vec![
        "send-keys".to_string(),
        "-t".to_string(),
        pane.id().to_string(),
    ];
    match key {
        Key::Escape => a.push("Escape".into()),
        Key::ClearLine => a.push("C-u".into()),
        Key::LiteralContinue => a.extend(["-l".to_string(), "continue".to_string()]),
        Key::LiteralCrossing | Key::LiteralUnresolved => {
            let affinity = if key == Key::LiteralCrossing {
                amplihack_utils::organisation_affinity::Affinity::Crossing
            } else {
                amplihack_utils::organisation_affinity::Affinity::Unresolved
            };
            a.extend([
                "-l".to_string(),
                format!("{} Continue.", affinity.warning().unwrap_or_default()),
            ]);
        }
        Key::Enter => a.push("Enter".into()),
        Key::Up => a.push("Up".into()),
        Key::Down => a.push("Down".into()),
    }
    a
}

/// The `tmux` argv that prints `pane`'s tty.
pub fn pane_tty_argv(pane: &Pane) -> Vec<String> {
    vec![
        "display-message".to_string(),
        "-p".to_string(),
        "-t".to_string(),
        pane.id().to_string(),
        "#{pane_tty}".to_string(),
    ]
}

/// The `tmux` argv that lists every pane of the server with its tty, one
/// `<pane id> <tty>` line each. Read-only: it names no target and sends
/// nothing.
pub fn list_panes_argv() -> Vec<String> {
    ["list-panes", "-a", "-F", "#{pane_id} #{pane_tty}"]
        .into_iter()
        .map(str::to_string)
        .collect()
}

/// Runs `program` with [`argv`] for `key`, without a shell and with null
/// stdio. A non-zero exit, or a program that cannot start, is an error.
/// The environment is inherited, so `$TMUX` selects the server.
pub fn send_with(program: &OsStr, pane: &Pane, key: Key) -> io::Result<()> {
    let status = Command::new(program)
        .args(argv(pane, key))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(match status.code() {
            Some(code) => format!("tmux send-keys exited with status {code}"),
            None => "tmux send-keys was stopped by a signal".to_string(),
        }))
    }
}

/// What `tmux`, found on `PATH`, prints for `argv`, run without a shell;
/// an error when it cannot start or exits non-zero. The pane watch's runs
/// (issue #3850) go through here, so every program the hook starts is
/// started from this file.
pub(crate) fn tmux_output(argv: &[String]) -> io::Result<Vec<u8>> {
    let out = Command::new("tmux")
        .args(argv)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(io::Error::other("tmux exited with a failure status"))
    }
}

/// [`send_with`] for `tmux`, found on `PATH`.
pub fn tmux_send(pane: &Pane, key: Key) -> io::Result<()> {
    send_with(OsStr::new("tmux"), pane, key)
}

/// `pane`'s tty as tmux prints it, newline included; an error when tmux
/// cannot be run or exits non-zero.
fn pane_tty(pane: &Pane) -> io::Result<Vec<u8>> {
    let out = Command::new("tmux")
        .args(pane_tty_argv(pane))
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    if out.status.success() {
        Ok(out.stdout)
    } else {
        Err(io::Error::other("tmux display-message failed"))
    }
}

/// What `tmux list-panes` prints for every pane of the server `$TMUX`
/// names (the default server when it is unset), read once through a pipe
/// and never past [`MAX_LISTING_BYTES`]. No shell, null stdin and stderr,
/// and the inherited environment. An error when tmux cannot be run, prints
/// more than the cap, or exits non-zero.
fn list_panes() -> io::Result<Vec<u8>> {
    let mut child = Command::new("tmux")
        .args(list_panes_argv())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut out = Vec::new();
    // The pipe is dropped at the end of this statement, before the wait, so
    // a tmux still writing past the cap gets EPIPE instead of blocking.
    let read = match child.stdout.take() {
        Some(pipe) => pipe
            .take(MAX_LISTING_BYTES as u64 + 1)
            .read_to_end(&mut out),
        None => Err(io::Error::other("tmux list-panes gave no output pipe")),
    };
    let status = child.wait()?;
    read?;
    if out.len() > MAX_LISTING_BYTES {
        return Err(io::Error::other(
            "tmux list-panes printed more than the pane lookup reads",
        ));
    }
    if !status.success() {
        return Err(io::Error::other("tmux list-panes failed"));
    }
    Ok(out)
}

/// One `<pane id> <tty>` line of a pane listing, or `None` when it is not
/// exactly that: one ASCII space, an id by the one `valid_pane_id` rule,
/// and a tty of 1 to [`MAX_TTY_BYTES`] bytes with no ASCII whitespace.
fn listing_line(line: &[u8]) -> Option<(&str, &[u8])> {
    let mut parts = line.split(|b| *b == b' ');
    let (id, tty) = (parts.next()?, parts.next()?);
    if parts.next().is_some() {
        return None;
    }
    let id = std::str::from_utf8(id)
        .ok()
        .filter(|id| valid_pane_id(id))?;
    let tty_ok =
        !tty.is_empty() && tty.len() <= MAX_TTY_BYTES && !tty.iter().any(u8::is_ascii_whitespace);
    tty_ok.then_some((id, tty))
}

/// The single pane `listing` (what [`list_panes_argv`] prints) shows on
/// `holder_tty`, the terminal the hook's own ancestry holds.
///
/// The listing is untrusted and read strictly: at most
/// [`MAX_LISTING_BYTES`], one trailing newline stripped, and every line
/// `<id> <tty>` as `listing_line` states it. One line that is not, an empty
/// line or a carriage return included, makes the whole listing malformed,
/// and so does one id shown on two different ttys. Identical lines count as
/// one pane, since `-a` lists a window once for each session it is linked
/// to. A line matches when [`same_tty`] holds. `None` unless `holder_tty`
/// is a terminal path and exactly one pane id matches; nothing from the
/// listing is kept but that id.
pub fn pane_on_tty(listing: &[u8], holder_tty: &Path) -> Option<Pane> {
    if listing.len() > MAX_LISTING_BYTES || !is_terminal_path(holder_tty) {
        return None;
    }
    // An empty body is one empty line, which `listing_line` refuses.
    let body = listing.strip_suffix(b"\n").unwrap_or(listing);
    let mut panes: BTreeMap<&str, &[u8]> = BTreeMap::new();
    for line in body.split(|b| *b == b'\n') {
        let (id, tty) = listing_line(line)?;
        if panes.insert(id, tty).is_some_and(|seen| seen != tty) {
            return None;
        }
    }
    let mut matching = panes
        .iter()
        .filter(|(_, tty)| same_tty(tty, holder_tty))
        .map(|(id, _)| *id);
    let id = matching.next()?;
    if matching.next().is_some() {
        return None;
    }
    Pane::listed(id)
}

/// The `/proc/<pid>/stat` fields the pane check needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcStat {
    /// The parent process.
    pub ppid: i32,
    /// The process group.
    pub pgrp: i32,
    /// The foreground process group of the controlling terminal, or -1.
    pub tpgid: i32,
}

/// The one foreground rule: a process's group is its terminal's foreground
/// process group. `tpgid` is -1 for a process with no controlling terminal,
/// so such a process is never foreground. Both [`ProcStat`], which
/// [`foreground_now`] reads, and [`ProcEntry`], which the pane check reads,
/// state the rule through this, so the two cannot drift apart.
const fn is_foreground(pgrp: i32, tpgid: i32) -> bool {
    tpgid > 0 && pgrp == tpgid
}

impl ProcStat {
    /// The process's group is its terminal's foreground group.
    pub fn foreground(&self) -> bool {
        is_foreground(self.pgrp, self.tpgid)
    }
}

/// Parses `/proc/<pid>/stat`. The command name may hold spaces and `)`, so
/// the fields are read after the last `)`: state, ppid, pgrp, session,
/// tty_nr, tpgid. `None` for anything else.
pub fn parse_stat(text: &str) -> Option<ProcStat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    if close < open {
        return None;
    }
    let mut f = text[close + 1..].split_ascii_whitespace();
    let _state = f.next()?;
    let ppid: i32 = f.next()?.parse().ok()?;
    let pgrp: i32 = f.next()?.parse().ok()?;
    let _session: i32 = f.next()?.parse().ok()?;
    let _tty_nr: i64 = f.next()?.parse().ok()?;
    let tpgid: i32 = f.next()?.parse().ok()?;
    Some(ProcStat { ppid, pgrp, tpgid })
}

/// Whether tmux's `#{pane_tty}` output names `stdin_target`, the file the
/// terminal's holder has on its stdin: at most 256 bytes and one trailing
/// newline, an absolute path under `/dev/` without `..`, and the same path.
pub fn same_tty(pane_tty_output: &[u8], stdin_target: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let raw = pane_tty_output
        .strip_suffix(b"\n")
        .unwrap_or(pane_tty_output);
    if raw.is_empty() || raw.len() > MAX_TTY_BYTES || raw.iter().any(|b| b.is_ascii_whitespace()) {
        return false;
    }
    let tty = Path::new(OsStr::from_bytes(raw));
    let plain = tty
        .components()
        .all(|c| !matches!(c, std::path::Component::ParentDir));
    plain && tty.starts_with("/dev/") && tty == stdin_target
}

/// Whether `pid` is in its terminal's foreground process group now: one
/// read of `/proc/<pid>/stat`. A suspended (Ctrl-Z) or vanished process,
/// or any read or parse failure, is `false`.
pub fn foreground_now(pid: u32) -> bool {
    std::fs::read_to_string(Path::new("/proc").join(pid.to_string()).join("stat"))
        .is_ok_and(|stat| parse_stat(&stat).is_some_and(|s| s.foreground()))
}

/// The process's start time, in clock ticks after boot: field 22 of
/// `/proc/<pid>/stat`, read after the last `)` as [`parse_stat`] reads.
/// With the process id it names one process for as long as the host runs,
/// as a reused id has a later start. `None` for anything else.
pub fn parse_start_time(text: &str) -> Option<u64> {
    let close = text.rfind(')')?;
    // Fields 3 (state) to 22 (starttime) follow the command name.
    text[close + 1..]
        .split_ascii_whitespace()
        .nth(19)?
        .parse()
        .ok()
}

/// Issue #3852: `[process id, start time]` of this process's parent and
/// each process above it, nearest first, up to [`MAX_ANCESTRY`] of them.
/// The Claude Code process holding the pane is among them for every hook
/// it runs ([`check_pane_owned`] finds it on this same chain), and keeps
/// the same pair across a copy to a new conversation id; another `claude`
/// started later in the pane does not. A `/proc` entry that cannot be read
/// ends the list.
pub fn lineage() -> Vec<[u64; 2]> {
    let mut out = Vec::new();
    let mut pid = std::os::unix::process::parent_id();
    while pid > 1 && out.len() < MAX_ANCESTRY {
        let Ok(stat) =
            std::fs::read_to_string(Path::new("/proc").join(pid.to_string()).join("stat"))
        else {
            break;
        };
        let (Some(s), Some(born)) = (parse_stat(&stat), parse_start_time(&stat)) else {
            break;
        };
        out.push([u64::from(pid), born]);
        match u32::try_from(s.ppid) {
            Ok(p) => pid = p,
            Err(_) => break,
        }
    }
    out
}

/// The hook's own ancestry is walked no further than this (issue #2695).
/// A session's launcher sits one or two processes above Claude Code; a
/// chain longer than this is malformed, not a session.
pub const MAX_ANCESTRY: usize = 16;

/// No ancestor of the hook, up to [`MAX_ANCESTRY`], has a terminal on its
/// standard input.
pub const NO_TTY_ANCESTOR: &str = "no-tty-ancestor";
/// The pane's `#{pane_tty}` is not the terminal the hook's own ancestry
/// holds, or tmux could not be asked for it.
pub const TTY_MISMATCH: &str = "tty-mismatch";
/// The process holding the terminal is not its foreground process group.
pub const NOT_FOREGROUND: &str = "not-foreground";
/// The walk reached [`MAX_ANCESTRY`] processes, or the chain looped.
pub const WALK_LIMIT: &str = "walk-limit";
/// A `/proc` entry on the way up could not be read or parsed, or a parent
/// pid of 0 ended the chain.
pub const UNREADABLE_PROC: &str = "unreadable-proc";
/// `$TMUX_PANE` is not `%` followed by digits.
pub const BAD_PANE_ID: &str = "bad-pane-id";

/// Every reason a pane can be refused. The log's `detail` for
/// `pane-unverified` is always one of these, so neither `/proc` content,
/// tmux output, environment values nor error text can reach the file.
pub const UNVERIFIED_REASONS: [&str; 6] = [
    NO_TTY_ANCESTOR,
    TTY_MISMATCH,
    NOT_FOREGROUND,
    WALK_LIMIT,
    UNREADABLE_PROC,
    BAD_PANE_ID,
];

/// What one process on the way up looks like to the pane check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcEntry {
    /// The parent process.
    pub ppid: u32,
    /// The process group.
    pub pgrp: i32,
    /// The foreground process group of the controlling terminal, or -1.
    pub tpgid: i32,
    /// Who owns the `/proc` entry.
    pub uid: u32,
    /// What standard input points at, when the link can be read.
    pub stdin: Option<PathBuf>,
}

impl ProcEntry {
    /// The process's group is its terminal's foreground group, by the one
    /// `is_foreground` rule [`ProcStat::foreground`] also states.
    pub fn foreground(&self) -> bool {
        is_foreground(self.pgrp, self.tpgid)
    }
}

/// The seam over `/proc` the pane check reads through: [`ProcFs`] in the
/// hook, an injected tree in tests.
pub trait ProcView {
    /// One process, or `None` when its `/proc` entry cannot be read.
    fn entry(&self, pid: u32) -> Option<ProcEntry>;
}

/// `/proc` as the kernel presents it.
pub struct ProcFs;

impl ProcView for ProcFs {
    fn entry(&self, pid: u32) -> Option<ProcEntry> {
        let dir = Path::new("/proc").join(pid.to_string());
        // The directory's owner is the process's real user; a process of
        // another user ends the walk.
        let uid = std::fs::metadata(&dir).ok()?.uid();
        let stat = parse_stat(&std::fs::read_to_string(dir.join("stat")).ok()?)?;
        Some(ProcEntry {
            ppid: u32::try_from(stat.ppid).ok()?,
            pgrp: stat.pgrp,
            tpgid: stat.tpgid,
            uid,
            stdin: std::fs::read_link(dir.join("fd").join("0")).ok(),
        })
    }
}

/// Whether `p` names a terminal device: an absolute path with no `..`,
/// either `/dev/pts/<digits>` or `/dev/tty…`. A pipe, a socket and
/// `/dev/null` are not terminals, so they never end the walk early.
fn is_terminal_path(p: &Path) -> bool {
    if !p.is_absolute() || p.components().any(|c| matches!(c, Component::ParentDir)) {
        return false;
    }
    let Ok(rest) = p.strip_prefix("/dev") else {
        return false;
    };
    let mut parts = rest.components();
    let Some(Component::Normal(first)) = parts.next() else {
        return false;
    };
    if first.as_encoded_bytes() == b"pts" {
        let Some(Component::Normal(n)) = parts.next() else {
            return false;
        };
        let digits = !n.is_empty() && n.as_encoded_bytes().iter().all(u8::is_ascii_digit);
        return digits && parts.next().is_none();
    }
    parts.next().is_none() && first.as_encoded_bytes().starts_with(b"tty")
}

/// The nearest ancestor of `hook_pid` whose standard input is a terminal.
///
/// The walk starts at the hook's parent and goes up at most
/// [`MAX_ANCESTRY`] processes. It stops at pid 1, which adopts orphans and
/// owns no session; at a parent pid of 0, which no readable chain has; at a
/// pid it has already visited, so a malformed chain cannot loop; and at the
/// first process that is not the hook's own user, so the walk never leaves
/// the user that started the session. Every failure is one of
/// [`UNVERIFIED_REASONS`], and none of them is a pane.
pub fn tty_ancestor<V: ProcView + ?Sized>(
    view: &V,
    hook_pid: u32,
    euid: u32,
) -> Result<u32, &'static str> {
    let Some(start) = view.entry(hook_pid) else {
        return Err(UNREADABLE_PROC);
    };
    if start.uid != euid {
        return Err(NO_TTY_ANCESTOR);
    }
    let mut pid = start.ppid;
    let mut visited: Vec<u32> = Vec::with_capacity(MAX_ANCESTRY);
    for _ in 0..MAX_ANCESTRY {
        if pid == 0 {
            return Err(UNREADABLE_PROC);
        }
        if pid == 1 {
            return Err(NO_TTY_ANCESTOR);
        }
        if visited.contains(&pid) {
            return Err(WALK_LIMIT);
        }
        visited.push(pid);
        let Some(entry) = view.entry(pid) else {
            return Err(UNREADABLE_PROC);
        };
        if entry.uid != euid {
            return Err(NO_TTY_ANCESTOR);
        }
        if entry.stdin.as_deref().is_some_and(is_terminal_path) {
            return Ok(pid);
        }
        pid = entry.ppid;
    }
    Err(WALK_LIMIT)
}

/// The verdict on the session's pane: the one its own environment names,
/// or else the one found on its terminal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaneCheck {
    /// The pane is this session's own terminal: the keys may be sent.
    Ready {
        /// The proved pane.
        pane: Pane,
        /// The holder: the nearest ancestor of the hook that has the pane's
        /// terminal on its standard input and is in that terminal's
        /// foreground process group. The check before each key watches
        /// this process.
        holder: u32,
    },
    /// No pane was named, and none was found on the session's terminal, so
    /// there is nothing to check.
    None,
    /// A pane was named or found but not proved to be this session's
    /// terminal. The reason is one of [`UNVERIFIED_REASONS`].
    Unverified(&'static str),
}

/// The pane check once the terminal's holder is known: the whole of the
/// decision and the only place `Ready` is produced, for a pane named by the
/// environment and for one found on the terminal alike.
///
/// `holder_pid` must be what [`tty_ancestor`] returned for this hook, the
/// nearest ancestor whose standard input is a terminal. Keeping the walk
/// outside this function is what lets every caller walk the ancestry
/// exactly once.
///
/// `Ready` needs both of: `pane_tty_output` naming the holder's own
/// terminal ([`same_tty`]), and the holder being that terminal's foreground
/// process group ([`ProcEntry::foreground`]). Every other path refuses. The
/// hook's parent is not consulted: it is the process Claude Code runs the
/// hook command through, in a process group of its own (#3156), and it was
/// already read by the walk. `Ready` carries `holder_pid`, so the check
/// before each key watches the process proved here.
pub(crate) fn check_pane_held<V: ProcView + ?Sized>(
    view: &V,
    holder_pid: u32,
    pane: Pane,
    pane_tty_output: &[u8],
) -> PaneCheck {
    let Some(holder) = view.entry(holder_pid) else {
        return PaneCheck::Unverified(UNREADABLE_PROC);
    };
    let Some(tty) = holder.stdin.as_deref() else {
        return PaneCheck::Unverified(UNREADABLE_PROC);
    };
    if !same_tty(pane_tty_output, tty) {
        return PaneCheck::Unverified(TTY_MISMATCH);
    }
    if !holder.foreground() {
        return PaneCheck::Unverified(NOT_FOREGROUND);
    }
    PaneCheck::Ready {
        pane,
        holder: holder_pid,
    }
}

/// The pane check, with `/proc` and tmux's answer supplied: a pane id that
/// is one, one walk up the hook's ancestry ([`tty_ancestor`]), then
/// `check_pane_held`. This is the pure core the tests drive.
pub fn check_pane_with<V: ProcView + ?Sized>(
    view: &V,
    hook_pid: u32,
    euid: u32,
    pane: Option<Pane>,
    pane_tty_output: &[u8],
) -> PaneCheck {
    let Some(pane) = pane else {
        return PaneCheck::None;
    };
    if !valid_pane_id(pane.id()) {
        return PaneCheck::Unverified(BAD_PANE_ID);
    }
    let holder_pid = match tty_ancestor(view, hook_pid, euid) {
        Ok(pid) => pid,
        Err(reason) => return PaneCheck::Unverified(reason),
    };
    check_pane_held(view, holder_pid, pane, pane_tty_output)
}

/// The pane check with `/proc` and both tmux questions supplied: the pure
/// core the tests drive, and what [`check_pane_owned_in`] runs with the
/// real tmux calls. Each question is asked at most once.
///
/// With `env_pane`, the pane the session's environment names, this is
/// exactly [`check_pane_with`]: the id is validated, the ancestry walked
/// once, `pane_tty` asked, and [`check_pane_held`] decides. A refusal is
/// final; it never falls back to the lookup below.
///
/// With no `env_pane` (issue #3104), the ancestry is walked once. When no
/// terminal is found the verdict is [`PaneCheck::None`] and tmux is not
/// run. Otherwise `list_panes` is asked once and [`pane_on_tty`] picks the
/// single pane on the holder's terminal; a failed or unmatched listing is
/// `None`. That pane is then proved exactly as an environment pane is: one
/// `pane_tty` answer, then [`check_pane_held`]. A pane id reused between
/// the listing and the proof is a [`TTY_MISMATCH`].
pub fn find_pane_with<V, L, T>(
    view: &V,
    hook_pid: u32,
    euid: u32,
    env_pane: Option<Pane>,
    list_panes: L,
    pane_tty: T,
) -> PaneCheck
where
    V: ProcView + ?Sized,
    L: FnOnce() -> io::Result<Vec<u8>>,
    T: FnOnce(&Pane) -> io::Result<Vec<u8>>,
{
    if let Some(pane) = env_pane {
        if !valid_pane_id(pane.id()) {
            return PaneCheck::Unverified(BAD_PANE_ID);
        }
        let holder_pid = match tty_ancestor(view, hook_pid, euid) {
            Ok(pid) => pid,
            Err(reason) => return PaneCheck::Unverified(reason),
        };
        let out = pane_tty(&pane).unwrap_or_default();
        return check_pane_held(view, holder_pid, pane, &out);
    }
    let Ok(holder_pid) = tty_ancestor(view, hook_pid, euid) else {
        return PaneCheck::None;
    };
    // The listing lives only for this match; nothing but the id is kept.
    let found = view
        .entry(holder_pid)
        .and_then(|e| e.stdin)
        .and_then(|tty| pane_on_tty(&list_panes().ok()?, &tty));
    let Some(pane) = found else {
        return PaneCheck::None;
    };
    let out = pane_tty(&pane).unwrap_or_default();
    check_pane_held(view, holder_pid, pane, &out)
}

/// [`find_pane_with`] over `view`, with the real tmux calls: one
/// `tmux list-panes -a` when the lookup needs it, and one
/// `tmux display-message` for the proof. The seam the stand-in tests drive
/// with an injected process tree and a stand-in `tmux` on `PATH`.
pub fn check_pane_owned_in<V: ProcView + ?Sized>(
    view: &V,
    hook_pid: u32,
    euid: u32,
    env_pane: Option<Pane>,
) -> PaneCheck {
    find_pane_with(view, hook_pid, euid, env_pane, list_panes, pane_tty)
}

/// The pane check against the live `/proc` tree and the tmux server
/// `$TMUX` names: the pane the session's environment names, or else the
/// single pane on the session's terminal, proved either way by
/// [`check_pane_held`] (see [`find_pane_with`]).
///
/// A named pane id is checked before anything is spawned, and the ancestry
/// is walked once, so a tmux call is made only once the hook knows which
/// terminal it is looking for. A proof run that fails or prints nothing
/// leaves the pane's terminal unproved, which is a [`TTY_MISMATCH`]. Panes
/// are listed only when the environment names none, and the listing is
/// matched and dropped. There is no retry, delay or poll: the check runs
/// once.
pub fn check_pane_owned(pane: Option<&Pane>) -> PaneCheck {
    check_pane_owned_in(
        &ProcFs,
        std::process::id(),
        amplihack_utils::secure_files::euid(),
        pane.cloned(),
    )
}

// ── What the proved pane is showing (issue #2695) ───────────────────────────

/// Longest capture the screen check looks at. A pane is at most a few
/// hundred columns by a few hundred rows, so this is far above any real
/// screen; bytes past it are ignored rather than matched.
const MAX_CAPTURE_BYTES: usize = 64 * 1024;

/// The fixed phrases that make a pane's visible screen one the resume keys
/// answer, matched as lowercase substrings.
///
/// A closed set, and deliberately short. `What do you want to do?` is the
/// menu the three standing sessions in #2695 were held on; `usage limit`
/// and `continuing automatically` are the line five sessions were held on
/// in #2085; the three window names are what Claude Code prints when a
/// usage limit stops a turn. [`STOPPED_MARKER`] is the line a session is
/// left on when its automatic continue stops after a login change (#3771),
/// and it can show without `usage limit` in view.
///
/// Claude Code's spend-limit stop line (#3784) and its per-model stop lines
/// ("You've hit your Opus limit · resets 5pm") are not in this list. Their
/// words are ordinary conversation vocabulary, so a substring match would
/// make any reply that mentions them limit text, and a reply line that is
/// limit text is not a turn ([`is_turn_line`]). Those lines are matched on
/// their whole sentence instead, by [`is_spend_limit_line`] and
/// [`is_model_limit_line`].
///
/// `amplihack-cli`'s `limit_patterns.rs` holds the recipe runner's own
/// limit vocabulary. It is not shared here: this crate does not depend on
/// the CLI, and the two answer different questions. That list asks whether
/// a run's *output* reported a limit; this one asks whether a *terminal* is
/// showing a prompt that Escape and a typed `continue` are the answer to.
pub const SCREEN_MARKERS: [&str; 7] = [
    MENU_MARKER,
    "usage limit",
    "continuing automatically",
    "session limit",
    "5-hour limit",
    "weekly limit",
    STOPPED_MARKER,
];

/// The question Claude Code's spend-limit menu asks (#2695). A pane that
/// shows it is still held at the menu, unless a conversation turn follows
/// it on screen (#3771).
pub const MENU_MARKER: &str = "what do you want to do?";

/// The phrase Claude Code shows when its automatic continue has stopped and
/// the session waits for a prompt (#3771): `Automatic continue stopped ·
/// your login changed or ended · send a prompt to continue`. While a pane
/// shows it with no conversation turn after it, the session has not moved
/// on, whatever wrote a prompt marker. Nothing shows whether Claude Code
/// clears the line when a person sends a prompt, so a turn below it ends
/// its hold ([`shown`]).
pub const STOPPED_MARKER: &str = "send a prompt to continue";

/// The words that end the sentence of Claude Code's spend-limit stop lines
/// (#3784): `You have hit your individual spend limit`, `You've hit your
/// individual spend limit · …` and `You've hit your org's monthly spend
/// limit · …`. On their own they are not a marker: [`is_spend_limit_line`]
/// matches them only at the end of a sentence that opens with one of
/// [`SPEND_LIMIT_OPENINGS`].
pub const SPEND_LIMIT_MARKER: &str = "spend limit";

/// How Claude Code's spend-limit stop line opens, lowercased, with the
/// straight and the typographic apostrophe.
pub const SPEND_LIMIT_OPENINGS: [&str; 3] = [
    "you have hit your ",
    "you've hit your ",
    "you\u{2019}ve hit your ",
];

/// Whether a lowercased screen line is Claude Code's spend-limit stop line
/// (#3784).
///
/// The line, with box sides, whitespace and a leading reply bullet (`●`,
/// `⏺`) or result mark (`⎿`) taken off, must open with one of
/// [`SPEND_LIMIT_OPENINGS`], and its first sentence, up to the first `·`,
/// `. ` or `! `, with a closing `.` or `!` dropped, must end with
/// [`SPEND_LIMIT_MARKER`].
/// A reply that only mentions a spend limit, such as `● Added a spend limit
/// marker to keys.rs`, is not that line: it stays a turn, and it neither
/// holds the pane nor makes the screen [`PromptScreen::Stopped`].
pub fn is_spend_limit_line(line: &str) -> bool {
    hit_your_sentence(line).is_some_and(|s| s.ends_with(SPEND_LIMIT_MARKER))
}

/// The first sentences of Claude Code's per-model stop lines, after the
/// opening (`You've hit your Opus limit · resets 5pm`), lowercased.
pub const MODEL_LIMIT_SENTENCES: [&str; 3] = ["opus limit", "sonnet limit", "fable limit"];

/// Whether a lowercased screen line is one of Claude Code's per-model stop
/// lines: it opens like the spend-limit line ([`SPEND_LIMIT_OPENINGS`]) and
/// its first sentence is exactly one of [`MODEL_LIMIT_SENTENCES`]. It is
/// matched whole for the same reason as [`is_spend_limit_line`], so a reply
/// that mentions an Opus limit stays a turn. The notice that Claude Code has
/// moved to another model (`Opus limit reached · now using Sonnet`) holds no
/// turn and is not this line.
pub fn is_model_limit_line(line: &str) -> bool {
    hit_your_sentence(line).is_some_and(|s| MODEL_LIMIT_SENTENCES.contains(&s))
}

/// The first sentence of a `you have hit your …` line, after the opening:
/// box sides, whitespace and a leading reply bullet or result mark taken off,
/// cut at the first `·`, `. ` or `! `, with a closing `.` or `!` dropped.
fn hit_your_sentence(line: &str) -> Option<&str> {
    let box_side = |c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '|');
    let t = line.trim_matches(box_side);
    let t = t.strip_prefix(['●', '⏺', '⎿']).unwrap_or(t).trim_start();
    let rest = SPEND_LIMIT_OPENINGS
        .iter()
        .find_map(|o| t.strip_prefix(o))?;
    let end = [rest.find('·'), rest.find(". "), rest.find("! ")]
        .into_iter()
        .flatten()
        .min()
        .unwrap_or(rest.len());
    Some(rest[..end].trim_end().trim_end_matches(['.', '!']))
}

/// Whether a lowercased screen line is a line a session is left waiting at
/// for a prompt: the automatic continue's stop line, [`STOPPED_MARKER`]
/// (#3771), the spend-limit line, [`is_spend_limit_line`] (#3784), or a
/// per-model stop line, [`is_model_limit_line`]. Each of them, with no
/// conversation turn after it, makes the screen [`PromptScreen::Stopped`]:
/// Claude Code stops the call at each and waits for a prompt.
fn is_stop_line(line: &str) -> bool {
    line.contains(STOPPED_MARKER) || is_spend_limit_line(line) || is_model_limit_line(line)
}

/// Whether a lowercased screen line is limit text: it holds one of
/// [`SCREEN_MARKERS`], or it is a stop line ([`is_stop_line`]).
fn is_limit_line(line: &str) -> bool {
    SCREEN_MARKERS.iter().any(|m| line.contains(m)) || is_stop_line(line)
}

/// The phrases of Claude Code's account-change menu (#3771). After a login
/// change some panes show a menu whose first option is `Exit Claude Code`,
/// and Enter there opens `Exit and stop tasks`. Escape, `continue` and Enter
/// must never answer it, so a screen showing it gets no keys, whatever else
/// it shows.
///
/// A phrase counts only as a line of its own: an option line such as
/// `> 1. Exit Claude Code` or a title such as `Exit and stop tasks?`, after
/// [`menu_line_text`] strips the cursor, the option number and closing
/// punctuation. The same words inside a sentence of conversation output do
/// not make the screen that menu.
pub const EXIT_MENU_MARKERS: [&str; 2] = ["exit claude code", "exit and stop tasks"];

/// The text of a lowercased screen line with the menu dressing taken off:
/// surrounding whitespace and box sides, a leading cursor (`>` or `❯`), an
/// option number (`1.` or `1)`) and closing `?`, `.` or `:`. What is left is
/// compared whole against [`EXIT_MENU_MARKERS`].
pub(crate) fn menu_line_text(line: &str) -> &str {
    let box_side = |c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '|');
    let t = line.trim_matches(box_side);
    let t = t.strip_prefix(['>', '❯']).unwrap_or(t).trim_start();
    let digits = t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let t = match t[digits..].strip_prefix(['.', ')']) {
        Some(rest) if digits > 0 => rest.trim_start(),
        _ => t,
    };
    t.trim_end_matches(['?', '.', ':']).trim_end()
}

/// Whether a lowercased screen line is an option or title of the
/// account-change menu.
fn is_exit_menu_line(line: &str) -> bool {
    EXIT_MENU_MARKERS.contains(&menu_line_text(line))
}

/// Whether a trimmed line is a horizontal rule, such as the one Claude Code
/// draws above its input line.
pub(crate) fn is_rule(trimmed: &str) -> bool {
    !trimmed.is_empty()
        && trimmed
            .chars()
            .all(|c| ('\u{2500}'..='\u{257f}').contains(&c) || c == '-')
}

/// Whether a lowercased screen line is part of a conversation turn (#3771):
/// a submitted prompt (`> continue`), a line of the reply (`●` or `⏺`) or
/// the line of a turn still running (`esc to interrupt`).
///
/// A reply line that is limit text ([`is_limit_line`]) is not a turn. Claude
/// Code writes the limit message as an assistant message, so it can be
/// drawn with the reply bullet (`● You've hit your 5-hour limit · resets
/// 3pm`). That line is the limit, not a turn after it, and it must hold the
/// pane like the same text drawn without a bullet (review of PR #3772).
/// The spend-limit line counts here only as its whole sentence, so a reply
/// that merely mentions a spend limit is still a turn (review of PR #3785).
///
/// A `>` line is not a turn when it is a numbered menu option (the menu
/// cursor), an option or title of the account-change menu with or without
/// a number ([`is_exit_menu_line`]), or the input line under a rule, which
/// can hold a draft or a placeholder. A line inside a boxed input (`│ > …`)
/// never starts with `>`, so it is not a turn either.
fn is_turn_line(line: &str, after_rule: bool) -> bool {
    let t = line.trim();
    if t.contains("esc to interrupt") {
        return true;
    }
    if t.starts_with(['●', '⏺']) {
        return !is_limit_line(t);
    }
    let Some(rest) = t.strip_prefix(['>', '❯']) else {
        return false;
    };
    if is_exit_menu_line(t) {
        return false;
    }
    let rest = rest.trim();
    let option = rest.starts_with(|c: char| c.is_ascii_digit())
        && rest
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .starts_with(['.', ')']);
    !rest.is_empty() && !option && !after_rule
}

/// What a lowercased capture shows, line by line (#3771).
///
/// A marker holds the pane only when no conversation turn
/// ([`is_turn_line`]) comes after it on screen. Claude Code's automatic
/// continue draws its own `> continue` before the stop line, so a stop
/// line below that turn holds. A person's turn comes after whatever was on
/// screen when they sent it, so any marker still in view above it,
/// `send a prompt to continue` included, no longer holds: the session is in
/// that person's turn, and Escape would interrupt it.
struct Shown {
    /// An account-change menu line with no turn after it.
    exit_menu: bool,
    /// A stop line ([`is_stop_line`]) with no turn after it.
    stopped: bool,
    /// [`MENU_MARKER`] with no turn after it.
    menu: bool,
    /// Limit text ([`is_limit_line`]) with no turn after it.
    held: bool,
    /// Limit text ([`is_limit_line`]) anywhere on screen.
    limit_text: bool,
}

/// The index of the last conversation turn line ([`is_turn_line`]) among
/// lowercased `lines`, leaving out any line `not_turn` accepts. The one
/// rule [`shown`] and the move path (#3777) use for "below any turn".
pub(crate) fn last_turn(lines: &[&str], not_turn: &dyn Fn(&str) -> bool) -> Option<usize> {
    let mut last = None;
    let mut after_rule = false;
    for (i, line) in lines.iter().enumerate() {
        if !not_turn(line) && is_turn_line(line, after_rule) {
            last = Some(i);
        }
        let t = line.trim();
        if !t.is_empty() {
            after_rule = is_rule(t);
        }
    }
    last
}

fn shown(text: &str) -> Shown {
    let lines: Vec<&str> = text.lines().collect();
    let last_turn = last_turn(&lines, &|_| false);
    let below_turn = |i: usize| last_turn.is_none_or(|t| i > t);
    let last = |pred: &dyn Fn(&str) -> bool| lines.iter().rposition(|l| pred(l));
    Shown {
        exit_menu: last(&is_exit_menu_line).is_some_and(below_turn),
        stopped: last(&is_stop_line).is_some_and(below_turn),
        menu: last(&|l: &str| l.contains(MENU_MARKER)).is_some_and(below_turn),
        held: last(&is_limit_line).is_some_and(below_turn),
        limit_text: lines.iter().any(|l| is_limit_line(l)),
    }
}

/// tmux could not be asked what the pane shows, or it printed nothing.
pub const SCREEN_UNREADABLE: &str = "screen-unreadable";
/// The pane was read and shows no limit text: none of [`SCREEN_MARKERS`]
/// and no stop line ([`is_stop_line`]).
pub const SCREEN_UNKNOWN: &str = "screen-unknown";
/// The pane was read and shows the account-change menu,
/// [`EXIT_MENU_MARKERS`] (#3771).
pub const SCREEN_EXIT_MENU: &str = "account-change-menu";
/// The pane was read and its limit phrases are all above a conversation
/// turn (#3771): a person has taken the session on, and Escape would
/// interrupt their turn.
pub const SCREEN_TURN: &str = "turn-in-view";

/// Every reason a screen can be refused. The log's `detail` for
/// `screen-unrecognised` is always one of these, so no captured text can
/// reach the file.
pub const UNRECOGNISED_REASONS: [&str; 4] = [
    SCREEN_UNREADABLE,
    SCREEN_UNKNOWN,
    SCREEN_EXIT_MENU,
    SCREEN_TURN,
];

/// The verdict on what the proved pane is showing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScreenCheck {
    /// The screen holds limit text ([`is_limit_line`]) with no turn after
    /// it: the keys answer it.
    Held,
    /// It does not, or it could not be read. The reason is one of
    /// [`UNRECOGNISED_REASONS`].
    Unrecognised(&'static str),
}

/// The `tmux` argv that prints what `pane` is showing. `-p` writes to
/// standard output; no `-S` is given, so only the visible screen is read
/// and never the scrollback.
pub fn capture_argv(pane: &Pane) -> Vec<String> {
    vec![
        "capture-pane".to_string(),
        "-p".to_string(),
        "-t".to_string(),
        pane.id().to_string(),
    ]
}

/// The verdict on text tmux printed: the whole rule, with [`shown`] the
/// only place a marker is matched. Bytes past [`MAX_CAPTURE_BYTES`] are ignored, and
/// nothing read here is returned, so no screen text can reach a log or a
/// message.
pub fn recognise(capture: &[u8]) -> ScreenCheck {
    let head = &capture[..capture.len().min(MAX_CAPTURE_BYTES)];
    if head.iter().all(u8::is_ascii_whitespace) {
        return ScreenCheck::Unrecognised(SCREEN_UNREADABLE);
    }
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let shown = shown(&text);
    if shown.exit_menu {
        ScreenCheck::Unrecognised(SCREEN_EXIT_MENU)
    } else if shown.held {
        ScreenCheck::Held
    } else if shown.limit_text {
        ScreenCheck::Unrecognised(SCREEN_TURN)
    } else {
        ScreenCheck::Unrecognised(SCREEN_UNKNOWN)
    }
}

/// What a proved pane shows when a prompt marker is weighed (#3771). The
/// hook keeps no screen text, only this verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptScreen {
    /// The screen holds a stop line ([`is_stop_line`]) with no conversation
    /// turn after it: an automatic continue stopped after a login change, or
    /// a call stopped at a spend limit or a per-model limit (#3784), and the
    /// session waits for a prompt.
    ///
    /// A stop line is weighed before [`MENU_MARKER`], so a spend-limit menu
    /// that draws the spend-limit sentence above its question reads
    /// `Stopped`, not `Menu`. The hook treats the two alike at both checks:
    /// neither is a move-on, and the keys answer either.
    Stopped,
    /// The screen holds [`MENU_MARKER`] but not the stop line: the session
    /// is still held on the spend-limit menu. Claude Code's automatic
    /// continue can write its prompt marker before it draws the stop line,
    /// so the menu alone is no move-on at either check (#3771).
    Menu,
    /// The screen holds other limit text ([`is_limit_line`]), but neither
    /// the stop line nor the menu, or holds them only above a conversation
    /// turn: limit text is in view, which can stay above a turn a person
    /// started.
    Limit,
    /// The screen shows the account-change menu ([`EXIT_MENU_MARKERS`]) with
    /// no turn after it: the session is held there and has not moved on.
    ExitMenu,
    /// The screen was read and holds no limit text ([`is_limit_line`]).
    Other,
    /// tmux could not be asked what the pane shows, or it printed nothing.
    Unreadable,
}

/// The verdict on text tmux printed, under the same rule as [`recognise`]:
/// bytes past [`MAX_CAPTURE_BYTES`] are ignored, case is folded, and
/// whitespace alone is [`PromptScreen::Unreadable`]. Nothing read is
/// returned.
pub fn prompt_screen(capture: &[u8]) -> PromptScreen {
    let head = &capture[..capture.len().min(MAX_CAPTURE_BYTES)];
    if head.iter().all(u8::is_ascii_whitespace) {
        return PromptScreen::Unreadable;
    }
    let text = String::from_utf8_lossy(head).to_ascii_lowercase();
    let shown = shown(&text);
    if shown.exit_menu {
        PromptScreen::ExitMenu
    } else if shown.stopped {
        PromptScreen::Stopped
    } else if shown.menu {
        PromptScreen::Menu
    } else if shown.limit_text {
        PromptScreen::Limit
    } else {
        PromptScreen::Other
    }
}

/// What the tmux server `$TMUX` names prints for `capture-pane -p` on
/// `pane`, or `None` when the id fails the `valid_pane_id` rule, the run
/// cannot start or it exits non-zero. The one place the screen is read:
/// once per call, with no retry, delay or poll.
fn capture_once(pane: &Pane) -> Option<Vec<u8>> {
    capture_with(pane, capture_argv(pane))
}

/// [`capture_once`] with `argv`, for a pane whose id passes the
/// `valid_pane_id` rule.
fn capture_with(pane: &Pane, argv: Vec<String>) -> Option<Vec<u8>> {
    if !valid_pane_id(pane.id()) {
        return None;
    }
    let out = Command::new("tmux")
        .args(argv)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// [`recognise`] for what the tmux server `$TMUX` names shows in `pane`.
///
/// The pane id is checked against the one `valid_pane_id` rule again before
/// the call, so it can never become an option. A run that cannot start,
/// exits non-zero or prints nothing leaves the screen unrecognised, which
/// sends no keys. The capture runs once: no retry, delay or poll.
pub fn screen_of(pane: &Pane) -> ScreenCheck {
    match capture_once(pane) {
        Some(out) => recognise(&out),
        None => ScreenCheck::Unrecognised(SCREEN_UNREADABLE),
    }
}

/// [`prompt_screen`] for what `pane` shows now, read once (#3771): one
/// `capture-pane -p`, with no retry, delay or poll. A pane that cannot be
/// read is [`PromptScreen::Unreadable`].
pub fn prompt_screen_of(pane: &Pane) -> PromptScreen {
    match capture_once(pane) {
        Some(out) => prompt_screen(&out),
        None => PromptScreen::Unreadable,
    }
}

/// [`super::move_screen::classify`] for what `pane` shows after a login
/// move (issue #3777): one capture, by the same rule as [`screen_of`].
///
/// The capture keeps the escape sequences (`-e`), so a confirmation
/// screen whose options are drawn dim, and so still disabled, is told
/// apart (#3850).
pub fn move_screen_of(pane: &Pane) -> super::move_screen::MoveScreen {
    let mut argv = capture_argv(pane);
    argv.insert(1, "-e".to_string());
    match capture_with(pane, argv) {
        Some(out) => super::move_screen::classify(&out),
        None => super::move_screen::MoveScreen::Unrecognised(SCREEN_UNREADABLE),
    }
}

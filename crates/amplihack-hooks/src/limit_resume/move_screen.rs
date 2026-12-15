//! What a proved pane shows after a login move (issues #3777, #3850 and
//! #3852): the screens `move-resume` answers, matched by their own text and
//! never by position on the screen.
//!
//! Claude Code refuses to send a turn for a session another account
//! started. It prints [`NOTHING_SENT`] and, when the session goes on, shows
//! the account menu. The menu's options have no numbers and come in this
//! order, each only when its condition holds: [`EXIT_OPTION`], `Change
//! login`, `Copy to <account> and continue` ([`is_copy_option`]) and
//! [`DONT_ASK_AGAIN`]. The menu counts only with [`EXIT_OPTION`] and at
//! least one of the last two present as option lines. Its target is
//! [`DONT_ASK_AGAIN`] when offered, else the copy option (#3852). `Exit
//! Claude Code` and `Change login` are never the target.
//!
//! The menu sets no starting focus, so its cursor starts on `Exit Claude
//! Code`. The selected option is the one menu line that carries the cursor
//! (`>` or `❯`); [`MoveScreen::Menu`] gives its place and the target's
//! place among the menu's lines, and the hook moves the cursor by that
//! difference. A menu whose cursor cannot be proved on one of its own lines
//! is [`MoveScreen::MenuSelectionUnproven`].
//!
//! Either target leads to the confirmation screen (#3850): a title that
//! starts `Copy this session to` or `Continue this session as`, text that
//! starts [`CONFIRM_TEXT`] (or, in the copy form with loops,
//! [`CONFIRM_MARKER`]), then the options `Continue` and `Go Back`, with the
//! cursor on `Go Back`. For its first moments the options are disabled and
//! drawn dim; a capture taken with tmux's `-e` shows that as the dim
//! attribute (SGR 2) on the option lines, and such a screen is
//! [`MoveScreen::ConfirmUnproven`] until a later draw shows them plain.
//!
//! Nothing read here is returned or logged: the verdict is one of
//! [`MoveScreen`]'s values, and each refusal carries a fixed word.

use super::keys::{self, SCREEN_UNKNOWN, SCREEN_UNREADABLE, menu_line_text};

/// The sentence Claude Code prints when a move stops a turn, lowercased.
pub const NOTHING_SENT: &str = "this session belongs to another account, so nothing was sent.";
/// The menu option that goes on as the new account without asking again,
/// lowercased. The menu may follow it with ` for <login>`, so an option
/// line is matched by its start.
pub const DONT_ASK_AGAIN: &str = "continue, and don't ask again";
/// The menu option that ends the session, lowercased.
pub const EXIT_OPTION: &str = "exit claude code";
/// The menu option that changes the login, lowercased. Never chosen.
pub const CHANGE_LOGIN: &str = "change login";
/// How the copy option starts and ends, lowercased: `Copy to <account> and
/// continue`.
pub const COPY_OPTION: [&str; 2] = ["copy to ", " and continue"];
/// The text that marks the confirmation screen after the copy option when
/// the session has loops or scheduled tasks, lowercased.
pub const CONFIRM_MARKER: &str =
    "from then on, this conversation's loops and scheduled tasks can run";
/// How the confirmation screen's text starts in every form, lowercased.
pub const CONFIRM_TEXT: &str = "continuing this conversation in a new account";
/// How the confirmation screen's title starts, lowercased, after the copy
/// option and after [`DONT_ASK_AGAIN`].
pub const CONFIRM_TITLES: [&str; 2] = ["copy this session to ", "continue this session as "];
/// The confirmation screen's options, lowercased, in their order.
pub const CONFIRM_OPTIONS: [&str; 2] = ["continue", "go back"];

/// `detail` for a menu whose selection could not be proved.
pub const SELECTION_UNPROVEN: &str = "selection-unproven";
/// `detail` for a confirmation screen whose options are still disabled, or
/// whose cursor could not be proved, when no later draw can be waited on.
pub const CONFIRM_UNPROVEN: &str = "confirm-unproven";

/// `detail` for a screen that shows none of the move screens and a turn
/// still running ([`RUNNING_TEXT`]).
pub const TURN_RUNNING: &str = "turn-running";
/// `detail` for a screen that shows none of the move screens and is
/// positively the session at its input prompt, idle or with a prompt being
/// typed ([`at_input_prompt`]). Any other screen with none of them is
/// [`keys::SCREEN_UNKNOWN`], which includes a running turn whose working
/// line does not show [`RUNNING_TEXT`] (cut off in a narrow pane, or
/// reworded by a release).
pub const AT_PROMPT: &str = "at-prompt";
/// The text of the line Claude Code draws while a turn runs, lowercased.
pub const RUNNING_TEXT: &str = "esc to interrupt";

/// Every `detail` word the move path adds to `screen-unrecognised`, beside
/// [`keys::SCREEN_UNREADABLE`] and [`keys::SCREEN_UNKNOWN`].
pub const MOVE_REASONS: [&str; 4] = [
    SELECTION_UNPROVEN,
    CONFIRM_UNPROVEN,
    TURN_RUNNING,
    AT_PROMPT,
];

/// Longest capture looked at, as for the limit path's screen check.
const MAX_CAPTURE_BYTES: usize = 64 * 1024;
/// Lines above the first matched menu option that may still hold a cursor;
/// a cursor there is outside the menu's known lines and proves nothing.
const MENU_LINES_ABOVE: usize = 4;

/// Which menu option the hook goes on with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// [`DONT_ASK_AGAIN`]: the session goes on under its own id.
    DontAskAgain,
    /// `Copy to <account> and continue`: the session goes on under a new
    /// conversation id (#3852).
    Copy,
}

/// The verdict on what the proved pane shows after a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveScreen {
    /// [`NOTHING_SENT`] is on screen below any conversation turn, and no
    /// menu is.
    NothingSent,
    /// The account menu, its cursor proved on the line at `cursor`, and
    /// the option the hook goes on with at `target`; both count the menu's
    /// non-blank lines from its first known option.
    Menu {
        cursor: usize,
        target: usize,
        choice: Choice,
    },
    /// The account menu, with no single cursor line among its own lines.
    MenuSelectionUnproven,
    /// The confirmation screen with its options drawn plain and the cursor
    /// proved on `Continue` (`true`) or `Go Back` (`false`). `form` is the
    /// menu option the screen confirms, read from its title or, for the
    /// copy form with loops, from [`CONFIRM_MARKER`]; `None` when neither
    /// is on screen.
    Confirm {
        on_continue: bool,
        form: Option<Choice>,
    },
    /// The confirmation screen with its options drawn dim (still
    /// disabled), or with no single cursor on its two options.
    ConfirmUnproven,
    /// None of these, or an unreadable screen; the reason is a fixed word.
    Unrecognised(&'static str),
}

/// One screen line, lowercased with its escape sequences removed, and
/// whether its first visible character is drawn dim.
struct Line {
    text: String,
    dim: bool,
}

/// Applies one SGR parameter list to `dim`. Colour forms (`38;5;n`,
/// `38;2;r;g;b` and the same for 48 and 58) are skipped whole, so a colour
/// value of 2 is not read as dim.
fn apply_sgr(params: &str, dim: &mut bool) {
    let list: Vec<&str> = params.split(';').collect();
    if params.is_empty() {
        *dim = false;
        return;
    }
    let mut i = 0;
    while i < list.len() {
        let p = list[i].split(':').next().unwrap_or("");
        match p {
            "" | "0" | "22" => *dim = false,
            "2" => *dim = true,
            "38" | "48" | "58" if !list[i].contains(':') => {
                i += match list.get(i + 1).copied() {
                    Some("5") => 2,
                    Some("2") => 4,
                    _ => 0,
                };
            }
            _ => {}
        }
        i += 1;
    }
}

/// The lines of a capture, with the dim attribute followed across them: a
/// `capture-pane -e` run carries attributes from one line to the next.
/// Text with no escape sequences gives every line `dim: false`.
fn screen_lines(text: &str) -> Vec<Line> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut first_dim: Option<bool> = None;
    let mut dim = false;
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\u{1b}' => match chars.next() {
                Some('[') => {
                    let mut params = String::new();
                    for p in chars.by_ref() {
                        if ('\u{40}'..='\u{7e}').contains(&p) {
                            if p == 'm' {
                                apply_sgr(&params, &mut dim);
                            }
                            break;
                        }
                        params.push(p);
                    }
                }
                Some(']') => {
                    while let Some(p) = chars.next() {
                        if p == '\u{7}' || (p == '\u{1b}' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\n' => {
                out.push(Line {
                    text: std::mem::take(&mut cur).to_lowercase(),
                    dim: first_dim.take().unwrap_or(false),
                });
            }
            '\r' => {}
            c => {
                if first_dim.is_none() && !c.is_whitespace() && !matches!(c, '│' | '┃' | '|') {
                    first_dim = Some(dim);
                }
                cur.push(c);
            }
        }
    }
    if !cur.is_empty() {
        out.push(Line {
            text: cur.to_lowercase(),
            dim: first_dim.unwrap_or(false),
        });
    }
    out
}

/// Whether a lowercased screen line carries the menu cursor.
fn has_cursor(line: &str) -> bool {
    let box_side = |c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '|');
    line.trim_matches(box_side).starts_with(['>', '❯'])
}

/// Whether the text of a menu line is the copy option.
pub fn is_copy_option(t: &str) -> bool {
    t.starts_with(COPY_OPTION[0]) && t.ends_with(COPY_OPTION[1])
}

/// The menu's verdict, when `lines` hold the account menu.
fn menu(lines: &[Line]) -> Option<MoveScreen> {
    let text = |i: usize| menu_line_text(&lines[i].text);
    let exit = (0..lines.len()).rfind(|&i| text(i) == EXIT_OPTION)?;
    let dont_ask = (0..lines.len()).find(|&i| text(i).starts_with(DONT_ASK_AGAIN));
    let copy = (0..lines.len()).find(|&i| is_copy_option(text(i)));
    let (target_line, choice) = match (dont_ask, copy) {
        (Some(a), _) => (a, Choice::DontAskAgain),
        (None, Some(c)) => (c, Choice::Copy),
        (None, None) => return None,
    };
    let known = [Some(exit), dont_ask, copy]
        .into_iter()
        .flatten()
        .chain((0..lines.len()).filter(|&i| text(i) == CHANGE_LOGIN));
    let lo = known.clone().min().unwrap_or(exit);
    let hi = known.max().unwrap_or(exit);
    let around = lo.saturating_sub(MENU_LINES_ABOVE)..=hi;
    let mut cursors = around.filter(|&i| has_cursor(&lines[i].text));
    let (Some(at), None) = (cursors.next(), cursors.next()) else {
        return Some(MoveScreen::MenuSelectionUnproven);
    };
    if at < lo {
        return Some(MoveScreen::MenuSelectionUnproven);
    }
    let options: Vec<usize> = (lo..=hi)
        .filter(|&i| !lines[i].text.trim().is_empty())
        .collect();
    let place = |line: usize| options.iter().position(|&i| i == line);
    match (place(at), place(target_line)) {
        (Some(cursor), Some(target)) => Some(MoveScreen::Menu {
            cursor,
            target,
            choice,
        }),
        _ => Some(MoveScreen::MenuSelectionUnproven),
    }
}

/// The confirmation screen's verdict, when `lines` hold it.
fn confirm(lines: &[Line]) -> Option<MoveScreen> {
    let text = |i: usize| menu_line_text(&lines[i].text);
    let titled = lines.iter().any(|l| {
        let t = menu_line_text(&l.text);
        CONFIRM_TITLES.iter().any(|p| t.starts_with(p))
            || l.text.contains(CONFIRM_TEXT)
            || l.text.contains(CONFIRM_MARKER)
    });
    if !titled {
        return None;
    }
    let shown = |title: &str| {
        lines
            .iter()
            .any(|l| menu_line_text(&l.text).starts_with(title))
    };
    // The title names the form; with no title on screen, the marker that
    // only the copy form carries does.
    let form = match (shown(CONFIRM_TITLES[0]), shown(CONFIRM_TITLES[1])) {
        (true, false) => Some(Choice::Copy),
        (false, true) => Some(Choice::DontAskAgain),
        (false, false) if lines.iter().any(|l| l.text.contains(CONFIRM_MARKER)) => {
            Some(Choice::Copy)
        }
        _ => None,
    };
    let go = (0..lines.len()).rfind(|&i| text(i) == CONFIRM_OPTIONS[1])?;
    let cont = (0..go)
        .rev()
        .find(|&i| !lines[i].text.trim().is_empty())
        .filter(|&i| text(i) == CONFIRM_OPTIONS[0])?;
    let pair = [&lines[cont], &lines[go]];
    if pair.iter().any(|l| l.dim) {
        return Some(MoveScreen::ConfirmUnproven);
    }
    match pair.map(|l| has_cursor(&l.text)) {
        [true, false] => Some(MoveScreen::Confirm {
            on_continue: true,
            form,
        }),
        [false, true] => Some(MoveScreen::Confirm {
            on_continue: false,
            form,
        }),
        _ => Some(MoveScreen::ConfirmUnproven),
    }
}

/// Whether lowercased screen `lines` positively show the session at its
/// input prompt with no turn running, which is how
/// [`AT_PROMPT`] is told from [`keys::SCREEN_UNKNOWN`].
///
/// Three things must all be on screen; a screen missing any of them is not
/// this one, so a frame that cannot be read as idle is never taken for it:
///
/// * a horizontal rule (the top of Claude Code's input box),
/// * the input line under it: the next line with text starts with `>` or
///   `❯`, inside box sides or not, with or without a draft typed, and
/// * a finished reply above the rule: going up from the rule past blank
///   and indented lines (a reply's continuation lines, `⎿` tool output, a
///   tip or a task list), the first line that starts in the first column
///   is a reply bullet (`●` or `⏺`).
///
/// A running turn draws its working line (a spinner glyph and a verb, then
/// timer, tokens and `esc to interrupt`) in the first column between the
/// reply and the input box. That line is not a reply bullet, so the screen
/// is not this one, whatever the line says and however much of it the pane
/// is wide enough to show. A turn just submitted, with no reply drawn yet,
/// has the submitted prompt (`> …`) there instead, and is not this one
/// either.
pub fn at_input_prompt(lines: &[&str]) -> bool {
    let box_side = |c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '|');
    let input_under = |rule: usize| {
        lines[rule + 1..]
            .iter()
            .map(|l| l.trim_matches(box_side))
            .find(|t| !t.is_empty())
            .is_some_and(|t| t.starts_with(['>', '❯']))
    };
    let Some(rule) = (0..lines.len())
        .rev()
        .find(|&i| keys::is_rule(lines[i].trim()) && input_under(i))
    else {
        return false;
    };
    lines[..rule]
        .iter()
        .rev()
        .find(|l| !l.trim().is_empty() && !l.starts_with(char::is_whitespace))
        .is_some_and(|l| l.starts_with(['●', '⏺']))
}

/// The verdict on text tmux printed for a pane after a move, with or
/// without its escape sequences: the one place these screens are matched.
/// A selection is looked for only among the lines of the menu itself, so a
/// `>` elsewhere, such as a submitted prompt, cannot prove one.
pub fn classify(capture: &[u8]) -> MoveScreen {
    let head = &capture[..capture.len().min(MAX_CAPTURE_BYTES)];
    let raw = String::from_utf8_lossy(head);
    let lines = screen_lines(&raw);
    if lines.iter().all(|l| l.text.trim().is_empty()) {
        return MoveScreen::Unrecognised(SCREEN_UNREADABLE);
    }
    if let Some(screen) = menu(&lines) {
        return screen;
    }
    if let Some(screen) = confirm(&lines) {
        return screen;
    }
    let plain: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    let none = if plain.iter().any(|l| l.contains(RUNNING_TEXT)) {
        MoveScreen::Unrecognised(TURN_RUNNING)
    } else if at_input_prompt(&plain) {
        MoveScreen::Unrecognised(AT_PROMPT)
    } else {
        MoveScreen::Unrecognised(SCREEN_UNKNOWN)
    };
    let refusal = |l: &str| l.contains(NOTHING_SENT);
    if let Some(i) = plain.iter().rposition(|l| refusal(l)) {
        return match keys::last_turn(&plain, &refusal) {
            Some(t) if t > i => none,
            _ => MoveScreen::NothingSent,
        };
    }
    none
}

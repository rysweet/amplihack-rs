//! What a proved pane shows after a login move (issue #3777): the screens
//! `move-resume` answers, matched by their own text and never by position.
//!
//! Claude Code refuses to send a turn for a session another account
//! started. It prints [`NOTHING_SENT`] and, when the session goes on, asks
//! through the account-change menu whether it may continue as the new
//! account. The menu's option lines are read by text, with the one rule
//! the limit path uses ([`keys::menu_line_text`]). The selected option is
//! the one menu line that carries the cursor (`>` or `❯`). Enter is
//! answered only when that line is [`DONT_ASK_AGAIN`]. The menu counts only
//! with both [`DONT_ASK_AGAIN`] and [`EXIT_OPTION`] present as option
//! lines, so Enter is never sent while `Exit Claude Code` is the selected
//! line.
//!
//! Nothing read here is returned or logged: the verdict is one of
//! [`MoveScreen`]'s values, and each refusal carries a fixed word.

use super::keys::{self, SCREEN_UNKNOWN, SCREEN_UNREADABLE, menu_line_text};

/// The sentence Claude Code prints when a move stops a turn, lowercased.
pub const NOTHING_SENT: &str = "this session belongs to another account, so nothing was sent.";
/// The menu option the owner approved for rotator moves, lowercased. The
/// menu may follow it with ` for <login>`, so an option line is matched by
/// its start.
pub const DONT_ASK_AGAIN: &str = "continue, and don't ask again";
/// The menu option that ends the session, lowercased.
pub const EXIT_OPTION: &str = "exit claude code";
/// The text that marks the confirm screen after the menu, lowercased.
pub const CONFIRM_MARKER: &str =
    "from then on, this conversation's loops and scheduled tasks can run";
/// The confirm screen's option that goes on, lowercased; the whole line.
pub const CONFIRM_OPTION: &str = "continue";

/// `detail` for a menu whose selected line is not [`DONT_ASK_AGAIN`], or
/// whose selection could not be proved.
pub const SELECTION_UNPROVEN: &str = "selection-unproven";
/// `detail` for a confirm screen not directly after this hook's menu
/// answer, or whose selected line is not [`CONFIRM_OPTION`].
pub const CONFIRM_UNPROVEN: &str = "confirm-unproven";
/// `detail` for a screen that has not moved on after this hook's own keys
/// answered it.
pub const MOVE_UNPROVEN: &str = "move-unproven";

/// Every `detail` word the move path adds to `screen-unrecognised`, beside
/// [`keys::SCREEN_UNREADABLE`] and [`keys::SCREEN_UNKNOWN`].
pub const MOVE_REASONS: [&str; 3] = [SELECTION_UNPROVEN, CONFIRM_UNPROVEN, MOVE_UNPROVEN];

/// Longest capture looked at, as for the limit path's screen check.
const MAX_CAPTURE_BYTES: usize = 64 * 1024;
/// Lines above the first matched menu option that may still hold the
/// menu's own cursor (its other options can precede `don't ask again`).
const MENU_LINES_ABOVE: usize = 4;
/// Lines below the confirm text that may hold its options.
const CONFIRM_LINES_BELOW: usize = 15;

/// The verdict on what the proved pane shows after a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveScreen {
    /// [`NOTHING_SENT`] is on screen below any conversation turn, and no
    /// menu is.
    NothingSent,
    /// The account-change menu, with [`DONT_ASK_AGAIN`] the selected line.
    MenuDontAskSelected,
    /// The account-change menu, with another line selected or no single
    /// selected line.
    MenuSelectionUnproven,
    /// The confirm screen, with [`CONFIRM_OPTION`] the selected line.
    ConfirmContinueSelected,
    /// The confirm screen without a proved [`CONFIRM_OPTION`] selection.
    ConfirmUnproven,
    /// None of these, or an unreadable screen; the reason is a fixed word.
    Unrecognised(&'static str),
}

/// Whether a lowercased screen line carries the menu cursor.
fn has_cursor(line: &str) -> bool {
    let box_side = |c: char| c.is_whitespace() || matches!(c, '│' | '┃' | '|');
    line.trim_matches(box_side).starts_with(['>', '❯'])
}

/// Among `lines`, `Some(true)` when exactly one carries the cursor and its
/// text is one `wanted` accepts, `Some(false)` when exactly one carries it
/// and it is another, `None` when the selection cannot be proved.
fn selection(lines: &[&str], wanted: impl Fn(&str) -> bool) -> Option<bool> {
    let mut selected = lines.iter().filter(|l| has_cursor(l));
    let line = selected.next()?;
    if selected.next().is_some() {
        return None;
    }
    Some(wanted(menu_line_text(line)))
}

/// The verdict on text tmux printed for a pane after a move: the one place
/// these screens are matched. A selection is looked for only among the
/// lines of the menu or confirm screen itself, so a `>` elsewhere, such as
/// a submitted prompt, cannot prove one; two cursor lines there leave the
/// selection unproven.
pub fn classify(capture: &[u8]) -> MoveScreen {
    let head = &capture[..capture.len().min(MAX_CAPTURE_BYTES)];
    if head.iter().all(u8::is_ascii_whitespace) {
        return MoveScreen::Unrecognised(SCREEN_UNREADABLE);
    }
    let text = String::from_utf8_lossy(head).to_lowercase();
    let lines: Vec<&str> = text.lines().collect();
    let dont_ask = |t: &str| t.starts_with(DONT_ASK_AGAIN);
    let ask = lines.iter().position(|l| dont_ask(menu_line_text(l)));
    let exit = lines.iter().rposition(|l| menu_line_text(l) == EXIT_OPTION);
    if let (Some(a), Some(e)) = (ask, exit) {
        let lo = a.min(e).saturating_sub(MENU_LINES_ABOVE);
        return match selection(&lines[lo..=a.max(e)], dont_ask) {
            Some(true) => MoveScreen::MenuDontAskSelected,
            _ => MoveScreen::MenuSelectionUnproven,
        };
    }
    if let Some(m) = lines.iter().position(|l| l.contains(CONFIRM_MARKER)) {
        let hi = (m + CONFIRM_LINES_BELOW).min(lines.len() - 1);
        return match selection(&lines[m..=hi], |t| t == CONFIRM_OPTION) {
            Some(true) => MoveScreen::ConfirmContinueSelected,
            _ => MoveScreen::ConfirmUnproven,
        };
    }
    let refusal = |l: &str| l.contains(NOTHING_SENT);
    if let Some(i) = lines.iter().rposition(|l| refusal(l)) {
        return match keys::last_turn(&lines, &refusal) {
            Some(t) if t > i => MoveScreen::Unrecognised(SCREEN_UNKNOWN),
            _ => MoveScreen::NothingSent,
        };
    }
    MoveScreen::Unrecognised(SCREEN_UNKNOWN)
}

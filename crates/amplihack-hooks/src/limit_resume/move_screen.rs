//! What a proved pane shows after a login move (issue #3777): the screens
//! `move-resume` answers, matched by their own text and never by position.
//!
//! Claude Code refuses to send a turn for a session another account
//! started. It prints [`NOTHING_SENT`] and, when the user goes on, asks
//! through the account-change menu whether the session may continue as the
//! new account. The menu's option lines are read by text: the selected
//! option is the one line that carries the cursor (`>` or `❯`). Enter is
//! answered only when that line is [`DONT_ASK_AGAIN`]; it can never be
//! sent while [`EXIT_OPTION`] is selected, because the menu is recognised
//! only with both lines present and the selected one proved.
//!
//! Nothing read here is returned or logged: the verdict is one of
//! [`MoveScreen`]'s values, and each refusal carries a fixed word.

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
/// `detail` for a screen that does not move on after this hook's keys.
pub const MOVE_UNPROVEN: &str = "move-unproven";
/// `detail` for a move that does not qualify: not the rotator's own move
/// between plan logins inside this session's turn.
pub const NOT_A_ROTATOR_MOVE: &str = "not-a-rotator-move";

/// Every `detail` word the move path adds to `screen-unrecognised`.
pub const MOVE_REASONS: [&str; 4] = [
    SELECTION_UNPROVEN,
    CONFIRM_UNPROVEN,
    MOVE_UNPROVEN,
    NOT_A_ROTATOR_MOVE,
];

/// Longest capture looked at, as for the limit path's screen check.
const MAX_CAPTURE_BYTES: usize = 64 * 1024;

/// The verdict on what the proved pane shows after a move.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MoveScreen {
    /// [`NOTHING_SENT`] is on screen and no menu is.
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

/// One option line: whether it carries the cursor, and its text with the
/// border, the cursor and any `1.` number taken off.
fn option_line(line: &str) -> (bool, &str) {
    let t = line.trim().trim_matches('│').trim();
    let (selected, t) = match t.strip_prefix('❯').or_else(|| t.strip_prefix('>')) {
        Some(rest) => (true, rest.trim_start()),
        None => (false, t),
    };
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let t = if digits > 0 {
        t[digits..].strip_prefix('.').map_or(t, str::trim_start)
    } else {
        t
    };
    (selected, t.trim_end())
}

/// The menu text of an option line, as [`classify`] reads it. Public so
/// tests and readers share the one rule.
pub fn menu_line_text(line: &str) -> &str {
    option_line(line).1
}

/// The selected line among `lines` matching `is_option`: `Some(true)` when
/// exactly one cursor line is present and it is the one `wanted` accepts,
/// `Some(false)` when exactly one cursor line is present and it is another,
/// `None` when the selection cannot be proved.
fn selection(lines: &[&str], wanted: impl Fn(&str) -> bool) -> Option<bool> {
    let mut selected = lines.iter().map(|l| option_line(l)).filter(|(s, _)| *s);
    let (_, text) = selected.next()?;
    if selected.next().is_some() {
        return None;
    }
    Some(wanted(text))
}

/// Lines above the first matched menu option that may still hold the
/// menu's own cursor (its first option precedes "don't ask again").
const MENU_LINES_ABOVE: usize = 4;
/// Lines below the confirm text that may hold its options.
const CONFIRM_LINES_BELOW: usize = 15;

/// The verdict on text tmux printed for a pane after a move. The one place
/// these screens are matched. A selection is looked for only among the
/// lines of the menu or confirm screen itself, so a `>` elsewhere on the
/// screen, such as a quoted prompt, makes the selection unproven rather
/// than proved.
pub fn classify(capture: &[u8]) -> MoveScreen {
    let head = &capture[..capture.len().min(MAX_CAPTURE_BYTES)];
    if head.iter().all(u8::is_ascii_whitespace) {
        return MoveScreen::Unrecognised(super::keys::SCREEN_UNREADABLE);
    }
    let text = String::from_utf8_lossy(head).to_lowercase();
    let lines: Vec<&str> = text.lines().collect();
    let find = |f: &dyn Fn(&str) -> bool| -> Vec<usize> {
        (0..lines.len())
            .filter(|&i| f(menu_line_text(lines[i])))
            .collect()
    };
    let dont_ask = |t: &str| t.starts_with(DONT_ASK_AGAIN);
    let asks = find(&dont_ask);
    let exits = find(&|t: &str| t.starts_with(EXIT_OPTION));
    if let (Some(&a), Some(&e)) = (asks.first(), exits.last()) {
        let lo = a.min(e).saturating_sub(MENU_LINES_ABOVE);
        let hi = a.max(e);
        return match selection(&lines[lo..=hi], dont_ask) {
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
    if text.contains(NOTHING_SENT) {
        return MoveScreen::NothingSent;
    }
    MoveScreen::Unrecognised(super::keys::SCREEN_UNKNOWN)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn option_lines_lose_border_cursor_and_number() {
        assert_eq!(
            option_line("│ ❯ 2. Continue, and don't ask again │"),
            (true, "Continue, and don't ask again")
        );
        assert_eq!(
            option_line("    3. Exit Claude Code"),
            (false, "Exit Claude Code")
        );
        assert_eq!(option_line("> Continue"), (true, "Continue"));
    }
}

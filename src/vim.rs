//! The optional vim-style keyboard layer.
//!
//! A tiny, pure state machine (count prefix + pending operator) that turns keystrokes into
//! [`Command`]s. It knows nothing about GPUI, so it is trivially unit-testable; the view
//! feeds it the keys that no GPUI keybinding claimed.

use crate::model::Tool;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    Left,
    Right,
    Up,
    Down,
    /// `w` / `e`: a big step right.
    WordRight,
    /// `b`: a big step left.
    WordLeft,
    /// `{`: a big step up.
    ParaUp,
    /// `}`: a big step down.
    ParaDown,
    /// `ctrl-u`
    HalfUp,
    /// `ctrl-d`
    HalfDown,
    /// `0` / `^`
    LineStart,
    /// `$`
    LineEnd,
    /// `gg`
    Top,
    /// `G`
    Bottom,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// Move the cursor; `fast` is the Shift (×10) variant of `hjkl`/arrows.
    Move {
        motion: Motion,
        fast: bool,
    },
    /// `v` / `space`: start a shape at the cursor, or finish the one in progress.
    Anchor,
    /// `o`: swap the fixed and moving corners of the shape in progress.
    SwapAnchor,
    Tool(Tool),
    /// `tab`
    CycleColor,
    /// `f`: toggle the spotlight (dim everything outside highlights).
    ToggleFocus,
    /// `[` / `]`
    Stroke(i8),
    /// `dd`
    DeleteLast,
    /// `u`
    Undo,
    /// `ctrl-r`
    Redo,
    /// `y`: copy to the clipboard and exit.
    Yank,
    /// `q`
    Quit,
    /// `?`
    Help,
    /// `t`
    CycleTheme,
    /// `T`
    CycleFont,
    /// `m`: region → freeform → window → full screen.
    CycleMode,
    /// `F`: no fill → 25% → 50% → solid (boxes and circles).
    CycleFill,
    /// `S`: drop shadow on new shapes.
    ToggleShadow,
    /// `Y`: copy the text in the selection (OCR).
    CopyText,
    /// `D`: black out emails and phone numbers; again to remove them.
    Redact,
    /// `Q`: read a QR code in the selection.
    Qr,
    /// `B`: trim plain borders off the selection.
    AutoCrop,
    /// `R`: record the selection as a video.
    Record,
    /// `W`, `5W`: capture again after a delay (seconds; 3 without a count).
    Delay(u32),
    /// `Z`: magnifier loupe.
    ToggleLoupe,
    /// `M`: the "More" panel (extra tools and actions).
    More,
}

/// A keystroke, decoupled from GPUI's type.
#[derive(Clone, Copy, Debug)]
pub struct Key<'a> {
    /// The key name, e.g. `"h"`, `"left"`, `"space"`.
    pub key: &'a str,
    /// The character it types, e.g. `"H"` for shift-h; `None` with ctrl held.
    pub ch: Option<&'a str>,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Feed {
    /// A complete command, to be applied `count` times (count is always ≥ 1).
    Command(Command, u32),
    /// The key extended a count or operator; wait for more.
    Pending,
    /// Not a vim key; pending state was reset.
    Unhandled,
}

const MAX_COUNT: u32 = 9_999;

#[derive(Debug, Default)]
pub struct Vim {
    count: Option<u32>,
    pending: Option<char>,
}

impl Vim {
    /// Pending input to display, e.g. `"12d"`.
    pub fn pending_display(&self) -> Option<String> {
        if self.count.is_none() && self.pending.is_none() {
            return None;
        }
        let mut s = self.count.map(|c| c.to_string()).unwrap_or_default();
        s.extend(self.pending);
        Some(s)
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn feed(&mut self, key: Key<'_>) -> Feed {
        let feed = self.decode(key);
        if !matches!(feed, Feed::Pending) {
            self.reset();
        }
        feed
    }

    fn decode(&mut self, key: Key<'_>) -> Feed {
        use Command::*;
        use Motion::*;

        let explicit_count = self.count;
        let count = self.count.unwrap_or(1);
        let cmd = |c| Feed::Command(c, count);
        let mv = |motion, fast| Feed::Command(Move { motion, fast }, count);

        // Windows sets Ctrl+Alt for AltGr; treat that as plain character input when `ch` is set.
        let altgr = key.ctrl && key.alt && key.ch.is_some();
        let ctrl = key.ctrl && !altgr;
        let alt = key.alt && !altgr;

        if alt {
            return Feed::Unhandled;
        }

        // Operator-pending (`g` / `d`): any non-matching key (including arrows, Space, Tab, Ctrl)
        // must abort the pending operator rather than bypassing it.
        if let Some(op) = self.pending.take() {
            if ctrl {
                return Feed::Unhandled;
            }
            let Some(c) = key.ch.and_then(single_char) else {
                return Feed::Unhandled;
            };
            return match (op, c) {
                ('g', 'g') => mv(Top, false),
                ('d', 'd') => cmd(DeleteLast),
                _ => Feed::Unhandled,
            };
        }

        if ctrl {
            if key.shift {
                return Feed::Unhandled;
            }
            return match key.key {
                "d" => mv(HalfDown, false),
                "u" => mv(HalfUp, false),
                "r" => cmd(Redo),
                _ => Feed::Unhandled,
            };
        }

        match key.key {
            "left" => return mv(Left, key.shift),
            "right" => return mv(Right, key.shift),
            "up" => return mv(Up, key.shift),
            "down" => return mv(Down, key.shift),
            "space" => return cmd(Anchor),
            "tab" => return cmd(CycleColor),
            _ => {}
        }

        let Some(c) = key.ch.and_then(single_char) else {
            return Feed::Unhandled;
        };

        if let Some(d) = c.to_digit(10)
            && (d != 0 || self.count.is_some())
        {
            self.count = Some((self.count.unwrap_or(0) * 10 + d).min(MAX_COUNT));
            return Feed::Pending;
        }

        match c {
            'h' => mv(Left, false),
            'j' => mv(Down, false),
            'k' => mv(Up, false),
            'l' => mv(Right, false),
            'H' => mv(Left, true),
            'J' => mv(Down, true),
            'K' => mv(Up, true),
            'L' => mv(Right, true),
            'w' | 'e' => mv(WordRight, false),
            'b' => mv(WordLeft, false),
            '{' => mv(ParaUp, false),
            '}' => mv(ParaDown, false),
            '0' | '^' => mv(LineStart, false),
            '$' => mv(LineEnd, false),
            'G' => mv(Bottom, false),
            'g' | 'd' => {
                self.pending = Some(c);
                Feed::Pending
            }
            'v' => cmd(Anchor),
            'o' => cmd(SwapAnchor),
            'f' => cmd(ToggleFocus),
            'F' => cmd(CycleFill),
            'S' => cmd(ToggleShadow),
            'Y' => cmd(CopyText),
            'D' => cmd(Redact),
            'Q' => cmd(Qr),
            'B' => cmd(AutoCrop),
            'R' => cmd(Record),
            'W' => Feed::Command(Delay(explicit_count.unwrap_or(3).min(60)), 1),
            'Z' => cmd(ToggleLoupe),
            'M' => cmd(More),
            '[' => cmd(Stroke(-1)),
            ']' => cmd(Stroke(1)),
            'u' => cmd(Undo),
            'y' => cmd(Yank),
            'q' => cmd(Quit),
            '?' => cmd(Help),
            't' => cmd(CycleTheme),
            'T' => cmd(CycleFont),
            'm' => cmd(CycleMode),
            c => match crate::model::Tool::ALL.into_iter().find(|t| t.key().chars().eq([c])) {
                Some(tool) => cmd(Tool(tool)),
                None => Feed::Unhandled,
            },
        }
    }
}

fn single_char(s: &str) -> Option<char> {
    let mut it = s.chars();
    let c = it.next()?;
    it.next().is_none().then_some(c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ch(c: &'static str) -> Key<'static> {
        Key { key: c, ch: Some(c), ctrl: false, alt: false, shift: false }
    }

    fn feed_all(vim: &mut Vim, keys: &[&'static str]) -> Vec<Feed> {
        keys.iter().map(|k| vim.feed(ch(k))).collect()
    }

    #[test]
    fn count_prefix_multiplies() {
        let mut vim = Vim::default();
        let out = feed_all(&mut vim, &["2", "0", "l"]);
        assert_eq!(out[2], Feed::Command(Command::Move { motion: Motion::Right, fast: false }, 20));
    }

    #[test]
    fn bare_zero_is_line_start() {
        let mut vim = Vim::default();
        assert_eq!(
            vim.feed(ch("0")),
            Feed::Command(Command::Move { motion: Motion::LineStart, fast: false }, 1)
        );
    }

    #[test]
    fn gg_and_dd_sequences() {
        let mut vim = Vim::default();
        let out = feed_all(&mut vim, &["g", "g", "d", "d"]);
        assert_eq!(out[0], Feed::Pending);
        assert_eq!(out[1], Feed::Command(Command::Move { motion: Motion::Top, fast: false }, 1));
        assert_eq!(out[3], Feed::Command(Command::DeleteLast, 1));
    }

    #[test]
    fn invalid_sequence_resets_state() {
        let mut vim = Vim::default();
        let out = feed_all(&mut vim, &["3", "g", "z", "l"]);
        assert_eq!(out[2], Feed::Unhandled);
        assert_eq!(out[3], Feed::Command(Command::Move { motion: Motion::Right, fast: false }, 1));
        assert_eq!(vim.pending_display(), None);
    }

    #[test]
    fn ctrl_keys() {
        let mut vim = Vim::default();
        let k = Key { key: "d", ch: None, ctrl: true, alt: false, shift: false };
        assert_eq!(
            vim.feed(k),
            Feed::Command(Command::Move { motion: Motion::HalfDown, fast: false }, 1)
        );
    }

    #[test]
    fn tool_keys_and_delay_count() {
        let mut vim = Vim::default();
        assert_eq!(vim.feed(ch("a")), Feed::Command(Command::Tool(crate::model::Tool::Arrow), 1));
        assert_eq!(vim.feed(ch("E")), Feed::Command(Command::Tool(crate::model::Tool::Eraser), 1));
        assert_eq!(vim.feed(ch("W")), Feed::Command(Command::Delay(3), 1));
        let out = feed_all(&mut vim, &["1", "0", "W"]);
        assert_eq!(out[2], Feed::Command(Command::Delay(10), 1));
    }

    #[test]
    fn every_tool_key_is_reachable() {
        for tool in crate::model::Tool::ALL {
            let mut vim = Vim::default();
            assert_eq!(vim.feed(ch(tool.key())), Feed::Command(Command::Tool(tool), 1), "{tool:?}");
        }
    }

    #[test]
    fn count_is_capped() {
        let mut vim = Vim::default();
        feed_all(&mut vim, &["9", "9", "9", "9", "9"]);
        assert_eq!(vim.pending_display().as_deref(), Some("9999"));
    }

    #[test]
    fn pending_operator_aborts_on_arrows_space_and_ctrl() {
        let mut vim = Vim::default();
        assert_eq!(vim.feed(ch("d")), Feed::Pending);
        assert_eq!(
            vim.feed(Key { key: "right", ch: None, ctrl: false, alt: false, shift: false }),
            Feed::Unhandled
        );
        assert_eq!(vim.pending_display(), None);

        assert_eq!(vim.feed(ch("g")), Feed::Pending);
        assert_eq!(
            vim.feed(Key { key: "space", ch: Some(" "), ctrl: false, alt: false, shift: false }),
            Feed::Unhandled
        );
    }

    #[test]
    fn altgr_brackets_and_ctrl_shift_guard() {
        let mut vim = Vim::default();
        assert_eq!(
            vim.feed(Key { key: "8", ch: Some("["), ctrl: true, alt: true, shift: false }),
            Feed::Command(Command::Stroke(-1), 1)
        );
        assert_eq!(
            vim.feed(Key { key: "r", ch: None, ctrl: true, alt: false, shift: true }),
            Feed::Unhandled
        );
    }
}

//! ANSI escape sequence parser and terminal state accumulator.
//!
//! Uses the `vte` crate to parse VT100/ANSI escape codes and builds a
//! scrollback buffer of `TerminalLine`s ready for rendering in iced.
//!
//! # Hardening notes
//!
//! This parser is deliberately defensive so that untrusted/malformed PTY
//! output (e.g. from a forensic image of a hostile disk, or a runaway
//! process) can never exhaust memory or panic the host application:
//!
//! * Scrollback is bounded by `max_lines`; committed lines beyond the cap
//!   are evicted from the front.
//! * Each line is bounded by `max_cols`; printable output wider than the cap
//!   wraps onto a new line instead of growing a single line without bound.
//! * All SGR colour indices and parameters are clamped to valid ranges, so an
//!   extreme parameter (e.g. `38;5;99999`) can never panic or overflow.
//! * `vte` performs the UTF-8 decoding internally and substitutes U+FFFD for
//!   invalid byte sequences, so `feed` accepts arbitrary bytes safely.

use vte::{Parser, Perform};

// ──────────────────────────────────────────────────────────────────────────────
// Limits
// ──────────────────────────────────────────────────────────────────────────────

/// Default maximum number of columns (characters) retained per line.
///
/// A flood of bytes with no newline can otherwise grow a single line without
/// bound; once a line reaches this width it wraps onto a fresh line.
pub const DEFAULT_MAX_COLS: usize = 4096;

/// Hard lower bound for the scrollback cap. `max_lines` of 0 is meaningless
/// (it would evict every line immediately), so it is clamped up to this.
const MIN_MAX_LINES: usize = 1;

/// Hard lower bound for the column cap.
const MIN_MAX_COLS: usize = 1;

/// Tab stop width used when expanding `\t`.
const TAB_WIDTH: usize = 8;

// ──────────────────────────────────────────────────────────────────────────────
// Color types
// ──────────────────────────────────────────────────────────────────────────────

/// Terminal colour (maps to iced `Color` in the UI layer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnsiColor {
    /// xterm 256-colour index
    Indexed(u8),
    /// 24-bit RGB
    Rgb(u8, u8, u8),
    /// Terminal default foreground
    DefaultFg,
    /// Terminal default background
    DefaultBg,
}

impl AnsiColor {
    /// Convert to an `[f32; 4]` RGBA tuple for iced.
    pub fn to_rgba(&self) -> [f32; 4] {
        match self {
            AnsiColor::DefaultFg => [0.91, 0.929, 0.953, 1.0],
            AnsiColor::DefaultBg => [0.039, 0.047, 0.059, 1.0],
            AnsiColor::Rgb(r, g, b) => {
                [*r as f32 / 255.0, *g as f32 / 255.0, *b as f32 / 255.0, 1.0]
            }
            AnsiColor::Indexed(i) => indexed_to_rgba(*i),
        }
    }
}

/// Map xterm 256-colour index to RGBA.
fn indexed_to_rgba(i: u8) -> [f32; 4] {
    // Standard 16 colours
    let (r, g, b): (u8, u8, u8) = match i {
        0 => (0, 0, 0),
        1 => (170, 0, 0),
        2 => (0, 170, 0),
        3 => (170, 85, 0),
        4 => (0, 0, 170),
        5 => (170, 0, 170),
        6 => (0, 170, 170),
        7 => (170, 170, 170),
        8 => (85, 85, 85),
        9 => (255, 85, 85),
        10 => (85, 255, 85),
        11 => (255, 255, 85),
        12 => (85, 85, 255),
        13 => (255, 85, 255),
        14 => (85, 255, 255),
        15 => (255, 255, 255),
        16..=231 => {
            // 6x6x6 colour cube
            let idx = i - 16;
            let b_val = idx % 6;
            let g_val = (idx / 6) % 6;
            let r_val = idx / 36;
            // `55 + v * 40` for v in 1..=5 stays within u8 (max 255), but use
            // saturating arithmetic so the mapping can never overflow/panic.
            let scale = |v: u8| {
                if v == 0 {
                    0
                } else {
                    55u8.saturating_add(v.saturating_mul(40))
                }
            };
            (scale(r_val), scale(g_val), scale(b_val))
        }
        232..=255 => {
            // Greyscale ramp. `8 + (i - 232) * 10` reaches 238 at i=255, within
            // u8, but keep it saturating for safety.
            let level = 8u8.saturating_add((i - 232).saturating_mul(10));
            (level, level, level)
        }
    };
    [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0]
}

// ──────────────────────────────────────────────────────────────────────────────
// Terminal state
// ──────────────────────────────────────────────────────────────────────────────

/// A styled text span within a terminal line.
#[derive(Debug, Clone)]
pub struct TerminalSpan {
    pub text: String,
    pub fg: AnsiColor,
    pub bg: AnsiColor,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Default for TerminalSpan {
    fn default() -> Self {
        Self {
            text: String::new(),
            fg: AnsiColor::DefaultFg,
            bg: AnsiColor::DefaultBg,
            bold: false,
            italic: false,
            underline: false,
        }
    }
}

impl TerminalSpan {
    /// A fresh span that inherits the current styling but has empty text.
    fn restyled(&self) -> Self {
        Self {
            text: String::new(),
            ..self.clone()
        }
    }
}

/// A full line of terminal output.
#[derive(Debug, Clone, Default)]
pub struct TerminalLine {
    pub spans: Vec<TerminalSpan>,
}

impl TerminalLine {
    /// Returns all text content concatenated.
    pub fn plain_text(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }
}

/// Accumulated terminal state: a scrollback buffer of lines.
pub struct TerminalState {
    pub lines: Vec<TerminalLine>,
    /// Maximum number of lines retained in scrollback (>= 1).
    pub max_lines: usize,
    /// Maximum number of columns (characters) retained per line (>= 1).
    pub max_cols: usize,
    parser: Parser,
    current_line: TerminalLine,
    current_span: TerminalSpan,
    /// Number of printable columns currently accumulated on `current_line`
    /// (including `current_span`). Tracked incrementally to avoid rescanning.
    current_cols: usize,
    /// A carriage return was seen and no printable char has followed yet; the
    /// next printed char restarts the line from column 0 (overwrite).
    cr_pending: bool,
}

impl TerminalState {
    /// Create a new terminal state with a scrollback buffer of `max_lines`.
    ///
    /// `max_lines` is clamped to at least 1. The per-line column cap defaults
    /// to [`DEFAULT_MAX_COLS`]; use [`TerminalState::with_max_cols`] to change
    /// it.
    pub fn new(max_lines: usize) -> Self {
        Self {
            lines: Vec::new(),
            max_lines: max_lines.max(MIN_MAX_LINES),
            max_cols: DEFAULT_MAX_COLS,
            parser: Parser::new(),
            current_line: TerminalLine::default(),
            current_span: TerminalSpan::default(),
            current_cols: 0,
            cr_pending: false,
        }
    }

    /// Builder-style override for the per-line column cap. Clamped to >= 1.
    pub fn with_max_cols(mut self, max_cols: usize) -> Self {
        self.max_cols = max_cols.max(MIN_MAX_COLS);
        self
    }

    /// Feed raw bytes from the PTY into the parser.
    ///
    /// Accepts arbitrary bytes; invalid UTF-8 is handled by `vte` (replaced
    /// with U+FFFD) and never panics.
    pub fn feed(&mut self, data: &[u8]) {
        let mut performer = Performer {
            lines: &mut self.lines,
            current_line: &mut self.current_line,
            current_span: &mut self.current_span,
            current_cols: &mut self.current_cols,
            cr_pending: &mut self.cr_pending,
            max_lines: self.max_lines,
            max_cols: self.max_cols,
        };
        self.parser.advance(&mut performer, data);
    }

    /// Return the last `n` lines of the scrollback buffer.
    pub fn tail(&self, n: usize) -> &[TerminalLine] {
        let start = self.lines.len().saturating_sub(n);
        &self.lines[start..]
    }
}

// ──────────────────────────────────────────────────────────────────────────────
// vte Perform implementation
// ──────────────────────────────────────────────────────────────────────────────

struct Performer<'a> {
    lines: &'a mut Vec<TerminalLine>,
    current_line: &'a mut TerminalLine,
    current_span: &'a mut TerminalSpan,
    current_cols: &'a mut usize,
    cr_pending: &'a mut bool,
    max_lines: usize,
    max_cols: usize,
}

impl<'a> Performer<'a> {
    fn flush_span(&mut self) {
        if !self.current_span.text.is_empty() {
            // Keep the active styling for the next span.
            let next = self.current_span.restyled();
            let span = std::mem::replace(self.current_span, next);
            self.current_line.spans.push(span);
        }
    }

    /// Discard everything accumulated on the current line (cursor to col 0),
    /// preserving the active styling.
    fn clear_current_line(&mut self) {
        self.current_line.spans.clear();
        self.current_span.text.clear();
        *self.current_cols = 0;
    }

    fn commit_line(&mut self) {
        self.flush_span();
        let line = std::mem::take(self.current_line);
        self.lines.push(line);
        *self.current_cols = 0;
        *self.cr_pending = false;
        // Trim scrollback from the front so memory stays bounded by max_lines.
        if self.lines.len() > self.max_lines {
            let overflow = self.lines.len() - self.max_lines;
            self.lines.drain(0..overflow);
        }
    }

    /// Append a single printable character, honouring a pending carriage
    /// return (overwrite-from-start) and the column cap (wrap).
    fn print_char(&mut self, c: char) {
        if *self.cr_pending {
            self.clear_current_line();
            *self.cr_pending = false;
        }
        if *self.current_cols >= self.max_cols {
            // Wrap: commit the full line and continue on a fresh one with the
            // same styling.
            self.commit_line();
        }
        self.current_span.text.push(c);
        *self.current_cols += 1;
    }
}

impl<'a> Perform for Performer<'a> {
    fn print(&mut self, c: char) {
        self.print_char(c);
    }

    fn execute(&mut self, byte: u8) {
        match byte {
            b'\n' | b'\x0b' | b'\x0c' => {
                // LF, VT, FF all move to a new line in a scrollback model.
                self.commit_line();
            }
            b'\r' => {
                // Carriage return: defer. The next printed char (if any)
                // restarts the line; a following LF commits the line intact,
                // so "foo\r\n" keeps "foo".
                *self.cr_pending = true;
            }
            b'\t' => {
                // Expand to the next tab stop with spaces (bounded by max_cols
                // via print_char's wrap logic).
                let next_stop = (*self.current_cols / TAB_WIDTH + 1) * TAB_WIDTH;
                let fill = next_stop.saturating_sub(*self.current_cols).max(1);
                for _ in 0..fill {
                    self.print_char(' ');
                }
            }
            0x08 => {
                // Backspace: remove the last printed char if any.
                if *self.cr_pending {
                    *self.cr_pending = false;
                }
                if self.current_span.text.pop().is_some() {
                    *self.current_cols = self.current_cols.saturating_sub(1);
                } else if let Some(span) = self.current_line.spans.last_mut() {
                    if span.text.pop().is_some() {
                        *self.current_cols = self.current_cols.saturating_sub(1);
                    }
                }
            }
            _ => {}
        }
    }

    fn csi_dispatch(
        &mut self,
        params: &vte::Params,
        _intermediates: &[u8],
        _ignore: bool,
        action: char,
    ) {
        match action {
            'm' => self.sgr_dispatch(params),
            'K' => {
                // Erase in line. Without a column cursor we can only model the
                // "erase entire line" (param 2) case precisely; treat it as a
                // line clear, which also bounds progress-style redraws.
                let mode = params
                    .iter()
                    .next()
                    .and_then(|p| p.first().copied())
                    .unwrap_or(0);
                if mode == 2 {
                    self.clear_current_line();
                    *self.cr_pending = false;
                }
            }
            'J' => {
                // Erase in display with param 2/3 clears the screen; drop the
                // in-progress line so a `clear`/TUI redraw doesn't accumulate.
                let mode = params
                    .iter()
                    .next()
                    .and_then(|p| p.first().copied())
                    .unwrap_or(0);
                if mode == 2 || mode == 3 {
                    self.clear_current_line();
                    *self.cr_pending = false;
                }
            }
            _ => {
                // All other CSI sequences (cursor moves, etc.) are not modelled
                // by this line-based accumulator. They are ignored rather than
                // applied, so no parameter — however extreme — can panic or
                // move an out-of-range cursor.
            }
        }
    }

    fn hook(&mut self, _params: &vte::Params, _intermediates: &[u8], _ignore: bool, _action: char) {
    }

    fn put(&mut self, _byte: u8) {}

    fn unhook(&mut self) {}

    fn osc_dispatch(&mut self, _params: &[&[u8]], _bell_terminated: bool) {}

    fn esc_dispatch(&mut self, _intermediates: &[u8], _ignore: bool, _byte: u8) {}
}

impl<'a> Performer<'a> {
    /// Handle an SGR (Select Graphic Rendition, `CSI ... m`) sequence.
    fn sgr_dispatch(&mut self, params: &vte::Params) {
        // Styling changes start a new span.
        self.flush_span();

        // An empty parameter list is equivalent to `CSI 0 m` (reset).
        if params.is_empty() {
            self.reset_style();
            return;
        }

        let mut iter = params.iter();
        while let Some(param) = iter.next() {
            let code = param.first().copied().unwrap_or(0);
            match code {
                0 => self.reset_style(),
                1 => self.current_span.bold = true,
                3 => self.current_span.italic = true,
                4 => self.current_span.underline = true,
                22 => self.current_span.bold = false,
                23 => self.current_span.italic = false,
                24 => self.current_span.underline = false,
                // Standard foreground colours (30–37)
                30..=37 => {
                    self.current_span.fg = AnsiColor::Indexed((code - 30) as u8);
                }
                38 => {
                    // Extended fg. Colon form packs sub-params into this param
                    // (e.g. `38:5:n`); semicolon form spreads them across the
                    // following params (`38;5;n`).
                    if param.len() >= 2 {
                        self.set_extended_color_from_subparams(true, param);
                    } else {
                        self.set_extended_color_from_params(true, &mut iter);
                    }
                }
                39 => self.current_span.fg = AnsiColor::DefaultFg,
                // Standard background colours (40–47)
                40..=47 => {
                    self.current_span.bg = AnsiColor::Indexed((code - 40) as u8);
                }
                48 => {
                    if param.len() >= 2 {
                        self.set_extended_color_from_subparams(false, param);
                    } else {
                        self.set_extended_color_from_params(false, &mut iter);
                    }
                }
                49 => self.current_span.bg = AnsiColor::DefaultBg,
                // Bright foreground (90–97)
                90..=97 => {
                    self.current_span.fg = AnsiColor::Indexed((code - 90 + 8) as u8);
                }
                // Bright background (100–107)
                100..=107 => {
                    self.current_span.bg = AnsiColor::Indexed((code - 100 + 8) as u8);
                }
                _ => {}
            }
        }
    }

    fn reset_style(&mut self) {
        self.current_span.fg = AnsiColor::DefaultFg;
        self.current_span.bg = AnsiColor::DefaultBg;
        self.current_span.bold = false;
        self.current_span.italic = false;
        self.current_span.underline = false;
    }

    /// Colon form: `38:5:n` / `38:2:r:g:b` — sub-params live inside `param`.
    fn set_extended_color_from_subparams(&mut self, is_fg: bool, param: &[u16]) {
        let sub = param.get(1).copied().unwrap_or(0);
        let color = match sub {
            5 => AnsiColor::Indexed(clamp_u8(param.get(2).copied().unwrap_or(0))),
            2 => {
                // Some encoders insert a colour-space id: 38:2::r:g:b. Accept
                // both 5-element (no id) and 6-element forms by taking the last
                // three present.
                let (r, g, b) = match param.len() {
                    n if n >= 6 => (param[3], param[4], param[5]),
                    _ => (
                        param.get(2).copied().unwrap_or(0),
                        param.get(3).copied().unwrap_or(0),
                        param.get(4).copied().unwrap_or(0),
                    ),
                };
                AnsiColor::Rgb(clamp_u8(r), clamp_u8(g), clamp_u8(b))
            }
            _ => return,
        };
        self.assign_color(is_fg, color);
    }

    /// Semicolon form: `38;5;n` / `38;2;r;g;b` — sub-params are later params.
    fn set_extended_color_from_params(&mut self, is_fg: bool, iter: &mut vte::ParamsIter<'_>) {
        let sub = match iter.next() {
            Some(p) => p.first().copied().unwrap_or(0),
            None => return,
        };
        let color = match sub {
            5 => {
                let idx = iter.next().and_then(|p| p.first().copied()).unwrap_or(0);
                AnsiColor::Indexed(clamp_u8(idx))
            }
            2 => {
                let r = iter.next().and_then(|p| p.first().copied()).unwrap_or(0);
                let g = iter.next().and_then(|p| p.first().copied()).unwrap_or(0);
                let b = iter.next().and_then(|p| p.first().copied()).unwrap_or(0);
                AnsiColor::Rgb(clamp_u8(r), clamp_u8(g), clamp_u8(b))
            }
            _ => return,
        };
        self.assign_color(is_fg, color);
    }

    fn assign_color(&mut self, is_fg: bool, color: AnsiColor) {
        if is_fg {
            self.current_span.fg = color;
        } else {
            self.current_span.bg = color;
        }
    }
}

/// Clamp a 16-bit SGR parameter to a valid colour byte (0..=255).
#[inline]
fn clamp_u8(v: u16) -> u8 {
    v.min(255) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_text(state: &TerminalState, i: usize) -> String {
        state.lines[i].plain_text()
    }

    #[test]
    fn plain_text_accumulation() {
        let mut state = TerminalState::new(100);
        state.feed(b"hello\nworld\n");
        assert_eq!(state.lines.len(), 2);
        assert_eq!(line_text(&state, 0), "hello");
        assert_eq!(line_text(&state, 1), "world");
    }

    #[test]
    fn text_without_trailing_newline_is_pending() {
        // The last, un-terminated line is not committed until a newline.
        let mut state = TerminalState::new(100);
        state.feed(b"abc");
        assert_eq!(state.lines.len(), 0);
        state.feed(b"def\n");
        assert_eq!(state.lines.len(), 1);
        assert_eq!(line_text(&state, 0), "abcdef");
    }

    #[test]
    fn scrollback_limit_hard_bound() {
        let mut state = TerminalState::new(5);
        for i in 0..100 {
            state.feed(format!("line{}\n", i).as_bytes());
        }
        assert_eq!(state.lines.len(), 5);
        // Oldest evicted, newest retained.
        assert_eq!(line_text(&state, 0), "line95");
        assert_eq!(line_text(&state, 4), "line99");
    }

    #[test]
    fn max_lines_zero_is_clamped() {
        let mut state = TerminalState::new(0);
        assert_eq!(state.max_lines, 1);
        state.feed(b"a\nb\nc\n");
        assert_eq!(state.lines.len(), 1);
        assert_eq!(line_text(&state, 0), "c");
    }

    #[test]
    fn long_line_wraps_at_max_cols() {
        let mut state = TerminalState::new(100).with_max_cols(4);
        // 10 chars, no newline: should wrap into ceil(10/4) = 3 committed lines
        // plus a pending remainder.
        state.feed(b"aaaabbbbcc");
        // Two full wrapped lines committed, remainder pending.
        assert_eq!(state.lines.len(), 2);
        assert_eq!(line_text(&state, 0), "aaaa");
        assert_eq!(line_text(&state, 1), "bbbb");
        state.feed(b"\n");
        assert_eq!(state.lines.len(), 3);
        assert_eq!(line_text(&state, 2), "cc");
    }

    #[test]
    fn flood_without_newline_is_memory_bounded() {
        // A megabyte of a single char with no newline must stay bounded by
        // roughly max_lines * max_cols, never growing without limit.
        let mut state = TerminalState::new(10).with_max_cols(80);
        let flood = vec![b'x'; 1_000_000];
        state.feed(&flood);
        assert!(state.lines.len() <= 10, "lines = {}", state.lines.len());
        for line in &state.lines {
            assert!(line.plain_text().chars().count() <= 80);
        }
    }

    #[test]
    fn carriage_return_then_newline_keeps_content() {
        let mut state = TerminalState::new(100);
        state.feed(b"hello\r\n");
        assert_eq!(state.lines.len(), 1);
        assert_eq!(line_text(&state, 0), "hello");
    }

    #[test]
    fn carriage_return_overwrites_line() {
        // Progress-bar style redraw: each \r restarts the line.
        let mut state = TerminalState::new(100);
        state.feed(b"Progress: 10%\rProgress: 90%\n");
        assert_eq!(state.lines.len(), 1);
        assert_eq!(line_text(&state, 0), "Progress: 90%");
    }

    #[test]
    fn repeated_cr_redraw_is_bounded() {
        // A progress bar emitting thousands of \r updates with no \n must not
        // grow the pending line without bound.
        let mut state = TerminalState::new(100).with_max_cols(80);
        for i in 0..100_000 {
            state.feed(format!("\rcount {}", i).as_bytes());
        }
        assert_eq!(state.lines.len(), 0);
        assert!(state.current_cols <= 80);
        state.feed(b"\n");
        assert_eq!(line_text(&state, 0), "count 99999");
    }

    #[test]
    fn backspace_removes_char() {
        let mut state = TerminalState::new(100);
        state.feed(b"abc\x08\x08X\n");
        assert_eq!(line_text(&state, 0), "aX");
    }

    #[test]
    fn tab_expands_to_stop() {
        let mut state = TerminalState::new(100);
        state.feed(b"a\tb\n");
        // 'a' at col 0, tab advances to col 8, 'b' at col 8.
        assert_eq!(line_text(&state, 0), "a       b");
    }

    #[test]
    fn sgr_color_semicolon_256() {
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[38;5;196mRED\n");
        let span = &state.lines[0].spans[0];
        assert_eq!(span.fg, AnsiColor::Indexed(196));
        assert_eq!(span.text, "RED");
    }

    #[test]
    fn sgr_color_colon_256() {
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[38:5:21mBLU\n");
        let span = &state.lines[0].spans[0];
        assert_eq!(span.fg, AnsiColor::Indexed(21));
    }

    #[test]
    fn sgr_truecolor_semicolon() {
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[38;2;10;20;30mX\n");
        assert_eq!(state.lines[0].spans[0].fg, AnsiColor::Rgb(10, 20, 30));
    }

    #[test]
    fn sgr_truecolor_colon() {
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[48:2:1:2:3mX\n");
        assert_eq!(state.lines[0].spans[0].bg, AnsiColor::Rgb(1, 2, 3));
    }

    #[test]
    fn sgr_extreme_params_are_clamped() {
        // Out-of-range colour index / channels must clamp, never overflow/panic.
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[38;5;99999mX\n");
        assert_eq!(state.lines[0].spans[0].fg, AnsiColor::Indexed(255));
        let mut state2 = TerminalState::new(100);
        state2.feed(b"\x1b[38;2;99999;88888;77777mY\n");
        assert_eq!(state2.lines[0].spans[0].fg, AnsiColor::Rgb(255, 255, 255));
    }

    #[test]
    fn sgr_attributes_and_reset() {
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[1;3;4mstyled\x1b[0mplain\n");
        let spans = &state.lines[0].spans;
        assert_eq!(spans[0].text, "styled");
        assert!(spans[0].bold && spans[0].italic && spans[0].underline);
        assert_eq!(spans[1].text, "plain");
        assert!(!spans[1].bold && !spans[1].italic && !spans[1].underline);
    }

    #[test]
    fn empty_sgr_is_reset() {
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[1mBOLD\x1b[mplain\n");
        let spans = &state.lines[0].spans;
        assert!(spans[0].bold);
        assert!(!spans[1].bold);
    }

    #[test]
    fn bright_colors() {
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[91mX\x1b[101mY\n");
        let spans = &state.lines[0].spans;
        assert_eq!(spans[0].fg, AnsiColor::Indexed(9)); // 91 -> bright red (1+8)
        assert_eq!(spans[1].bg, AnsiColor::Indexed(9)); // 101 -> bright red bg
    }

    #[test]
    fn malformed_escapes_do_not_panic() {
        let mut state = TerminalState::new(100);
        // Truncated CSI, bogus parameters, lone ESC, incomplete truecolor.
        state.feed(b"\x1b[");
        state.feed(b"\x1b[999999999999m");
        state.feed(b"\x1b");
        state.feed(b"\x1b[38;2;");
        state.feed(b"\x1b[38;5m");
        state.feed(b"\x1b]0;title\x07");
        state.feed(b"\x1b[?25h");
        state.feed(b"normal text\n");
        // The parser survived and still produced the trailing line.
        assert!(state
            .lines
            .iter()
            .any(|l| l.plain_text().contains("normal text")));
    }

    #[test]
    fn invalid_utf8_does_not_panic() {
        let mut state = TerminalState::new(100);
        state.feed(&[0xff, 0xfe, 0x80, b'o', b'k', b'\n']);
        assert_eq!(state.lines.len(), 1);
        assert!(state.lines[0].plain_text().contains("ok"));
    }

    #[test]
    fn erase_line_clears_current() {
        let mut state = TerminalState::new(100);
        state.feed(b"junk\x1b[2Kfresh\n");
        assert_eq!(line_text(&state, 0), "fresh");
    }

    #[test]
    fn erase_display_clears_pending_line() {
        let mut state = TerminalState::new(100);
        state.feed(b"stale\x1b[2Jnew\n");
        assert_eq!(line_text(&state, 0), "new");
    }

    #[test]
    fn cursor_move_csi_is_ignored_safely() {
        // Extreme cursor-position params must not panic and must not corrupt
        // the line text.
        let mut state = TerminalState::new(100);
        state.feed(b"\x1b[99999;99999Habc\n");
        assert_eq!(line_text(&state, 0), "abc");
    }

    #[test]
    fn tail_returns_last_n() {
        let mut state = TerminalState::new(100);
        for i in 0..10 {
            state.feed(format!("l{}\n", i).as_bytes());
        }
        let tail = state.tail(3);
        assert_eq!(tail.len(), 3);
        assert_eq!(tail[2].plain_text(), "l9");
        // Asking for more than exist is saturating.
        assert_eq!(state.tail(1000).len(), 10);
    }

    #[test]
    fn indexed_colour_mapping() {
        let rgba = indexed_to_rgba(0);
        assert_eq!(rgba, [0.0, 0.0, 0.0, 1.0]);
        let rgba15 = indexed_to_rgba(15);
        assert_eq!(rgba15, [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn indexed_colour_all_values_no_panic() {
        // Every possible index must map without overflow/panic.
        for i in 0..=255u8 {
            let [r, g, b, a] = indexed_to_rgba(i);
            assert!((0.0..=1.0).contains(&r));
            assert!((0.0..=1.0).contains(&g));
            assert!((0.0..=1.0).contains(&b));
            assert_eq!(a, 1.0);
        }
    }
}

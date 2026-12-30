//! A keyboard on the screen for a remote control, as on a TV.
//!
//! While it is open it takes the arrows, OK and Back. What is chosen reaches
//! the widgets as ordinary typing, so they need to know nothing about it.

use crate::color::Color;
use crate::context::{Context, Id, Order};
use crate::geometry::{Rect, rect, vec2};
use crate::input::Key;
use crate::text::{TextStyle, Weight};

const LETTERS: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl@", "zxcvbnm._-"];
const SYMBOLS: [&str; 4] = ["1234567890", "!\"#$%&'()*", "+,/:;<=>?@", "[\\]^`{|}~€"];
/// The keys below the characters.
const ACTIONS: [Action; 5] =
    [Action::Shift, Action::Symbols, Action::Space, Action::Delete, Action::Done];
const COLUMNS: usize = 10;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Action {
    Shift,
    Symbols,
    Space,
    Delete,
    Done,
}

#[derive(Default)]
pub(crate) struct Keyboard {
    row: usize,
    column: usize,
    shift: bool,
    symbols: bool,
    /// Opened by a text field, so it leaves with the field.
    pub(crate) for_field: bool,
}

impl Keyboard {
    fn rows(&self) -> &'static [&'static str; 4] {
        if self.symbols { &SYMBOLS } else { &LETTERS }
    }

    fn typed(&self, row: usize, column: usize) -> Option<char> {
        let c = self.rows()[row].chars().nth(column)?;
        Some(if self.shift { c.to_ascii_uppercase() } else { c })
    }

    /// Each action is two columns wide.
    fn action(&self) -> Action {
        ACTIONS[self.column / 2]
    }

    fn step(&mut self, dx: isize, dy: isize) {
        let rows = LETTERS.len() + 1;
        self.row = (self.row as isize + dy).rem_euclid(rows as isize) as usize;
        if dx != 0 {
            let width = if self.row == LETTERS.len() { 2 } else { 1 };
            let at = (self.column / width) as isize + dx;
            let count = (COLUMNS / width) as isize;
            self.column = at.rem_euclid(count) as usize * width;
        }
    }
}

impl Context {
    /// Opens the keyboard of [`Self::remote`], for what reads typing without a
    /// text field. A text field opens it by itself when OK is pressed on it.
    pub fn open_remote_keyboard(&mut self) {
        self.keyboard.get_or_insert_with(Keyboard::default);
        self.request_repaint();
    }

    /// Whether the keyboard of a remote is on the screen.
    pub fn remote_keyboard_open(&self) -> bool {
        self.keyboard.is_some()
    }

    /// Gives the keys of the remote to the keyboard. Runs before any widget.
    pub(crate) fn keyboard_input(&mut self) {
        self.keyboard_done = false;
        let Some(mut board) = self.keyboard.take() else { return };
        if self.input.take_key(Key::Left) {
            board.step(-1, 0);
        }
        if self.input.take_key(Key::Right) {
            board.step(1, 0);
        }
        if self.input.take_key(Key::Up) {
            board.step(0, -1);
        }
        if self.input.take_key(Key::Down) {
            board.step(0, 1);
        }
        let mut close = self.input.take_key(Key::Escape);
        // A held OK types one character only.
        let ok = self.input.key_once(Key::Enter);
        self.input.take_key(Key::Enter);
        if ok {
            if board.row < LETTERS.len() {
                if let Some(c) = board.typed(board.row, board.column) {
                    self.input.text.push(c);
                }
            } else {
                match board.action() {
                    Action::Shift => board.shift = !board.shift,
                    Action::Symbols => board.symbols = !board.symbols,
                    Action::Space => self.input.text.push(' '),
                    Action::Delete => self.input.press(Key::Backspace),
                    Action::Done => {
                        // The field and the app see OK as if from a keyboard.
                        self.input.press(Key::Enter);
                        self.keyboard_done = true;
                        close = true;
                    }
                }
            }
        }
        if !close {
            self.keyboard = Some(board);
        }
        self.request_repaint();
    }

    /// Draws the keyboard over everything, at the bottom of the screen.
    pub(crate) fn show_keyboard(&mut self) {
        if self.keyboard.as_ref().is_some_and(|k| k.for_field && self.typing.is_none()) {
            self.keyboard = None;
        }
        let Some(board) = self.keyboard.take() else { return };
        let screen = self.screen;
        let key = vec2((screen.width() * 0.6 / COLUMNS as f32).min(64.0), (screen.height() * 0.07).min(46.0));
        let gap = 6.0;
        let size = vec2(
            key.x * COLUMNS as f32 + gap * (COLUMNS + 1) as f32,
            key.y * 5.0 + gap * 6.0,
        );
        let panel = Rect::from_min_size(
            vec2(screen.center().x - size.x / 2.0, screen.max.y - size.y - 12.0),
            size,
        );
        let layer = self.layer(Id::new("remote-keyboard"), Order::Toast);
        let (ground, face, ink, chosen) = if self.theme.dark {
            (Color::black(0.94), Color::white(0.14), Color::WHITE, self.theme.accent)
        } else {
            (Color::white(0.96), Color::black(0.08), Color::black(1.0), self.theme.accent)
        };
        self.painter(layer, Rect::EVERYTHING).fill(panel, 18.0, ground);
        let style = TextStyle::new(18.0).weight(Weight::Semibold);
        for row in 0..5 {
            let y = panel.min.y + gap + row as f32 * (key.y + gap);
            let width = if row == 4 { 2 } else { 1 };
            for column in (0..COLUMNS).step_by(width) {
                let x = panel.min.x + gap + column as f32 * (key.x + gap);
                let area = rect(x, y, key.x * width as f32 + gap * (width - 1) as f32, key.y);
                let on = row == board.row && column / width == board.column / width;
                let label = if row < 4 {
                    board.typed(row, column).map(String::from).unwrap_or_default()
                } else {
                    match ACTIONS[column / 2] {
                        Action::Shift => "Shift".into(),
                        Action::Symbols => if board.symbols { "abc" } else { "#+=" }.into(),
                        Action::Space => "Space".into(),
                        Action::Delete => "Delete".into(),
                        Action::Done => "OK".into(),
                    }
                };
                let layout = self.text.layout(&label, &style);
                let mut painter = self.painter(layer, Rect::EVERYTHING);
                painter.fill(area, 9.0, if on { chosen } else { face });
                painter.text_centered(area, &layout, if on { Color::WHITE } else { ink }, 1.0);
            }
        }
        self.keyboard = Some(board);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::Event;

    #[test]
    fn a_remote_types_with_the_keyboard_on_the_screen() {
        let mut ctx = Context::new();
        ctx.remote = true;
        ctx.open_remote_keyboard();
        let mut time = 0.0;
        let mut press = |ctx: &mut Context, key: Key| {
            time += 1.0 / 60.0;
            ctx.begin_frame(vec2(960.0, 540.0), 2.0, time, &[Event::Key(key)]);
            let typed = ctx.input.text.clone();
            let ok = ctx.input.take_key(Key::Enter);
            ctx.end_frame();
            (typed, ok)
        };
        // Down to the letters, then "q" and, to its right, "W".
        press(&mut ctx, Key::Down);
        assert_eq!(press(&mut ctx, Key::Enter), ("q".into(), false));
        for key in [Key::Down, Key::Down, Key::Down, Key::Enter] {
            press(&mut ctx, key);
        }
        press(&mut ctx, Key::Down);
        press(&mut ctx, Key::Down);
        press(&mut ctx, Key::Right);
        assert_eq!(press(&mut ctx, Key::Enter).0, "W");
        // "OK", the last of the bottom row, sends Enter and closes.
        for key in [Key::Up, Key::Up, Key::Left] {
            press(&mut ctx, key);
        }
        assert_eq!(press(&mut ctx, Key::Enter), (String::new(), true));
        assert!(!ctx.remote_keyboard_open());
    }
}

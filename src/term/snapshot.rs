//! What the renderer needs from one frame of the terminal: per visible row a
//! few batched text runs and background spans, colors already resolved.
//! Pure data, no GPUI types, so batching and color logic are unit-testable.
//!
//! This runs for every frame while the terminal lock is held, i.e. the output
//! waits for it. Keep it free of work and allocations per cell.

use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::index::{Column, Line, Point};
use alacritty_terminal::term::cell::{Cell, Flags};
use alacritty_terminal::term::color::Colors;
use alacritty_terminal::term::{RenderableContent, point_to_viewport};
use alacritty_terminal::vte::ansi::{Color, CursorShape, NamedColor};

pub use alacritty_terminal::vte::ansi::Rgb;

use super::core::{TermCore, is_spacer};
use super::highlight::{self, Highlighter};

/// How far dim text (SGR 2) is mixed into its background.
const DIM: f32 = 0.33;

/// The color `0xRRGGBB`.
pub(super) const fn rgb(hex: u32) -> Rgb {
    Rgb {
        r: (hex >> 16) as u8,
        g: (hex >> 8) as u8,
        b: hex as u8,
    }
}

/// Colors of one terminal theme.
#[derive(Debug, Clone, PartialEq)]
pub struct Palette {
    /// Default text color.
    pub fg: Rgb,
    /// Default background. Cells with it get no background span (the view
    /// shows its own background); it is used where colors are swapped.
    pub bg: Rgb,
    /// ANSI colors 0-15.
    pub ansi: [Rgb; 16],
    pub selection_bg: Rgb,
}

impl Palette {
    /// Windows Terminal's "Campbell" scheme, with the default text and
    /// background colors following the app theme.
    pub fn campbell(dark: bool) -> Self {
        let (fg, bg, selection_bg) = if dark {
            (rgb(0xcccccc), rgb(0x0c0c0c), rgb(0x264f78))
        } else {
            (rgb(0x1f1f1f), rgb(0xffffff), rgb(0xadd6ff))
        };
        Self {
            fg,
            bg,
            ansi: [
                rgb(0x0c0c0c),
                rgb(0xc50f1f),
                rgb(0x13a10e),
                rgb(0xc19c00),
                rgb(0x0037da),
                rgb(0x881798),
                rgb(0x3a96dd),
                rgb(0xcccccc),
                rgb(0x767676),
                rgb(0xe74856),
                rgb(0x16c60c),
                rgb(0xf9f1a5),
                rgb(0x3b78ff),
                rgb(0xb4009e),
                rgb(0x61d6d6),
                rgb(0xf2f2f2),
            ],
            selection_bg,
        }
    }

    /// Whether the background is dark, for choosing readable rule colors.
    fn is_dark(&self) -> bool {
        u32::from(self.bg.r) + u32::from(self.bg.g) + u32::from(self.bg.b) < 3 * 128
    }

    /// The colors of text on the default background. Campbell is made for a
    /// dark one: on the light theme bright yellow or white text (PowerShell
    /// colors commands that way) would all but vanish, so every ANSI color
    /// there has a shade with at least 4.5:1. A program that sets the
    /// background as well gets the original colors.
    fn for_text(&self) -> Self {
        let mut pal = self.clone();
        if !self.is_dark() {
            pal.ansi = [
                rgb(0x0c0c0c),
                rgb(0xc50f1f),
                rgb(0x0e7a0b),
                rgb(0x7d6500),
                rgb(0x0037da),
                rgb(0x881798),
                rgb(0x1b6a9c),
                rgb(0x5c5c5c),
                rgb(0x6b6b6b),
                rgb(0xc42b3a),
                rgb(0x0d7a05),
                rgb(0x806000),
                rgb(0x2b62dc),
                rgb(0xb4009e),
                rgb(0x0f7070),
                rgb(0x3b3b3b),
            ];
        }
        pal
    }

    /// xterm 256-color palette: 16 ANSI colors, 6x6x6 cube, 24 grays.
    pub fn indexed(&self, i: u8) -> Rgb {
        match i {
            0..=15 => self.ansi[usize::from(i)],
            16..=231 => {
                let i = i - 16;
                let level = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                Rgb {
                    r: level(i / 36),
                    g: level((i / 6) % 6),
                    b: level(i % 6),
                }
            }
            _ => {
                let v = 8 + (i - 232) * 10;
                Rgb { r: v, g: v, b: v }
            }
        }
    }
}

/// Mixes `a` toward `b`; `t` = 0 gives `a`, 1 gives `b`.
fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Rgb {
        r: m(a.r, b.r),
        g: m(a.g, b.g),
        b: m(a.b, b.b),
    }
}

/// Resolves a cell color. `None` means "default background".
fn resolve(color: Color, colors: &Colors, pal: &Palette) -> Option<Rgb> {
    let named = |n: NamedColor| -> Option<Rgb> {
        // Set by the program (OSC 4, 10, 11).
        if let Some(c) = colors[n as usize] {
            return Some(c);
        }
        let dim = |base: NamedColor| mix(pal.ansi[base as usize], pal.bg, DIM);
        Some(match n {
            NamedColor::Background => return None,
            NamedColor::Foreground | NamedColor::BrightForeground | NamedColor::Cursor => pal.fg,
            NamedColor::DimForeground => mix(pal.fg, pal.bg, DIM),
            NamedColor::DimBlack => dim(NamedColor::Black),
            NamedColor::DimRed => dim(NamedColor::Red),
            NamedColor::DimGreen => dim(NamedColor::Green),
            NamedColor::DimYellow => dim(NamedColor::Yellow),
            NamedColor::DimBlue => dim(NamedColor::Blue),
            NamedColor::DimMagenta => dim(NamedColor::Magenta),
            NamedColor::DimCyan => dim(NamedColor::Cyan),
            NamedColor::DimWhite => dim(NamedColor::White),
            other => pal.ansi[(other as usize).min(15)],
        })
    };
    match color {
        Color::Spec(c) => Some(c),
        Color::Indexed(i) => Some(colors[usize::from(i)].unwrap_or_else(|| pal.indexed(i))),
        Color::Named(n) => named(n),
    }
}

/// Text of one style, starting at `col`, `cells` columns wide. A run never
/// contains a wide character next to others, so the renderer can place
/// narrow glyphs on a fixed grid and wide ones at their own column.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub col: usize,
    pub cells: usize,
    pub text: String,
    pub fg: Rgb,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
}

/// Non-default background over `cells` columns starting at `col`.
#[derive(Debug, Clone, PartialEq)]
pub struct BgSpan {
    pub col: usize,
    pub cells: usize,
    pub color: Rgb,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub runs: Vec<TextRun>,
    pub bgs: Vec<BgSpan>,
}

/// Cursor position in the view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cursor {
    pub col: usize,
    pub row: usize,
    /// On a wide character (two cells).
    pub wide: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Snapshot {
    pub cols: usize,
    pub rows: Vec<Row>,
    /// `None` when hidden by the app or scrolled out of view.
    pub cursor: Option<Cursor>,
}

/// What cells must have in common to be drawn as one run.
#[derive(Clone, Copy, PartialEq)]
struct Style {
    fg: Rgb,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
}

impl Style {
    /// The style of a cell with `flags`, in its final color.
    #[inline]
    fn new(fg: Rgb, flags: Flags) -> Self {
        Self {
            fg,
            bold: flags.intersects(Flags::BOLD),
            italic: flags.intersects(Flags::ITALIC),
            underline: flags.intersects(Flags::ALL_UNDERLINES),
            strike: flags.contains(Flags::STRIKEOUT),
        }
    }
}

/// Writes what a cell shows to `text`: its character with the combining ones, or
/// a blank for concealed text (SGR 8) and empty cells.
#[inline]
fn cell_text(cell: &Cell, text: &mut String) {
    text.clear();
    if cell.flags.contains(Flags::HIDDEN) || cell.c == '\0' {
        text.push(' ');
        return;
    }
    text.push(cell.c);
    if let Some(zw) = cell.zerowidth() {
        text.extend(zw);
    }
}

/// Builds the runs of one row.
#[derive(Default)]
struct RowBuilder {
    row: Row,
    /// Run being filled and its style.
    open: Option<(TextRun, Style)>,
    /// Blank cells seen after the open run; kept only if the run continues.
    blanks: usize,
}

impl RowBuilder {
    /// Ends the open run. Blanks after it are dropped, they draw nothing.
    fn close(&mut self) {
        if let Some((run, _)) = self.open.take() {
            self.row.runs.push(run);
        }
        self.blanks = 0;
    }

    /// Adds a background, joined with the one before if it goes on there.
    fn push_bg(&mut self, col: usize, cells: usize, color: Option<Rgb>) {
        let Some(color) = color else { return };
        if let Some(last) = self.row.bgs.last_mut()
            && last.color == color
            && last.col + last.cells == col
        {
            last.cells += cells;
            return;
        }
        self.row.bgs.push(BgSpan { col, cells, color });
    }

    /// Adds the text of one cell (two with `wide`) at column `col`.
    fn push_text(&mut self, col: usize, wide: bool, text: &str, style: Style) {
        let blank = text == " " && !style.underline && !style.strike;
        if blank {
            if self.open.is_some() {
                self.blanks += 1;
            }
            return;
        }
        let continues = !wide
            && matches!(&self.open, Some((run, s)) if *s == style
                && run.col + run.cells + self.blanks == col
                && !run.text.is_empty());
        if continues && let Some((run, _)) = self.open.as_mut() {
            run.text.extend(std::iter::repeat_n(' ', self.blanks));
            run.cells += self.blanks + 1;
            run.text.push_str(text);
            self.blanks = 0;
            return;
        }
        self.close();
        let run = TextRun {
            col,
            cells: if wide { 2 } else { 1 },
            text: text.to_string(),
            fg: style.fg,
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strike: style.strike,
        };
        self.open = Some((run, style));
        if wide {
            // Nothing may follow a wide character in the same run.
            self.close();
        }
    }
}

impl TermCore {
    /// Render data of the visible screen. With `block_cursor` the cell under
    /// the cursor is drawn inverted (block cursor); other cursor shapes are
    /// drawn by the view on top.
    #[cfg(test)]
    pub fn snapshot(&self, pal: &Palette, block_cursor: bool) -> Snapshot {
        self.snapshot_with(pal, block_cursor, None)
    }

    /// Text color per visible cell from the highlighting rules (`rows` x
    /// `cols`, row-major), `None` where no rule matched. Empty without any
    /// match, so the caller's lookup stays cheap.
    fn highlight_colors(&self, hl: &Highlighter, dark: bool) -> Vec<Option<Rgb>> {
        let grid = self.term.grid();
        let (rows, cols) = (grid.screen_lines(), grid.columns());
        let offset = grid.display_offset() as i32;
        let mut out: Vec<Option<Rgb>> = Vec::new();
        let mut text = String::with_capacity(cols);
        // Byte offset in `text` and column of every character, and whether it
        // is a wide one.
        let mut starts: Vec<(usize, usize, bool)> = Vec::with_capacity(cols);
        for row in 0..rows {
            let line = Line(row as i32 - offset);
            text.clear();
            starts.clear();
            for col in 0..cols {
                let cell = &grid[Point::new(line, Column(col))];
                if is_spacer(cell.flags) {
                    continue;
                }
                starts.push((text.len(), col, cell.flags.contains(Flags::WIDE_CHAR)));
                text.push(if cell.c == '\0' { ' ' } else { cell.c });
            }
            let spans = hl.line(&text);
            if spans.is_empty() {
                continue;
            }
            if out.is_empty() {
                out = vec![None; rows * cols];
            }
            // Spans and characters are both sorted, so one pass is enough.
            let mut ix = 0;
            for span in spans.iter() {
                let rgb = highlight::color(span.color, dark);
                while let Some(&(byte, col, wide)) = starts.get(ix) {
                    if byte >= span.end {
                        break;
                    }
                    if byte >= span.start {
                        out[row * cols + col] = Some(rgb);
                        if wide && col + 1 < cols {
                            out[row * cols + col + 1] = Some(rgb);
                        }
                    }
                    ix += 1;
                }
            }
        }
        out
    }

    /// Where the cursor is in a view of `lines` rows, if it is visible.
    fn view_cursor(&self, content: &RenderableContent, lines: usize) -> Option<Cursor> {
        if content.cursor.shape == CursorShape::Hidden {
            return None;
        }
        point_to_viewport(content.display_offset, content.cursor.point)
            .filter(|p| p.line < lines)
            .map(|p| Cursor {
                col: p.column.0,
                row: p.line,
                wide: self.term.grid()[content.cursor.point]
                    .flags
                    .contains(Flags::WIDE_CHAR),
            })
    }

    /// Like `snapshot`, with the text of matching cells recolored by the
    /// highlighting rules (display only).
    pub fn snapshot_with(
        &self,
        pal: &Palette,
        block_cursor: bool,
        hl: Option<&Highlighter>,
    ) -> Snapshot {
        let marked = match hl {
            Some(hl) if !hl.is_empty() => self.highlight_colors(hl, pal.is_dark()),
            _ => Vec::new(),
        };
        let term = &self.term;
        let content = term.renderable_content();
        let cols = term.columns();
        let lines = term.screen_lines();
        let offset = content.display_offset;
        let colors = content.colors;
        let selection = content.selection;
        let cursor = self.view_cursor(&content, lines);
        let text_pal = pal.for_text();

        let mut rows: Vec<RowBuilder> = (0..lines).map(|_| RowBuilder::default()).collect();
        // One buffer for all cells.
        let mut text = String::new();
        for item in content.display_iter {
            let cell = item.cell;
            if is_spacer(cell.flags) {
                continue;
            }
            let Some(vp) = point_to_viewport(offset, item.point) else {
                continue;
            };
            let Some(b) = rows.get_mut(vp.line) else {
                continue;
            };
            let col = vp.column.0;
            let wide = cell.flags.contains(Flags::WIDE_CHAR);
            let flags = cell.flags;

            // Later steps win: inverse and dim, rule colors, selection, cursor.
            let mut bg = resolve(cell.bg, colors, pal);
            let plain = bg.is_none() && !flags.contains(Flags::INVERSE);
            let fg_pal = if plain { &text_pal } else { pal };
            let mut fg = resolve(cell.fg, colors, fg_pal).unwrap_or(pal.fg);
            if flags.contains(Flags::INVERSE) {
                (fg, bg) = (bg.unwrap_or(pal.bg), Some(fg));
            }
            if flags.intersects(Flags::DIM) {
                fg = mix(fg, bg.unwrap_or(pal.bg), DIM);
            }
            // Inverse text keeps its colors: the rule colors are only chosen to
            // be readable on the default background.
            if !flags.contains(Flags::INVERSE)
                && let Some(Some(c)) = marked.get(vp.line * cols + col)
            {
                fg = *c;
            }
            if selection.is_some_and(|s| s.contains(item.point)) {
                bg = Some(pal.selection_bg);
            }
            if block_cursor && cursor.is_some_and(|c| c.row == vp.line && c.col == col) {
                (fg, bg) = (bg.unwrap_or(pal.bg), Some(pal.fg));
            }
            b.push_bg(col, if wide { 2 } else { 1 }, bg);

            cell_text(cell, &mut text);
            b.push_text(col, wide, &text, Style::new(fg, flags));
        }
        Snapshot {
            cols,
            rows: rows
                .into_iter()
                .map(|mut b| {
                    b.close();
                    b.row
                })
                .collect(),
            cursor,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(bytes: &[u8]) -> Snapshot {
        let mut t = TermCore::new(40, 5, 100);
        t.feed(bytes);
        t.snapshot(&Palette::campbell(true), false)
    }

    #[test]
    fn plain_row_is_one_run_with_inner_spaces() {
        let s = snap(b"hello world   ");
        assert_eq!(s.rows.len(), 5);
        assert_eq!(s.rows[0].runs.len(), 1);
        let r = &s.rows[0].runs[0];
        assert_eq!((r.col, r.cells, r.text.as_str()), (0, 11, "hello world"));
        assert!(s.rows[0].bgs.is_empty());
        assert!(s.rows[1].runs.is_empty());
        assert_eq!(
            s.cursor,
            Some(Cursor {
                col: 14,
                row: 0,
                wide: false
            })
        );
    }

    #[test]
    fn style_change_splits_runs() {
        let s = snap(b"ab\x1b[31mcd\x1b[0m  ef");
        let runs: Vec<_> = s.rows[0]
            .runs
            .iter()
            .map(|r| (r.col, r.text.as_str()))
            .collect();
        assert_eq!(runs, vec![(0, "ab"), (2, "cd"), (6, "ef")]);
        let pal = Palette::campbell(true);
        assert_eq!(s.rows[0].runs[1].fg, pal.ansi[1]);
        assert_eq!(s.rows[0].runs[0].fg, pal.fg);
    }

    #[test]
    fn ansi_text_is_readable_on_the_light_background() {
        use crate::ui::style::contrast;
        let hsla = |c: Rgb| gpui::Hsla::from(gpui::rgb(u32::from_be_bytes([0, c.r, c.g, c.b])));
        let light = Palette::campbell(false);
        for (i, c) in light.for_text().ansi.into_iter().enumerate() {
            let ratio = contrast(hsla(c), gpui::rgb(0xf9f9f9).into());
            assert!(ratio >= 4.5, "ANSI color {i}: {ratio}");
        }
        let mut t = TermCore::new(40, 5, 100);
        t.feed(b"\x1b[93mA\x1b[44mB\x1b[0;7;93mC");
        let runs = &t.snapshot(&light, false).rows[0].runs;
        assert_eq!(runs[0].fg, light.for_text().ansi[11]);
        // On a background of its own the color stays as it is.
        assert_eq!(runs[1].fg, light.ansi[11]);
        assert_eq!(
            t.snapshot(&light, false).rows[0].bgs[1].color,
            light.ansi[11]
        );
        let dark = Palette::campbell(true);
        assert_eq!(dark.for_text(), dark);
    }

    #[test]
    fn colors_256_and_truecolor() {
        let s = snap(b"\x1b[38;5;196mA\x1b[38;5;244mB\x1b[38;2;1;2;3mC\x1b[48;2;9;8;7mD");
        let runs = &s.rows[0].runs;
        assert_eq!(runs[0].fg, rgb(0xff0000));
        assert_eq!(runs[1].fg, rgb(0x808080));
        assert_eq!(runs[2].fg, rgb(0x010203));
        assert_eq!(
            s.rows[0].bgs,
            vec![BgSpan {
                col: 3,
                cells: 1,
                color: rgb(0x090807)
            }]
        );
    }

    #[test]
    fn wide_chars_get_their_own_run() {
        let s = snap("a漢字b".as_bytes());
        let runs: Vec<_> = s.rows[0]
            .runs
            .iter()
            .map(|r| (r.col, r.cells, r.text.as_str()))
            .collect();
        assert_eq!(
            runs,
            vec![(0, 1, "a"), (1, 2, "漢"), (3, 2, "字"), (5, 1, "b")]
        );
    }

    #[test]
    fn inverse_and_selection_backgrounds() {
        let pal = Palette::campbell(true);
        let s = snap(b"\x1b[7mX\x1b[0m");
        assert_eq!(s.rows[0].runs[0].fg, pal.bg);
        assert_eq!(s.rows[0].bgs[0].color, pal.fg);

        let mut t = TermCore::new(40, 5, 100);
        t.feed(b"select me");
        t.start_selection(0, 0, false, super::super::core::SelectKind::Cell);
        t.update_selection(5, 0, true);
        let s = t.snapshot(&pal, false);
        assert_eq!(
            s.rows[0].bgs,
            vec![BgSpan {
                col: 0,
                cells: 6,
                color: pal.selection_bg
            }]
        );
        assert_eq!(t.selection_text().as_deref(), Some("select"));
    }

    #[test]
    fn block_cursor_inverts_its_cell() {
        let pal = Palette::campbell(true);
        let mut t = TermCore::new(40, 5, 100);
        t.feed(b"ab\x1b[D");
        let s = t.snapshot(&pal, true);
        assert_eq!(
            s.rows[0].bgs,
            vec![BgSpan {
                col: 1,
                cells: 1,
                color: pal.fg
            }]
        );
        assert_eq!(s.rows[0].runs[1].fg, pal.bg);
    }

    #[test]
    fn hidden_cursor_and_scrollback() {
        let s = snap(b"\x1b[?25l");
        assert_eq!(s.cursor, None);

        let mut t = TermCore::new(40, 5, 100);
        for i in 0..20 {
            t.feed(format!("line {i}\r\n").as_bytes());
        }
        t.scroll(3);
        assert_eq!(t.display_offset(), 3);
        let s = t.snapshot(&Palette::campbell(true), false);
        assert_eq!(s.rows[0].runs[0].text, "line 13");
        // The cursor sits on the live screen, below the scrolled view.
        assert_eq!(s.cursor, None);
        t.scroll_to_bottom();
        assert_eq!(t.display_offset(), 0);
    }

    #[test]
    fn palette_cube_and_grays() {
        let p = Palette::campbell(false);
        assert_eq!(p.indexed(16), rgb(0x000000));
        assert_eq!(p.indexed(21), rgb(0x0000ff));
        assert_eq!(p.indexed(231), rgb(0xffffff));
        assert_eq!(p.indexed(232), rgb(0x080808));
        assert_eq!(p.indexed(255), rgb(0xeeeeee));
        assert_eq!(p.indexed(9), p.ansi[9]);
    }

    #[test]
    fn highlight_recolors_text_only() {
        use crate::model::{HlColor, default_highlight_rules};
        let pal = Palette::campbell(true);
        let hl = Highlighter::new(&default_highlight_rules());
        let mut t = TermCore::new(40, 5, 100);
        t.feed("build \x1b[1mfailed\x1b[0m 漢 ok\r\n\x1b[7merror\x1b[0m".as_bytes());
        let s = t.snapshot_with(&pal, false, Some(&hl));
        let runs: Vec<_> = s.rows[0]
            .runs
            .iter()
            .map(|r| (r.col, r.text.as_str(), r.fg, r.bold))
            .collect();
        let red = highlight::color(HlColor::Red, true);
        let green = highlight::color(HlColor::Green, true);
        assert_eq!(
            runs,
            vec![
                (0, "build", pal.fg, false),
                (6, "failed", red, true),
                (13, "漢", pal.fg, false),
                (16, "ok", green, false),
            ]
        );
        // Inverse text keeps its colors.
        assert_eq!(s.rows[1].runs[0].fg, pal.bg);
        // The light theme gets the dark shade.
        let light = Palette::campbell(false);
        let s = t.snapshot_with(&light, false, Some(&hl));
        assert_eq!(s.rows[0].runs[1].fg, highlight::color(HlColor::Red, false));
        // The grid itself is untouched.
        assert_eq!(t.grid_text()[0], "build failed 漢 ok");
        assert!(
            t.snapshot(&pal, false).rows[0]
                .runs
                .iter()
                .all(|r| r.fg == pal.fg)
        );
    }

    /// `cat` of a big file: output is parsed per chunk and a frame drawn
    /// after each; highlighting must not make that noticeably slower.
    #[test]
    fn highlight_keeps_big_output_fast() {
        use crate::model::default_highlight_rules;
        use std::time::{Duration, Instant};
        let pal = Palette::campbell(true);
        let hl = Highlighter::new(&default_highlight_rules());
        let mut data = Vec::new();
        for i in 0..30_000 {
            data.extend_from_slice(
                format!("{i:>6} INFO request ok in 3ms, warning: none, error count {i}\r\n")
                    .as_bytes(),
            );
        }
        let run = |hl: Option<&Highlighter>| {
            let mut t = TermCore::new(200, 50, 10_000);
            let start = Instant::now();
            for chunk in data.chunks(32 * 1024) {
                t.feed(chunk);
                std::hint::black_box(t.snapshot_with(&pal, false, hl));
            }
            start.elapsed()
        };
        let plain = run(None);
        let colored = run(Some(&hl));
        assert!(
            colored < plain * 2 + Duration::from_millis(250),
            "plain {plain:?}, highlighted {colored:?}"
        );
    }

    /// Not a regression test: parser and snapshot numbers.
    /// `cargo test --release -- --ignored --nocapture term_timing`
    #[test]
    #[ignore = "timing report, run by hand"]
    fn term_timing() {
        use std::time::Instant;
        let median = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let yes = b"y\r\n".repeat(16 << 20);
        let mut colored = Vec::new();
        let mut i = 0u32;
        while colored.len() < 48 << 20 {
            colored.extend_from_slice(
                format!(
                    "\x1b[1;3{}m{i:>8}\x1b[0m drwxr-xr-x  2 user group  4096 Dec 12 \x1b[38;5;{}mfile_{i}.rs\x1b[0m some more text here\r\n",
                    i % 8,
                    i % 256
                )
                .as_bytes(),
            );
            i += 1;
        }
        for (name, data) in [("yes", &yes), ("colored", &colored)] {
            let mut runs = Vec::new();
            for _ in 0..5 {
                let mut t = TermCore::new(200, 50, 10_000);
                let start = Instant::now();
                for chunk in data.chunks(32 * 1024) {
                    t.feed(chunk);
                }
                runs.push(data.len() as f64 / (1 << 20) as f64 / start.elapsed().as_secs_f64());
            }
            println!("TIMING feed {name}: {:.0} MiB/s", median(runs));
        }
        let pal = Palette::campbell(true);
        let mut t = TermCore::new(200, 50, 10_000);
        t.feed(&colored[..1 << 20]);
        let mut runs = Vec::new();
        for _ in 0..2000 {
            let start = Instant::now();
            std::hint::black_box(t.snapshot(&pal, true));
            runs.push(start.elapsed().as_secs_f64() * 1e6);
        }
        println!("TIMING snapshot 200x50 colored: {:.0} us", median(runs));
        // Highlighting, worst case: a fresh highlighter (empty cache) per frame.
        let rules = crate::model::default_highlight_rules();
        let mut runs = Vec::new();
        for _ in 0..500 {
            let hl = Highlighter::new(&rules);
            let start = Instant::now();
            std::hint::black_box(t.snapshot_with(&pal, true, Some(&hl)));
            runs.push(start.elapsed().as_secs_f64() * 1e6);
        }
        println!(
            "TIMING snapshot 200x50 highlighted, cold cache: {:.0} us",
            median(runs)
        );
        let hl = Highlighter::new(&rules);
        let mut runs = Vec::new();
        for _ in 0..2000 {
            let start = Instant::now();
            std::hint::black_box(t.snapshot_with(&pal, true, Some(&hl)));
            runs.push(start.elapsed().as_secs_f64() * 1e6);
        }
        println!(
            "TIMING snapshot 200x50 highlighted, warm cache: {:.0} us",
            median(runs)
        );
    }
}

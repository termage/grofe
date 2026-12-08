//! Drawing text into the strip's cells.

use unicode_width::UnicodeWidthChar;

use crate::server::pane::{CellFlags, SnapCell};
use crate::server::render::Screen;
use crate::server::status::Style;

pub(super) fn put_cell(screen: &mut Screen, x: usize, y: usize, c: char, style: &Style) {
    put_with(screen, x, y, c, style, CellFlags::empty());
}

pub(super) fn put_with(
    screen: &mut Screen,
    x: usize,
    y: usize,
    c: char,
    style: &Style,
    flags: CellFlags,
) {
    if x >= usize::from(screen.cols) || y >= usize::from(screen.rows) {
        return;
    }
    let at = y * usize::from(screen.cols) + x;
    screen.cells[at] = SnapCell {
        c,
        fg: style.fg,
        bg: style.bg,
        flags: style.attrs | flags,
        zerowidth: Vec::new(),
        underline_color: style.underline_color,
        hyperlink: None,
    };
}

/// Draws `text` from `x`, cut at column `end` (exclusive). A wide character
/// that does not fit whole is dropped, not split; a combining mark joins the
/// character before it.
/// Returns the column after the text.
pub(super) fn put_text(
    screen: &mut Screen,
    mut x: usize,
    y: usize,
    end: usize,
    text: &str,
    style: &Style,
) -> usize {
    let cols = usize::from(screen.cols);
    let mut last: Option<usize> = None;
    for c in text.chars() {
        let w = match UnicodeWidthChar::width(c) {
            Some(0) => {
                if let Some(cell) = last.and_then(|at| screen.cells.get_mut(at)) {
                    cell.zerowidth.push(c);
                }
                continue;
            }
            Some(w) => w,
            None => continue,
        };
        if x + w > end {
            break;
        }
        last = Some(y * cols + x);
        if w == 2 {
            put_with(screen, x, y, c, style, CellFlags::WIDE_CHAR);
            put_with(screen, x + 1, y, ' ', style, CellFlags::WIDE_CHAR_SPACER);
        } else {
            put_cell(screen, x, y, c, style);
        }
        x += w;
    }
    x
}

/// As [`put_text`], but text cut at `end` ends in an ellipsis.
pub(super) fn put_fit(
    screen: &mut Screen,
    x: usize,
    y: usize,
    end: usize,
    text: &str,
    style: &Style,
) {
    let room = end.saturating_sub(x);
    let width = |t: &str| {
        t.chars()
            .map(|c| UnicodeWidthChar::width(c).unwrap_or(0))
            .sum::<usize>()
    };
    if width(text) <= room {
        put_text(screen, x, y, end, text, style);
        return;
    }
    let at = put_text(screen, x, y, end.saturating_sub(1), text, style);
    put_text(screen, at, y, end, "…", style);
}

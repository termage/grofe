//! Drawing the palette: a framed list, the filter line on top and each row
//! as title, dim detail, source tag and key.

use super::Palettes;
use super::rows::Row;
use crate::server::State;
use crate::server::keymenu;
use crate::server::listdraw::{self, draw_hint, fill, fit_text, put_text, query_line, width, with};
use crate::server::listview::{self, ListState};
use crate::server::pane::{CellFlags, CursorShape, CursorState};
use crate::server::render::{Overlay, OverlayCtx, Screen};
use crate::server::status::Style;
use crate::types::{ClientId, Rect};

/// A client narrower than this gives the palette its full width.
const NARROW: u16 = 40;
/// The widest key column (`prefix M-Right`), longer keys are cut.
const KEY_CAP: usize = 16;
/// Width of the widest source tag, `action`.
const TAG_W: usize = 6;
const HINT: &str = "Enter run · ↑↓ move · Esc close";

pub(super) fn area(size: (u16, u16)) -> Rect {
    let base = listdraw::centred(size, 70, 70);
    if size.0 < NARROW {
        return Rect {
            x: 0,
            cols: size.0,
            ..base
        };
    }
    base
}

/// Result rows the box holds: its height less the frame and the filter line.
pub(super) fn list_height(size: (u16, u16)) -> usize {
    usize::from(area(size).rows.saturating_sub(3))
}

/// Draws `text` from `x`, the chars whose index (plus `offset`) is in
/// `hits` marked. Returns the column after it.
fn put_marked(
    screen: &mut Screen,
    (mut x, end, y): (usize, usize, usize),
    text: &str,
    offset: usize,
    hits: &[usize],
    style: &Style,
) -> usize {
    let mark = with(*style, CellFlags::BOLD | CellFlags::UNDERLINE);
    for (i, c) in text.chars().enumerate() {
        let st = if hits.contains(&(offset + i)) {
            &mark
        } else {
            style
        };
        x = put_text(screen, x, y, end, c.encode_utf8(&mut [0; 4]), st);
    }
    x
}

/// One row in cells `x..end`: title and detail on the left, tag and key
/// right-aligned in their own columns, which never wrap.
fn draw_row(
    screen: &mut Screen,
    (x, end, y): (usize, usize, usize),
    keyw: usize,
    row: &Row,
    hits: &[usize],
    base: Style,
) {
    let dim = with(base, CellFlags::DIM);
    let right = TAG_W + if keyw > 0 { 2 + keyw } else { 0 };
    let room = (end - x).saturating_sub(right + 2);
    let title = fit_text(&row.title, room);
    let after = put_marked(screen, (x, x + room, y), &title, 0, hits, &base);
    let spare = (x + room).saturating_sub(after + 2);
    if spare > 3 && !row.detail.is_empty() {
        let at = put_text(screen, after, y, x + room, "  ", &dim);
        let offset = row.title.chars().count() + 1;
        let detail = fit_text(&row.detail, spare);
        put_marked(screen, (at, x + room, y), &detail, offset, hits, &dim);
    }
    let tag_x = end - right;
    put_text(screen, tag_x, y, end, row.source.tag(), &dim);
    if let Some(key) = &row.key {
        let key = fit_text(key, keyw);
        let at = end - width(&key);
        put_text(screen, at, y, end, &key, &with(base, CellFlags::BOLD));
    }
}

/// What the palette shows.
pub(super) struct View<'a> {
    pub title: &'a str,
    pub rows: &'a [Row],
    /// Positions in `rows` the filter leaves, in display order.
    pub shown: &'a [usize],
    pub ui: &'a ListState,
}

/// Draws the palette on `screen`; the cell the filter's cursor goes to.
pub(super) fn render(screen: &mut Screen, v: &View, mode: Style) -> Option<(usize, usize)> {
    let full = area((screen.cols, screen.rows));
    if !listdraw::draw_frame(screen, full, v.title) || full.cols < 5 || full.rows < 4 {
        return None;
    }
    let (x, y0) = (usize::from(full.x) + 2, usize::from(full.y));
    let end = usize::from(full.x + full.cols) - 2;
    let head = with(Style::default(), CellFlags::BOLD);
    query_line(
        screen,
        (x, end, y0 + 1),
        ("> ", &head),
        &v.ui.query,
        "type to filter",
    );
    let cursor = (x + width("> ") + width(&v.ui.query)).min(end);
    let keyw = v
        .rows
        .iter()
        .filter_map(|r| r.key.as_deref())
        .map(width)
        .max()
        .unwrap_or(0)
        .min(KEY_CAP);
    let height = list_height((screen.cols, screen.rows));
    let mut ui = v.ui.clone();
    ui.clamp(v.shown.len(), height);
    if v.shown.is_empty() {
        let dim = with(Style::default(), CellFlags::DIM);
        put_text(screen, x, y0 + 2, end, "no match", &dim);
    }
    for (n, &i) in v.shown.iter().enumerate().skip(ui.top).take(height) {
        let row = &v.rows[i];
        let y = y0 + 2 + n - ui.top;
        let selected = n == ui.selected;
        let base = if selected { mode } else { Style::default() };
        if selected {
            fill(screen, x, end, y, &base);
        }
        let hits = listview::matches(&v.ui.query, &format!("{} {}", row.title, row.detail))
            .map(|(_, h)| h)
            .unwrap_or_default();
        draw_row(screen, (x, end, y), keyw, row, &hits, base);
    }
    draw_hint(screen, full, HINT);
    Some((cursor, y0 + 1))
}

/// Draws a client's palette.
pub struct PaletteOverlay;

impl Overlay for PaletteOverlay {
    fn draw(&self, state: &State, client: ClientId, _cx: &OverlayCtx, screen: &mut Screen) {
        let Palettes { open, recent, .. } = &state.palettes;
        let Some(p) = open.get(&client) else {
            return;
        };
        let shown = p.shown(recent);
        let view = View {
            title: "Command palette",
            rows: &p.rows,
            shown: &shown,
            ui: &p.ui,
        };
        let mode = keymenu::mode_style(state, client);
        screen.cursor = render(screen, &view, mode).map(|(col, row)| CursorState {
            row: row as u16,
            col: col as u16,
            visible: true,
            shape: CursorShape::Bar,
            blink: false,
        });
    }
}

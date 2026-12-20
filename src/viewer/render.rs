//! Drawing. Pure: takes `&App` and draws a frame, never changes state.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Margin, Rect};
use ratatui::style::{Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};
use serde_json::Value;

use super::app::{
    App, Binding, ColonCommand, CommandLine, GRID_BINDINGS, Marker, Mode, PANEL_BINDINGS, Panel,
    RECORD_BINDINGS, key_label,
};
use super::layout::{self, Align, VisibleColumn};
use crate::comments::{Author, Message, Thread};
use crate::table::{ColumnType, cell_text, single_line};

/// The narrowest screen with the cell panel beside the table. On a narrower
/// one, half the width is too little for either, so the panel goes under it.
const SIDE_PANEL_MIN_WIDTH: u16 = 100;

/// Where each part of the screen goes.
pub struct Areas {
    pub header: Rect,
    pub body: Rect,
    pub panel: Option<PanelArea>,
    /// The full screen width, so the divider can join the side borders.
    pub divider: Rect,
    pub status: Rect,
}

/// Where the cell panel's parts go.
pub struct PanelArea {
    /// Horizontal when the panel is beside the table, vertical when under it.
    split: Direction,
    /// The line between the table and the panel.
    rule: Rect,
    heading: Rect,
    pub text: Rect,
    /// How much text is out of view.
    more: Rect,
}

/// The screen layout. `draw` uses it, and the event loop uses it to tell `App`
/// how big the grid and the panel are, so the two can't disagree.
pub fn areas(screen: Rect, app: &App) -> Areas {
    let inner = Block::bordered().inner(screen);
    let [main, divider, status] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(inner);
    let (table, panel) = match app.shown_panel() {
        Some(_) => {
            let (table, panel) = split_for_panel(main, screen.width, app);
            (table, Some(panel))
        }
        None => (main, None),
    };
    let [header, body] =
        Layout::vertical([Constraint::Length(1), Constraint::Fill(1)]).areas(table);
    let divider = Rect {
        x: screen.x,
        width: screen.width,
        ..divider
    };
    Areas {
        header,
        body,
        panel,
        divider,
        status,
    }
}

/// Split `main` between the table and the panel. The table takes the space it
/// needs, up to half, and the panel the rest. That depends on the table, not
/// on the cursor's cell, so nothing jumps as the cursor moves.
fn split_for_panel(main: Rect, screen_width: u16, app: &App) -> (Rect, PanelArea) {
    let (split, needed, space) = if screen_width >= SIDE_PANEL_MIN_WIDTH {
        (Direction::Horizontal, app.table_width(), main.width)
    } else {
        // The header and the rows.
        let lines = app.table_height(usize::from(main.height)).saturating_add(1);
        let lines = u16::try_from(lines).unwrap_or(u16::MAX);
        (Direction::Vertical, lines, main.height)
    };
    let [table, rule, panel] = Layout::new(
        split,
        [
            Constraint::Length(needed.min(space / 2)),
            Constraint::Length(1),
            Constraint::Fill(1),
        ],
    )
    .areas(main);
    let [heading, text, more] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(1),
    ])
    .areas(panel.inner(Margin::new(layout::CELL_PADDING, 0)));
    let panel = PanelArea {
        split,
        rule,
        heading,
        text,
        more,
    };
    (table, panel)
}

pub fn draw(frame: &mut Frame, app: &App) {
    let screen = frame.area();
    let table = app.table();
    let areas = areas(screen, app);

    let mut block = Block::bordered();
    if let Some(title) = &table.title {
        let title = single_line(title);
        block = block.title_top(Line::from(format!(" {title} ")).left_aligned());
    }
    if let Some(session_id) = &app.session_id {
        block = block.title_top(Line::from(format!(" {session_id} ")).right_aligned());
    }
    frame.render_widget(block, screen);

    if app.mode == Mode::Record {
        draw_record(frame, app, areas.header.union(areas.body));
    } else {
        let visible = app.visible_columns();
        frame.render_widget(
            Paragraph::new(header_lines(app, &visible, areas.header.width)),
            areas.header,
        );
        frame.render_widget(
            Paragraph::new(body_lines(app, &visible, areas.body)),
            areas.body,
        );
    }
    frame.render_widget(Line::from(divider(screen.width)), areas.divider);
    draw_status(frame, app, areas.status);
    // The record view lists every field, so none is off to the side.
    if app.mode != Mode::Record {
        draw_hidden_columns(frame, app, areas.body, areas.divider);
    }
    if let (Some(panel), Some(area)) = (app.shown_panel(), &areas.panel) {
        draw_panel(frame, app, panel, area);
    }
    if app.mode == Mode::Help {
        draw_help(frame, screen);
    }
}

/// The header is always one line, so long names are cut off with `…`.
fn header_lines(app: &App, visible: &[VisibleColumn], width: u16) -> Vec<Line<'static>> {
    let header = app.theme.header;
    grid_lines(visible, width, Style::new(), |shown| {
        let column = &app.table().columns[shown.index];
        let name = layout::fit(&column.display_name(), shown.width, align(column.kind));
        GridCell {
            lines: vec![name],
            style: header,
            marker: None,
        }
    })
}

fn body_lines(app: &App, visible: &[VisibleColumn], area: Rect) -> Vec<Line<'static>> {
    let (width, height) = (area.width, area.height);
    let table = app.table();
    if table.rows.is_empty() {
        return vec![Line::from(" No rows")];
    }
    let mut lines = Vec::new();
    for row in app.first_row..table.rows.len() {
        let room = usize::from(height).saturating_sub(lines.len());
        if room == 0 {
            break;
        }
        let row_style = if row == app.cursor.row {
            app.theme.cursor_line
        } else {
            Style::new()
        };
        lines.extend(grid_lines(visible, width, row_style, |shown| {
            let col = shown.index;
            GridCell {
                lines: app.cell_lines(row, shown, align(table.columns[col].kind), room),
                style: cell_style(app, row, col),
                marker: app.marker(row, col).map(|marker| match marker {
                    Marker::Awaiting => app.theme.awaiting,
                    Marker::Replied => app.theme.replied,
                }),
            }
        }));
    }
    lines
}

/// The one place that decides how a body cell looks: the cursor cell is
/// brightest, then the cursor's row and column, then everything else. A cell
/// the last reload changed is highlighted over its row and column, but not
/// on the cursor: that one stays reversed, the brightest thing on screen.
/// Comment markers aren't part of this: `grid_lines` draws them in the right
/// padding.
fn cell_style(app: &App, row: usize, col: usize) -> Style {
    let theme = &app.theme;
    let cursor = app.cursor;
    let on_cursor = (row, col) == (cursor.row, cursor.col);
    let mut style = if on_cursor {
        theme.cursor_cell
    } else if row == cursor.row || col == cursor.col {
        theme.cursor_line
    } else {
        Style::new()
    };
    if app.is_highlighted(row, col) && !on_cursor {
        style = style.patch(theme.changed);
    }
    let table = app.table();
    if table
        .cell(row, &table.columns[col].name)
        .is_none_or(Value::is_null)
    {
        style = style.patch(theme.null);
    }
    style
}

fn align(kind: Option<ColumnType>) -> Align {
    if kind == Some(ColumnType::Number) {
        Align::Right
    } else {
        Align::Left
    }
}

/// Marks a cell with comment threads, in the cell's right padding.
const MARKER: &str = "▸";

/// What `grid_lines` draws in one column.
struct GridCell {
    /// The text, each line exactly as wide as the column.
    lines: Vec<String>,
    style: Style,
    /// The comment marker's style, if the cell has threads.
    marker: Option<Style>,
}

/// The only code that lays out a grid row: each visible column's lines are
/// padded and followed by the separator, and a cell with fewer lines than the
/// tallest is blank below its text. The header and body rows both go through
/// here; `cell` says what goes in each column. Separators take `row_style`, so
/// a highlighted row isn't striped at each `│`.
///
/// When a line fills `width` exactly, the last separator would sit against
/// the right border and look doubled (`││`), so it's dropped.
fn grid_lines(
    visible: &[VisibleColumn],
    width: u16,
    row_style: Style,
    cell: impl Fn(VisibleColumn) -> GridCell,
) -> Vec<Line<'static>> {
    let padding = " ".repeat(usize::from(layout::CELL_PADDING));
    let cells: Vec<GridCell> = visible.iter().map(|&column| cell(column)).collect();
    let height = cells.iter().map(|cell| cell.lines.len()).max().unwrap_or(1);
    (0..height)
        .map(|index| {
            let spans: Vec<Span> = visible
                .iter()
                .zip(&cells)
                .flat_map(|(column, cell)| {
                    let text = cell
                        .lines
                        .get(index)
                        .cloned()
                        .unwrap_or_else(|| " ".repeat(usize::from(column.width)));
                    // The marker takes the first line's right padding, so it
                    // never hides text or changes a column's width. With
                    // `CELL_PADDING` at 1, that's all of the padding.
                    let right = match cell.marker {
                        Some(marker) if index == 0 => {
                            Span::styled(MARKER, cell.style.patch(marker))
                        }
                        _ => Span::styled(padding.clone(), cell.style),
                    };
                    [
                        Span::styled(format!("{padding}{text}"), cell.style),
                        right,
                        Span::styled(layout::SEPARATOR, row_style),
                    ]
                })
                .collect();
            let mut line = Line::from(spans);
            if line.width() == usize::from(width) {
                line.spans.pop();
            }
            line
        })
        .collect()
}

/// `◀ 1 more · 3 more ▶` on the divider, at the table's right edge: how many
/// columns are scrolled off each side.
fn draw_hidden_columns(frame: &mut Frame, app: &App, table: Rect, divider: Rect) {
    let (left, right) = app.hidden_columns();
    let label = more_label(left, right, ["◀", "▶"]);
    if label.is_empty() {
        return;
    }
    let label = format!(" {label} ");
    // One cell of the line shows after the label, so it reads as part of it.
    let width = layout::display_width(&label).min(table.width.saturating_sub(1));
    let area = Rect {
        x: table.right().saturating_sub(width + 1),
        width,
        ..divider
    };
    frame.render_widget(Line::styled(label, app.theme.header), area);
}

fn divider(width: u16) -> String {
    let middle = "─".repeat(usize::from(width.saturating_sub(2)));
    format!("├{middle}┤")
}

/// Key hints after the position, unless a message or a reload error is
/// showing. The full list is in the help overlay.
const STATUS_HINTS: &str = "? help  : command  q quit";

/// Asked in the status line before `y` deletes a cell's threads.
const DELETE_PROMPT: &str = " delete this cell's comments? y/n";

/// What the status row shows in each mode: an input line while one is being
/// typed, the delete prompt, or the status line.
fn draw_status(frame: &mut Frame, app: &App, area: Rect) {
    match &app.mode {
        Mode::Command(line) => draw_input(frame, area, ":", line),
        Mode::Comment(input) => draw_input(frame, area, "comment: ", &input.line),
        Mode::ConfirmDelete(_) => frame.render_widget(Line::from(DELETE_PROMPT), area),
        _ => frame.render_widget(status_line(app), area),
    }
}

/// An input line: `prefix`, then the text, with the terminal's cursor where
/// typing goes, measured in cells, not bytes. When the text before the cursor
/// doesn't fit, characters are dropped from the front until it does, so what
/// you're typing stays on screen.
fn draw_input(frame: &mut Frame, area: Rect, prefix: &str, line: &CommandLine) {
    let prefix_width = layout::display_width(prefix);
    // Room for the text before the cursor, leaving a cell for the cursor.
    let room = area.width.saturating_sub(prefix_width.saturating_add(1));
    let before = line.before_cursor();
    let start = before
        .char_indices()
        .map(|(index, _)| index)
        .chain([before.len()])
        .find(|&index| layout::display_width(&before[index..]) <= room)
        .unwrap_or(before.len());
    frame.render_widget(Line::from(format!("{prefix}{}", &line.text[start..])), area);
    let offset = prefix_width.saturating_add(layout::display_width(&before[start..]));
    let x = area
        .x
        .saturating_add(offset)
        .min(area.right().saturating_sub(1));
    frame.set_cursor_position((x, area.y));
}

/// Status-line hints while the cell panel is open.
const PANEL_HINTS: &str = "PgDn scroll  Esc close";

/// Status-line hints in the record view.
const RECORD_HINTS: &str = "j/k field  n/p row  Esc back";

fn status_line(app: &App) -> Line<'static> {
    let table = app.table();
    let (rows, cols) = (table.rows.len(), table.columns.len());
    // Positions count from 1 and go by screen order, as the user sees them.
    let (row, col) = (app.cursor.row + 1, app.cursor_position() + 1);
    let (position, hints) = if rows == 0 {
        ("no rows".to_string(), STATUS_HINTS)
    } else if app.mode == Mode::Record {
        (
            format!("row {row}/{rows}  field {col}/{cols}"),
            RECORD_HINTS,
        )
    } else {
        let hints = if app.panel.is_some() {
            PANEL_HINTS
        } else {
            STATUS_HINTS
        };
        (format!("row {row}/{rows}  col {col}/{cols}"), hints)
    };
    // A message (a save result, say) wins while it's up; a reload error
    // stays until a reload succeeds, so it comes back when the message goes.
    let after = match (&app.message, &app.reload_error) {
        (Some(message), _) => message.text.clone(),
        (None, Some(error)) => format!("reload failed: {error}"),
        (None, None) => hints.to_string(),
    };
    let mut parts = vec![position];
    parts.extend(comment_counts(app));
    parts.push(after);
    Line::from(format!(" {}", parts.join("  ·  ")))
}

/// `1 awaiting reply` and `1 orphaned` for the status line, leaving out a
/// zero.
fn comment_counts(app: &App) -> Vec<String> {
    let threads = app.threads();
    let awaiting = threads
        .iter()
        .filter(|thread| thread.awaiting_reply)
        .count();
    let orphaned = threads.iter().filter(|thread| thread.orphaned).count();
    [(awaiting, "awaiting reply"), (orphaned, "orphaned")]
        .into_iter()
        .filter(|&(count, _)| count > 0)
        .map(|(count, what)| format!("{count} {what}"))
        .collect()
}

/// A centered box listing every key and `:` command. It's built from the
/// bindings tables and `ColonCommand::HELP`, so it always matches what works.
fn draw_help(frame: &mut Frame, screen: Rect) {
    let sections: [(&str, Vec<(String, &str)>); 4] = [
        ("Grid", binding_rows(GRID_BINDINGS)),
        (
            "Cell panel (grid keys work too)",
            binding_rows(PANEL_BINDINGS),
        ),
        ("Record view", binding_rows(RECORD_BINDINGS)),
        (
            "Commands",
            ColonCommand::HELP
                .iter()
                .map(|&(name, help)| (name.to_string(), help))
                .collect(),
        ),
    ];
    let label_width = sections
        .iter()
        .flat_map(|(_, rows)| rows)
        .map(|(label, _)| layout::display_width(label))
        .max()
        .unwrap_or(0);
    let bold = Style::new().add_modifier(Modifier::BOLD);

    let mut lines: Vec<Line> = Vec::new();
    for (heading, rows) in &sections {
        if !lines.is_empty() {
            lines.push(Line::from(""));
        }
        lines.push(Line::styled(format!(" {heading}"), bold));
        for (label, help) in rows {
            lines.push(Line::from(vec![
                Span::styled(
                    format!(" {} ", layout::fit(label, label_width, Align::Right)),
                    bold,
                ),
                Span::raw(format!(" {help} ")),
            ]));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(" Press any key to close").dim());

    let width = lines.iter().map(Line::width).max().unwrap_or(0);
    let popup = popup_area(screen, width, lines.len());
    frame.render_widget(Clear, popup);
    frame.render_widget(
        Paragraph::new(lines).block(Block::bordered().title(" Keys ")),
        popup,
    );
}

/// `(keys, help)` for each binding, with keys as the overlay writes them.
fn binding_rows<A>(bindings: &[Binding<A>]) -> Vec<(String, &'static str)> {
    bindings
        .iter()
        .map(|binding| {
            let labels: Vec<String> = binding.keys.iter().copied().map(key_label).collect();
            (labels.join(" "), binding.help)
        })
        .collect()
}

/// The cell panel: the cell's name, its text from the panel's scroll position,
/// and how much text is out of view.
fn draw_panel(frame: &mut Frame, app: &App, panel: Panel, area: &PanelArea) {
    draw_rule(frame, area);
    let heading = layout::fit(&cell_name(app), area.heading.width, Align::Left);
    frame.render_widget(Line::styled(heading, app.theme.header), area.heading);

    let lines = panel_lines(app, area.text.width);
    let height = usize::from(area.text.height);
    let below = lines.len().saturating_sub(panel.scroll + height);
    let shown: Vec<Line> = lines.into_iter().skip(panel.scroll).take(height).collect();
    frame.render_widget(Paragraph::new(shown), area.text);
    frame.render_widget(
        Line::styled(
            more_label(panel.scroll, below, ["▲", "▼"]),
            app.theme.header,
        ),
        area.more,
    );
}

/// The line between the table and the panel, joined to the lines it meets. A
/// joint never replaces text, such as a title that runs past the rule.
fn draw_rule(frame: &mut Frame, area: &PanelArea) {
    let rule = area.rule;
    if rule.is_empty() {
        return;
    }
    let (borders, joints) = match area.split {
        Direction::Horizontal => (
            Borders::LEFT,
            [
                ((rule.x, rule.y.saturating_sub(1)), "┬"),
                ((rule.x, rule.bottom()), "┴"),
            ],
        ),
        Direction::Vertical => (
            Borders::TOP,
            [
                ((rule.x.saturating_sub(1), rule.y), "├"),
                ((rule.right(), rule.y), "┤"),
            ],
        ),
    };
    frame.render_widget(Block::new().borders(borders), rule);
    for (position, joint) in joints {
        if let Some(cell) = frame.buffer_mut().cell_mut(position)
            && matches!(cell.symbol(), "─" | "│")
        {
            cell.set_symbol(joint);
        }
    }
}

/// `▲ 2 more · 5 more ▼`: how much is out of view before and after, leaving
/// out a side with nothing. `arrows` point to the two sides.
fn more_label(before: usize, after: usize, arrows: [&str; 2]) -> String {
    let [back, forward] = arrows;
    let sides = [
        (before > 0).then(|| format!("{back} {before} more")),
        (after > 0).then(|| format!("{after} more {forward}")),
    ];
    let sides: Vec<String> = sides.into_iter().flatten().collect();
    sides.join(" · ")
}

/// `title · number 404`: the cursor's column, then its row the way the grid
/// shows it: by its key value, or by the same 1-based number the status line
/// uses. (Unkeyed row IDs like `#0` are for agents, and would read as an
/// off-by-one next to `row 1/1`.)
fn cell_name(app: &App) -> String {
    let table = app.table();
    let row = app.cursor.row;
    let row_name = match &table.key {
        Some(key) => format!("{} {}", single_line(key), single_line(&table.row_id(row))),
        None => format!("row {}", row + 1),
    };
    let column = table.columns[app.cursor.col].display_name();
    format!("{column} · {row_name}")
}

/// The panel's text, wrapped to `width`: the cursor cell's full value, then
/// its comment threads. `fit_viewport` counts these lines to limit scrolling
/// and `draw_panel` draws them, so the two can't disagree. Needs a cell under
/// the cursor, like the panel itself.
pub fn panel_lines(app: &App, width: u16) -> Vec<Line<'static>> {
    let table = app.table();
    let value = table.cell(app.cursor.row, &table.columns[app.cursor.col].name);
    let style = if value.is_none_or(Value::is_null) {
        app.theme.null
    } else {
        Style::new()
    };
    let mut lines: Vec<Line> = wrap(&full_text(value), width)
        .into_iter()
        .map(|line| Line::styled(line, style))
        .collect();
    lines.push(Line::from(""));
    lines.extend(comment_lines(&app.cell_threads(), width));
    lines
}

/// A cell's whole value: strings as written (newlines kept), nested JSON
/// pretty-printed.
fn full_text(value: Option<&Value>) -> String {
    match value {
        None | Some(Value::Null) => "null".to_string(),
        Some(Value::String(text)) => text.clone(),
        // Pretty-printing a `Value` can't fail.
        Some(nested @ (Value::Array(_) | Value::Object(_))) => {
            serde_json::to_string_pretty(nested).unwrap_or_default()
        }
        Some(other) => other.to_string(),
    }
}

/// `layout::wrap` for text as written. The terminal would drop tabs, so they
/// become spaces.
fn wrap(text: &str, width: u16) -> Vec<String> {
    layout::wrap(&text.replace('\t', "    "), width)
}

/// The panel's comments: a heading, then every message of every thread, with
/// a blank line between threads. `none yet` without any.
fn comment_lines(threads: &[&Thread], width: u16) -> Vec<Line<'static>> {
    let bold = Style::new().add_modifier(Modifier::BOLD);
    if threads.is_empty() {
        return vec![Line::styled("Comments", bold), Line::from("none yet").dim()];
    }
    let heading = Line::from(vec![
        Span::styled("Comments", bold),
        Span::raw("  ·  c reply  ·  d delete"),
    ]);
    let mut lines = vec![heading];
    for (index, thread) in threads.iter().enumerate() {
        if index > 0 {
            lines.push(Line::from(""));
        }
        lines.extend(
            thread
                .messages
                .iter()
                .flat_map(|message| message_lines(message, width)),
        );
    }
    lines
}

/// One message: the author in bold, two spaces, then the text. It's wrapped
/// as plain text first, so the author counts towards the first line. ratatui
/// drops every control character inside a `Line`, so comment text can't send
/// escape sequences to the terminal.
fn message_lines(message: &Message, width: u16) -> Vec<Line<'static>> {
    let author = match message.author {
        Author::User => "user",
        Author::Agent => "agent",
    };
    let mut lines: Vec<Line> = wrap(&format!("{author}  {}", message.text), width)
        .into_iter()
        .map(Line::from)
        .collect();
    let bold = Style::new().add_modifier(Modifier::BOLD);
    if let Some(first) = lines.first_mut()
        && let Some(text) = first.to_string().strip_prefix(author)
    {
        *first = Line::from(vec![
            Span::styled(author, bold),
            Span::raw(text.to_string()),
        ]);
    }
    lines
}

/// The cursor's row as one line per field: name, `│`, value. The cursor's
/// column is the current field, so this needs no state of its own.
fn draw_record(frame: &mut Frame, app: &App, area: Rect) {
    let table = app.table();
    let theme = &app.theme;
    let cursor = app.cursor;
    let name_width = table
        .columns
        .iter()
        .map(|column| layout::display_width(&column.display_name()))
        .max()
        .unwrap_or(0)
        .min(layout::DEFAULT_WIDTH_CAP);
    // The name takes a column span (padding and separator); the value gets
    // padding on both sides.
    let value_width = area
        .width
        .saturating_sub(layout::column_span(name_width) + 2 * layout::CELL_PADDING);
    let padding = " ".repeat(usize::from(layout::CELL_PADDING));

    // Scroll so the current field is on screen; it sits on the last line once
    // there are more fields than lines.
    let height = usize::from(area.height);
    let first = app
        .cursor_position()
        .saturating_sub(height.saturating_sub(1));
    // Fields in screen order, so they match the grid's columns.
    let lines: Vec<Line> = app
        .column_order()
        .into_iter()
        .skip(first)
        .take(height)
        .map(|col| {
            let column = &table.columns[col];
            let value = table.cell(cursor.row, &column.name);
            let current = col == cursor.col;
            let line_style = if current {
                theme.cursor_line
            } else {
                Style::new()
            };
            let mut value_style = if current {
                theme.cursor_cell
            } else {
                Style::new()
            };
            if value.is_none_or(Value::is_null) {
                value_style = value_style.patch(theme.null);
            }
            let name = layout::fit(&column.display_name(), name_width, Align::Right);
            let text = layout::fit(&cell_text(value), value_width, Align::Left);
            Line::from(vec![
                Span::styled(
                    format!("{padding}{name}{padding}"),
                    theme.header.patch(line_style),
                ),
                Span::styled(layout::SEPARATOR, line_style),
                Span::styled(format!("{padding}{text}{padding}"), value_style),
            ])
        })
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
}

/// A centered box big enough for `width` × `height` of content plus its
/// border, shrunk to fit the screen.
fn popup_area(screen: Rect, width: usize, height: usize) -> Rect {
    let border = 2;
    let width = u16::try_from(width + border).unwrap_or(u16::MAX);
    let height = u16::try_from(height + border).unwrap_or(u16::MAX);
    screen.centered(Constraint::Length(width), Constraint::Length(height))
}

#[cfg(test)]
mod tests {
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    use super::*;
    use crate::comments;
    use crate::snapshot::{assert_snapshot, buffer_view};
    use crate::table::Table;
    use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use serde_json::json;
    use std::time::Instant;

    use crate::viewer::app::Cursor;
    use crate::viewer::fit_viewport;
    use crate::viewer::theme::Theme;

    fn app(json: &str) -> App {
        App::new(Table::parse(json).unwrap())
    }

    fn prs() -> App {
        App::new(Table::from_path("examples/prs.json").unwrap())
    }

    /// Draw `app` the way the event loop does: viewport first, then the frame.
    fn render(app: &mut App, width: u16, height: u16) -> Terminal<TestBackend> {
        fit_viewport(app, Rect::new(0, 0, width, height));
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        terminal
    }

    /// The screen's text plus its style runs, for snapshots.
    fn render_text(app: &mut App, width: u16, height: u16) -> String {
        buffer_view(render(app, width, height).backend().buffer())
    }

    #[test]
    fn prs_wide() {
        let mut app = prs();
        app.session_id = Some("k3f9x2".to_string());
        assert_snapshot("prs_wide", &render_text(&mut app, 100, 20));
    }

    #[test]
    fn prs_narrow() {
        assert_snapshot("prs_narrow", &render_text(&mut prs(), 50, 12));
    }

    #[test]
    fn pinned_column_survives_scrolling() {
        let mut app = app(r#"{"title": "Pinned", "key": "id", "rows": [
                {"id": "a-fairly-long-identifier", "name": "first", "size": 10, "note": "kept"},
                {"id": "b-another-long-identifier", "name": "second", "size": 200, "note": "also"}
            ]}"#);
        app.first_col = 2;
        assert_snapshot("pinned_scrolled", &render_text(&mut app, 45, 7));
    }

    #[test]
    fn wide_characters_truncate_cleanly() {
        let mut app = app(
            r#"{"columns": [{"name": "text", "width": 7}, {"name": "n"}], "rows": [
                {"text": "日本語のテキスト", "n": 1},
                {"text": "🦀 crab 🦀 crab", "n": 2},
                {"text": "ascii", "n": 3}
            ]}"#,
        );
        assert_snapshot("wide_characters", &render_text(&mut app, 24, 12));
    }

    #[test]
    fn empty_table() {
        let mut app = app(
            r#"{"title": "Empty", "columns": [{"name": "id"}, {"name": "title"}], "rows": []}"#,
        );
        assert_snapshot("empty", &render_text(&mut app, 30, 6));
    }

    #[test]
    fn title_and_headers_show_newlines_like_cells() {
        let mut app = app(
            r#"{"title": "two\nlines", "columns": [{"name": "a\nb"}], "rows": [{"a\nb": "c\nd"}]}"#,
        );
        let text = render_text(&mut app, 30, 6);
        assert!(text.contains(" two↵lines "), "{text}");
        assert!(text.contains("│ a↵b │"), "{text}");
        assert!(text.contains("│ c↵d │"), "{text}");
    }

    #[test]
    fn header_is_bold_and_nulls_are_dim() {
        let mut app = app(r#"[{"a": null, "b": 1}, {"a": 2, "b": null}, {"a": 3, "b": 4}]"#);
        app.cursor = Cursor { row: 2, col: 1 };
        assert_snapshot("nulls_and_header", &render_text(&mut app, 20, 7));
    }

    #[test]
    fn cursor_bottom_right() {
        let mut app = prs();
        app.cursor = Cursor { row: 39, col: 8 };
        assert_snapshot("cursor_bottom_right", &render_text(&mut app, 70, 12));
    }

    #[test]
    fn cursor_mid_table() {
        let mut app = prs();
        app.cursor = Cursor { row: 3, col: 2 };
        assert_snapshot("cursor_mid_table", &render_text(&mut app, 70, 12));
    }

    #[test]
    fn cursor_mid_table_mono() {
        let mut app = prs();
        app.theme = Theme::mono();
        app.cursor = Cursor { row: 3, col: 2 };
        assert_snapshot("cursor_mid_table_mono", &render_text(&mut app, 70, 12));
    }

    #[test]
    fn empty_table_status() {
        let mut app = app(r#"{"columns": [{"name": "a"}], "rows": []}"#);
        let text = render_text(&mut app, 40, 6);
        assert!(text.contains(" no rows  ·  ? help"), "{text}");
    }

    #[test]
    fn help_overlay() {
        let mut app = prs();
        app.mode = Mode::Help;
        // Tall enough for every row: `popup_area` shrinks the box to the
        // screen, so a short one would cut off the end without failing.
        assert_snapshot("help", &render_text(&mut app, 60, 48));
    }

    #[test]
    fn command_line_mid_edit() {
        let mut app = prs();
        for code in [':', 'w', ' ', 'o', 'u', 't', '.', 'j', 's', 'o', 'n']
            .map(KeyCode::Char)
            .into_iter()
            .chain([KeyCode::Left, KeyCode::Left])
        {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        let mut terminal = render(&mut app, 50, 8);
        assert_snapshot("command_line", &buffer_view(terminal.backend().buffer()));
        // After `:w out.js`, so at column 1 (border) + 9; on the status row.
        terminal.backend_mut().assert_cursor_position((10, 6));
    }

    #[test]
    fn status_message() {
        let mut app = prs();
        for code in [':', 'f', 'r', 'o', 'b']
            .map(KeyCode::Char)
            .into_iter()
            .chain([KeyCode::Enter])
        {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        }
        assert_snapshot("status_message", &render_text(&mut app, 70, 8));
    }

    #[test]
    fn panel_long_string() {
        let mut app = app(
            r#"{"key": "id", "rows": [{"id": 7, "note": "First line of a long note that keeps going well past the width of the popup so it has to wrap.\nSecond line.\tTabbed."}]}"#,
        );
        app.cursor = Cursor { row: 0, col: 1 };
        app.panel = Some(Panel::default());
        assert_snapshot("panel_long_string", &render_text(&mut app, 50, 16));
    }

    #[test]
    fn panel_nested_and_null() {
        let mut app = app(r#"[{"meta": {"labels": ["bug", "ci"], "draft": false}, "gone": null}]"#);
        app.panel = Some(Panel::default());
        assert_snapshot("panel_nested", &render_text(&mut app, 50, 20));
        app.cursor = Cursor { row: 0, col: 1 };
        assert_snapshot("panel_null", &render_text(&mut app, 50, 12));
    }

    #[test]
    fn panel_beside_the_table() {
        let mut app = prs_with_comments();
        app.session_id = Some("k3f9x2".to_string());
        app.cursor = Cursor { row: 1, col: 1 };
        press_keys(&mut app, [KeyCode::Enter]);
        assert_snapshot("panel_beside", &render_text(&mut app, 120, 14));
    }

    /// A table narrower than half the screen, whose `note` is 40 lines long.
    fn long_note() -> App {
        let note: Vec<String> = (1..=40).map(|n| format!("line {n}.")).collect();
        let rows = json!([{"id": 1, "note": note.join("\n")}, {"id": 2, "note": "short"}]);
        let mut app = app(&json!({"key": "id", "rows": rows}).to_string());
        app.cursor = Cursor { row: 0, col: 1 };
        app.panel = Some(Panel::default());
        app
    }

    #[test]
    fn the_panel_scrolls_to_the_last_line_and_says_what_is_out_of_view() {
        let mut app = long_note();
        let top = render_text(&mut app, 120, 24);
        assert!(top.contains("line 1."), "{top}");
        // 43 lines of text (the note, a blank line and the comments) in 18.
        assert!(top.contains(" 25 more ▼"), "{top}");
        assert!(!top.contains('▲'), "{top}");

        press_keys(&mut app, [KeyCode::PageDown]);
        let middle = render_text(&mut app, 120, 24);
        assert!(middle.contains("▲ 18 more · 7 more ▼"), "{middle}");

        press_keys(&mut app, [KeyCode::PageDown, KeyCode::PageDown]);
        let end = render_text(&mut app, 120, 24);
        assert!(end.contains("▲ 25 more "), "{end}");
        assert!(
            end.contains("line 40.") && end.contains("none yet"),
            "{end}"
        );
        assert!(!end.contains('▼'), "{end}");

        press_keys(&mut app, [KeyCode::Down]);
        let next = render_text(&mut app, 120, 24);
        assert!(next.contains("note · id 2"), "{next}");
        assert!(!next.contains("more"), "{next}");
    }

    /// The table in the request for this feature: three columns that leave
    /// half of a wide screen empty at their normal widths.
    fn gaps() -> App {
        app(&json!({"title": "Gaps", "key": "Gap", "rows": [
            {"Gap": "Which program runs", "Today": "The worker always serves the stock agent, whatever the machine was built for", "Why": "You cannot yet put a factory-built agent on a machine"},
            {"Gap": "Keys", "Today": "The worker and any code it runs can read the provider key", "Why": "Untrusted code gets your provider key. It needs a spend-capped key of its own, or a proxy"},
        ]}).to_string())
    }

    #[test]
    fn cut_off_columns_fill_a_wide_screen() {
        assert_snapshot("wide_columns", &render_text(&mut gaps(), 150, 9));
        let text = render_text(&mut gaps(), 200, 7);
        assert!(!text.contains('…'), "{text}");
    }

    #[test]
    fn a_row_cut_off_at_the_bottom_ends_in_an_ellipsis() {
        // PR 403's title takes two lines, and one is left for it.
        let text = render_text(&mut prs(), 100, 8);
        assert!(text.contains("backoff to the webhook…"), "{text}");
        let text = render_text(&mut prs(), 100, 9);
        assert!(text.contains("│ delivery worker"), "{text}");
    }

    #[test]
    fn w_shows_one_line_per_row() {
        let mut app = prs();
        press_keys(&mut app, [KeyCode::Char('w')]);
        app.message = None;
        assert_snapshot("wrapping_off", &render_text(&mut app, 100, 12));
    }

    #[test]
    fn the_divider_says_how_many_columns_are_off_screen() {
        let mut app = prs();
        let start = render_text(&mut app, 100, 10);
        assert!(start.contains("─ 4 more ▶ ─┤"), "{start}");
        press_keys(&mut app, [KeyCode::Char('$')]);
        let end = render_text(&mut app, 100, 10);
        assert!(end.contains("◀ ") && !end.contains('▶'), "{end}");
        // Beside the panel, it stays under the table.
        press_keys(&mut app, [KeyCode::Char('0'), KeyCode::Enter]);
        let beside = render_text(&mut app, 120, 10);
        assert!(beside.contains(" more ▶ ─┴─"), "{beside}");

        let all_shown = render_text(&mut gaps(), 150, 7);
        assert!(!all_shown.contains(" more "), "{all_shown}");
        app.panel = None;
        app.mode = Mode::Record;
        let record = render_text(&mut app, 60, 14);
        assert!(!record.contains(" more "), "{record}");
    }

    #[test]
    fn the_split_stays_put_as_the_cursor_moves() {
        for width in [60, 99, 100, 185] {
            let mut app = long_note();
            let before = areas(Rect::new(0, 0, width, 24), &app).body;
            press_keys(&mut app, [KeyCode::Down, KeyCode::Left]);
            assert_eq!(areas(Rect::new(0, 0, width, 24), &app).body, before);
        }
    }

    #[test]
    fn the_cursor_stays_on_screen_when_the_panel_opens() {
        for (width, height) in [(185, 44), (100, 20), (80, 24)] {
            let mut app = prs();
            press_keys(&mut app, ['G', '$'].map(KeyCode::Char));
            render(&mut app, width, height);
            press_keys(&mut app, [KeyCode::Enter]);
            render(&mut app, width, height);
            let visible = app.visible_columns();
            assert!(visible.iter().any(|column| column.index == 8), "{width}");
            let body = areas(Rect::new(0, 0, width, height), &app).body;
            assert!(app.first_row + usize::from(body.height) >= 40, "{width}");
        }
    }

    #[test]
    fn record_view() {
        let mut app = prs();
        app.cursor = Cursor { row: 7, col: 5 };
        app.mode = Mode::Record;
        assert_snapshot("record_view", &render_text(&mut app, 60, 14));
    }

    #[test]
    fn record_view_with_the_key_in_the_middle() {
        let mut app = app(r#"{"key": "id", "rows": [{"name": "a", "id": 1, "size": 2}]}"#);
        app.mode = Mode::Record;
        assert_snapshot("record_view_key_in_middle", &render_text(&mut app, 30, 8));
    }

    #[test]
    fn record_view_scrolls_to_the_current_field() {
        let mut app = prs();
        app.cursor = Cursor { row: 0, col: 8 };
        app.mode = Mode::Record;
        assert_snapshot("record_view_scrolled", &render_text(&mut app, 60, 9));
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        for (width, height) in [
            (0, 0),
            (1, 1),
            (3, 2),
            (10, 3),
            (100, 3),
            (100, 5),
            (200, 1),
        ] {
            render(&mut prs(), width, height);
            for mode in [
                Mode::Grid,
                Mode::Help,
                Mode::Record,
                Mode::ConfirmDelete(vec!["c1".to_string()]),
            ] {
                let mut app = prs();
                app.mode = mode;
                app.panel = Some(Panel::default());
                render(&mut app, width, height);
            }
            // `CommentInput`'s fields are private, so type `c` instead.
            let mut app = prs();
            app.handle_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::NONE));
            assert!(matches!(app.mode, Mode::Comment(_)));
            render(&mut app, width, height);
        }
    }

    #[test]
    fn reload_highlights() {
        let mut app = prs();
        let mut table = app.table().clone();
        table.rows[1].insert("title".to_string(), json!("Bump serde to 1.0.230"));
        let mut added = table.rows[0].clone();
        added.insert("number".to_string(), json!(999));
        table.rows.insert(2, added);
        app.set_table(table, Instant::now());
        // The cursor is on row 0: the changed cell is on row 1, the new row
        // is row 2, and neither touches the cursor cell.
        assert_snapshot("reload_highlights", &render_text(&mut app, 100, 8));
    }

    #[test]
    fn reload_error_status() {
        let mut app = prs();
        app.reload_error = Some("table.json: expected value at line 3 column 1".to_string());
        assert_snapshot("reload_error_status", &render_text(&mut app, 80, 6));
    }

    #[test]
    fn a_reload_to_an_empty_table_with_the_panel_open_does_not_panic() {
        let mut app = prs();
        app.handle_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        assert!(app.panel.is_some());
        app.set_table(Table::parse("[{}]").unwrap(), Instant::now());
        render(&mut app, 60, 10);
        assert_eq!(app.panel, None);
    }

    fn press_keys(app: &mut App, codes: impl IntoIterator<Item = KeyCode>) {
        for code in codes {
            app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
        }
    }

    /// `prs()` with three threads: one awaiting a reply on 404's title, one
    /// the agent answered on 409's author, and an orphaned one the agent had
    /// the last word on, so only one is awaiting.
    fn prs_with_comments() -> App {
        let mut app = prs();
        let log = [
            r#"{"op":"add","id":"c1","author":"user","row_id":"404","column":"title","text":"Why is this still open?","ts":"2026-10-29T10:00:00Z"}"#,
            r#"{"op":"add","id":"c2","author":"user","row_id":"409","column":"author","text":"Who reviews this?","ts":"2026-10-29T10:01:00Z"}"#,
            r#"{"op":"add","id":"c3","author":"agent","reply_to":"c2","text":"Sam, tomorrow.","ts":"2026-10-29T10:02:00Z"}"#,
            r#"{"op":"add","id":"c4","author":"agent","row_id":"1","column":"title","text":"Row 1 is gone","ts":"2026-10-29T10:03:00Z"}"#,
        ];
        app.set_events(comments::parse_log(&log.join("\n")).events);
        app
    }

    /// Where the `▸` markers are on screen.
    fn markers(terminal: &Terminal<TestBackend>) -> Vec<(u16, u16)> {
        let buffer = terminal.backend().buffer();
        let area = buffer.area;
        (area.top()..area.bottom())
            .flat_map(|y| (area.left()..area.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| buffer[(x, y)].symbol() == "▸")
            .collect()
    }

    #[test]
    fn comment_markers() {
        let mut app = prs_with_comments();
        assert_snapshot("comment_markers", &render_text(&mut app, 100, 8));
        let status = render_text(&mut app, 100, 8);
        assert!(
            status.contains("1 awaiting reply  ·  1 orphaned"),
            "{status}"
        );
    }

    #[test]
    fn comment_markers_mono() {
        let mut app = prs_with_comments();
        app.theme = Theme::mono();
        assert_snapshot("comment_markers_mono", &render_text(&mut app, 100, 8));
        // The replied marker on 409's author sits on the bold cursor line,
        // and must still read as faint.
        let terminal = render(&mut app, 100, 8);
        let replied = markers(&terminal)
            .into_iter()
            .find(|&(_, y)| y == 2)
            .unwrap();
        let modifier = terminal.backend().buffer()[replied].modifier;
        assert!(modifier.contains(Modifier::DIM), "{modifier:?}");
        assert!(!modifier.contains(Modifier::BOLD), "{modifier:?}");
    }

    #[test]
    fn a_marker_on_a_null_cell_isnt_dimmed() {
        for theme in [Theme::color(), Theme::mono()] {
            let mut app = app(r#"{"key": "id", "rows": [{"id": "a", "note": null}, {"id": "b"}]}"#);
            app.theme = theme;
            let log = r#"{"op":"add","id":"c1","author":"user","row_id":"a","column":"note","text":"why blank?","ts":"t"}"#;
            app.set_events(comments::parse_log(log).events);
            let terminal = render(&mut app, 40, 8);
            let found = markers(&terminal);
            assert_eq!(found.len(), 1, "{found:?}");
            let modifier = terminal.backend().buffer()[found[0]].modifier;
            assert!(!modifier.contains(Modifier::DIM), "{modifier:?}");
        }
    }

    #[test]
    fn panel_comments() {
        let mut app = prs_with_comments();
        let log = [
            r#"{"op":"add","id":"c1","author":"user","row_id":"404","column":"title","text":"Why is this still open?","ts":"2026-10-29T10:00:00Z"}"#,
            r#"{"op":"add","id":"c5","author":"agent","reply_to":"c1","text":"Waiting on CI.\nShould be green by noon.","ts":"2026-10-29T10:05:00Z"}"#,
        ];
        app.set_events(comments::parse_log(&log.join("\n")).events);
        app.cursor = Cursor { row: 1, col: 1 };
        press_keys(&mut app, [KeyCode::Enter]);
        assert_snapshot("panel_comments", &render_text(&mut app, 70, 20));
    }

    #[test]
    fn comment_input() {
        let mut app = prs();
        press_keys(&mut app, ['c', 'h', 'i'].map(KeyCode::Char));
        let mut terminal = render(&mut app, 50, 8);
        assert_snapshot("comment_input", &buffer_view(terminal.backend().buffer()));
        // After `comment: hi`: column 1 (border) + 11, on the status row.
        terminal.backend_mut().assert_cursor_position((12, 6));
    }

    #[test]
    fn a_long_comment_scrolls_to_the_end() {
        let mut app = prs();
        press_keys(&mut app, [KeyCode::Char('c')]);
        let text: String = (0..100)
            .map(|index| char::from(b'a' + index % 26))
            .collect();
        press_keys(&mut app, text.chars().map(KeyCode::Char));
        let mut terminal = render(&mut app, 50, 8);
        let status = buffer_view(terminal.backend().buffer());
        let status_row = status.lines().nth(6).unwrap();
        assert!(status_row.contains(&text[90..]), "{status_row}");
        assert!(status_row.contains("comment: "), "{status_row}");
        // The cursor is just after the last character, inside the border.
        let cursor = terminal.get_cursor_position().unwrap();
        assert_eq!(cursor.y, 6);
        assert!(cursor.x < 49, "{cursor:?}");
    }

    #[test]
    fn comment_delete_prompt() {
        let mut app = prs_with_comments();
        app.cursor = Cursor { row: 1, col: 1 };
        press_keys(&mut app, [KeyCode::Enter, KeyCode::Char('d')]);
        assert!(matches!(app.mode, Mode::ConfirmDelete(_)), "{:?}", app.mode);
        assert_snapshot("comment_delete_prompt", &render_text(&mut app, 70, 12));
    }

    #[test]
    fn a_reload_to_an_empty_table_in_the_delete_prompt_does_not_panic() {
        let mut app = prs_with_comments();
        app.cursor = Cursor { row: 1, col: 1 };
        press_keys(&mut app, [KeyCode::Enter, KeyCode::Char('d')]);
        app.set_table(Table::parse("[{}]").unwrap(), Instant::now());
        render(&mut app, 60, 10);
        assert_eq!(app.mode, Mode::Grid);
    }

    #[test]
    fn a_short_thread_leaves_the_value_room() {
        let body: Vec<String> = (1..=12).map(|n| format!("line {n}")).collect();
        let json = serde_json::json!({"key": "id", "rows": [{"id": "a", "body": body.join("\n")}]});
        let mut app = app(&json.to_string());
        let log = r#"{"op":"add","id":"c1","author":"user","row_id":"a","column":"body","text":"why?","ts":"t"}"#;
        app.set_events(comments::parse_log(log).events);
        app.cursor = Cursor { row: 0, col: 1 };
        press_keys(&mut app, [KeyCode::Enter]);
        let screen = render_text(&mut app, 80, 26);
        assert!(screen.contains("user  why?"), "{screen}");
        assert!(screen.contains("line 10"), "{screen}");
    }
}

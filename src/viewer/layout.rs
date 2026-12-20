//! Column geometry: widths, which columns fit on screen, and sizing cell text.
//! Pure functions over numbers and strings, so they're easy to unit test.

use unicode_width::UnicodeWidthStr;

use crate::table::{Table, cell_text};

/// The most lines a wrapped cell takes in the grid. More is in the cell panel.
pub const MAX_CELL_LINES: usize = 3;
/// Column width cap when the table doesn't set `columns[].width`. `widen`
/// goes past it when the screen has room.
pub const DEFAULT_WIDTH_CAP: u16 = 40;
/// Spaces on each side of a cell's text.
pub const CELL_PADDING: u16 = 1;
/// Drawn after every column.
pub const SEPARATOR: &str = "│";
const SEPARATOR_WIDTH: u16 = 1;
const ELLIPSIS: char = '…';

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Right,
}

/// How many terminal cells `text` takes. Wide characters (CJK, most emoji)
/// take two, so this is not the same as `.len()` or `.chars().count()`.
pub fn display_width(text: &str) -> u16 {
    u16::try_from(text.width()).unwrap_or(u16::MAX)
}

/// How wide a column is drawn, depending on the space there is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ColumnWidth {
    /// `min(cap, full)`, at least 1 so a truncated cell still has room for `…`.
    pub normal: u16,
    /// The most it's useful to widen it to: its header or widest cell, or the
    /// `width` the table sets, which is always the limit.
    pub full: u16,
}

/// The widths of every column. This reads every cell, so `App` does it once
/// per table, not per frame.
pub fn column_widths(table: &Table) -> Vec<ColumnWidth> {
    table
        .columns
        .iter()
        .map(|column| {
            let widest_cell = table
                .rows
                .iter()
                .map(|row| display_width(&cell_text(row.get(&column.name))))
                .max()
                .unwrap_or(0);
            let content = widest_cell.max(display_width(&column.display_name()));
            let capped = |cap: u16| content.min(cap).max(1);
            ColumnWidth {
                normal: capped(column.width.unwrap_or(DEFAULT_WIDTH_CAP)),
                full: capped(column.width.unwrap_or(u16::MAX)),
            }
        })
        .collect()
}

/// The widths to draw at in `total_width`. When every column fits with room to
/// spare, the cut-off ones share it evenly until none is cut off or the room
/// is used up. Otherwise these are the normal widths.
pub fn widen(columns: &[ColumnWidth], total_width: u16) -> Vec<u16> {
    let mut widths: Vec<u16> = columns.iter().map(|column| column.normal).collect();
    let mut spare = total_width.saturating_sub(table_width(&widths));
    while spare > 0 {
        let cut_off: Vec<usize> = (0..columns.len())
            .filter(|&index| widths[index] < columns[index].full)
            .collect();
        if cut_off.is_empty() {
            break;
        }
        let count = u16::try_from(cut_off.len()).unwrap_or(u16::MAX);
        let each = (spare / count).max(1);
        for index in cut_off {
            let more = each.min(spare).min(columns[index].full - widths[index]);
            widths[index] += more;
            spare -= more;
        }
    }
    widths
}

/// Screen width one column takes: padding on both sides plus the separator.
/// `visible_columns` budgets with this and render draws with the same constants,
/// so the two can't disagree.
pub fn column_span(width: u16) -> u16 {
    width
        .saturating_add(2 * CELL_PADDING)
        .saturating_add(SEPARATOR_WIDTH)
}

/// Column indices in the order they're drawn: the pinned column first, then
/// the rest in table order. Cursor movement, the record view, and
/// `visible_columns` all use this, so they agree on what's left and right.
pub fn screen_order(count: usize, pinned: Option<usize>) -> Vec<usize> {
    pinned
        .into_iter()
        .chain((0..count).filter(|&index| Some(index) != pinned))
        .collect()
}

/// A column to draw and the width to draw it at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisibleColumn {
    pub index: usize,
    pub width: u16,
}

/// Columns to draw, left to right: the pinned column (if any), then the
/// non-pinned columns from `first_col` on that fully fit in `total_width`.
///
/// One exception: the pinned column and the first non-pinned column are always
/// included. If one doesn't fit, it is narrowed to the space left, so its text
/// is truncated with `…` (or clipped, if no space is left). That way every
/// column can be scrolled into view, however narrow the terminal.
///
/// The last column's separator may land just past `total_width`, where the
/// grid's right border is. Render clips it and the border draws the same line.
pub fn visible_columns(
    widths: &[u16],
    pinned: Option<usize>,
    first_col: usize,
    total_width: u16,
) -> Vec<VisibleColumn> {
    let budget = u32::from(total_width) + u32::from(SEPARATOR_WIDTH);
    let always_shown = 1 + usize::from(pinned.is_some());
    let shown = screen_order(widths.len(), pinned)
        .into_iter()
        .filter(|&index| Some(index) == pinned || index >= first_col);
    let mut visible = Vec::new();
    let mut used: u32 = 0;
    for (position, index) in shown.enumerate() {
        let remaining = budget.saturating_sub(used);
        let fits = u32::from(column_span(widths[index])) <= remaining;
        if !fits && position >= always_shown {
            break;
        }
        let width = if fits {
            widths[index]
        } else {
            width_within(remaining)
        };
        used += u32::from(column_span(width));
        visible.push(VisibleColumn { index, width });
    }
    visible
}

/// The widest column whose span fits in `space`, but at least 1.
fn width_within(space: u32) -> u16 {
    let overhead = u32::from(column_span(0));
    u16::try_from(space.saturating_sub(overhead))
        .unwrap_or(u16::MAX)
        .max(1)
}

/// The width that shows every column whole. The last separator isn't counted:
/// it can sit on the border.
pub fn table_width(widths: &[u16]) -> u16 {
    widths
        .iter()
        .map(|&width| column_span(width))
        .fold(0, u16::saturating_add)
        .saturating_sub(SEPARATOR_WIDTH)
}

/// Make `text` exactly `width` display cells: truncate with `…` if it's too
/// long, then pad on the side `align` says. This is the only place cell text
/// is sized.
pub fn fit(text: &str, width: u16, align: Align) -> String {
    let width = usize::from(width);
    let fitted = if text.width() > width {
        truncate(text, width)
    } else {
        text.to_string()
    };
    let padding = " ".repeat(width.saturating_sub(fitted.width()));
    match align {
        Align::Left => fitted + &padding,
        Align::Right => padding + &fitted,
    }
}

/// Cut `text` to fit in `width - 1` cells and add `…`. A wide character that
/// would straddle the limit is dropped whole; `fit` pads the gap.
fn truncate(text: &str, width: usize) -> String {
    if width == 0 {
        return String::new();
    }
    format!("{}{ELLIPSIS}", prefix_that_fits(text, width - 1))
}

/// The longest start of `text` that fits in `width` cells.
///
/// Measures the whole string as it grows rather than adding up character
/// widths: they disagree for sequences like `❤️` (U+2764 + U+FE0F), which is 2
/// cells as a string but 1 + 0 as characters.
fn prefix_that_fits(text: &str, width: usize) -> &str {
    let end = text
        .char_indices()
        .map(|(index, character)| index + character.len_utf8())
        .take_while(|&end| text[..end].width() <= width)
        .last()
        .unwrap_or(0);
    &text[..end]
}

/// Split `text` into lines at most `width` cells wide: at its own newlines,
/// then between words, and inside a word only when the word is wider than a
/// line. Indentation is kept, so pretty-printed JSON stays readable. Never
/// empty: text without characters is one empty line.
pub fn wrap(text: &str, width: u16) -> Vec<String> {
    text.split('\n')
        .flat_map(|line| wrap_line(line, usize::from(width)))
        .collect()
}

fn wrap_line(line: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = line.trim_end_matches(' ');
    while let Some((first, after)) = break_line(rest, width) {
        lines.push(first.to_string());
        rest = after;
    }
    lines.push(rest.to_string());
    lines
}

/// The part of `text` that goes on a line `width` wide, and the rest without
/// the spaces at the break. `None` if it all fits on the line. `text` must
/// not end in a space, so the rest is never blank.
fn break_line(text: &str, width: usize) -> Option<(&str, &str)> {
    let fits = prefix_that_fits(text, width).len();
    let end = break_point(text, fits);
    if fits == text.len() || end == text.len() {
        return None;
    }
    let (first, after) = text.split_at(end);
    Some((first.trim_end_matches(' '), after.trim_start_matches(' ')))
}

/// A grid cell's lines, each exactly `width` wide: `text` wrapped onto up to
/// `max_lines` lines, the last one cut off with `…` if there's more. It stops
/// wrapping at the limit, so a huge cell costs little.
pub fn fit_lines(text: &str, width: u16, align: Align, max_lines: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut rest = text.trim_end_matches(' ');
    while lines.len() + 1 < max_lines
        && let Some((first, after)) = break_line(rest, usize::from(width))
    {
        lines.push(fit(first, width, align));
        rest = after;
    }
    lines.push(fit(rest, width, align));
    lines
}

/// How many rows fit whole in `space` lines, given their heights in order. At
/// least 1: a row taller than the screen is still shown, cut off. Only the
/// heights it needs are computed.
pub fn rows_that_fit(heights: impl Iterator<Item = usize>, space: usize) -> usize {
    heights
        .scan(0_usize, |used, height| {
            *used += height;
            Some(*used)
        })
        .take_while(|&used| used <= space)
        .count()
        .max(1)
}

/// Where to break `text`, whose first `fits` bytes fit on the line: at the
/// last space after a word, or else in the middle of the word. At least one
/// character goes on the line, even one too wide for it, so `wrap_line`
/// always moves on.
fn break_point(text: &str, fits: usize) -> usize {
    let indent = text.len() - text.trim_start_matches(' ').len();
    let after_a_word = text
        .char_indices()
        .take_while(|&(index, _)| index <= fits)
        .filter(|&(index, character)| character == ' ' && index > indent)
        .last();
    let first_character = text.chars().next().map_or(0, char::len_utf8);
    after_a_word.map_or(fits.max(first_character), |(index, _)| index)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Align::{Left, Right};

    /// The normal widths.
    fn widths_of(json: &str) -> Vec<u16> {
        widen(&column_widths(&Table::parse(json).unwrap()), 0)
    }

    /// Column widths from `(normal, full)` pairs.
    fn column_width_pairs(pairs: &[(u16, u16)]) -> Vec<ColumnWidth> {
        pairs
            .iter()
            .map(|&(normal, full)| ColumnWidth { normal, full })
            .collect()
    }

    #[test]
    fn a_width_the_table_sets_is_the_limit_even_with_room() {
        let long = "x".repeat(100);
        let table = Table::parse(&format!(
            r#"{{"columns": [{{"name": "a", "width": 10}}, {{"name": "b"}}], "rows": [{{"a": "{long}", "b": "{long}"}}]}}"#
        ))
        .unwrap();
        assert_eq!(
            column_widths(&table),
            column_width_pairs(&[(10, 10), (DEFAULT_WIDTH_CAP, 100)])
        );
    }

    #[test]
    fn widen_shares_spare_room_between_cut_off_columns() {
        let columns = column_width_pairs(&[(5, 5), (40, 100), (40, 100)]);
        // Spans 8 + 43 + 43, less the last separator: 93.
        assert_eq!(widen(&columns, 93), [5, 40, 40]);
        assert_eq!(widen(&columns, 94), [5, 41, 40]);
        assert_eq!(widen(&columns, 113), [5, 50, 50]);
        assert_eq!(widen(&columns, 500), [5, 100, 100]);
        // What one column doesn't need goes to the other.
        let uneven = column_width_pairs(&[(40, 45), (40, 100)]);
        assert_eq!(widen(&uneven, 85 + 30), [45, 65]);
    }

    #[test]
    fn widen_leaves_a_table_that_doesnt_fit_alone() {
        let columns = column_width_pairs(&[(40, 100), (40, 100)]);
        assert_eq!(widen(&columns, 60), [40, 40]);
        assert_eq!(widen(&[], 60), Vec::<u16>::new());
    }

    #[test]
    fn widened_columns_all_fit() {
        let columns = column_width_pairs(&[(3, 3), (40, 71), (40, 900), (12, 12)]);
        for total in 107..400 {
            let widths = widen(&columns, total);
            assert!(table_width(&widths) <= total, "{total}: {widths:?}");
            assert_eq!(visible_columns(&widths, None, 0, total).len(), 4);
        }
    }

    #[test]
    fn widths_take_the_widest_of_header_and_cells() {
        assert_eq!(
            widths_of(r#"[{"id": 7, "description": "x"}, {"id": 1234567, "description": "y"}]"#),
            [7, 11]
        );
    }

    #[test]
    fn widths_are_capped() {
        let long = "x".repeat(100);
        assert_eq!(
            widths_of(&format!(r#"[{{"a": "{long}"}}]"#)),
            [DEFAULT_WIDTH_CAP]
        );
        assert_eq!(
            widths_of(&format!(
                r#"{{"columns": [{{"name": "a", "width": 10}}], "rows": [{{"a": "{long}"}}]}}"#
            )),
            [10]
        );
    }

    #[test]
    fn widths_are_at_least_one() {
        assert_eq!(
            widths_of(r#"{"columns": [{"name": "a", "width": 0}], "rows": [{"a": "abc"}]}"#),
            [1]
        );
    }

    #[test]
    fn widths_with_no_rows_are_header_widths() {
        assert_eq!(
            widths_of(r#"{"columns": [{"name": "id"}, {"name": "title"}], "rows": []}"#),
            [2, 5]
        );
    }

    #[test]
    fn widths_measure_the_displayed_header() {
        // `a\nb` displays as `a↵b`, 3 cells.
        assert_eq!(
            widths_of(r#"{"columns": [{"name": "a\nb"}], "rows": []}"#),
            [3]
        );
    }

    #[test]
    fn display_width_counts_wide_characters() {
        assert_eq!(display_width("abc"), 3);
        assert_eq!(display_width("日本語"), 6);
        assert_eq!(display_width("🦀"), 2);
    }

    #[test]
    fn fit_pads_short_text() {
        assert_eq!(fit("ab", 4, Left), "ab  ");
        assert_eq!(fit("12", 4, Right), "  12");
        assert_eq!(fit("abcd", 4, Left), "abcd");
    }

    #[test]
    fn fit_truncates_long_text() {
        assert_eq!(fit("hello world", 5, Left), "hell…");
        assert_eq!(fit("1234567", 4, Right), "123…");
        assert_eq!(fit("hello", 1, Left), "…");
        assert_eq!(fit("hello", 0, Left), "");
    }

    #[test]
    fn fit_drops_a_wide_character_that_would_straddle() {
        assert_eq!(fit("日本語", 3, Left), "日…");
        assert_eq!(fit("日本語", 4, Left), "日… ");
        assert_eq!(fit("日本語", 4, Right), " 日…");
        assert_eq!(display_width(&fit("🦀🦀🦀", 4, Left)), 4);
        // A variation selector makes ❤️ 2 cells wide, though its characters are 1 + 0.
        assert_eq!(display_width(&fit("❤️❤️❤️❤️", 4, Left)), 4);
        assert_eq!(display_width(&fit("❤️❤️❤️❤️", 5, Left)), 5);
    }

    #[test]
    fn wrap_breaks_between_words() {
        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("one two", 7), ["one two"]);
        assert_eq!(wrap("one   two", 4), ["one", "two"]);
    }

    #[test]
    fn wrap_breaks_a_word_only_when_it_is_wider_than_the_line() {
        assert_eq!(wrap("abcdefgh", 3), ["abc", "def", "gh"]);
        assert_eq!(wrap("a bcdefgh", 4), ["a", "bcde", "fgh"]);
    }

    #[test]
    fn wrap_keeps_newlines_blank_lines_and_indentation() {
        assert_eq!(wrap("a\n\nb", 5), ["a", "", "b"]);
        assert_eq!(wrap("", 5), [""]);
        assert_eq!(wrap("a  ", 1), ["a"]);
        assert_eq!(wrap("    ", 2), [""]);
        assert_eq!(wrap("  \"key\": 12", 9), ["  \"key\":", "12"]);
        assert_eq!(wrap("    abcdef", 6), ["    ab", "cdef"]);
    }

    #[test]
    fn wrap_measures_wide_characters() {
        assert_eq!(wrap("日本語", 4), ["日本", "語"]);
        assert_eq!(wrap("日本語", 5), ["日本", "語"]);
        for line in wrap("❤️❤️❤️ 🦀🦀 日本語のテキスト", 5) {
            assert!(display_width(&line) <= 5, "{line}");
        }
    }

    #[test]
    fn wrap_always_moves_on() {
        // Too narrow for any of these characters: one a line.
        assert_eq!(wrap("日本", 1), ["日", "本"]);
        assert_eq!(wrap("ab", 0), ["a", "b"]);
        assert_eq!(wrap(" a b", 0).concat().replace(' ', ""), "ab");
    }

    #[test]
    fn fit_lines_wraps_up_to_the_limit() {
        let text = "one two three four five";
        assert_eq!(
            fit_lines(text, 8, Left, 3),
            ["one two ", "three   ", "four fi…"]
        );
        assert_eq!(
            fit_lines(text, 9, Left, 3),
            ["one two  ", "three    ", "four five"]
        );
        assert_eq!(fit_lines("one", 5, Right, 3), ["  one"]);
        assert_eq!(fit_lines("", 3, Left, 3), ["   "]);
        assert_eq!(fit_lines("one   ", 3, Left, 3), ["one"]);
    }

    #[test]
    fn fit_lines_with_a_limit_of_one_is_fit() {
        for text in ["", "short", "much too long for it", "日本語のテキスト"] {
            assert_eq!(fit_lines(text, 7, Left, 1), [fit(text, 7, Left)]);
        }
    }

    #[test]
    fn fit_lines_are_exactly_the_width() {
        for width in 1..12 {
            for line in fit_lines("日本語 ❤️❤️ 🦀🦀 and words", width, Left, 3) {
                assert_eq!(display_width(&line), width, "{line:?}");
            }
        }
    }

    #[test]
    fn rows_that_fit_counts_whole_rows_and_at_least_one() {
        let count = |heights: &[usize], space| rows_that_fit(heights.iter().copied(), space);
        assert_eq!(count(&[1, 1, 1, 1], 3), 3);
        assert_eq!(count(&[3, 1, 2], 5), 2);
        assert_eq!(count(&[3, 1, 2], 6), 3);
        assert_eq!(count(&[3, 1], 2), 1, "a row taller than the screen");
        assert_eq!(count(&[], 5), 1);
    }

    #[test]
    fn table_width_leaves_out_the_last_separator() {
        assert_eq!(table_width(&[5, 5]), 15);
        assert_eq!(table_width(&[]), 0);
        assert_eq!(visible_columns(&[5, 5], None, 0, 15).len(), 2);
        assert_eq!(visible_columns(&[5, 5], None, 0, 14).len(), 1);
    }

    #[test]
    fn screen_order_puts_the_pinned_column_first() {
        assert_eq!(screen_order(4, None), [0, 1, 2, 3]);
        assert_eq!(screen_order(4, Some(2)), [2, 0, 1, 3]);
        assert_eq!(screen_order(0, None), Vec::<usize>::new());
    }

    #[test]
    fn column_span_includes_padding_and_separator() {
        assert_eq!(column_span(5), 8);
    }

    /// Shorthand for expected results: `(index, width)` pairs.
    fn columns(pairs: &[(usize, u16)]) -> Vec<VisibleColumn> {
        pairs
            .iter()
            .map(|&(index, width)| VisibleColumn { index, width })
            .collect()
    }

    #[test]
    fn visible_columns_without_pin_stop_before_a_partial_column() {
        // Spans are 8 each. The budget is the width plus 1, because the last
        // separator can sit on the border.
        let widths = [5, 5, 5];
        assert_eq!(
            visible_columns(&widths, None, 0, 20),
            columns(&[(0, 5), (1, 5)])
        );
        assert_eq!(
            visible_columns(&widths, None, 0, 24),
            columns(&[(0, 5), (1, 5), (2, 5)])
        );
        assert_eq!(
            visible_columns(&widths, None, 1, 24),
            columns(&[(1, 5), (2, 5)])
        );
    }

    #[test]
    fn visible_columns_put_the_pinned_column_first() {
        // Spans: 9, 13, 13, 13.
        let widths = [6, 10, 10, 10];
        assert_eq!(
            visible_columns(&widths, Some(0), 2, 40),
            columns(&[(0, 6), (2, 10), (3, 10)])
        );
        assert_eq!(
            visible_columns(&widths, Some(2), 0, 40),
            columns(&[(2, 10), (0, 6), (1, 10)])
        );
    }

    #[test]
    fn visible_columns_skip_the_pinned_column_when_scrolled_to_it() {
        let widths = [6, 10, 10, 10];
        assert_eq!(
            visible_columns(&widths, Some(0), 0, 40),
            visible_columns(&widths, Some(0), 1, 40)
        );
    }

    #[test]
    fn visible_columns_narrow_the_first_scrolled_column_to_fit() {
        // Budget 31; pinned span 9 leaves 22; minus padding and separator, 19.
        assert_eq!(
            visible_columns(&[6, 40, 5], Some(0), 1, 30),
            columns(&[(0, 6), (1, 19)])
        );
        assert_eq!(visible_columns(&[40, 5], None, 0, 10), columns(&[(0, 8)]));
    }

    #[test]
    fn visible_columns_keep_both_shown_columns_with_no_space_left() {
        // The pinned column is narrowed to fill the screen; the first scrolled
        // column still comes back (at width 1, off screen) so scrolling can
        // find it.
        assert_eq!(
            visible_columns(&[40, 5], Some(0), 1, 10),
            columns(&[(0, 8), (1, 1)])
        );
    }
}

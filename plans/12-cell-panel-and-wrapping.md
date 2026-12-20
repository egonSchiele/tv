# Plan: cell side panel, then wrapped text in the table

**Problem:** long cells are hard to read, an open cell blocks the arrow keys, and columns can be hidden without a clear sign.
**Solution:** PR 1 replaces the cell popup with a side panel. PR 2 wraps text inside the table. I estimate about 25 minutes of my time in total, plus your review.

## PR 1: side panel, wider columns, hidden-column label
- **Open a cell to the right** (medium effort, high impact). The table takes the width it needs, up to half the screen. The panel gets the rest. The cell's name is the panel's first line, so the session ID stays visible in the top border.
- **Keep the grid's keys working with the panel open** (small effort, high impact). The panel is a field on `App`, and the mode stays `Mode::Grid`. `Mode::Detail` goes away. The panel's own keys are checked first, then the grid's. This covers the arrows, `]`/`[`, `c`, `:` and `?`.
- **Give the panel its own keys** (small effort, high impact). `Enter`, `Esc` and `q` close it. `d` deletes the cell's comments. The page keys scroll its text. Both key lists share one constant for the page keys.
- **Scroll long text** (small effort, high impact). The value and its comments scroll together. The panel shows when there is more below. Moving to another cell starts at the top.
- **Widen cut-off columns** (small effort, high impact). When every column fits, cut-off columns share the spare width. This happens only while the panel is closed.
- **Label hidden columns** (small effort, medium impact). The line above the status bar shows `◀ 1 more · 3 more ▶`, with only the sides that apply.
- **Open the panel under the table below 100 characters wide** (small effort, medium impact). This only changes the direction of the split. If it needs more than that, I'll drop it and tell you.

## PR 2: wrapped text in the table, started after you have tried PR 1
- **Wrap cells up to 3 lines, then `…`** (medium effort, high impact). Short rows stay one line tall. Headers stay on one line.
- **Scroll by rows of different heights** (medium effort, required for wrapping). The cursor's row always stays fully visible, including after a resize, a reload or opening the panel.
- **Add `w` to turn wrapping on and off** (small effort, medium impact). It starts on each time you open a table. It changes the line limit between 3 and 1, so both settings run the same code.

## Where the logic lives
- **Panel state:** one field, `panel: Option<Panel>`, where `Panel` holds the scroll position. A closed panel can't have a leftover scroll position.
- **Scroll reset:** `move_to` does it when the cursor's index changes, and every cursor move already goes through `move_to`. `set_table` does it when a reload puts another row at the same index.
- **Screen split:** `areas()` returns the table's and the panel's rectangles. Drawing and the event loop both call it, as they do today. It uses the normal column widths, so widening can't affect the split.
- **Panel text:** one function returns the wrapped lines. Drawing shows them, and `App` counts them to stop scrolling at the end. Drawing still never changes state.
- **Widened columns:** a pure function in `layout.rs` works them out from the space available. They aren't stored, so they can't go stale.
- **Hidden columns:** one function compares the existing `visible_columns()` with `column_order()`.
- **Wrapped cells:** the last line goes through the existing `layout::fit`, which adds the `…`. With a limit of 1, a cell looks as it does today.
- **Row heights:** one pure function in `layout.rs` says which rows fit from a given first row. Moving, paging, resizing and drawing all use it.
- **Limits:** `SIDE_PANEL_MIN_WIDTH` is 100 and `MAX_CELL_LINES` is 3.

## Key decisions
- **Side panel instead of a popup:** you can see where you are moving. The cost is fewer visible columns while it is open.
- **The split ignores the current cell's length:** the table would otherwise jump as you move.
- **`tv agent goto` works while the panel is open:** you may leave the panel open and ask an agent to show you a cell. The cost is that an agent can move you while you read. It still waits while you type, and in help, the record view and the delete prompt.
- **A `width` set in the table's JSON is still the maximum:** wide text in that column wraps or ends in `…`.
- **One text-wrapping function of our own, used by the panel and the table:** ratatui marks its wrapped-line count as unstable, and we need that count for scrolling. The function takes plain text. The panel makes comment authors bold after wrapping. This adds no crates.
- **Each column's full width is measured once per table load:** measuring on every redraw would read every row each time.
- **The record view (`r`) stays as it is.** It covers the panel, which is still open when you go back.

## Risks
- **Scrolling bugs in PR 2:** paging and "keep the cursor visible" assume one-line rows today. I'll test mixed heights, the last row, and screens shorter than one row.
- **Wide characters:** emoji and Chinese, Japanese or Korean text can wrap at the wrong place. I'll test these in the wrapping function.
- **A reload while the panel is open:** the table can become empty. The panel must close, as the popup does today.
- **Layout shift:** opening the panel narrows the widened columns, so the table changes shape once. I'll check how this feels in a real terminal.
- **Open question:** 100 characters and 3 lines are my guesses. Each is one constant to change.

## How I'll check it
- Each commit passes `make check`. I'll review every changed render snapshot.
- I'll run the real app at about 185, 100 and 80 characters wide, using a table like the one in your screenshot.

## Files, largest change first
- `src/viewer/render.rs`, `src/viewer/app.rs`, `src/viewer/layout.rs`
- `src/viewer/snapshots/*.txt`, `src/viewer/mod.rs`, `src/viewer/sync.rs`
- `docs/SPEC.md`, `docs/schema.md` (column width no longer always stops at 40), `skills/tv-tables/SKILL.md` (when `goto` waits)
- `plans/12-cell-panel-and-wrapping.md`, a copy of this plan to match your other plans

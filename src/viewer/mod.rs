//! The terminal viewer: `app` holds state, `render` draws it, `layout` does
//! the column math, `sync` does the session's file IO, `diff` compares a
//! reloaded table with the old one, and this module runs the event loop.

mod app;
mod diff;
pub mod layout;
mod render;
mod sync;
mod theme;

use std::time::{Duration, Instant};

use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event};
use ratatui::layout::Rect;

use crate::session::Session;
use crate::table::Table;
use app::App;
use sync::SessionSync;
use theme::Theme;

/// How long to wait for a key before drawing again. Each wake-up also checks
/// whether `table.json` changed (`SessionSync::tick`), so a reload shows up
/// within this long.
const TICK: Duration = Duration::from_millis(250);

pub fn run(table: Table, session: Session) -> anyhow::Result<()> {
    let mut app = App::new(table);
    app.session_id = Some(session.id().to_string());
    app.theme = Theme::detect();
    let mut sync = SessionSync::start(session, &mut app);
    // `ratatui::run` switches the terminal to raw mode and the alternate
    // screen, and puts it back afterwards, also if we return an error or panic.
    let result = ratatui::run(|terminal| event_loop(terminal, &mut app, &mut sync));
    // Also after an error, so `view.json` says the viewer is gone. The loop's
    // error matters more, so it's the one returned if both fail.
    let finished = sync.finish(&app);
    result.and(finished)
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    sync: &mut SessionSync,
) -> anyhow::Result<()> {
    while !app.should_quit {
        let now = Instant::now();
        let size = terminal.size()?;
        prepare_frame(app, sync, Rect::new(0, 0, size.width, size.height), now);
        terminal.draw(|frame| render::draw(frame, app))?;
        // Wake up early when a `view.json` write is due. A resize event needs
        // no handling: the next draw uses the new size.
        let timeout = sync.next_due(now).map_or(TICK, |due| due.min(TICK));
        if event::poll(timeout)?
            && let Event::Key(key) = event::read()?
        {
            app.handle_key(key);
        }
    }
    Ok(())
}

/// Everything that happens before a frame is drawn. It measures twice: a
/// reload or a `goto` needs the current size to scroll by, and a reload can
/// change how the screen is split and how long the panel's text is.
fn prepare_frame(app: &mut App, sync: &mut SessionSync, screen: Rect, now: Instant) {
    fit_viewport(app, screen);
    app.tick(now);
    sync.tick(app, now);
    fit_viewport(app, screen);
}

/// Tell `app` how big the grid and the panel are on a screen of this size.
/// Called before every draw, so a resize is picked up on the next frame.
fn fit_viewport(app: &mut App, screen: Rect) {
    let areas = render::areas(screen, app);
    app.set_viewport(areas.body.width, areas.body.height);
    if let Some(panel) = areas.panel {
        let text_lines = render::panel_lines(app, panel.text.width).len();
        app.set_panel_size(usize::from(panel.text.height), text_lines);
    }
}

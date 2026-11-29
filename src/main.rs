use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind},
    layout::Rect,
    style::Style,
    widgets::{Block, List, ListState},
};

const DATA_DIR: &str = "data";
const VISIBLE_ITEMS: u16 = 5;

struct App {
    files: Vec<String>,
    state: ListState,
}

fn main() -> std::io::Result<()> {
    // Load before entering the TUI so any error prints normally.
    let files = load_mp3s(DATA_DIR)?;
    let mut app = App {
        files,
        state: ListState::default().with_selected(Some(0)),
    };

    let terminal = ratatui::init(); // raw mode + alternate screen + panic hook
    let result = run(terminal, &mut app);
    ratatui::restore(); // always put the terminal back
    result
}

/// Top-level `.mp3` filenames (case-insensitive extension),sorted case-sensitively.
fn load_mp3s(dir: &str) -> std::io::Result<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_file())
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"))
        })
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    Ok(names)
}

fn run(mut terminal: DefaultTerminal, app: &mut App) -> std::io::Result<()> {
    loop {
        terminal.draw(|frame| draw(frame, app))?;
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
        {
            match key.code {
                KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                KeyCode::Down | KeyCode::Char('j') => app.state.select_next(),
                KeyCode::Up | KeyCode::Char('k') => app.state.select_previous(),
                _ => {}
            }
        }
    }
}

fn draw(frame: &mut Frame, app: &mut App) {
    let area = frame.area();
    // Full width; 5 items + 2 border rows (clamped for very small windows).
    let list_area = Rect {
        height: (VISIBLE_ITEMS + 2).min(area.height),
        ..area
    };

    let list = List::new(app.files.iter().map(String::as_str))
        .block(Block::bordered().title(" data "))
        .highlight_style(Style::new().reversed())
        .highlight_symbol("▶ ");

    frame.render_stateful_widget(list, list_area, &mut app.state);
}

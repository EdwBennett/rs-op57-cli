use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind},
    layout::Rect,
    style::Style,
    widgets::{Block, List, ListState},
};

const DATA_DIR: &str = "data";
const VISIBLE_ITEMS: u16 = 5;

struct App {
    files: Vec<String>,
    state: ListState,
    exit: bool,
}

fn main() -> std::io::Result<()> {
    let files = load_mp3s(DATA_DIR)?;
    let mut app = App::new(files);
    ratatui::run(|terminal| app.run(terminal))
}

/// Top-level `.mp3` filenames (case-insensitive extension), sorted case-sensitively.
fn load_mp3s(dir: &str) -> std::io::Result<Vec<String>> {
    let mut names: Vec<String> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let is_mp3 = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"));
            if is_mp3 && path.is_file() {
                // assumes filename is valid UTF-8, otherwise skip
                path.file_name().and_then(|n| n.to_str()).map(str::to_owned)
            } else {
                None
            }
        })
        .collect();
    names.sort();
    Ok(names)
}

impl App {
    fn new(files: Vec<String>) -> Self {
        Self {
            files,
            state: ListState::default().with_selected(Some(0)),
            exit: false,
        }
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> std::io::Result<()> {
        while !self.exit {
            terminal.draw(|frame| self.draw(frame))?;
            if let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                self.handle_key(key);
            }
        }
        Ok(())
    }

    fn handle_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.exit = true,
            KeyCode::Down | KeyCode::Char('j') => self.state.select_next(),
            KeyCode::Up | KeyCode::Char('k') => self.state.select_previous(),
            _ => {}
        }
    }

    fn draw(&mut self, frame: &mut Frame) {
        let area = frame.area();
        // Full width; 5 items + 2 border rows (clamped for very small windows).
        let list_area = Rect {
            height: (VISIBLE_ITEMS + 2).min(area.height),
            ..area
        };

        let list = List::new(self.files.iter().map(String::as_str))
            .block(Block::bordered().title(" data "))
            .highlight_style(Style::new().reversed())
            .highlight_symbol("▶ ");

        frame.render_stateful_widget(list, list_area, &mut self.state);
    }
}

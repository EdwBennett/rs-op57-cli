use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};

use lofty::file::AudioFile;
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind},
    layout::{Constraint, Layout},
    style::Style,
    widgets::{Block, List, ListState, Paragraph},
};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};

const DATA_DIR: &str = "data";
const VISIBLE_ITEMS: u16 = 5;

struct Track {
    name: String,
    path: PathBuf,
    /// `None` if the file's audio properties could not be read.
    duration: Option<Duration>,
}

struct App {
    tracks: Vec<Track>,
    state: ListState,
    exit: bool,
    /// Must outlive every `Player`: dropping it silences all audio.
    audio: MixerDeviceSink,
    /// The current track; replacing or dropping it stops playback.
    player: Option<Player>,
}

fn main() -> std::io::Result<()> {
    let tracks = load_mp3s(Path::new(DATA_DIR))?;
    let mut audio = DeviceSinkBuilder::open_default_sink().map_err(std::io::Error::other)?;
    // The drop message would be printed to stderr over the TUI.
    audio.log_on_drop(false);
    let mut app = App::new(tracks, audio);
    ratatui::run(|terminal| app.run(terminal))
}

/// Top-level `.mp3` files (case-insensitive extension), sorted case-sensitively by name,
/// with their play length read up front.
fn load_mp3s(dir: &Path) -> std::io::Result<Vec<Track>> {
    let mut tracks: Vec<Track> = std::fs::read_dir(dir)?
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let path = entry.path();
            let is_mp3 = path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3"));
            if !(is_mp3 && path.is_file()) {
                return None;
            }
            // assumes filename is valid UTF-8, otherwise skip
            let name = path.file_name()?.to_str()?.to_owned();
            let duration = lofty::read_from_path(&path)
                .ok()
                .map(|file| file.properties().duration());
            Some(Track {
                name,
                path,
                duration,
            })
        })
        .collect();
    tracks.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(tracks)
}

/// Formats as `m:ss`, rounded to the nearest second.
fn format_duration(d: Duration) -> String {
    let secs = (d + Duration::from_millis(500)).as_secs();
    format!("{}:{:02}", secs / 60, secs % 60)
}

impl App {
    fn new(tracks: Vec<Track>, audio: MixerDeviceSink) -> Self {
        Self {
            tracks,
            state: ListState::default().with_selected(Some(0)),
            exit: false,
            audio,
            player: None,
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
            KeyCode::Enter => self.play_selected(),
            _ => {}
        }
    }

    /// Stops any current track and plays the selected one.
    /// Failures are ignored for now: silence is the only feedback.
    fn play_selected(&mut self) {
        // Stop first so a file that fails to decode doesn't leave the old track playing.
        self.player = None;

        // The selection may be one past the end until the next render clamps it.
        let Some(track) = self
            .state
            .selected()
            .map(|i| i.min(self.tracks.len().saturating_sub(1)))
            .and_then(|i| self.tracks.get(i))
        else {
            return;
        };

        let Some(source) = File::open(&track.path)
            .ok()
            .and_then(|file| Decoder::try_from(file).ok())
        else {
            return;
        };

        let player = Player::connect_new(self.audio.mixer());
        player.append(source);
        self.player = Some(player);
    }

    fn draw(&mut self, frame: &mut Frame) {
        // 5 items + 2 border rows, then one line for the duration.
        let [list_area, duration_area, _] = Layout::vertical([
            Constraint::Length(VISIBLE_ITEMS + 2),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(frame.area());

        let list = List::new(self.tracks.iter().map(|t| t.name.as_str()))
            .block(Block::bordered().title(" data "))
            .highlight_style(Style::new().reversed())
            .highlight_symbol("▶ ");

        frame.render_stateful_widget(list, list_area, &mut self.state);

        // Read the selection after rendering: the List clamps an out-of-range index.
        let duration = self
            .state
            .selected()
            .and_then(|i| self.tracks.get(i))
            .map(|t| {
                t.duration
                    .map_or_else(|| "--:--".to_owned(), format_duration)
            });

        if let Some(text) = duration {
            frame.render_widget(Paragraph::new(format!(" Length: {text}")), duration_area);
        }
    }
}

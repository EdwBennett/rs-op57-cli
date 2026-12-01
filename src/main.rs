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
/// Redraw interval while a track is playing, so the elapsed time advances.
const TICK_RATE: Duration = Duration::from_millis(250);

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
    playing: Option<Playing>,
}

struct Playing {
    /// Index into `App::tracks`.
    index: usize,
    player: Player,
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

/// Formats whole seconds as `m:ss`.
fn format_secs(secs: u64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

/// Track length, rounded to the nearest second.
fn format_length(d: Duration) -> String {
    format_secs((d + Duration::from_millis(500)).as_secs())
}

/// Elapsed time, truncated to whole seconds as media players count up.
fn format_elapsed(d: Duration) -> String {
    format_secs(d.as_secs())
}

impl App {
    fn new(tracks: Vec<Track>, audio: MixerDeviceSink) -> Self {
        Self {
            tracks,
            state: ListState::default().with_selected(Some(0)),
            exit: false,
            audio,
            playing: None,
        }
    }

    fn run(&mut self, terminal: &mut DefaultTerminal) -> std::io::Result<()> {
        while !self.exit {
            self.clear_finished();
            terminal.draw(|frame| self.draw(frame))?;
            // Block until a key arrives when idle; wake periodically while playing.
            let ready = match self.tick_rate() {
                Some(timeout) => event::poll(timeout)?,
                None => true,
            };
            if ready
                && let Event::Key(key) = event::read()?
                && key.kind == KeyEventKind::Press
            {
                self.handle_key(key);
            }
        }
        Ok(())
    }

    fn tick_rate(&self) -> Option<Duration> {
        self.playing.as_ref().map(|_| TICK_RATE)
    }

    /// Forgets a track that has played to the end, so ticking stops.
    fn clear_finished(&mut self) {
        if self.playing.as_ref().is_some_and(|p| p.player.empty()) {
            self.playing = None;
        }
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
        self.playing = None;

        // The selection may be one past the end until the next render clamps it.
        let Some(index) = self
            .state
            .selected()
            .map(|i| i.min(self.tracks.len().saturating_sub(1)))
        else {
            return;
        };
        let Some(track) = self.tracks.get(index) else {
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
        self.playing = Some(Playing { index, player });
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
        let Some(selected) = self.state.selected() else {
            return;
        };
        let Some(track) = self.tracks.get(selected) else {
            return;
        };

        let length = track
            .duration
            .map_or_else(|| "--:--".to_owned(), format_length);
        // Elapsed time only belongs next to the length of the track that is playing.
        let text = match &self.playing {
            Some(playing) if playing.index == selected => {
                format!(
                    " Length: {} / {length}",
                    format_elapsed(playing.player.get_pos())
                )
            }
            _ => format!(" Length: {length}"),
        };
        frame.render_widget(Paragraph::new(text), duration_area);
    }
}

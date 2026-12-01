use std::{
    fs::File,
    path::{Path, PathBuf},
    time::Duration,
};

use lofty::file::AudioFile;
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind},
    layout::{Constraint, Layout, Rect},
    style::{Style, Stylize},
    widgets::{Block, List, ListState, Paragraph},
};
use rodio::{Decoder, DeviceSinkBuilder, MixerDeviceSink, Player};

const DATA_DIR: &str = "data";
const VISIBLE_ITEMS: u16 = 5;
/// Redraw interval while a track is playing, so the elapsed time advances.
const TICK_RATE: Duration = Duration::from_millis(250);
/// Longest start-time input, e.g. `99:59`.
const MAX_START_LEN: usize = 5;
/// Key reference shown under the start-time box; keep in sync with `handle_key`.
const KEY_HELP: &str =
    " ↑/k ↓/j select · Enter/p play · s stop · 0-9 : start · Bksp del · q/Esc quit";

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
    /// Start time as typed: digits and `:` only.
    start_input: String,
    /// Set when Enter was refused because `start_input` is invalid; cleared on edit.
    start_error: bool,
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

#[derive(Debug, PartialEq, Eq)]
struct InvalidStartTime;

/// Parses a start time: empty (the beginning), bare seconds (`90`), or `m:ss` (`1:30`).
/// Seconds after a colon must be exactly two digits below 60.
fn parse_start(input: &str) -> Result<Duration, InvalidStartTime> {
    let secs = match input.split_once(':') {
        None if input.is_empty() => 0,
        None => parse_digits(input)?,
        Some((mins, secs)) => {
            if secs.len() != 2 {
                return Err(InvalidStartTime);
            }
            let (mins, secs) = (parse_digits(mins)?, parse_digits(secs)?);
            if secs >= 60 {
                return Err(InvalidStartTime);
            }
            mins * 60 + secs
        }
    };
    Ok(Duration::from_secs(secs))
}

/// Non-empty ASCII digits only (`u64::from_str` would also accept a leading `+`).
fn parse_digits(s: &str) -> Result<u64, InvalidStartTime> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return Err(InvalidStartTime);
    }
    s.parse().map_err(|_| InvalidStartTime)
}

impl App {
    fn new(tracks: Vec<Track>, audio: MixerDeviceSink) -> Self {
        Self {
            state: ListState::default().with_selected((!tracks.is_empty()).then_some(0)),
            tracks,
            exit: false,
            audio,
            playing: None,
            start_input: String::new(),
            start_error: false,
        }
    }

    /// The selected track's index. Selection is never moved past the end, so this
    /// is only a guard.
    fn selected_index(&self) -> Option<usize> {
        self.state.selected().filter(|&i| i < self.tracks.len())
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
            KeyCode::Down | KeyCode::Char('j') => self.select_next(),
            KeyCode::Up | KeyCode::Char('k') => {
                self.state.select_previous();
                self.stop_if_deselected();
            }
            KeyCode::Enter | KeyCode::Char('p') => self.play_selected(),
            KeyCode::Char('s') => self.playing = None,
            KeyCode::Char(c) if c.is_ascii_digit() || c == ':' => {
                if self.start_input.len() < MAX_START_LEN {
                    self.start_input.push(c);
                }
                self.start_error = false;
            }
            KeyCode::Backspace => {
                self.start_input.pop();
                self.start_error = false;
            }
            _ => {}
        }
    }

    /// Like `ListState::select_next`, but stays on the last item instead of moving past it.
    fn select_next(&mut self) {
        if let Some(i) = self.selected_index()
            && i + 1 < self.tracks.len()
        {
            self.state.select(Some(i + 1));
            self.stop_if_deselected();
        }
    }

    /// Stops playback as soon as the selection leaves the playing track.
    fn stop_if_deselected(&mut self) {
        if self
            .playing
            .as_ref()
            .is_some_and(|p| Some(p.index) != self.selected_index())
        {
            self.playing = None;
        }
    }

    /// Stops any current track and plays the selected one from the typed start time.
    /// An invalid start time is refused (leaving any current track playing) and flagged;
    /// other failures are ignored for now: silence is the only feedback.
    fn play_selected(&mut self) {
        let Ok(start) = parse_start(&self.start_input) else {
            self.start_error = true;
            return;
        };

        // Stop first so a file that fails to decode doesn't leave the old track playing.
        self.playing = None;

        let Some(index) = self.selected_index() else {
            return;
        };
        let track = &self.tracks[index];

        let Some(source) = File::open(&track.path)
            .ok()
            .and_then(|file| Decoder::try_from(file).ok())
        else {
            return;
        };

        let player = Player::connect_new(self.audio.mixer());
        player.append(source);
        // Must follow `append`: with nothing queued the seek is silently skipped.
        // Past the end, the seek lands at the end and the track finishes at once.
        if !start.is_zero() && player.try_seek(start).is_err() {
            return;
        }
        self.playing = Some(Playing { index, player });
    }

    fn draw(&mut self, frame: &mut Frame) {
        // 5 items + 2 border rows, one line for the duration, the start-time box, key help.
        let [list_area, duration_area, start_area, help_area, _] = Layout::vertical([
            Constraint::Length(VISIBLE_ITEMS + 2),
            Constraint::Length(1),
            Constraint::Length(3),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(frame.area());
        let [start_area, _] =
            Layout::horizontal([Constraint::Length(16), Constraint::Fill(1)]).areas(start_area);

        let list = List::new(self.tracks.iter().map(|t| t.name.as_str()))
            .block(Block::bordered().title(" data "))
            .highlight_style(Style::new().reversed())
            .highlight_symbol("▶ ");

        frame.render_stateful_widget(list, list_area, &mut self.state);
        self.draw_start_input(frame, start_area);
        frame.render_widget(Paragraph::new(KEY_HELP.dim()), help_area);

        let Some(selected) = self.selected_index() else {
            return;
        };
        let track = &self.tracks[selected];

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

    fn draw_start_input(&self, frame: &mut Frame, area: Rect) {
        let block = Block::bordered().title(" start (m:ss) ");
        let block = if self.start_error { block.red() } else { block };
        let text = if self.start_input.is_empty() {
            "0:00".dim()
        } else {
            self.start_input.as_str().into()
        };
        frame.render_widget(Paragraph::new(text).block(block), area);

        // Keys always edit the box, so the cursor always sits at the end of the input.
        let offset = u16::try_from(self.start_input.len()).unwrap_or(0);
        frame.set_cursor_position((area.x + 1 + offset, area.y + 1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn empty_is_beginning() {
        assert_eq!(parse_start(""), Ok(secs(0)));
    }

    #[test]
    fn bare_number_is_seconds() {
        assert_eq!(parse_start("0"), Ok(secs(0)));
        assert_eq!(parse_start("90"), Ok(secs(90)));
    }

    #[test]
    fn minutes_and_seconds() {
        assert_eq!(parse_start("0:00"), Ok(secs(0)));
        assert_eq!(parse_start("1:30"), Ok(secs(90)));
        assert_eq!(parse_start("12:05"), Ok(secs(725)));
    }

    #[test]
    fn rejects_invalid() {
        for input in [
            ":", "1:", ":30", "1:5", "1:75", "1:60", "1:2:3", "1:005", "+5", "a",
        ] {
            assert_eq!(parse_start(input), Err(InvalidStartTime), "{input:?}");
        }
    }
}

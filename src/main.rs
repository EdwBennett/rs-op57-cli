use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind},
    layout::Alignment,
    style::Stylize,
    widgets::{Block, Paragraph},
};

fn main() -> std::io::Result<()> {
    let terminal = ratatui::init(); // raw mode + alternate screen + panic hook
    let result = run(terminal);
    ratatui::restore(); // always put the terminal back
    result
}

fn run(mut terminal: DefaultTerminal) -> std::io::Result<()> {
    loop {
        terminal.draw(draw)?;
        if let Event::Key(key) = event::read()?
            && key.kind == KeyEventKind::Press
            && matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        {
            return Ok(());
        }
    }
}

fn draw(frame: &mut Frame) {
    let text = Paragraph::new("Hello, world! (press q to quit)")
        .bold()
        .alignment(Alignment::Center)
        .block(Block::bordered().title(" rs-op57-cli "));
    frame.render_widget(text, frame.area());
}

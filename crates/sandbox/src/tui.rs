use crate::state::{self, State};
use anyhow::Result;
use crossterm::event::{self, Event, KeyCode};
use ratatui::{prelude::*, widgets::*};
use std::time::Duration;

pub fn run() -> Result<()> {
    let mut term = ratatui::init();
    let res = event_loop(&mut term);
    ratatui::restore();
    res
}

fn event_loop(term: &mut ratatui::DefaultTerminal) -> Result<()> {
    let (mut sel, mut msg) = (ListState::default().with_selected(Some(0)), String::new());
    loop {
        let fleet = state::list();
        let i = sel.selected().unwrap_or(0).min(fleet.len().saturating_sub(1));
        sel.select(Some(i));
        let cur: Option<&State> = fleet.get(i);
        term.draw(|f| draw(f, &fleet, &mut sel, cur, &msg))?;
        if event::poll(Duration::from_millis(1000))? {
            if let Event::Key(k) = event::read()? {
                match k.code {
                    KeyCode::Char('q') | KeyCode::Esc => return Ok(()),
                    KeyCode::Down | KeyCode::Char('j') => sel.select(Some(i + 1)),
                    KeyCode::Up | KeyCode::Char('k') => sel.select(Some(i.saturating_sub(1))),
                    KeyCode::Char('s') => {
                        if let Some(s) = cur {
                            msg = match state::stop(&s.name) {
                                Ok(()) => format!("stopping {}", s.name),
                                Err(e) => e.to_string(),
                            };
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

fn draw(f: &mut Frame, fleet: &[State], sel: &mut ListState, cur: Option<&State>, msg: &str) {
    let [main, help] = Layout::vertical([Constraint::Min(3), Constraint::Length(1)]).areas(f.area());
    let [left, right] = Layout::horizontal([Constraint::Percentage(35), Constraint::Percentage(65)]).areas(main);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let items: Vec<_> = fleet
        .iter()
        .map(|s| ListItem::new(format!("{:<16} {:<18} {}s", s.name, s.image, now.saturating_sub(s.started))))
        .collect();
    f.render_stateful_widget(
        List::new(items)
            .block(Block::bordered().title(" sandboxes "))
            .highlight_style(Style::new().reversed()),
        left,
        sel,
    );
    let (title, lines) = match cur {
        Some(s) => (format!(" {} · proxy {} · pid {} ", s.name, s.proxy, s.pid), state::log_tail(&s.name, right.height as usize)),
        None => (" no running sandboxes (start one with `sandbox run -f sandbox.toml`) ".into(), vec![]),
    };
    f.render_widget(
        Paragraph::new(lines.join("\n")).block(Block::bordered().title(title)).wrap(Wrap { trim: false }),
        right,
    );
    f.render_widget(Paragraph::new(format!("j/k select · s stop · q quit   {msg}")).dim(), help);
}

use std::{
    io::{self, stdout},
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind, KeyModifiers},
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
    ExecutableCommand,
};
use ratatui::{prelude::*, widgets::*};
use thousands::Separable;

use crate::{
    fmt_duration, lookalike,
    odds::{chance_by_now, chance_per_address, fmt_chance},
    Account, AddressMatch, Config, Placement, Shared, ANY_PHRASE,
};

/// Progress bars shown at most; further patterns are only counted
const MAX_BARS: usize = 4;

/// Restores the terminal when dropped, even on error or panic
struct TerminalGuard;

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let _ = disable_raw_mode();
        let _ = stdout().execute(LeaveAlternateScreen);
    }
}

pub fn run(shared: &Shared, config: &Config, start: Instant) -> io::Result<()> {
    enable_raw_mode()?;
    let _guard = TerminalGuard;
    stdout().execute(EnterAlternateScreen)?;
    let mut terminal = Terminal::new(CrosstermBackend::new(stdout()))?;

    let mut rate = 0.0f64;
    let mut last_count = 0u64;
    let mut last_time = Instant::now();

    while shared.keep_alive.load(Ordering::Relaxed) {
        // Update the smoothed search rate twice a second
        let dt = last_time.elapsed().as_secs_f64();
        if dt >= 0.5 {
            let count = shared.attempts.load(Ordering::Relaxed);
            let inst = (count - last_count) as f64 / dt;
            rate = if rate == 0.0 { inst } else { rate * 0.7 + inst * 0.3 };
            last_count = count;
            last_time = Instant::now();
        }

        terminal.draw(|frame| draw(frame, shared, config, start.elapsed(), rate))?;

        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    let quit = key.code == KeyCode::Char('q')
                        || (key.code == KeyCode::Char('c')
                            && key.modifiers.contains(KeyModifiers::CONTROL));
                    if quit {
                        shared.keep_alive.store(false, Ordering::Relaxed);
                    }
                }
            }
        }
    }
    Ok(())
}

fn titled_block(title: String) -> Block<'static> {
    Block::default()
        .title(title)
        .title_style(Style::default().bold())
        .title_alignment(Alignment::Center)
        .borders(Borders::ALL)
        .padding(Padding::new(3, 3, 1, 1))
}

/// Progress towards the next match of one pattern
struct Progress {
    name: String,
    /// Chance that one address matches
    chance: f64,
    /// Addresses checked since the pattern was last found, or since the start
    checked: u64,
}

fn progress(shared: &Shared, config: &Config) -> Vec<Progress> {
    let targets = match config.phrase_chance {
        Some(chance) => vec![(ANY_PHRASE.to_string(), chance)],
        None => {
            let targets = shared.targets.read().map(|t| t.clone()).unwrap_or_default();
            targets
                .into_iter()
                .map(|t| {
                    let chance = chance_per_address(&t, &config.placement, config.lookalikes);
                    (t, chance)
                })
                .collect()
        }
    };
    // Lock first: a match that is recorded later must not have a higher count than `total`
    let Ok(ui) = shared.ui.lock() else { return Vec::new() };
    let total = shared.attempts.load(Ordering::Relaxed);
    targets
        .into_iter()
        .map(|(name, chance)| {
            let checked = total.saturating_sub(ui.last_found.get(&name).copied().unwrap_or(0));
            Progress { name, chance, checked }
        })
        .collect()
}

/// One line per pattern: name, bar, chance of a match by now, average time per match
fn progress_lines(progress: &[Progress], rate: f64, width: usize) -> Vec<Line<'static>> {
    const NAME: usize = 16;
    const CHANCE: usize = 6;
    const AVERAGE: usize = 28;
    let dim = Style::default().add_modifier(Modifier::DIM);

    let hidden = progress.len().saturating_sub(MAX_BARS);
    let shown = if hidden > 0 { MAX_BARS - 1 } else { progress.len() };
    let names = progress[..shown].iter().map(|p| p.name.len()).max().unwrap_or(0).min(NAME);
    let bar = width.saturating_sub(names + CHANCE + AVERAGE + 6).max(5);

    let mut lines: Vec<Line> = progress[..shown]
        .iter()
        .map(|p| {
            let name = if p.name.len() > NAME { format!("{}...", &p.name[..NAME - 3]) } else { p.name.clone() };
            let average = 1.0 / (p.chance * rate);
            if rate > 0.0 && average < 1.0 {
                return Line::raw(format!("{name:<names$}  found more than once a second"));
            }
            let chance = chance_by_now(p.chance, p.checked);
            let full = ((chance * bar as f64) as usize).min(bar);
            let average = if rate > 0.0 { format!("average {}", fmt_duration(average)) } else { String::new() };
            Line::from(vec![
                Span::raw(format!("{name:<names$}  ")),
                Span::styled("\u{2588}".repeat(full), Style::default().fg(Color::Green)),
                Span::styled("\u{2591}".repeat(bar - full), dim),
                Span::styled(format!("  {:>CHANCE$}", fmt_chance(chance)), Style::default().bold()),
                Span::raw(format!("  {average}")),
            ])
        })
        .collect();
    if hidden > 0 {
        lines.push(Line::styled(format!("and {} more patterns", progress.len() - shown), dim));
    }
    lines
}

fn draw(frame: &mut Frame, shared: &Shared, config: &Config, elapsed: Duration, rate: f64) {
    let progress = progress(shared, config);
    let bars = progress.len().clamp(1, MAX_BARS) as u16;
    let areas = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(8),
            Constraint::Length(bars + 2),
            Constraint::Min(3),
            Constraint::Length(1),
        ])
        .vertical_margin(1)
        .horizontal_margin(2)
        .split(frame.size());

    let top = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(50), Constraint::Percentage(50)])
        .split(areas[0]);

    let secs = elapsed.as_secs();
    let (hrs, min, sec) = (secs / 3600, (secs / 60) % 60, secs % 60);

    let total = shared.attempts.load(Ordering::Relaxed) as f64;
    let count_message = if total >= 1e9 {
        format!("Total: {:.2} billion", total / 1e9)
    } else {
        format!("Total: {:.2} million", total / 1e6)
    };

    let (match_count, visible): (usize, Vec<AddressMatch>) = match shared.ui.lock() {
        Ok(ui) => {
            let rows = areas[2].height.saturating_sub(4) as usize;
            let skip = ui.matches.len().saturating_sub(rows);
            (ui.match_count, ui.matches[skip..].to_vec())
        }
        Err(_) => (0, Vec::new()),
    };

    let patterns = match &config.patterns_label {
        Some(label) => label.clone(),
        None => shared
            .targets
            .read()
            .map(|t| {
                let label = |t: &String| match t.bytes().filter(|&c| lookalike(c).is_some()).count() {
                    n if config.lookalikes && n > 0 => format!("{t} ({} spellings)", 1u64 << n),
                    _ => t.clone(),
                };
                t.iter().map(label).collect::<Vec<_>>().join(", ")
            })
            .unwrap_or_default(),
    };

    let stats = vec![
        Line::raw(format!("Timer: {hrs}h:{min:02}m:{sec:02}s")),
        Line::raw(format!("Speed: {} a/s", (rate as u64).separate_with_commas())),
        Line::raw(count_message),
        Line::raw(format!("Found: {match_count} matches")),
    ];
    let conf = vec![
        Line::raw(match config.account {
            Account::Ed25519 => format!("Device:    {}", config.device),
            Account::Falcon => format!("Device:    {}, for Falcon-1024 accounts", config.device),
        }),
        Line::raw(format!("Patterns:  {patterns}")),
        Line::raw(format!("Saves to:  {}", config.save_path)),
        Line::raw(format!("Placement: {}", config.placement)),
    ];

    let title_matches = match visible.len() {
        0 => " Matches will appear here ".to_string(),
        1 => " Last match ".to_string(),
        n => format!(" Last {n} matches "),
    };
    let match_lines: Vec<Line> = visible.iter().map(match_to_line).collect();

    frame.render_widget(
        Paragraph::new(Text::from(stats)).block(titled_block(" Session stats ".into())),
        top[0],
    );
    frame.render_widget(
        Paragraph::new(Text::from(conf)).block(titled_block(" Configuration ".into())),
        top[1],
    );
    let block = titled_block(" Chance of a match by now (restarts after each one) ".into()).padding(Padding::horizontal(3));
    let width = block.inner(areas[1]).width as usize;
    frame.render_widget(
        Paragraph::new(Text::from(progress_lines(&progress, rate, width))).block(block),
        areas[1],
    );
    frame.render_widget(
        Paragraph::new(Text::from(match_lines))
            .block(titled_block(title_matches))
            .alignment(Alignment::Center),
        areas[2],
    );
    frame.render_widget(
        Paragraph::new(" Press 'q' to exit ").style(Style::default().add_modifier(Modifier::DIM)),
        areas[3],
    );
}

fn match_to_line(m: &AddressMatch) -> Line<'static> {
    let len = m.public.len();
    let t = m.target.len();
    let (a, b) = match m.placement {
        Placement::Start => (0, t),
        Placement::Anywhere(p) => (p, p + t),
        Placement::End => (len - t, len),
    };

    let dim = Style::default().fg(Color::Gray).add_modifier(Modifier::DIM);
    let hit = Style::default().fg(Color::Green).add_modifier(Modifier::BOLD);

    Line::from(vec![
        Span::styled(m.public[..a].to_string(), dim),
        Span::styled(m.public[a..b].to_string(), hit),
        Span::styled(m.public[b..].to_string(), dim),
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SearchPlacement;
    use ratatui::backend::TestBackend;

    /// The screen as text
    fn screen(patterns: &[&str], width: u16, checked: u64, last_found: &[(&str, u64)]) -> String {
        let shared = Shared::new(patterns.iter().map(|p| p.to_string()).collect(), false, false);
        shared.attempts.store(checked, Ordering::Relaxed);
        shared.ui.lock().unwrap().last_found = last_found.iter().map(|(t, n)| (t.to_string(), *n)).collect();
        let config = Config {
            account: Account::Ed25519,
            device: "GPU".into(),
            placement: SearchPlacement { start: true, anywhere: false, end: false },
            save_path: "vanities.json".into(),
            patterns_label: None,
            phrase_chance: None,
            lookalikes: false,
        };
        let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
        terminal.draw(|f| draw(f, &shared, &config, Duration::from_secs(30), 7e8)).unwrap();
        let buffer = terminal.backend().buffer();
        let rows = buffer.content.chunks(width as usize);
        rows.map(|r| r.iter().map(|c| c.symbol.as_str()).collect::<String>() + "\n").collect()
    }

    fn row<'a>(screen: &'a str, start: &str) -> &'a str {
        screen.lines().rfind(|l| l.contains(&format!("  {start} "))).unwrap()
    }

    #[test]
    fn progress_restarts_for_the_pattern_that_was_found() {
        let average = 32u64.pow(7);
        let s = screen(&["ALGORAN", "WALLETS"], 80, average, &[("WALLETS", average)]);
        println!("{s}");
        assert!(row(&s, "ALGORAN").contains("63%  average 49.1 seconds"));
        assert!(row(&s, "WALLETS").contains("<0.1%"));
        assert!(!row(&s, "WALLETS").contains('\u{2588}'));
    }

    #[test]
    fn progress_fits_the_screen() {
        let long = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
        for width in [80, 120] {
            let s = screen(&["ABCD", long, "ALGORAND", "WALLETS", "ROCKS"], width, 700_000_000 * 1000, &[]);
            println!("{s}");
            assert!(row(&s, "ABCD").contains("found more than once a second"));
            assert!(s.contains("ABCDEFGHIJKLM..."));
            assert!(s.contains("average over a million years "));
            assert!(s.contains("and 2 more patterns"));
        }
        screen(&["ALGORAN"], 20, 1, &[]); // tiny window: must not panic
    }
}

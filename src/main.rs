use crossterm::{
    event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEventKind, KeyModifiers},
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use fuzzy_matcher::{skim::SkimMatcherV2, FuzzyMatcher};
use humansize::{format_size, BINARY};
use ratatui::{
    backend::CrosstermBackend,
    layout::{Constraint, Direction, Layout},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, List, ListItem, ListState, Paragraph},
    Terminal,
};
use arboard::Clipboard;
use rayon::prelude::*;
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant, SystemTime},
};
use walkdir::WalkDir;

#[derive(Clone)]
struct FileEntry {
    name: String,
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
    is_dir: bool,
}

struct App {
    query: String,
    all_files: Arc<Mutex<Vec<FileEntry>>>,
    filtered: Vec<(i64, FileEntry)>,
    list_state: ListState,
    indexing: Arc<Mutex<bool>>,
    indexed_count: Arc<Mutex<usize>>,
    cursor_pos: usize,
    toast: Option<(String, Instant)>, // message + when it was set
}

impl App {
    fn new() -> Self {
        let all_files = Arc::new(Mutex::new(Vec::new()));
        let indexing = Arc::new(Mutex::new(true));
        let indexed_count = Arc::new(Mutex::new(0usize));

        // Spawn indexer thread
        let files_clone = Arc::clone(&all_files);
        let indexing_clone = Arc::clone(&indexing);
        let count_clone = Arc::clone(&indexed_count);

        thread::spawn(move || {
            let roots = get_roots();
            let mut batch: Vec<FileEntry> = Vec::with_capacity(500);

            for root in roots {
                let walker = WalkDir::new(&root)
                    .follow_links(false)
                    .into_iter()
                    .filter_map(|e| e.ok());

                for entry in walker {
                    let path = entry.path().to_path_buf();
                    let name = entry.file_name().to_string_lossy().to_string();
                    let is_dir = entry.file_type().is_dir();
                    let (size, modified) = if let Ok(meta) = entry.metadata() {
                        (meta.len(), meta.modified().ok())
                    } else {
                        (0, None)
                    };
                    batch.push(FileEntry { name, path, size, modified, is_dir });

                    // Lock once per 500 files instead of per file
                    if batch.len() >= 500 {
                        let n = batch.len();
                        if let Ok(mut guard) = files_clone.lock() {
                            guard.extend(batch.drain(..));
                        }
                        if let Ok(mut c) = count_clone.lock() {
                            *c += n;
                        }
                    }
                }
            }
            // Flush remainder
            if !batch.is_empty() {
                let n = batch.len();
                if let Ok(mut guard) = files_clone.lock() {
                    guard.extend(batch.drain(..));
                }
                if let Ok(mut c) = count_clone.lock() {
                    *c += n;
                }
            }

            if let Ok(mut guard) = indexing_clone.lock() {
                *guard = false;
            }
        });

        let mut s = Self {
            query: String::new(),
            all_files,
            filtered: Vec::new(),
            list_state: ListState::default(),
            indexing,
            indexed_count,
            cursor_pos: 0,
            toast: None,
        };
        s.update_filter();
        s
    }

    fn update_filter(&mut self) {
        let files = self.all_files.lock().unwrap();

        if self.query.is_empty() {
            self.filtered = files
                .iter()
                .take(500)
                .map(|f| (0i64, f.clone()))
                .collect();
        } else {
            let q = self.query.to_lowercase();
            // Parallel fuzzy match with rayon
            let mut scored: Vec<(i64, FileEntry)> = files
                .par_iter()
                .filter_map(|f| {
                    let matcher = SkimMatcherV2::default();
                    matcher
                        .fuzzy_match(&f.name.to_lowercase(), &q)
                        .map(|score| (score, f.clone()))
                })
                .collect();
            scored.sort_unstable_by(|a, b| b.0.cmp(&a.0));
            scored.truncate(500);
            self.filtered = scored;
        }

        if !self.filtered.is_empty() {
            self.list_state.select(Some(0));
        } else {
            self.list_state.select(None);
        }
    }

    fn scroll_down(&mut self) {
        let len = self.filtered.len();
        if len == 0 { return; }
        let i = match self.list_state.selected() {
            Some(i) => (i + 1).min(len - 1),
            None => 0,
        };
        self.list_state.select(Some(i));
    }

    fn scroll_up(&mut self) {
        let i = match self.list_state.selected() {
            Some(0) | None => 0,
            Some(i) => i - 1,
        };
        self.list_state.select(Some(i));
    }

    fn page_down(&mut self) {
        let len = self.filtered.len();
        if len == 0 { return; }
        let i = match self.list_state.selected() {
            Some(i) => (i + 20).min(len - 1),
            None => 0,
        };
        self.list_state.select(Some(i));
    }

    fn page_up(&mut self) {
        let i = match self.list_state.selected() {
            Some(0) | None => 0,
            Some(i) => i.saturating_sub(20),
        };
        self.list_state.select(Some(i));
    }

    fn selected_path(&self) -> Option<String> {
        self.list_state.selected().map(|i| {
            self.filtered[i].1.path.to_string_lossy().to_string()
        })
    }
}

fn get_roots() -> Vec<PathBuf> {
    // Windows drives A-Z
    let mut roots = Vec::new();
    for c in b'A'..=b'Z' {
        let p = PathBuf::from(format!("{}:\\", c as char));
        if p.exists() {
            roots.push(p);
        }
    }
    if roots.is_empty() {
        roots.push(PathBuf::from("/"));
    }
    roots
}

fn format_time(t: Option<SystemTime>) -> String {
    match t {
        None => "—".to_string(),
        Some(st) => {
            match st.duration_since(SystemTime::UNIX_EPOCH) {
                Ok(d) => {
                    let secs = d.as_secs();
                    let days = secs / 86400;
                    // Simple date: days since epoch → approximate
                    let ymd = epoch_days_to_ymd(days);
                    format!("{:04}-{:02}-{:02}", ymd.0, ymd.1, ymd.2)
                }
                Err(_) => "—".to_string(),
            }
        }
    }
}

fn epoch_days_to_ymd(mut days: u64) -> (u64, u64, u64) {
    days += 719468;
    let era = days / 146097;
    let doe = days % 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y, m, d)
}

fn run_app() -> io::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    execute!(stdout, EnterAlternateScreen, EnableMouseCapture)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    let mut app = App::new();
    let mut last_query = app.query.clone();
    let mut last_file_count = 0usize;

    loop {
        // Re-filter if new files indexed or query changed
        let cur_count = *app.indexed_count.lock().unwrap();
        let query_changed = app.query != last_query;
        let count_changed = cur_count != last_file_count && !app.query.is_empty();

        if query_changed || (count_changed && cur_count % 1000 == 0) {
            app.update_filter();
            last_query = app.query.clone();
            last_file_count = cur_count;
        }

        let is_indexing = *app.indexing.lock().unwrap();
        let total = *app.indexed_count.lock().unwrap();

        terminal.draw(|f| {
            let chunks = Layout::default()
                .direction(Direction::Vertical)
                .constraints([
                    Constraint::Length(3), // search bar
                    Constraint::Length(1), // status
                    Constraint::Min(0),    // results
                    Constraint::Length(2), // bottom bar
                ])
                .split(f.area());

            // Search bar
            let search_title = if is_indexing {
                format!(" Search (indexing... {}) ", total)
            } else {
                format!(" Search ({} files indexed) ", total)
            };
            let search = Paragraph::new(app.query.as_str())
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(search_title)
                        .border_style(Style::default().fg(Color::Cyan)),
                )
                .style(Style::default().fg(Color::White));
            f.render_widget(search, chunks[0]);

            // Set cursor
            f.set_cursor_position((
                chunks[0].x + 1 + app.cursor_pos as u16,
                chunks[0].y + 1,
            ));

            // Status line
            let result_count = app.filtered.len();
            let status = Paragraph::new(format!(
                " {} result{}{}",
                result_count,
                if result_count == 1 { "" } else { "s" },
                if result_count >= 500 { " (top 500)" } else { "" }
            ))
            .style(Style::default().fg(Color::DarkGray));
            f.render_widget(status, chunks[1]);

            // Results list
            let items: Vec<ListItem> = app
                .filtered
                .iter()
                .map(|(_, fe)| {
                    let icon = if fe.is_dir { "📁" } else { "📄" };
                    let size_str = if fe.is_dir {
                        "       ".to_string()
                    } else {
                        format!("{:>8}", format_size(fe.size, BINARY))
                    };
                    let date_str = format_time(fe.modified);
                    let path_str = fe.path.to_string_lossy();

                    let line = Line::from(vec![
                        Span::styled(
                            format!("{} ", icon),
                            Style::default(),
                        ),
                        Span::styled(
                            format!("{:<40}", truncate(&fe.name, 38)),
                            Style::default().fg(if fe.is_dir { Color::Cyan } else { Color::White }),
                        ),
                        Span::styled(
                            format!("  {}  ", size_str),
                            Style::default().fg(Color::Yellow),
                        ),
                        Span::styled(
                            format!("{}  ", date_str),
                            Style::default().fg(Color::Green),
                        ),
                        Span::styled(
                            truncate(&path_str, 60).to_string(),
                            Style::default().fg(Color::DarkGray),
                        ),
                    ]);
                    ListItem::new(line)
                })
                .collect();

            let list = List::new(items)
                .block(
                    Block::default()
                        .borders(Borders::ALL)
                        .title(" Results ")
                        .border_style(Style::default().fg(Color::Blue)),
                )
                .highlight_style(
                    Style::default()
                        .bg(Color::DarkGray)
                        .add_modifier(Modifier::BOLD),
                )
                .highlight_symbol("▶ ");

            f.render_stateful_widget(list, chunks[2], &mut app.list_state);

            // Bottom: toast if active, else help
            let bottom_text = if let Some((msg, _)) = &app.toast {
                msg.as_str()
            } else {
                " ↑↓ navigate  PgUp/PgDn scroll  Enter open  Ctrl+C copy path  Esc quit"
            };
            let bottom_style = if app.toast.is_some() {
                Style::default().fg(Color::Green)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            let help = Paragraph::new(bottom_text).style(bottom_style);
            f.render_widget(help, chunks[3]);
        })?;

        // Poll events with short timeout so UI stays fresh during indexing
        if event::poll(Duration::from_millis(100))? {
            if let Event::Key(key) = event::read()? {
                // Skip Release/Repeat — only act on Press
                if key.kind != KeyEventKind::Press {
                    continue;
                }
                // Clear expired toast
                if let Some((_, t)) = &app.toast {
                    if t.elapsed() > Duration::from_secs(2) {
                        app.toast = None;
                    }
                }

                match key.code {
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        // Copy selected path to clipboard
                        if let Some(path) = app.selected_path() {
                            if let Ok(mut cb) = Clipboard::new() {
                                if cb.set_text(&path).is_ok() {
                                    app.toast = Some((format!(" ✓ Copied: {}", path), Instant::now()));
                                }
                            }
                        }
                    }
                    KeyCode::Esc => break,
                    KeyCode::Down => app.scroll_down(),
                    KeyCode::Up => app.scroll_up(),
                    KeyCode::PageDown => app.page_down(),
                    KeyCode::PageUp => app.page_up(),
                    KeyCode::Enter => {
                        if let Some(path) = app.selected_path() {
                            // Open with default app
                            let _ = opener_open(&path);
                        }
                    }
                    KeyCode::Backspace => {
                        if app.cursor_pos > 0 {
                            let idx = app.cursor_pos - 1;
                            app.query.remove(idx);
                            app.cursor_pos -= 1;
                        }
                    }
                    KeyCode::Delete => {
                        if app.cursor_pos < app.query.len() {
                            app.query.remove(app.cursor_pos);
                        }
                    }
                    KeyCode::Left => {
                        if app.cursor_pos > 0 {
                            app.cursor_pos -= 1;
                        }
                    }
                    KeyCode::Right => {
                        if app.cursor_pos < app.query.len() {
                            app.cursor_pos += 1;
                        }
                    }
                    KeyCode::Home => {
                        app.cursor_pos = 0;
                    }
                    KeyCode::End => {
                        app.cursor_pos = app.query.len();
                    }
                    KeyCode::Char(c) => {
                        app.query.insert(app.cursor_pos, c);
                        app.cursor_pos += 1;
                    }
                    _ => {}
                }
            }
        }
    }

    disable_raw_mode()?;
    execute!(
        terminal.backend_mut(),
        LeaveAlternateScreen,
        DisableMouseCapture
    )?;
    terminal.show_cursor()?;
    Ok(())
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    // Find char boundary
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn opener_open(path: &str) -> Result<(), std::io::Error> {
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()?;
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open").arg(path).spawn()?;
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open").arg(path).spawn()?;
    }
    Ok(())
}

fn main() {
    if let Err(e) = run_app() {
        eprintln!("Error: {}", e);
        std::process::exit(1);
    }
}

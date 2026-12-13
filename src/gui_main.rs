#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use arboard::Clipboard;
use eframe::egui;
use egui_extras::{Column, TableBuilder};
use fuzzy_matcher::{skim::SkimMatcherV2, FuzzyMatcher};
use humansize::{format_size, BINARY};
use rayon::prelude::*;
use std::{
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

struct Indexer {
    files: Arc<Mutex<Vec<FileEntry>>>,
    count: Arc<Mutex<usize>>,
    running: Arc<Mutex<bool>>,
}

impl Indexer {
    fn start() -> Self {
        let files = Arc::new(Mutex::new(Vec::<FileEntry>::new()));
        let count = Arc::new(Mutex::new(0usize));
        let running = Arc::new(Mutex::new(true));

        let files_c = Arc::clone(&files);
        let count_c = Arc::clone(&count);
        let running_c = Arc::clone(&running);

        thread::spawn(move || {
            let mut batch = Vec::with_capacity(500);
            for root in get_roots() {
                for entry in WalkDir::new(&root).follow_links(false).into_iter().filter_map(|e| e.ok()) {
                    let (size, modified) = entry.metadata()
                        .map(|m| (m.len(), m.modified().ok()))
                        .unwrap_or((0, None));
                    batch.push(FileEntry {
                        name: entry.file_name().to_string_lossy().to_string(),
                        path: entry.path().to_path_buf(),
                        size,
                        modified,
                        is_dir: entry.file_type().is_dir(),
                    });
                    if batch.len() >= 500 {
                        let n = batch.len();
                        files_c.lock().unwrap().extend(batch.drain(..));
                        *count_c.lock().unwrap() += n;
                    }
                }
            }
            if !batch.is_empty() {
                let n = batch.len();
                files_c.lock().unwrap().extend(batch.drain(..));
                *count_c.lock().unwrap() += n;
            }
            *running_c.lock().unwrap() = false;
        });

        Self { files, count, running }
    }

    fn filter(&self, query: &str) -> Vec<FileEntry> {
        let files = self.files.lock().unwrap();
        if query.is_empty() {
            return files.iter().take(500).cloned().collect();
        }
        let q = query.to_lowercase();
        let mut scored: Vec<(i64, FileEntry)> = files
            .par_iter()
            .filter_map(|f| {
                SkimMatcherV2::default()
                    .fuzzy_match(&f.name.to_lowercase(), &q)
                    .map(|s| (s, f.clone()))
            })
            .collect();
        scored.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        scored.truncate(500);
        scored.into_iter().map(|(_, f)| f).collect()
    }

    fn count(&self) -> usize { *self.count.lock().unwrap() }
    fn is_running(&self) -> bool { *self.running.lock().unwrap() }
}

fn get_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for c in b'A'..=b'Z' {
        let p = PathBuf::from(format!("{}:\\", c as char));
        if p.exists() { roots.push(p); }
    }
    if roots.is_empty() { roots.push(PathBuf::from("/")); }
    roots
}

struct LocateApp {
    indexer: Indexer,
    query: String,
    results: Vec<FileEntry>,
    selected: Option<usize>,
    last_query: String,
    last_count: usize,
    toast: Option<(String, Instant)>,
    search_id: egui::Id,
}

impl LocateApp {
    fn new(_cc: &eframe::CreationContext) -> Self {
        Self {
            indexer: Indexer::start(),
            query: String::new(),
            results: Vec::new(),
            selected: None,
            last_query: String::from("\x00"),
            last_count: 0,
            toast: None,
            search_id: egui::Id::new("search_box"),
        }
    }
}

impl eframe::App for LocateApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.indexer.is_running() {
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        if self.toast.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }

        let cur_count = self.indexer.count();
        if self.query != self.last_query || cur_count != self.last_count {
            self.results = self.indexer.filter(&self.query);
            self.last_query = self.query.clone();
            self.last_count = cur_count;
            self.selected = None;
        }

        if let Some((_, t)) = &self.toast {
            if t.elapsed() > Duration::from_secs(2) { self.toast = None; }
        }

        // Search bar
        egui::TopBottomPanel::top("search_panel")
            .min_height(44.0)
            .show(ctx, |ui| {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label("🔍");
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .id(self.search_id)
                            .hint_text("Search files...")
                            .desired_width(f32::INFINITY),
                    );
                    // Focus search bar on start
                    if self.last_count == 0 || resp.lost_focus() && !resp.clicked() {
                        resp.request_focus();
                    }
                });
                ui.add_space(4.0);
            });

        // Status bar
        egui::TopBottomPanel::bottom("status_panel")
            .min_height(24.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    if let Some((msg, _)) = &self.toast {
                        ui.colored_label(egui::Color32::from_rgb(80, 200, 100), msg);
                    } else if self.indexer.is_running() {
                        ui.spinner();
                        ui.label(format!("Indexing... {} files", cur_count));
                    } else {
                        let n = self.results.len();
                        let suffix = if n >= 500 { " (top 500)" } else { "" };
                        ui.label(
                            egui::RichText::new(
                                format!("{} result{}{} · {} files indexed", n, if n == 1 { "" } else { "s" }, suffix, cur_count)
                            ).weak()
                        );
                        if let Some(i) = self.selected {
                            if i < self.results.len() {
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new(
                                            self.results[i].path.to_string_lossy().as_ref()
                                        ).weak().small()
                                    );
                                });
                            }
                        }
                    }
                });
            });

        // Results table
        egui::CentralPanel::default().show(ctx, |ui| {
            let row_height = 22.0;
            let n = self.results.len();
            let mut new_selected = self.selected;
            let mut to_open: Option<String> = None;
            let mut to_copy: Option<String> = None;

            {
                let results = &self.results;
                TableBuilder::new(ui)
                    .striped(true)
                    .resizable(true)
                    .sense(egui::Sense::click())
                    .column(Column::exact(28.0))
                    .column(Column::initial(240.0).at_least(80.0))
                    .column(Column::initial(80.0).at_least(60.0))
                    .column(Column::initial(100.0).at_least(80.0))
                    .column(Column::remainder().at_least(100.0))
                    .header(22.0, |mut h| {
                        h.col(|_| {});
                        h.col(|ui| { ui.strong("Name"); });
                        h.col(|ui| { ui.strong("Size"); });
                        h.col(|ui| { ui.strong("Modified"); });
                        h.col(|ui| { ui.strong("Path"); });
                    })
                    .body(|body| {
                        body.rows(row_height, n, |mut row| {
                            let i = row.index();
                            let fe = &results[i];
                            let is_sel = new_selected == Some(i);

                            row.set_selected(is_sel);

                            row.col(|ui| {
                                ui.label(if fe.is_dir { "📁" } else { "📄" });
                            });
                            row.col(|ui| {
                                ui.label(&fe.name);
                            });
                            row.col(|ui| {
                                if !fe.is_dir {
                                    ui.label(
                                        egui::RichText::new(format_size(fe.size, BINARY)).weak()
                                    );
                                }
                            });
                            row.col(|ui| {
                                ui.label(
                                    egui::RichText::new(format_time(fe.modified)).weak()
                                );
                            });
                            row.col(|ui| {
                                ui.label(
                                    egui::RichText::new(
                                        fe.path.parent()
                                            .map(|p| p.to_string_lossy().to_string())
                                            .unwrap_or_default()
                                    ).weak()
                                );
                            });

                            let resp = row.response();
                            if resp.clicked() {
                                new_selected = Some(i);
                            }
                            if resp.double_clicked() {
                                to_open = Some(fe.path.to_string_lossy().to_string());
                            }
                        });
                    });
            }

            self.selected = new_selected;
            if let Some(path) = to_open { let _ = opener_open(&path); }

            // Keyboard shortcuts (checked after table so search bar still gets regular keys)
            let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
            let ctrl_c = ui.input(|i| i.modifiers.ctrl && i.key_pressed(egui::Key::C));
            let esc = ui.input(|i| i.key_pressed(egui::Key::Escape));

            if enter {
                if let Some(i) = self.selected {
                    if i < self.results.len() {
                        let _ = opener_open(&self.results[i].path.to_string_lossy());
                    }
                }
            }
            if ctrl_c {
                if let Some(i) = self.selected {
                    if i < self.results.len() {
                        to_copy = Some(self.results[i].path.to_string_lossy().to_string());
                    }
                }
            }
            if esc {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }

            if let Some(path) = to_copy {
                if let Ok(mut cb) = Clipboard::new() {
                    if cb.set_text(&path).is_ok() {
                        self.toast = Some((format!("✓  {}", path), Instant::now()));
                    }
                }
            }
        });
    }
}

fn format_time(t: Option<SystemTime>) -> String {
    match t {
        None => "—".to_string(),
        Some(st) => match st.duration_since(SystemTime::UNIX_EPOCH) {
            Ok(d) => {
                let (y, m, day) = epoch_days_to_ymd(d.as_secs() / 86400);
                format!("{:04}-{:02}-{:02}", y, m, day)
            }
            Err(_) => "—".to_string(),
        },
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

fn opener_open(path: &str) -> Result<(), std::io::Error> {
    #[cfg(target_os = "windows")]
    std::process::Command::new("explorer").arg(path).spawn()?;
    #[cfg(not(target_os = "windows"))]
    std::process::Command::new("xdg-open").arg(path).spawn()?;
    Ok(())
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("locate")
            .with_inner_size([960.0, 620.0])
            .with_min_inner_size([400.0, 300.0]),
        ..Default::default()
    };
    eframe::run_native(
        "locate",
        options,
        Box::new(|cc| Ok(Box::new(LocateApp::new(cc)))),
    )
}

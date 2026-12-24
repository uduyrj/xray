//! Application state, action decoding and applying.
//!
//! Keys are decoded into a plain `Action` first (`decode_key(&self)`) and applied later
//! (`apply(&mut self, action)`), which keeps the borrow checker out of the match arms.

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver, Sender};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use crate::detail::{binary_detail, image_detail, Detail};
use crate::docker::ImageRow;
use crate::model::{BinaryReport, ImageReport};
use crate::worker::{self, Job, JobKind, Msg};

const PAGE: usize = 15;

pub enum StartMode {
    Images,
    Image(String),
    Binary(PathBuf),
    Demo,
}

pub enum Screen {
    Images,
    Detail(Detail),
}

pub enum Action {
    None,
    Quit,
    Back,
    Help,
    Dismiss,
    Up,
    Down,
    PageUp,
    PageDown,
    Top,
    Bottom,
    NextTab,
    PrevTab,
    Tab(usize),
    OpenSelected,
    Reload,
}

pub struct App {
    pub screen: Screen,
    pub images: Vec<ImageRow>,
    pub selected: usize,
    pub loading: Option<String>,
    pub error: Option<String>,
    pub docker_ok: bool,
    pub show_help: bool,
    pub should_quit: bool,
    pub pending: Option<JobKind>,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
}

impl App {
    pub fn new(mode: StartMode) -> Self {
        let (tx, rx) = channel();
        let mut app = App {
            screen: Screen::Images,
            images: Vec::new(),
            selected: 0,
            loading: None,
            error: None,
            docker_ok: true,
            show_help: false,
            should_quit: false,
            pending: None,
            tx,
            rx,
        };
        match mode {
            StartMode::Images => app.reload_images(),
            StartMode::Image(target) => {
                let label = target.clone();
                app.analyze_image(target, label);
            }
            StartMode::Binary(path) => app.analyze_binary(path),
            StartMode::Demo => app.show_demo(),
        }
        app
    }

    pub fn show_demo(&mut self) {
        self.docker_ok = true;
        self.error = None;
        self.loading = None;
        self.pending = None;
        self.images = crate::demo::demo_images();
        self.selected = 0;
        self.screen = Screen::Detail(image_detail(&crate::demo::demo_image_report()));
    }

    // -----------------------------------------------------------------------
    // Worker plumbing
    // -----------------------------------------------------------------------

    pub fn reload_images(&mut self) {
        self.error = None;
        self.loading = Some("listing docker images ...".to_string());
        self.pending = Some(JobKind::List);
        worker::spawn(self.tx.clone(), Job::ListImages);
    }

    pub fn analyze_image(&mut self, target: String, label: String) {
        self.error = None;
        self.loading = Some(format!("analyzing image {label} ..."));
        self.pending = Some(JobKind::Image);
        worker::spawn(self.tx.clone(), Job::AnalyzeImage { target });
    }

    pub fn analyze_binary(&mut self, path: PathBuf) {
        self.error = None;
        self.loading = Some(format!("analyzing binary {} ...", path.display()));
        self.pending = Some(JobKind::Binary);
        worker::spawn(self.tx.clone(), Job::AnalyzeBinary { path });
    }

    /// Drain worker results. Called once per UI tick.
    pub fn poll(&mut self) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Images(list) => {
                    self.docker_ok = true;
                    self.images = list;
                    if self.selected >= self.images.len() {
                        self.selected = self.images.len().saturating_sub(1);
                    }
                    if self.pending == Some(JobKind::List) {
                        self.loading = None;
                        self.pending = None;
                    }
                }
                Msg::Image(report) => {
                    if self.pending == Some(JobKind::Image) {
                        self.install_image(report);
                    }
                }
                Msg::Binary(report) => {
                    if self.pending == Some(JobKind::Binary) {
                        self.install_binary(report);
                    }
                }
                Msg::Error { job, message } => {
                    if self.pending == Some(job) {
                        self.loading = None;
                        self.pending = None;
                        if job == JobKind::List {
                            self.docker_ok = false;
                        }
                        self.error = Some(message);
                    }
                }
            }
        }
    }

    fn install_image(&mut self, report: ImageReport) {
        self.screen = Screen::Detail(image_detail(&report));
        self.loading = None;
        self.pending = None;
        self.error = None;
    }

    fn install_binary(&mut self, report: BinaryReport) {
        self.screen = Screen::Detail(binary_detail(&report));
        self.loading = None;
        self.pending = None;
        self.error = None;
    }

    // -----------------------------------------------------------------------
    // Input
    // -----------------------------------------------------------------------

    pub fn on_key(&mut self, key: KeyEvent) {
        let action = self.decode_key(key);
        self.apply(action);
    }

    fn decode_key(&self, key: KeyEvent) -> Action {
        if self.show_help {
            return Action::Dismiss;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let in_images = matches!(self.screen, Screen::Images);

        match key.code {
            KeyCode::Char('c') if ctrl => Action::Quit,
            KeyCode::Char('q') => Action::Quit,
            KeyCode::Esc => Action::Back,
            KeyCode::Char('?') => Action::Help,
            KeyCode::Char('r') if in_images => Action::Reload,
            KeyCode::Enter if in_images => Action::OpenSelected,
            KeyCode::Up | KeyCode::Char('k') => Action::Up,
            KeyCode::Down | KeyCode::Char('j') => Action::Down,
            KeyCode::PageUp => Action::PageUp,
            KeyCode::PageDown => Action::PageDown,
            KeyCode::Char('d') if ctrl => Action::PageDown,
            KeyCode::Char('u') if ctrl => Action::PageUp,
            KeyCode::Home | KeyCode::Char('g') => Action::Top,
            KeyCode::End | KeyCode::Char('G') => Action::Bottom,
            KeyCode::Tab | KeyCode::Right | KeyCode::Char('l') => Action::NextTab,
            KeyCode::BackTab | KeyCode::Left | KeyCode::Char('h') => Action::PrevTab,
            KeyCode::Char('1') => Action::Tab(0),
            KeyCode::Char('2') => Action::Tab(1),
            KeyCode::Char('3') => Action::Tab(2),
            KeyCode::Char('4') => Action::Tab(3),
            _ => Action::None,
        }
    }

    fn apply(&mut self, action: Action) {
        match action {
            Action::None => {}
            Action::Quit => self.should_quit = true,
            Action::Help => self.show_help = true,
            Action::Dismiss => self.show_help = false,
            Action::Back => {
                if matches!(self.screen, Screen::Detail(_)) {
                    self.screen = Screen::Images;
                    self.error = None;
                } else {
                    self.should_quit = true;
                }
            }
            Action::Up => match &mut self.screen {
                Screen::Images => {
                    self.selected = self.selected.saturating_sub(1);
                }
                Screen::Detail(d) => d.scroll_by(-1),
            },
            Action::Down => match &mut self.screen {
                Screen::Images => {
                    let max = self.images.len().saturating_sub(1);
                    if self.selected < max {
                        self.selected += 1;
                    }
                }
                Screen::Detail(d) => d.scroll_by(1),
            },
            Action::PageUp => match &mut self.screen {
                Screen::Images => {
                    self.selected = self.selected.saturating_sub(PAGE);
                }
                Screen::Detail(d) => d.pgup(20),
            },
            Action::PageDown => match &mut self.screen {
                Screen::Images => {
                    let max = self.images.len().saturating_sub(1);
                    self.selected = (self.selected + PAGE).min(max);
                }
                Screen::Detail(d) => d.pgdn(20),
            },
            Action::Top => match &mut self.screen {
                Screen::Images => self.selected = 0,
                Screen::Detail(d) => d.home(),
            },
            Action::Bottom => match &mut self.screen {
                Screen::Images => self.selected = self.images.len().saturating_sub(1),
                Screen::Detail(d) => d.end(),
            },
            Action::NextTab => {
                if let Screen::Detail(d) = &mut self.screen {
                    d.next_tab(1);
                }
            }
            Action::PrevTab => {
                if let Screen::Detail(d) = &mut self.screen {
                    d.next_tab(-1);
                }
            }
            Action::Tab(i) => {
                if let Screen::Detail(d) = &mut self.screen {
                    if i < d.tabs.len() {
                        d.tab = i;
                        d.scroll = 0;
                    }
                }
            }
            Action::OpenSelected => {
                if let Some(row) = self.images.get(self.selected).cloned() {
                    self.analyze_image(row.id, row.name);
                }
            }
            Action::Reload => self.reload_images(),
        }
    }
}

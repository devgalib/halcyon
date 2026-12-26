//! Main window: instances, their settings, Android versions and the setup check.
use crate::gfx::{Gfx, Rect, rgb, rgba};
use crate::ui::{self, Input, Kind, Ui};
use halcyon_core::catalog;
use halcyon_core::check::{self, Check};
use halcyon_core::config::{Config, valid_name};
use halcyon_core::manager::Manager;
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowId};

const REFRESH: Duration = Duration::from_millis(1000);
const TOAST: Duration = Duration::from_secs(5);
const SCREENS: [(u32, u32, u32); 7] = [
    (720, 1280, 280),
    (1080, 1920, 420),
    (1600, 2560, 320),
    (1280, 720, 240),
    (1600, 900, 240),
    (1920, 1080, 280),
    (2560, 1440, 360),
];
const RATES: [u32; 7] = [30, 45, 60, 90, 120, 144, 240];
const MEMORY: [u32; 8] = [1536, 2048, 3072, 4096, 6144, 8192, 12288, 16384];
const DISKS: [u32; 6] = [8, 16, 32, 64, 128, 256];

pub enum Event {
    Toast(String, bool),
    Progress(String, String, u32),
    InstallDone(String, Result<(), String>),
    Finished(String),
    Command(String, halcyon_core::ipc::Stream),
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Instances,
    Versions,
    Setup,
}

enum Dialog {
    New { name: String, config: Config },
    Clone { from: String, name: String },
    Delete { name: String },
    Remove { id: String },
}

struct Row {
    name: String,
    config: Config,
    running: bool,
}

struct App {
    manager: Manager,
    proxy: EventLoopProxy<Event>,
    window: Option<Arc<Window>>,
    gfx: Option<Gfx>,
    input: Input,
    rows: Vec<Row>,
    images: Vec<String>,
    selected: Option<String>,
    tab: Tab,
    dialog: Option<Dialog>,
    checks: Vec<Check>,
    toast: Option<(String, bool, Instant)>,
    /// Instances with a stop, clone or delete in progress.
    busy: Vec<String>,
    windows: HashMap<String, Child>,
    installing: Option<(String, String, u32, Arc<AtomicBool>)>,
    refreshed: Instant,
    scroll: f32,
    shot: Option<PathBuf>,
}

/// What the user asked for during one frame; applied after drawing.
enum Act {
    Tab(Tab),
    Select(String),
    Start(String),
    Show(String),
    Stop(String),
    StartAll,
    StopAll,
    Open(Dialog),
    Save(String, Config),
    Confirm,
    Cancel,
    Install(String),
    CancelInstall,
    Recheck,
}

pub fn run(manager: Manager) -> Result<(), String> {
    let event_loop = EventLoop::<Event>::with_user_event()
        .build()
        .map_err(|e| format!("no display available: {e}"))?;
    let proxy = event_loop.create_proxy();
    let socket = manager.run_dir().join("manager-app.sock");
    if halcyon_core::ipc::connect(&socket).is_ok() {
        return Err("the manager window is already open".into());
    }
    crate::viewer::listen(&socket, proxy.clone(), Event::Command).map_err(|e| e.to_string())?;
    let mut app = App {
        checks: check::run(&manager),
        manager,
        proxy,
        window: None,
        gfx: None,
        input: Input::default(),
        rows: Vec::new(),
        images: Vec::new(),
        selected: None,
        tab: Tab::Instances,
        dialog: None,
        toast: None,
        busy: Vec::new(),
        windows: HashMap::new(),
        installing: None,
        refreshed: Instant::now(),
        scroll: 0.0,
        shot: None,
    };
    app.refresh();
    if app.checks.iter().any(|c| c.ok == Some(false)) {
        app.tab = Tab::Setup;
    } else if app.images.is_empty() || !catalog::tools_installed(&app.manager) {
        app.tab = Tab::Versions;
    }
    event_loop.run_app(&mut app).map_err(|e| e.to_string())
}

fn step<T: Copy + PartialOrd>(list: &[T], now: T, dir: i32) -> T {
    let next = if dir > 0 {
        list.iter().find(|v| **v > now)
    } else {
        list.iter().rev().find(|v| **v < now)
    };
    next.copied().unwrap_or(now)
}

fn step_screen(c: &mut Config, dir: i32) {
    let at = SCREENS
        .iter()
        .position(|s| (s.0, s.1) == (c.width, c.height));
    let n = SCREENS.len() as i32;
    let s = SCREENS[at.map_or(0, |i| (i as i32 + dir).rem_euclid(n)) as usize];
    (c.width, c.height, c.dpi) = s;
}

fn memory_name(mib: u32) -> String {
    if mib % 1024 == 0 {
        format!("{} GB", mib / 1024)
    } else {
        format!("{:.1} GB", mib as f32 / 1024.0)
    }
}

fn image_title(id: &str) -> String {
    catalog::version(id).map_or_else(|| id.to_owned(), |v| v.title.to_owned())
}

impl App {
    fn redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some((text.into(), error, Instant::now()));
        self.redraw();
    }

    /// Reads the current state from disk. Returns whether anything visible changed.
    fn refresh(&mut self) -> bool {
        self.refreshed = Instant::now();
        let rows: Vec<Row> = self
            .manager
            .list()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|name| {
                let config = self.manager.config(&name).ok()?;
                let running = self.manager.is_running(&name);
                Some(Row {
                    name,
                    config,
                    running,
                })
            })
            .collect();
        let images = self.manager.images();
        let same = images == self.images
            && rows.len() == self.rows.len()
            && rows
                .iter()
                .zip(&self.rows)
                .all(|(a, b)| a.name == b.name && a.running == b.running && a.config == b.config);
        (self.rows, self.images) = (rows, images);
        if self
            .selected
            .as_ref()
            .is_none_or(|s| !self.rows.iter().any(|r| r.name == *s))
        {
            self.selected = self.rows.first().map(|r| r.name.clone());
        }
        !same
    }

    /// Reports instance windows that ended with an error.
    fn reap(&mut self) {
        let mut failed = None;
        self.windows.retain(|name, child| match child.try_wait() {
            Ok(None) => true,
            Ok(Some(s)) if !s.success() => {
                failed = Some(name.clone());
                false
            }
            _ => false,
        });
        if let Some(name) = failed {
            let log = std::fs::read_to_string(self.manager.dir(&name).join("window.log"))
                .unwrap_or_default();
            let why = log
                .lines()
                .rev()
                .find_map(|l| l.strip_prefix("halcyon: "))
                .unwrap_or("it stopped unexpectedly");
            self.say(format!("{name}: {why}"), true);
        }
    }

    fn start(&mut self, name: &str) {
        let spawn = || -> io::Result<Child> {
            let log = std::fs::File::create(self.manager.dir(name).join("window.log"))?;
            halcyon_vm::helper(std::env::current_exe()?)
                .args(["view", name])
                .stdin(Stdio::null())
                .stdout(log.try_clone()?)
                .stderr(log)
                .spawn()
        };
        match spawn() {
            Ok(c) => {
                self.windows.insert(name.into(), c);
            }
            Err(e) => self.say(format!("{name}: {e}"), true),
        }
    }

    /// Runs slow work on another thread while the instance shows as busy.
    fn work(
        &mut self,
        name: &str,
        done: Option<String>,
        f: impl FnOnce(Manager) -> io::Result<()> + Send + 'static,
    ) {
        let (m, proxy, name) = (self.manager.clone(), self.proxy.clone(), name.to_owned());
        self.busy.push(name.clone());
        std::thread::spawn(move || {
            let result = f(m);
            let _ = proxy.send_event(Event::Finished(name));
            let _ = match (result, done) {
                (Err(e), _) => proxy.send_event(Event::Toast(e.to_string(), true)),
                (Ok(()), Some(t)) => proxy.send_event(Event::Toast(t, false)),
                _ => Ok(()),
            };
        });
    }

    fn stop(&mut self, name: &str) {
        let n = name.to_owned();
        self.work(name, None, move |m| m.stop(&n));
    }

    fn install(&mut self, id: String) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.installing = Some((id.clone(), "Starting".into(), 0, cancel.clone()));
        let (m, proxy) = (self.manager.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let mut last = (String::new(), u32::MAX);
            let r = catalog::install(&m, &id, &mut |step, percent| {
                if (last.0.as_str(), last.1) != (step, percent) {
                    last = (step.into(), percent);
                    let _ = proxy.send_event(Event::Progress(id.clone(), step.into(), percent));
                }
                !cancel.load(Ordering::Relaxed)
            });
            let _ = proxy.send_event(Event::InstallDone(id, r.map_err(|e| e.to_string())));
        });
    }

    fn apply(&mut self, act: Act) {
        match act {
            Act::Tab(t) => {
                self.tab = t;
                self.scroll = 0.0;
            }
            Act::Select(n) => self.selected = Some(n),
            Act::Start(n) => self.start(&n),
            Act::Show(n) => {
                let path = self.manager.run_dir().join(format!("{n}-app.sock"));
                if let Ok(mut s) = halcyon_core::ipc::connect(&path) {
                    let _ = io::Write::write_all(&mut s, b"focus\n");
                } else {
                    self.say(format!("{n} runs without a window"), false);
                }
            }
            Act::Stop(n) => self.stop(&n),
            Act::StartAll => {
                let names: Vec<_> = self
                    .rows
                    .iter()
                    .filter(|r| !r.running)
                    .map(|r| r.name.clone())
                    .collect();
                names.iter().for_each(|n| self.start(n));
            }
            Act::StopAll => {
                let names: Vec<_> = self
                    .rows
                    .iter()
                    .filter(|r| r.running)
                    .map(|r| r.name.clone())
                    .collect();
                names.iter().for_each(|n| self.stop(n));
            }
            Act::Open(d) => self.dialog = Some(d),
            Act::Save(n, c) => {
                if let Err(e) = self.manager.save_config(&n, &c) {
                    self.say(e.to_string(), true);
                }
            }
            Act::Cancel => self.dialog = None,
            Act::Confirm => self.confirm(),
            Act::Install(id) => self.install(id),
            Act::CancelInstall => {
                if let Some((_, step, _, cancel)) = &mut self.installing {
                    cancel.store(true, Ordering::Relaxed);
                    *step = "Cancelling".into();
                }
            }
            Act::Recheck => self.checks = check::run(&self.manager),
        }
        self.refresh();
        self.redraw();
    }

    fn confirm(&mut self) {
        match self.dialog.take() {
            Some(Dialog::New { name, config }) => {
                match self.manager.create(&name, config.clone()) {
                    Ok(()) => self.selected = Some(name),
                    Err(e) => {
                        self.say(e.to_string(), true);
                        self.dialog = Some(Dialog::New { name, config });
                    }
                }
            }
            Some(Dialog::Clone { from, name }) => {
                let (f, n) = (from.clone(), name.clone());
                self.work(&from, Some(format!("{name} is ready")), move |m| {
                    m.clone_instance(&f, &n)
                });
            }
            Some(Dialog::Delete { name }) => match self.manager.delete(&name) {
                Ok(()) => self.say(format!("{name} is deleted"), false),
                Err(e) => self.say(e.to_string(), true),
            },
            Some(Dialog::Remove { id }) => match catalog::uninstall(&self.manager, &id) {
                Ok(()) => self.say(format!("{} is removed", image_title(&id)), false),
                Err(e) => self.say(e.to_string(), true),
            },
            None => {}
        }
    }

    fn new_dialog(&self) -> Dialog {
        let config = Config {
            image: self.images.first().cloned().unwrap_or_default(),
            ..Config::default()
        };
        let name = (1..)
            .map(|n| format!("android-{n}"))
            .find(|n| !self.manager.dir(n).exists())
            .unwrap_or_default();
        Dialog::New { name, config }
    }

    fn draw(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let Some(mut g) = self.gfx.take() else { return };
        let s = window.scale_factor() as f32;
        let (w, h) = (g.size.0 as f32, g.size.1 as f32);
        let mut act = None;
        let mut dialog = self.dialog.take();
        {
            let mut u = Ui {
                g: &mut g,
                i: &self.input,
                scale: s,
                enabled: dialog.is_none(),
            };
            let side = Rect::new(0.0, 0.0, 200.0 * s, h);
            self.sidebar(&mut u, side, &mut act);
            let body = Rect::new(side.w, 0.0, w - side.w, h);
            match self.tab {
                Tab::Instances => self.instances(&mut u, body, &mut act),
                Tab::Versions => self.versions(&mut u, body, &mut act),
                Tab::Setup => self.setup(&mut u, body, &mut act),
            }
            u.enabled = true;
            if let Some(d) = &mut dialog {
                self.dialog_box(&mut u, w, h, d, &mut act);
            }
            if let Some((text, error, _)) = &self.toast {
                let f = u.font(ui::BODY);
                let text = u.fit(text, ui::BODY, w - 80.0 * s);
                let tw = u.g.text_width(&text, f) + 36.0 * s;
                let r = Rect::new((w - tw) / 2.0, h - 60.0 * s, tw, 42.0 * s);
                u.g.fill(r, 10.0 * s, ui::HOVER);
                u.g.outline(
                    r,
                    10.0 * s,
                    1.0,
                    if *error { ui::DANGER } else { ui::ACCENT },
                );
                u.g.text_centered(r, &text, f, ui::TEXT);
            }
        }
        self.dialog = dialog;
        self.input.end_frame();
        window.pre_present_notify();
        if let Err(e) = g.present(ui::BG, None, self.shot.take().as_deref()) {
            eprintln!("could not save the window picture: {e}");
        }
        self.gfx = Some(g);
        if let Some(a) = act {
            self.apply(a);
        }
    }

    fn sidebar(&self, u: &mut Ui, r: Rect, act: &mut Option<Act>) {
        let s = u.scale;
        u.g.fill(r, 0.0, ui::PANEL);
        u.label(22.0 * s, 22.0 * s, "Halcyon", ui::TITLE, ui::TEXT);
        let problems = self.checks.iter().any(|c| c.ok == Some(false));
        let tabs = [
            ("Instances", Tab::Instances),
            ("Android versions", Tab::Versions),
            (
                if problems {
                    "Setup check !"
                } else {
                    "Setup check"
                },
                Tab::Setup,
            ),
        ];
        for (i, (label, tab)) in tabs.into_iter().enumerate() {
            let b = Rect::new(
                10.0 * s,
                (76.0 + 44.0 * i as f32) * s,
                r.w - 20.0 * s,
                38.0 * s,
            );
            let on = self.tab == tab;
            if on || u.hover(b) {
                u.g.fill(b, 8.0 * s, if on { ui::HOVER } else { ui::CARD });
            }
            u.label(
                b.x + 12.0 * s,
                b.y + 9.0 * s,
                label,
                ui::STRONG,
                if on { ui::TEXT } else { ui::DIM },
            );
            if u.clicked(b) {
                *act = Some(Act::Tab(tab));
            }
        }
        let running = self.rows.iter().filter(|r| r.running).count();
        let (_, free) = check::memory_mib();
        u.label(
            22.0 * s,
            r.h - 52.0 * s,
            &format!("{running} running"),
            ui::SMALL,
            ui::DIM,
        );
        u.label(
            22.0 * s,
            r.h - 32.0 * s,
            &format!("{:.1} GB memory free", free as f32 / 1024.0),
            ui::SMALL,
            ui::DIM,
        );
    }

    fn instances(&self, u: &mut Ui, r: Rect, act: &mut Option<Act>) {
        let s = u.scale;
        let detail_w = 300.0 * s;
        let list = Rect::new(r.x + 24.0 * s, 24.0 * s, r.w - detail_w - 48.0 * s, r.h);
        u.label(list.x, list.y, "Instances", ui::TITLE, ui::TEXT);
        let mut x = list.x + list.w - 80.0 * s;
        for (label, kind, on, make) in [
            ("New", Kind::Primary, !self.images.is_empty(), 0),
            (
                "Stop all",
                Kind::Normal,
                self.rows.iter().any(|r| r.running),
                1,
            ),
            (
                "Start all",
                Kind::Normal,
                self.rows.iter().filter(|r| !r.running).count() > 1,
                2,
            ),
        ] {
            if on
                && u.button(
                    Rect::new(x, list.y - 2.0 * s, 80.0 * s, 36.0 * s),
                    label,
                    kind,
                )
            {
                *act = Some(match make {
                    0 => Act::Open(self.new_dialog()),
                    1 => Act::StopAll,
                    _ => Act::StartAll,
                });
            }
            if on {
                x -= 88.0 * s;
            }
        }
        if self.rows.is_empty() {
            let (text, button) = if self.images.is_empty() {
                ("Install an Android version to begin.", "Android versions")
            } else {
                ("No instances yet.", "Create one")
            };
            let c = Rect::new(list.x, r.h * 0.4, list.w, 30.0 * s);
            let f = u.font(ui::BODY);
            u.g.text_centered(c, text, f, ui::DIM);
            let b = Rect::new(
                c.x + (c.w - 160.0 * s) / 2.0,
                c.y + 44.0 * s,
                160.0 * s,
                40.0 * s,
            );
            if u.button(b, button, Kind::Primary) {
                *act = Some(if self.images.is_empty() {
                    Act::Tab(Tab::Versions)
                } else {
                    Act::Open(self.new_dialog())
                });
            }
        }
        let top = 80.0 * s;
        let mut y = top - self.scroll * s;
        for row in &self.rows {
            let card = Rect::new(list.x, y, list.w, 76.0 * s);
            y += 86.0 * s;
            if card.y < top - 1.0 || card.y > r.h {
                continue;
            }
            let selected = self.selected.as_ref() == Some(&row.name);
            u.g.fill(
                card,
                12.0 * s,
                if selected || u.hover(card) {
                    ui::HOVER
                } else {
                    ui::CARD
                },
            );
            if selected {
                u.g.outline(card, 12.0 * s, 1.5 * s, ui::ACCENT);
            }
            let busy = self.busy.contains(&row.name);
            let starting = self.windows.contains_key(&row.name) && !row.running;
            let dot = Rect::new(card.x + 20.0 * s, card.y + 33.0 * s, 10.0 * s, 10.0 * s);
            let color = if busy || starting {
                ui::WARN
            } else if row.running {
                ui::ACCENT
            } else {
                rgb(0x4A5468)
            };
            u.g.fill(dot, 5.0 * s, color);
            let room = card.w - if row.running { 230.0 } else { 150.0 } * s;
            let name = u.fit(&row.name, ui::STRONG, room);
            u.label(
                card.x + 46.0 * s,
                card.y + 16.0 * s,
                &name,
                ui::STRONG,
                ui::TEXT,
            );
            let c = &row.config;
            let spec = format!(
                "{}  \u{b7}  {} \u{d7} {}  \u{b7}  {} cores  \u{b7}  {}",
                image_title(&c.image),
                c.width,
                c.height,
                c.cpus,
                memory_name(c.memory_mib)
            );
            let spec = u.fit(&spec, ui::SMALL, room);
            u.label(
                card.x + 46.0 * s,
                card.y + 41.0 * s,
                &spec,
                ui::SMALL,
                ui::DIM,
            );
            let b = Rect::new(
                card.x + card.w - 86.0 * s,
                card.y + 20.0 * s,
                70.0 * s,
                36.0 * s,
            );
            let mut used = false;
            if busy || starting {
                let f = u.font(ui::SMALL);
                u.g.text_centered(
                    b,
                    if busy {
                        "Working\u{2026}"
                    } else {
                        "Starting\u{2026}"
                    },
                    f,
                    ui::DIM,
                );
            } else if row.running {
                used |= u.hover(b);
                if u.button(b, "Stop", Kind::Danger) {
                    *act = Some(Act::Stop(row.name.clone()));
                }
                let open = Rect {
                    x: b.x - 76.0 * s,
                    ..b
                };
                used |= u.hover(open);
                if u.button(open, "Show", Kind::Quiet) {
                    *act = Some(Act::Show(row.name.clone()));
                }
            } else {
                used |= u.hover(b);
                if u.button(b, "Start", Kind::Primary) {
                    *act = Some(Act::Start(row.name.clone()));
                }
            }
            if !used && u.clicked(card) {
                *act = Some(Act::Select(row.name.clone()));
            }
        }
        if let Some(row) = self
            .rows
            .iter()
            .find(|r| self.selected.as_ref() == Some(&r.name))
        {
            let d = Rect::new(r.x + r.w - detail_w, 0.0, detail_w, r.h);
            self.details(u, d, row, act);
        }
    }

    fn details(&self, u: &mut Ui, r: Rect, row: &Row, act: &mut Option<Act>) {
        let s = u.scale;
        u.g.fill(r, 0.0, rgb(0x131720));
        let (x, w) = (r.x + 20.0 * s, r.w - 40.0 * s);
        let name = u.fit(&row.name, ui::TITLE, w);
        u.label(x, 24.0 * s, &name, ui::TITLE, ui::TEXT);
        let mut c = row.config.clone();
        let y = settings(u, x, 66.0 * s, w, &mut c);
        if c != row.config {
            *act = Some(Act::Save(row.name.clone(), c));
        }
        let note = if row.running {
            "Changes apply at the next start."
        } else {
            "Disk size is fixed after creation."
        };
        u.label(x, y + 6.0 * s, note, ui::SMALL, ui::DIM);
        let b = Rect::new(x, r.h - 58.0 * s, (w - 10.0 * s) / 2.0, 38.0 * s);
        if row.running || self.busy.contains(&row.name) {
            return;
        }
        if u.button(b, "Clone", Kind::Normal) {
            let name = (2..)
                .map(|n| format!("{}-{n}", row.name.chars().take(28).collect::<String>()))
                .find(|n| !self.manager.dir(n).exists())
                .unwrap_or_default();
            *act = Some(Act::Open(Dialog::Clone {
                from: row.name.clone(),
                name,
            }));
        }
        if u.button(
            Rect {
                x: b.x + b.w + 10.0 * s,
                ..b
            },
            "Delete",
            Kind::Danger,
        ) {
            *act = Some(Act::Open(Dialog::Delete {
                name: row.name.clone(),
            }));
        }
    }

    fn versions(&self, u: &mut Ui, r: Rect, act: &mut Option<Act>) {
        let s = u.scale;
        let (x, w) = (r.x + 24.0 * s, r.w - 48.0 * s);
        u.label(x, 24.0 * s, "Android versions", ui::TITLE, ui::TEXT);
        u.label(
            x,
            60.0 * s,
            "Downloaded from Google's Android build server when you choose to.",
            ui::SMALL,
            ui::DIM,
        );
        let mut y = 96.0 * s;
        let tools = catalog::tools_installed(&self.manager);
        let extra = self.images.iter().filter(|i| catalog::version(i).is_none());
        let known = catalog::available().map(|v| {
            let mut size = v.image.size;
            if !tools {
                size += catalog::TOOLS.size;
            }
            (
                v.id,
                v.title,
                format!("{}  Download: {:.1} GB", v.note, size as f64 / 1e9),
            )
        });
        for (id, title, note) in
            known.chain(extra.map(|i| (i.as_str(), i.as_str(), "Imported from this PC".to_owned())))
        {
            let card = Rect::new(x, y, w, 76.0 * s);
            y += 86.0 * s;
            u.g.fill(card, 12.0 * s, ui::CARD);
            u.label(
                card.x + 20.0 * s,
                card.y + 16.0 * s,
                title,
                ui::STRONG,
                ui::TEXT,
            );
            let installed = self.images.iter().any(|i| i == id) && tools;
            let b = Rect::new(
                card.x + card.w - 116.0 * s,
                card.y + 20.0 * s,
                100.0 * s,
                36.0 * s,
            );
            let now = self.installing.as_ref().filter(|i| i.0 == id);
            let line = match now {
                Some((_, step, percent, _)) if *percent > 0 => format!("{step}  {percent}%"),
                Some((_, step, ..)) => step.clone(),
                None if installed => "Installed".to_owned(),
                None => note,
            };
            u.label(
                card.x + 20.0 * s,
                card.y + 41.0 * s,
                &line,
                ui::SMALL,
                if installed { ui::ACCENT } else { ui::DIM },
            );
            if let Some((_, _, percent, _)) = now {
                let bar = Rect::new(
                    card.x + 20.0 * s,
                    card.y + 66.0 * s,
                    card.w - 160.0 * s,
                    4.0 * s,
                );
                u.g.fill(bar, 2.0 * s, ui::PANEL);
                u.g.fill(
                    Rect {
                        w: bar.w * *percent as f32 / 100.0,
                        ..bar
                    },
                    2.0 * s,
                    ui::ACCENT,
                );
                if u.button(b, "Cancel", Kind::Normal) {
                    *act = Some(Act::CancelInstall);
                }
            } else if installed {
                if u.button(b, "Remove", Kind::Quiet) {
                    *act = Some(Act::Open(Dialog::Remove { id: id.to_owned() }));
                }
            } else if self.installing.is_none() && u.button(b, "Install", Kind::Primary) {
                *act = Some(Act::Install(id.to_owned()));
            }
        }
        u.label(
            x,
            y + 8.0 * s,
            "To use a zip you already have: halcyon import-android <name> <file.zip>",
            ui::SMALL,
            ui::DIM,
        );
    }

    fn setup(&self, u: &mut Ui, r: Rect, act: &mut Option<Act>) {
        let s = u.scale;
        let (x, w) = (r.x + 24.0 * s, r.w - 48.0 * s);
        u.label(x, 24.0 * s, "Setup check", ui::TITLE, ui::TEXT);
        if u.button(
            Rect::new(x + w - 110.0 * s, 22.0 * s, 110.0 * s, 36.0 * s),
            "Check again",
            Kind::Normal,
        ) {
            *act = Some(Act::Recheck);
        }
        for (i, c) in self.checks.iter().enumerate() {
            let card = Rect::new(x, (80.0 + 66.0 * i as f32) * s, w, 58.0 * s);
            u.g.fill(card, 12.0 * s, ui::CARD);
            let (color, state) = match c.ok {
                Some(true) => (ui::ACCENT, "Good"),
                Some(false) => (ui::DANGER, "Problem"),
                None => (ui::WARN, "Limited"),
            };
            u.label(
                card.x + 20.0 * s,
                card.y + 10.0 * s,
                c.name,
                ui::STRONG,
                ui::TEXT,
            );
            let detail = u.fit(&c.detail, ui::SMALL, w - 130.0 * s);
            u.label(
                card.x + 20.0 * s,
                card.y + 32.0 * s,
                &detail,
                ui::SMALL,
                ui::DIM,
            );
            let f = u.font(ui::STRONG);
            u.g.text_centered(
                Rect::new(card.x + w - 100.0 * s, card.y, 90.0 * s, card.h),
                state,
                f,
                color,
            );
        }
    }

    fn dialog_box(&self, u: &mut Ui, w: f32, h: f32, d: &mut Dialog, act: &mut Option<Act>) {
        let s = u.scale;
        u.g.fill(Rect::new(0.0, 0.0, w, h), 0.0, rgba(0x05070B, 0.62));
        let height = if matches!(d, Dialog::New { .. }) {
            560.0
        } else {
            220.0
        };
        let r = Rect::new(
            (w - 420.0 * s) / 2.0,
            ((h - height * s) / 2.0).max(8.0),
            420.0 * s,
            height * s,
        );
        u.g.fill(r, 16.0 * s, ui::CARD);
        let (x, inner) = (r.x + 24.0 * s, r.w - 48.0 * s);
        let field = Rect::new(x, r.y + 62.0 * s, inner, 42.0 * s);
        let (title, confirm, kind) = match d {
            Dialog::New { .. } => ("New instance".to_owned(), "Create", Kind::Primary),
            Dialog::Clone { from, .. } => (format!("Clone {from}"), "Clone", Kind::Primary),
            Dialog::Delete { name } => (format!("Delete {name}?"), "Delete", Kind::Danger),
            Dialog::Remove { id } => (
                format!("Remove {}?", image_title(id)),
                "Remove",
                Kind::Danger,
            ),
        };
        let title = u.fit(&title, ui::TITLE, inner);
        u.label(x, r.y + 20.0 * s, &title, ui::TITLE, ui::TEXT);
        let mut valid = true;
        match d {
            Dialog::New { name, config } => {
                u.text_field(field, name, "Name");
                valid = valid_name(name) && !self.manager.dir(name).exists();
                let y = field.y + field.h + 10.0 * s;
                let row = |i: f32| {
                    Rect::new(x + 130.0 * s, y + 42.0 * i * s, inner - 130.0 * s, 34.0 * s)
                };
                u.label(x, row(0.0).y + 7.0 * s, "Android", ui::BODY, ui::DIM);
                let dir = u.stepper(row(0.0), &image_title(&config.image));
                if dir != 0 && !self.images.is_empty() {
                    let at = self
                        .images
                        .iter()
                        .position(|i| *i == config.image)
                        .unwrap_or(0) as i32;
                    config.image = self.images
                        [(at + dir).rem_euclid(self.images.len() as i32) as usize]
                        .clone();
                }
                u.label(x, row(1.0).y + 7.0 * s, "Disk", ui::BODY, ui::DIM);
                let dir = u.stepper(row(1.0), &format!("{} GB", config.disk_gib));
                if dir != 0 {
                    config.disk_gib = step(&DISKS, config.disk_gib, dir);
                }
                settings(u, x, y + 84.0 * s, inner, config);
            }
            Dialog::Clone { name, .. } => {
                u.text_field(field, name, "Name of the copy");
                valid = valid_name(name) && !self.manager.dir(name).exists();
            }
            Dialog::Delete { .. } => {
                u.label(
                    x,
                    r.y + 70.0 * s,
                    "Its apps, files and settings are erased.",
                    ui::BODY,
                    ui::DIM,
                );
                u.label(
                    x,
                    r.y + 94.0 * s,
                    "This cannot be undone.",
                    ui::BODY,
                    ui::DIM,
                );
            }
            Dialog::Remove { .. } => {
                u.label(
                    x,
                    r.y + 70.0 * s,
                    "You can download it again later.",
                    ui::BODY,
                    ui::DIM,
                );
            }
        }
        let b = Rect::new(
            r.x + r.w - 134.0 * s,
            r.y + r.h - 60.0 * s,
            110.0 * s,
            40.0 * s,
        );
        let cancel = Rect {
            x: b.x - 120.0 * s,
            ..b
        };
        if u.button(cancel, "Cancel", Kind::Quiet) {
            *act = Some(Act::Cancel);
        }
        if valid {
            let enter = u.i.enter && kind != Kind::Danger;
            if u.button(b, confirm, kind) || enter {
                *act = Some(Act::Confirm);
            }
        } else {
            let f = u.font(ui::SMALL);
            u.g.text_centered(b, "Choose another name", f, ui::WARN);
        }
    }
}

/// Settings shared by the details pane and the new instance dialog. Returns the y position below them.
fn settings(u: &mut Ui, x: f32, mut y: f32, w: f32, c: &mut Config) -> f32 {
    let s = u.scale;
    let label_w = 90.0 * s;
    let max_cpus = std::thread::available_parallelism().map_or(4, |n| n.get() as u32);
    let mut row = |u: &mut Ui, label: &str, value: &str| {
        u.label(x, y + 7.0 * s, label, ui::BODY, ui::DIM);
        let d = u.stepper(Rect::new(x + label_w, y, w - label_w, 34.0 * s), value);
        y += 42.0 * s;
        d
    };
    let d = row(u, "Processor", &format!("{} cores", c.cpus));
    c.cpus = c.cpus.saturating_add_signed(d).clamp(1, max_cpus.max(1));
    let d = row(u, "Memory", &memory_name(c.memory_mib));
    if d != 0 {
        c.memory_mib = step(&MEMORY, c.memory_mib, d);
    }
    let d = row(u, "Screen", &format!("{} \u{d7} {}", c.width, c.height));
    if d != 0 {
        step_screen(c, d);
    }
    let d = row(u, "Density", &format!("{} dpi", c.dpi));
    c.dpi = c.dpi.saturating_add_signed(d * 20).clamp(120, 640);
    let d = row(u, "Speed limit", &format!("{} FPS", c.fps));
    if d != 0 {
        c.fps = step(&RATES, c.fps, d);
    }
    for (label, v) in [
        ("Internet", &mut c.network),
        ("Sound", &mut c.audio),
        ("Shared clipboard", &mut c.clipboard),
        ("Eco in background", &mut c.eco),
        ("GPU graphics", &mut c.gpu),
        ("Lean Android", &mut c.lean),
    ] {
        // QEMU always draws in software.
        if label == "GPU graphics" && halcyon_vm::uses_qemu() {
            continue;
        }
        u.label(x, y + 6.0 * s, label, ui::BODY, ui::DIM);
        if u.toggle(Rect::new(x, y, w, 32.0 * s), *v) {
            *v = !*v;
        }
        y += 36.0 * s;
    }
    y
}

impl ApplicationHandler<Event> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = crate::gfx::window_attributes()
            .with_title("Halcyon")
            .with_inner_size(LogicalSize::new(1040.0, 660.0))
            .with_min_inner_size(LogicalSize::new(860.0, 640.0));
        let made = el
            .create_window(attrs)
            .map_err(|e| e.to_string())
            .and_then(|w| {
                let w = Arc::new(w);
                Gfx::new(w.clone()).map(|g| (w, g))
            });
        match made {
            Ok((w, g)) => {
                (self.window, self.gfx) = (Some(w), Some(g));
                self.redraw();
            }
            Err(e) => {
                eprintln!("halcyon: {e}");
                el.exit();
            }
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, event: Event) {
        match event {
            Event::Toast(t, error) => self.say(t, error),
            Event::Finished(n) => {
                if let Some(i) = self.busy.iter().position(|b| *b == n) {
                    self.busy.remove(i);
                }
                self.refresh();
            }
            Event::Progress(id, step, percent) => {
                if let Some(i) = &mut self.installing
                    && i.0 == id
                    && !i.3.load(Ordering::Relaxed)
                {
                    (i.1, i.2) = (step, percent);
                }
            }
            Event::InstallDone(id, r) => {
                self.installing = None;
                self.refresh();
                match r {
                    Ok(()) => self.say(format!("{} is ready", image_title(&id)), false),
                    Err(e) => self.say(e, true),
                }
            }
            Event::Command(line, mut s) => {
                if let Some(path) = line.strip_prefix("shot ") {
                    self.shot = Some(path.into());
                }
                let _ = io::Write::write_all(&mut s, b"ok\n");
            }
        }
        self.redraw();
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            // Running instances have their own windows and keep running.
            WindowEvent::CloseRequested => el.exit(),
            WindowEvent::Resized(size) => {
                if let Some(g) = &mut self.gfx {
                    g.resize(size.width, size.height);
                }
                self.redraw();
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::CursorMoved { position, .. } => {
                self.input.pointer = (position.x as f32, position.y as f32);
                self.redraw();
            }
            WindowEvent::MouseInput {
                state,
                button: MouseButton::Left,
                ..
            } => {
                self.input.down = state == ElementState::Pressed;
                if self.input.down {
                    (self.input.pressed, self.input.origin) = (true, self.input.pointer);
                } else {
                    self.input.released = true;
                }
                self.redraw();
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                let most = (self.rows.len() as f32 - 4.0).max(0.0) * 86.0;
                self.scroll = (self.scroll - lines.signum() * 86.0).clamp(0.0, most);
                self.redraw();
            }
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key {
                    Key::Named(NamedKey::Backspace) => self.input.backspace = true,
                    Key::Named(NamedKey::Enter) => self.input.enter = true,
                    Key::Named(NamedKey::Escape) => self.dialog = None,
                    _ => {
                        if let Some(t) = &event.text {
                            self.input.typed.push_str(t);
                        }
                    }
                }
                self.redraw();
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if self.refreshed.elapsed() >= REFRESH {
            self.reap();
            if self.refresh() {
                self.redraw();
            }
        }
        if self.toast.as_ref().is_some_and(|t| t.2.elapsed() > TOAST) {
            self.toast = None;
            self.redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + REFRESH));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_stay_in_range() {
        assert_eq!(step(&RATES, 60, 1), 90);
        assert_eq!(step(&RATES, 240, 1), 240);
        assert_eq!(step(&MEMORY, 2500, -1), 2048);
        let mut c = Config {
            width: 999,
            height: 999,
            ..Config::default()
        };
        step_screen(&mut c, 1);
        assert_eq!((c.width, c.height), (720, 1280));
        step_screen(&mut c, -1);
        assert_eq!((c.width, c.height), (2560, 1440));
    }
}

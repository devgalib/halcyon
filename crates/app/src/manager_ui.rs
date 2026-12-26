//! Main window: instances, their settings, Android versions and the setup check.
use crate::gfx::{Gfx, Rect, rgb, rgba};
use crate::icons;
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
/// Name, width, height, density.
const SCREENS: [(&str, u32, u32, u32); 8] = [
    ("Phone", 1080, 2400, 420),
    ("Phone, light", 720, 1600, 280),
    ("Phone, 16:9", 1080, 1920, 420),
    ("Tablet", 1600, 2560, 320),
    ("Wide HD", 1280, 720, 240),
    ("Wide HD+", 1600, 900, 240),
    ("Wide Full HD", 1920, 1080, 280),
    ("Wide QHD", 2560, 1440, 360),
];
/// Size of a phone in the gallery, and the space between two.
const CARD: (f32, f32, f32) = (212.0, 372.0, 18.0);
const SIDE: f32 = 224.0;
const DETAIL: f32 = 336.0;
const RATES: [u32; 7] = [30, 45, 60, 90, 120, 144, 240];
const MEMORY: [u32; 8] = [1536, 2048, 3072, 4096, 6144, 8192, 12288, 16384];
const DISKS: [u32; 6] = [8, 16, 32, 64, 128, 256];

pub enum Event {
    Toast(String, bool),
    Progress(String, String, u32),
    InstallDone(String, Result<(), String>),
    Chosen(PathBuf),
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
    StopAll,
    Open(Dialog),
    Save(String, Config),
    Confirm,
    Cancel,
    Install(String),
    ChooseImage,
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
        .position(|s| (s.1, s.2) == (c.width, c.height));
    let n = SCREENS.len() as i32;
    let s = SCREENS[at.map_or(0, |i| (i as i32 + dir).rem_euclid(n)) as usize];
    (c.width, c.height, c.dpi) = (s.1, s.2, s.3);
}

fn screen_name(c: &Config) -> String {
    SCREENS
        .iter()
        .find(|s| (s.1, s.2) == (c.width, c.height))
        .map_or_else(
            || format!("{} \u{d7} {}", c.width, c.height),
            |s| s.0.to_owned(),
        )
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
        self.long_job(id, catalog::install);
    }

    /// Lets the user pick an Android image zip without blocking the window.
    fn choose_image(&self) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let _ = match crate::pick::zip("Choose an Android image") {
                Ok(Some(path)) => proxy.send_event(Event::Chosen(path)),
                Ok(None) => Ok(()),
                Err(e) => proxy.send_event(Event::Toast(e.to_string(), true)),
            };
        });
    }

    fn add_image(&mut self, zip: PathBuf) {
        if self.installing.is_some() {
            self.say("Wait until the other version is ready", true);
            return;
        }
        let id = (1..)
            .map(|n| match n {
                1 => "my-android".to_owned(),
                n => format!("my-android-{n}"),
            })
            .find(|id| !self.images.contains(id))
            .unwrap_or_default();
        self.long_job(id, move |m, id, progress| {
            catalog::import(m, id, &zip, progress)
        });
    }

    fn long_job(
        &mut self,
        id: String,
        job: impl FnOnce(&Manager, &str, &mut catalog::Progress) -> io::Result<()> + Send + 'static,
    ) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.installing = Some((id.clone(), "Starting".into(), 0, cancel.clone()));
        let (m, proxy) = (self.manager.clone(), self.proxy.clone());
        std::thread::spawn(move || {
            let mut last = (String::new(), u32::MAX);
            let r = job(&m, &id, &mut |step, percent| {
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
            Act::ChooseImage => self.choose_image(),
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
            // The catalog lists the newest version first.
            image: catalog::available()
                .map(|v| v.id.to_owned())
                .find(|id| self.images.contains(id))
                .or_else(|| self.images.first().cloned())
                .unwrap_or_default(),
            ..Config::default()
        };
        let name = (1..)
            .map(|n| format!("phone-{n}"))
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
            let side = Rect::new(0.0, 0.0, SIDE * s, h);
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
                u.g.shadow(r, 21.0 * s, 18.0 * s, rgba(0, 0.55));
                u.g.fill(r, 21.0 * s, ui::HOVER);
                u.g.outline(
                    r,
                    21.0 * s,
                    1.0,
                    if *error { ui::DANGER } else { ui::ACCENT },
                );
                u.g.text_centered(r, &text, f, ui::TEXT);
            }
        }
        self.dialog = dialog;
        self.input.end_frame();
        window.pre_present_notify();
        if let Err(e) = g.present(ui::BG, self.shot.take().as_deref()) {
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
        u.g.fill(Rect::new(r.w - 1.0, 0.0, 1.0, r.h), 0.0, ui::LINE);
        let logo = Rect::new(20.0 * s, 24.0 * s, 38.0 * s, 38.0 * s);
        u.g.gradient(logo, 12.0 * s, ui::ACCENT, ui::ACCENT_2);
        u.g.icon(logo, icons::SMARTPHONE, 22.0 * s, ui::ON_ACCENT);
        u.label(70.0 * s, 31.0 * s, "Halcyon", ui::HEAD, ui::TEXT);
        let problems = self.checks.iter().any(|c| c.ok == Some(false));
        let tabs = [
            (icons::SMARTPHONE, "My phones", Tab::Instances),
            (icons::ANDROID, "Android versions", Tab::Versions),
            (icons::VERIFIED_USER, "PC check", Tab::Setup),
        ];
        for (i, (icon, label, tab)) in tabs.into_iter().enumerate() {
            let b = Rect::new(
                12.0 * s,
                (92.0 + 50.0 * i as f32) * s,
                r.w - 24.0 * s,
                44.0 * s,
            );
            let on = self.tab == tab;
            if on || u.hover(b) {
                u.g.fill(b, 14.0 * s, if on { ui::HOVER } else { ui::CARD });
            }
            u.g.icon(
                Rect::new(b.x + 8.0 * s, b.y, 32.0 * s, b.h),
                icon,
                21.0 * s,
                if on { ui::ACCENT } else { ui::DIM },
            );
            u.label(
                b.x + 48.0 * s,
                b.y + 12.0 * s,
                label,
                ui::STRONG,
                if on { ui::TEXT } else { ui::DIM },
            );
            if tab == Tab::Setup && problems {
                let dot = Rect::new(b.x + b.w - 20.0 * s, b.y + 18.0 * s, 8.0 * s, 8.0 * s);
                u.g.fill(dot, dot.h, ui::DANGER);
            }
            if u.clicked(b) {
                *act = Some(Act::Tab(tab));
            }
        }
        let running = self.rows.iter().filter(|r| r.running).count();
        let (all, free) = check::memory_mib();
        let card = Rect::new(12.0 * s, r.h - 102.0 * s, r.w - 24.0 * s, 88.0 * s);
        u.g.fill(card, 16.0 * s, ui::CARD);
        let x = card.x + 16.0 * s;
        let text = match running {
            0 => "Nothing running".to_owned(),
            1 => "1 phone running".to_owned(),
            n => format!("{n} phones running"),
        };
        u.label(x, card.y + 13.0 * s, &text, ui::SMALL, ui::TEXT);
        u.label(
            x,
            card.y + 35.0 * s,
            &format!("{:.1} GB memory free", free as f32 / 1024.0),
            ui::SMALL,
            ui::DIM,
        );
        let used = 1.0 - free as f32 / all.max(1) as f32;
        let bar = Rect::new(x, card.y + 65.0 * s, card.w - 32.0 * s, 5.0 * s);
        u.progress(bar, used);
    }

    fn instances(&self, u: &mut Ui, r: Rect, act: &mut Option<Act>) {
        let s = u.scale;
        let detail_w = if self.rows.is_empty() {
            0.0
        } else {
            DETAIL * s
        };
        let list = Rect::new(r.x + 28.0 * s, 26.0 * s, r.w - detail_w - 56.0 * s, r.h);
        if self.rows.is_empty() {
            self.welcome(u, r, act);
            return;
        }
        let top = 86.0 * s;
        let (cw, ch, gap) = (CARD.0 * s, CARD.1 * s, CARD.2 * s);
        let columns = self.columns(r.w, s);
        for (i, row) in self.rows.iter().enumerate() {
            let card = Rect::new(
                list.x + (i % columns) as f32 * (cw + gap),
                top + (i / columns) as f32 * (ch + gap) - self.scroll * s,
                cw,
                ch,
            );
            if card.y + card.h > 0.0 && card.y < r.h {
                self.phone(u, card, row, act);
            }
        }
        // The title stays while the phones scroll under it.
        u.g.fill(Rect::new(r.x, 0.0, r.w - detail_w, 76.0 * s), 0.0, ui::BG);
        u.label(list.x, list.y, "My phones", ui::TITLE, ui::TEXT);
        let mut x = list.x + list.w;
        for (label, w, kind, on, make) in [
            (
                "New phone",
                116.0,
                Kind::Primary,
                !self.images.is_empty(),
                0,
            ),
            (
                "Stop all",
                88.0,
                Kind::Normal,
                self.rows.iter().filter(|r| r.running).count() > 1,
                1,
            ),
        ] {
            if !on {
                continue;
            }
            x -= w * s;
            if u.button(Rect::new(x, list.y, w * s, 38.0 * s), label, kind) {
                *act = Some(if make == 0 {
                    Act::Open(self.new_dialog())
                } else {
                    Act::StopAll
                });
            }
            x -= 10.0 * s;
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

    /// How many phones fit side by side in a page this wide.
    fn columns(&self, page: f32, s: f32) -> usize {
        let room = page - (DETAIL + 56.0) * s;
        (((room / s + CARD.2) / (CARD.0 + CARD.2)) as usize).max(1)
    }

    fn welcome(&self, u: &mut Ui, r: Rect, act: &mut Option<Act>) {
        let s = u.scale;
        let missing = self.images.is_empty();
        let logo = Rect::new(r.x + (r.w - 96.0 * s) / 2.0, r.h * 0.28, 96.0 * s, 96.0 * s);
        u.g.shadow(logo, 30.0 * s, 50.0 * s, rgba(0x5B8CFF, 0.35));
        u.g.gradient(logo, 30.0 * s, ui::ACCENT, ui::ACCENT_2);
        u.g.icon(logo, icons::ANDROID, 56.0 * s, ui::ON_ACCENT);
        let mut line = Rect::new(r.x, logo.y + 124.0 * s, r.w, 34.0 * s);
        let f = u.font(ui::TITLE);
        u.g.text_centered(line, "Your first Android phone", f, ui::TEXT);
        line.y += 40.0 * s;
        let text = if missing {
            "Choose an Android version to download. It takes a few minutes."
        } else {
            "Everything is installed. Create a phone and start it."
        };
        let f = u.font(ui::BODY);
        u.g.text_centered(line, text, f, ui::DIM);
        let b = Rect::new(
            r.x + (r.w - 190.0 * s) / 2.0,
            line.y + 56.0 * s,
            190.0 * s,
            46.0 * s,
        );
        let label = if missing {
            "Choose version"
        } else {
            "Create a phone"
        };
        if u.button(b, label, Kind::Primary) {
            *act = Some(if missing {
                Act::Tab(Tab::Versions)
            } else {
                Act::Open(self.new_dialog())
            });
        }
    }

    /// One phone in the gallery: its last picture, name, state and main button.
    fn phone(&self, u: &mut Ui, card: Rect, row: &Row, act: &mut Option<Act>) {
        let s = u.scale;
        let selected = self.selected.as_ref() == Some(&row.name);
        let hot = u.hover(card);
        if selected {
            u.g.shadow(card, 24.0 * s, 22.0 * s, rgba(0x5B8CFF, 0.22));
        }
        u.g.fill(
            card,
            24.0 * s,
            if hot && !selected {
                rgb(0x1B2130)
            } else {
                ui::CARD
            },
        );
        if selected {
            u.g.outline(card, 24.0 * s, 1.5 * s, ui::ACCENT_2);
        }
        let c = &row.config;
        let (room_w, room_h) = (card.w - 44.0 * s, 232.0 * s);
        let k = (room_w / c.width as f32).min(room_h / c.height as f32);
        let (w, h) = (c.width as f32 * k, c.height as f32 * k);
        let pic = Rect::new(
            (card.x + (card.w - w) / 2.0).round(),
            (card.y + 18.0 * s + (room_h - h) / 2.0).round(),
            w.round(),
            h.round(),
        );
        let radius = w.min(h) * 0.1;
        let rim = |by: f32| Rect::new(pic.x - by, pic.y - by, pic.w + 2.0 * by, pic.h + 2.0 * by);
        u.g.shadow(rim(3.0 * s), radius, 16.0 * s, rgba(0, 0.5));
        u.g.gradient(rim(4.0 * s), radius + 4.0 * s, rgb(0x59637A), rgb(0x2A3040));
        u.g.fill(rim(3.0 * s), radius + 3.0 * s, rgb(0x05070B));
        let thumb = self.manager.dir(&row.name).join("thumb.png");
        if !u.g.picture(pic, radius, &thumb) {
            u.g.gradient(pic, radius, rgb(0x33206B), rgb(0x1A8C96));
            u.g.icon(pic, icons::ANDROID, 40.0 * s, rgba(0xFFFFFF, 0.85));
        }
        let busy = self.busy.contains(&row.name);
        let starting = self.windows.contains_key(&row.name) && !row.running;
        let (state, color) = if busy {
            ("Working\u{2026}", ui::WARN)
        } else if starting {
            ("Starting\u{2026}", ui::WARN)
        } else if row.running {
            ("Running", ui::ACCENT)
        } else {
            ("Off", ui::DIM)
        };
        if !row.running && !busy && !starting {
            u.g.fill(pic, radius, rgba(0x0B0E15, 0.35));
        }
        let x = card.x + 18.0 * s;
        let name = u.fit(&row.name, ui::STRONG, card.w - 36.0 * s);
        u.label(x, card.y + 266.0 * s, &name, ui::STRONG, ui::TEXT);
        let dot = Rect::new(x, card.y + 298.0 * s, 8.0 * s, 8.0 * s);
        u.g.fill(dot, dot.h, color);
        u.label(x + 15.0 * s, card.y + 293.0 * s, state, ui::SMALL, ui::DIM);
        let mut used = false;
        if !busy && !starting {
            let b = Rect::new(
                card.x + card.w - 58.0 * s,
                card.y + card.h - 58.0 * s,
                42.0 * s,
                42.0 * s,
            );
            let wide = Rect::new(
                card.x + 16.0 * s,
                b.y,
                card.w - if row.running { 84.0 } else { 32.0 } * s,
                42.0 * s,
            );
            if row.running {
                used |= u.hover(b) || u.hover(wide);
                if u.button(wide, "Open", Kind::Primary) {
                    *act = Some(Act::Show(row.name.clone()));
                }
                if u.button(b, "", Kind::Danger) {
                    *act = Some(Act::Stop(row.name.clone()));
                }
                u.g.icon(b, icons::STOP, 22.0 * s, ui::DANGER);
            } else {
                used |= u.hover(wide);
                let kind = if selected || hot {
                    Kind::Primary
                } else {
                    Kind::Normal
                };
                if u.button(wide, "Start", kind) {
                    *act = Some(Act::Start(row.name.clone()));
                }
            }
        }
        if !used && u.clicked(card) {
            *act = Some(Act::Select(row.name.clone()));
        }
    }

    fn details(&self, u: &mut Ui, r: Rect, row: &Row, act: &mut Option<Act>) {
        let s = u.scale;
        u.g.fill(r, 0.0, ui::PANEL);
        u.g.fill(Rect::new(r.x, 0.0, 1.0, r.h), 0.0, ui::LINE);
        let (x, w) = (r.x + 24.0 * s, r.w - 48.0 * s);
        let free = !row.running && !self.busy.contains(&row.name);
        let name = u.fit(&row.name, ui::HEAD, w - 90.0 * s);
        u.label(x, 30.0 * s, &name, ui::HEAD, ui::TEXT);
        u.label(
            x,
            58.0 * s,
            &image_title(&row.config.image),
            ui::SMALL,
            ui::DIM,
        );
        if free {
            let b = Rect::new(x + w - 40.0 * s, 30.0 * s, 40.0 * s, 40.0 * s);
            if u.icon_button(b, icons::DELETE, false) {
                *act = Some(Act::Open(Dialog::Delete {
                    name: row.name.clone(),
                }));
            }
            let b = Rect {
                x: b.x - 44.0 * s,
                ..b
            };
            if u.icon_button(b, icons::CONTENT_COPY, false) {
                let name = (2..)
                    .map(|n| format!("{}-{n}", row.name.chars().take(28).collect::<String>()))
                    .find(|n| !self.manager.dir(n).exists())
                    .unwrap_or_default();
                *act = Some(Act::Open(Dialog::Clone {
                    from: row.name.clone(),
                    name,
                }));
            }
        }
        let mut c = row.config.clone();
        let y = settings(u, x, 98.0 * s, w, &mut c);
        if c != row.config {
            *act = Some(Act::Save(row.name.clone(), c));
        }
        if row.running {
            u.label(
                x,
                y + 8.0 * s,
                "Changes apply at the next start.",
                ui::SMALL,
                ui::WARN,
            );
        }
    }

    fn versions(&self, u: &mut Ui, r: Rect, act: &mut Option<Act>) {
        let s = u.scale;
        let (x, w) = (r.x + 28.0 * s, (r.w - 56.0 * s).min(860.0 * s));
        u.label(x, 26.0 * s, "Android versions", ui::TITLE, ui::TEXT);
        u.label(
            x,
            66.0 * s,
            "Downloaded from Google's Android build server when you choose to.",
            ui::SMALL,
            ui::DIM,
        );
        let mut y = 106.0 * s;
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
        for (id, title, note) in known.chain(extra.map(|i| {
            let note = match catalog::like(&self.manager, i) {
                Some(base) => format!("Added from this PC, combined with {}", image_title(&base)),
                None => "Added from this PC".to_owned(),
            };
            (i.as_str(), i.as_str(), note)
        })) {
            let card = Rect::new(x, y, w, 92.0 * s);
            y += 106.0 * s;
            u.g.fill(card, 20.0 * s, ui::CARD);
            let badge = Rect::new(card.x + 20.0 * s, card.y + 22.0 * s, 48.0 * s, 48.0 * s);
            u.g.gradient(badge, 15.0 * s, ui::ACCENT, ui::ACCENT_2);
            u.g.icon(badge, icons::ANDROID, 28.0 * s, ui::ON_ACCENT);
            u.label(
                card.x + 86.0 * s,
                card.y + 22.0 * s,
                title,
                ui::STRONG,
                ui::TEXT,
            );
            let installed = self.images.iter().any(|i| i == id) && tools;
            let b = Rect::new(
                card.x + card.w - 124.0 * s,
                card.y + 26.0 * s,
                100.0 * s,
                40.0 * s,
            );
            let now = self.installing.as_ref().filter(|i| i.0 == id);
            let line = match now {
                Some((_, step, percent, _)) if *percent > 0 => format!("{step}  {percent}%"),
                Some((_, step, ..)) => step.clone(),
                None if installed && catalog::version(id).is_some() => "Installed".to_owned(),
                None => note,
            };
            u.label(
                card.x + 86.0 * s,
                card.y + 48.0 * s,
                &line,
                ui::SMALL,
                if installed { ui::ACCENT } else { ui::DIM },
            );
            if let Some((_, _, percent, _)) = now {
                let bar = Rect::new(
                    card.x + 86.0 * s,
                    card.y + 74.0 * s,
                    card.w - 230.0 * s,
                    5.0 * s,
                );
                u.progress(bar, *percent as f32 / 100.0);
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
        // An image being added has no row of its own yet.
        let now = self
            .installing
            .as_ref()
            .filter(|i| catalog::version(&i.0).is_none());
        let card = Rect::new(x, y, w, 92.0 * s);
        u.g.outline(card, 20.0 * s, 1.0, ui::LINE);
        let (tx, text_w) = (card.x + 86.0 * s, card.w - 250.0 * s);
        let badge = Rect::new(card.x + 20.0 * s, card.y + 22.0 * s, 48.0 * s, 48.0 * s);
        u.g.icon(badge, icons::ANDROID, 28.0 * s, ui::DIM);
        let title = "Use your own Android image";
        u.label(tx, card.y + 22.0 * s, title, ui::STRONG, ui::TEXT);
        let line = match now {
            Some((_, step, percent, _)) => format!("{step}  {percent}%"),
            None => "A system image (GSI) for x86_64 as a zip. Its own terms of use apply.".into(),
        };
        let line = u.fit(&line, ui::SMALL, text_w);
        u.label(tx, card.y + 48.0 * s, &line, ui::SMALL, ui::DIM);
        let b = Rect::new(
            card.x + card.w - 144.0 * s,
            card.y + 26.0 * s,
            120.0 * s,
            40.0 * s,
        );
        if let Some((_, _, percent, _)) = now {
            let bar = Rect::new(tx, card.y + 74.0 * s, text_w, 5.0 * s);
            u.progress(bar, *percent as f32 / 100.0);
            if u.button(b, "Cancel", Kind::Normal) {
                *act = Some(Act::CancelInstall);
            }
        } else if self.installing.is_none() && u.button(b, "Choose file", Kind::Normal) {
            *act = Some(Act::ChooseImage);
        }
    }

    fn setup(&self, u: &mut Ui, r: Rect, act: &mut Option<Act>) {
        let s = u.scale;
        let (x, w) = (r.x + 28.0 * s, (r.w - 56.0 * s).min(860.0 * s));
        u.label(x, 26.0 * s, "PC check", ui::TITLE, ui::TEXT);
        if u.button(
            Rect::new(x + w - 120.0 * s, 26.0 * s, 120.0 * s, 38.0 * s),
            "Check again",
            Kind::Normal,
        ) {
            *act = Some(Act::Recheck);
        }
        for (i, c) in self.checks.iter().enumerate() {
            let card = Rect::new(x, (88.0 + 72.0 * i as f32) * s, w, 64.0 * s);
            u.g.fill(card, 18.0 * s, ui::CARD);
            let (color, icon) = match c.ok {
                Some(true) => (ui::ACCENT, icons::CHECK_CIRCLE),
                Some(false) => (ui::DANGER, icons::ERROR),
                None => (ui::WARN, icons::WARNING),
            };
            u.label(
                card.x + 62.0 * s,
                card.y + 12.0 * s,
                c.name,
                ui::STRONG,
                ui::TEXT,
            );
            let detail = u.fit(&c.detail, ui::SMALL, w - 84.0 * s);
            u.label(
                card.x + 62.0 * s,
                card.y + 35.0 * s,
                &detail,
                ui::SMALL,
                ui::DIM,
            );
            let place = Rect::new(card.x + 8.0 * s, card.y, 52.0 * s, card.h);
            u.g.icon(place, icon, 26.0 * s, color);
        }
    }

    fn dialog_box(&self, u: &mut Ui, w: f32, h: f32, d: &mut Dialog, act: &mut Option<Act>) {
        let s = u.scale;
        u.g.fill(Rect::new(0.0, 0.0, w, h), 0.0, rgba(0x05070B, 0.62));
        let height = if matches!(d, Dialog::New { .. }) {
            446.0
        } else {
            220.0
        };
        let r = Rect::new(
            (w - 460.0 * s) / 2.0,
            ((h - height * s) / 2.0).max(8.0),
            460.0 * s,
            height * s,
        );
        u.g.shadow(r, 28.0 * s, 40.0 * s, rgba(0, 0.6));
        u.g.fill(r, 28.0 * s, ui::PANEL);
        u.g.outline(r, 28.0 * s, 1.0, ui::LINE);
        let (x, inner) = (r.x + 24.0 * s, r.w - 48.0 * s);
        let field = Rect::new(x, r.y + 62.0 * s, inner, 42.0 * s);
        let (title, confirm, kind) = match d {
            Dialog::New { .. } => ("New phone".to_owned(), "Create", Kind::Primary),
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
                    // Drawing without the GPU is slow, so give it fewer pixels.
                    let gpu = catalog::hardware(&self.manager, &config.image).is_none_or(|v| v.gpu);
                    let s = SCREENS[usize::from(!gpu)];
                    (config.width, config.height, config.dpi) = (s.1, s.2, s.3);
                }
                u.label(x, row(1.0).y + 7.0 * s, "Disk", ui::BODY, ui::DIM);
                let dir = u.stepper(row(1.0), &format!("{} GB", config.disk_gib));
                if dir != 0 {
                    config.disk_gib = step(&DISKS, config.disk_gib, dir);
                }
                u.label(x, row(2.0).y + 7.0 * s, "Screen", ui::BODY, ui::DIM);
                let dir = u.stepper(row(2.0), &screen_name(config));
                if dir != 0 {
                    step_screen(config, dir);
                }
                u.label(x, row(3.0).y + 7.0 * s, "Memory", ui::BODY, ui::DIM);
                let dir = u.stepper(row(3.0), &memory_name(config.memory_mib));
                if dir != 0 {
                    config.memory_mib = step(&MEMORY, config.memory_mib, dir);
                }
                let place = Rect::new(x, row(4.0).y, inner, 34.0 * s);
                u.label(
                    x,
                    place.y + 7.0 * s,
                    "Modern look and apps",
                    ui::BODY,
                    ui::DIM,
                );
                if u.toggle(place, config.modern) {
                    config.modern = !config.modern;
                }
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

/// The settings in the details pane. Returns the y position below them.
fn settings(u: &mut Ui, x: f32, mut y: f32, w: f32, c: &mut Config) -> f32 {
    let s = u.scale;
    let label_w = 104.0 * s;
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
    let d = row(u, "Screen", &screen_name(c));
    if d != 0 {
        step_screen(c, d);
    }
    let d = row(u, "Zoom", &format!("{} dpi", c.dpi));
    c.dpi = c.dpi.saturating_add_signed(d * 20).clamp(120, 640);
    let d = row(u, "Speed limit", &format!("{} FPS", c.fps));
    if d != 0 {
        c.fps = step(&RATES, c.fps, d);
    }
    for (label, v) in [
        ("Modern look", &mut c.modern),
        ("Internet", &mut c.network),
        ("Sound", &mut c.audio),
        ("Shared clipboard", &mut c.clipboard),
        ("Save power in background", &mut c.eco),
        ("GPU graphics", &mut c.gpu),
        ("Without phone-only parts", &mut c.lean),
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
            .with_inner_size(LogicalSize::new(1240.0, 780.0))
            .with_min_inner_size(LogicalSize::new(900.0, 680.0));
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
            Event::Chosen(path) => self.add_image(path),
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
                let s = self
                    .window
                    .as_ref()
                    .map_or(1.0, |w| w.scale_factor() as f32);
                let (w, h) = self
                    .gfx
                    .as_ref()
                    .map_or((1.0, 1.0), |g| (g.size.0 as f32 / s, g.size.1 as f32 / s));
                let lines_of = self.rows.len().div_ceil(self.columns(w - SIDE, 1.0));
                let most = (lines_of as f32 * (CARD.1 + CARD.2) + 86.0 - h).max(0.0);
                self.scroll = (self.scroll - lines.signum() * 90.0).clamp(0.0, most);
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
        assert_eq!((c.width, c.height), (1080, 2400));
        step_screen(&mut c, -1);
        assert_eq!((c.width, c.height), (2560, 1440));
    }
}

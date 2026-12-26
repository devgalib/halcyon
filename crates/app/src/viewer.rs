//! Window for one running instance: screen, input, tools and overlay.
use crate::audio::Audio;
use crate::gfx::{Gfx, Rect, rgb, rgba, unrotate, write_png};
use crate::icons;
use crate::keys;
use crate::ui::{self, Input, Kind, Ui};
use halcyon_core::adb::Adb;
use halcyon_core::clipboard;
use halcyon_core::config::Config;
use halcyon_core::ipc;
use halcyon_core::manager::{Instance, Manager, boot_state, prepare_guest, watch_screen};
#[cfg(target_os = "linux")]
use halcyon_display::wayland;
use halcyon_display::{Frame, vnc};
use halcyon_input::device::{Keyboard, Touch};
use halcyon_input::macros::{Macro, Op, Player};
use halcyon_input::mapping::{Action, Binding, Look, Mapper, Profile};
use halcyon_vm::Display;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
#[cfg(target_os = "linux")]
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{
    DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent,
};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

const POINTER_SLOT: usize = 0;
const BAR: f32 = 60.0;
/// Space around the phone for its frame.
const EDGE: f32 = 14.0;
const CLEAR: [f32; 4] = ui::BG;
/// Width of the small picture that the manager window shows.
const THUMB: usize = 270;

pub enum Event {
    Frame,
    Ready(Duration),
    /// Show Android's screen without waiting any longer, and say why.
    Uncover(String),
    Message(String),
    /// Time to take the picture for the manager window.
    Thumb,
    /// Something that keeps the user waiting, and how far it is; `None` when it is over.
    Working(Option<(String, u32)>),
    Command(String, ipc::Stream),
    /// Package in front and Android's rotation in quarter turns.
    App(String, u8),
    VmStopped,
}

type Pipe = Box<dyn Write + Send>;

/// Socket the VM connects to; writes are dropped until it does.
#[cfg(target_os = "linux")]
#[derive(Clone, Default)]
struct GuestSocket(Arc<Mutex<Option<ipc::Stream>>>);

#[cfg(target_os = "linux")]
impl GuestSocket {
    fn listen(path: &Path) -> io::Result<Pipe> {
        let l = ipc::listen(path)?;
        let me = Self::default();
        let slot = me.0.clone();
        std::thread::Builder::new()
            .name("input-accept".into())
            .spawn(move || {
                if let Ok(s) = ipc::accept(&l) {
                    // A stuck guest must never freeze the window.
                    let _ = s.set_nonblocking(true);
                    *slot.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
                }
            })?;
        Ok(Box::new(me))
    }
}

#[cfg(target_os = "linux")]
impl Write for GuestSocket {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        if let Some(s) = &mut *self.0.lock().unwrap_or_else(|e| e.into_inner()) {
            let _ = s.write(b);
        }
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Keeps the connection that delivers the picture.
enum Screen {
    #[cfg(target_os = "linux")]
    Wayland(#[allow(dead_code)] wayland::Server),
    Vnc,
}

/// Frame timing over the last second.
struct Stats {
    times: [Instant; 256],
    n: usize,
    fps: u32,
    worst_ms: f32,
    text: String,
    updated: Instant,
    cpu: (u64, Instant),
}

impl Stats {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            times: [now; 256],
            n: 0,
            fps: 0,
            worst_ms: 0.0,
            text: String::new(),
            updated: now,
            cpu: (0, now),
        }
    }
    fn frame(&mut self) {
        self.times[self.n % 256] = Instant::now();
        self.n += 1;
    }
    /// Refreshes the overlay text twice a second.
    fn update(&mut self, pid: u32) {
        let now = Instant::now();
        if now - self.updated < Duration::from_millis(500) && !self.text.is_empty() {
            return;
        }
        self.updated = now;
        let have = self.n.min(256);
        let (mut fps, mut worst, mut prev) = (0, 0f32, None::<Instant>);
        for k in 0..have {
            let t = self.times[(self.n - 1 - k) % 256];
            if now - t > Duration::from_secs(1) {
                break;
            }
            fps += 1;
            if let Some(p) = prev {
                worst = worst.max(Instant::duration_since(&p, t).as_secs_f32() * 1000.0);
            }
            prev = Some(t);
        }
        (self.fps, self.worst_ms) = (fps, worst);
        let (ticks, rss) = usage(pid);
        let dt = (now - self.cpu.1).as_secs_f32().max(0.001);
        let cpu = ticks.saturating_sub(self.cpu.0) as f32 / dt;
        self.cpu = (ticks, now);
        self.text = format!("{fps} FPS   worst {worst:.1} ms   CPU {cpu:.0}%   RAM {rss} MB");
    }
}

/// CPU time in 1/100 s and resident memory in MB of a process.
#[cfg(windows)]
pub fn usage(pid: u32) -> (u64, u64) {
    halcyon_vm::windows::usage(pid).unwrap_or_default()
}

/// CPU time in 1/100 s and resident memory in MB of a process.
#[cfg(not(windows))]
pub fn usage(pid: u32) -> (u64, u64) {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap_or_default();
    let ticks = stat
        .rsplit_once(')')
        .map(|(_, r)| {
            r.split_whitespace()
                .skip(11)
                .take(2)
                .filter_map(|v| v.parse::<u64>().ok())
                .sum()
        })
        .unwrap_or(0);
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap_or_default();
    let rss = status
        .lines()
        .find_map(|l| l.strip_prefix("VmRSS:"))
        .and_then(|v| v.split_whitespace().next()?.parse::<u64>().ok())
        .unwrap_or(0);
    (ticks, rss / 1024)
}

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Tap,
    Stick,
    Look,
    Swipe,
    Delete,
}

struct Editor {
    profile: Profile,
    tool: Tool,
    /// Binding waiting for a key press.
    waiting: Option<usize>,
    drag: Option<usize>,
}

struct Recording {
    child: Child,
    stop: Arc<AtomicBool>,
    path: PathBuf,
}

struct Viewer {
    manager: Manager,
    instance: Instance,
    _server: Screen,
    latest: Arc<halcyon_display::Latest>,
    proxy: EventLoopProxy<Event>,
    window: Option<Arc<Window>>,
    gfx: Option<Gfx>,
    input: Input,
    touch: Touch<Pipe>,
    keyboard: Keyboard<Pipe>,
    mapper: Option<Mapper>,
    mapping_on: bool,
    captured: bool,
    editor: Option<Editor>,
    pointer_down: bool,
    turns: u8,
    screen: Rect,
    fullscreen: bool,
    overlay: bool,
    stats: Stats,
    audio: Option<Audio>,
    ready: bool,
    message: Option<(String, Instant)>,
    working: Option<(String, u32)>,
    macro_start: Option<Instant>,
    recorded: Macro,
    player: Option<(Player, Instant)>,
    recording: Option<Recording>,
    scroll: Option<(f32, f32, Instant)>,
    app: String,
    shot: Option<PathBuf>,
    focused: bool,
    power: Sender<bool>,
    pads: Option<gilrs::Gilrs>,
    clipboard: Option<Sender<Clip>>,
    closing: bool,
}

/// Runs the window for one instance until it is closed.
pub fn run(manager: Manager, name: &str) -> Result<(), String> {
    let mut builder = EventLoop::<Event>::with_user_event();
    #[cfg(target_os = "linux")]
    if std::env::var_os("HALCYON_WAYLAND").is_none() && std::env::var_os("DISPLAY").is_some() {
        // winit supports dropping files into the window only through X11.
        winit::platform::x11::EventLoopBuilderExtX11::with_x11(&mut builder);
    }
    let event_loop = builder
        .build()
        .map_err(|e| format!("no display available: {e}"))?;
    let proxy = event_loop.create_proxy();
    let text = |e: io::Error| e.to_string();

    let run_dir = manager.run_dir().to_owned();
    let app_path = run_dir.join(format!("{name}-app.sock"));
    if manager.is_running(name) {
        return Err(format!("{name:?} is already running"));
    }
    let config = manager.config(name).map_err(text)?;
    let notify = proxy.clone();
    let notify = move || {
        let _ = notify.send_event(Event::Frame);
    };
    #[cfg(target_os = "linux")]
    let crosvm = if halcyon_vm::uses_qemu() {
        None
    } else {
        let socket = |kind: &str| run_dir.join(format!("{name}-{kind}.sock"));
        let screen = socket("wl");
        halcyon_vm::remove_socket(&screen).map_err(text)?;
        // crosvm needs the buffer sharing protocol to be offered, even though it then sends shared memory.
        let formats = [
            wayland::FOURCC_AR24,
            wayland::FOURCC_XR24,
            wayland::FOURCC_AB24,
            wayland::FOURCC_XB24,
        ]
        .map(|f| (f, 0));
        let server =
            wayland::Server::start(&screen, formats.into(), notify.clone()).map_err(text)?;
        let touch = GuestSocket::listen(&socket("touch")).map_err(text)?;
        let keys = GuestSocket::listen(&socket("keys")).map_err(text)?;
        Some((
            server.latest.clone(),
            Screen::Wayland(server),
            Display::Wayland(screen),
            (touch, keys),
        ))
    };
    #[cfg(not(target_os = "linux"))]
    let crosvm = None;
    let (latest, server, display, sockets) = match crosvm {
        Some((latest, server, display, sockets)) => (latest, server, display, Some(sockets)),
        None => {
            let s = vnc::Server::start(notify).map_err(text)?;
            (s.latest, Screen::Vnc, Display::Vnc(s.port), None)
        }
    };
    let instance = manager.start(name, Some(display)).map_err(text)?;
    let (touch, keys) = instance
        .vm
        .input()
        .or(sockets)
        .ok_or("this machine takes no input")?;
    let touch = Touch::new(touch, config.width, config.height);
    let keyboard = Keyboard(keys);
    // QEMU plays the sound itself.
    #[cfg(unix)]
    let audio = (config.audio && !halcyon_vm::uses_qemu())
        .then(|| Audio::start(instance.spec.dir.join("audio")).ok())
        .flatten();
    #[cfg(not(unix))]
    let audio = None;
    watch_boot(manager.clone(), config.clone(), proxy.clone());
    listen(&app_path, proxy.clone(), Event::Command).map_err(text)?;

    let power = halcyon_core::power::manage(&config, instance.vm.control());
    let clipboard = config
        .clipboard
        .then(|| clipboard_worker(config.cid, proxy.clone()));

    let mut v = Viewer {
        manager,
        latest,
        _server: server,
        instance,
        proxy,
        window: None,
        gfx: None,
        input: Input::default(),
        touch,
        keyboard,
        mapper: None,
        mapping_on: true,
        captured: false,
        editor: None,
        pointer_down: false,
        turns: 0,
        screen: Rect::new(0.0, 0.0, 1.0, 1.0),
        fullscreen: false,
        overlay: false,
        stats: Stats::new(),
        audio,
        ready: false,
        message: None,
        working: None,
        macro_start: None,
        recorded: Macro::default(),
        player: None,
        recording: None,
        scroll: None,
        app: String::new(),
        shot: None,
        focused: true,
        power,
        pads: gilrs::Gilrs::new().ok(),
        clipboard,
        closing: false,
    };
    event_loop.run_app(&mut v).map_err(|e| e.to_string())?;
    v.stop_recording();
    let restart = !v.closing && v.instance.vm.wants_restart();
    let _ = v.instance.vm.kill();
    if !restart {
        return Ok(());
    }
    let (dir, was_ready) = (v.instance.spec.dir.clone(), v.ready);
    drop(v);
    start_again(&dir, was_ready).map_err(text)
}

/// Android asked for a restart. A fresh process starts from a clean state, like a phone does.
fn start_again(dir: &std::path::Path, was_ready: bool) -> io::Result<()> {
    const COUNT: &str = "HALCYON_FAILED_STARTS";
    let failed = std::env::var(COUNT).ok().and_then(|n| n.parse().ok());
    let failed = if was_ready {
        0
    } else {
        failed.unwrap_or(0) + 1
    };
    if failed > 2 {
        return Err(io::Error::other(format!(
            "Android keeps restarting before it is ready; see {}",
            dir.join("kernel.log").display()
        )));
    }
    // Keeps the reason for the restart, because the next start replaces this file.
    let _ = std::fs::rename(dir.join("kernel.log"), dir.join("kernel-before.log"));
    let mut again = halcyon_vm::helper(std::env::current_exe()?);
    again
        .args(std::env::args_os().skip(1))
        .env(COUNT, failed.to_string());
    #[cfg(unix)]
    return Err(std::os::unix::process::CommandExt::exec(&mut again));
    #[cfg(not(unix))]
    again.spawn().map(|_| ())
}

/// After this time the window shows Android's screen even if it has not reported that it is ready.
const PATIENCE: Duration = Duration::from_secs(120);

fn watch_boot(manager: Manager, config: Config, proxy: EventLoopProxy<Event>) {
    let cid = config.cid;
    std::thread::spawn(move || {
        let start = Instant::now();
        let mut shown = false;
        loop {
            let locked = match boot_state(cid) {
                Ok(true) => break,
                Err(e) => e.kind() == io::ErrorKind::PermissionDenied,
                Ok(false) => false,
            };
            // Finished images for real phones can refuse the connection. Their screen still works.
            if !shown && (locked || start.elapsed() > PATIENCE) {
                shown = true;
                let why = if locked {
                    "Locked image: some tools will not work"
                } else {
                    "Android takes unusually long to start"
                };
                if proxy.send_event(Event::Uncover(why.into())).is_err() {
                    return;
                }
            }
            if locked || start.elapsed() > 4 * PATIENCE {
                return;
            }
            std::thread::sleep(Duration::from_millis(150));
        }
        if proxy.send_event(Event::Ready(start.elapsed())).is_err() {
            return;
        }
        if let Err(e) = prepare_guest(&config) {
            let _ = proxy.send_event(Event::Message(e.to_string()));
        }
        let mut report = |step: &str, percent: u32| {
            let state = Some((step.to_owned(), percent));
            proxy.send_event(Event::Working(state)).is_ok()
        };
        let look = halcyon_core::look::apply(&manager, &config, &mut report);
        let _ = proxy.send_event(Event::Working(None));
        if let Err(e) = look {
            let _ = proxy.send_event(Event::Message(format!(
                "Android runs, but without the new look: {e}"
            )));
        }
        let later = proxy.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(6));
            let _ = later.send_event(Event::Thumb);
        });
        // Follow the app in front, so the right key mapping profile loads by itself.
        let _ = watch_screen(cid, |app, turns| {
            proxy.send_event(Event::App(app.to_owned(), turns)).is_ok()
        });
    });
}

enum Clip {
    ToGuest,
    ToHost,
    Paste,
}

/// Shares the clipboard when the window gains or loses focus, so nothing runs in between.
fn clipboard_worker(cid: u32, proxy: EventLoopProxy<Event>) -> Sender<Clip> {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        // Kept open: on Linux the program that copied has to serve the text.
        let Ok(mut host) = arboard::Clipboard::new() else {
            return;
        };
        let mut last = String::new();
        for job in rx {
            let result = match job {
                Clip::ToHost => clipboard::get(cid).map(|t| {
                    if let Some(t) = t.filter(|t| !t.is_empty() && *t != last)
                        && host.set_text(t.clone()).is_ok()
                    {
                        last = t;
                    }
                }),
                Clip::ToGuest | Clip::Paste => {
                    let text = host.get_text().unwrap_or_default();
                    let sent = if text.is_empty() || text == last {
                        Ok(())
                    } else {
                        clipboard::set(cid, &text).map(|()| last = text)
                    };
                    if matches!(job, Clip::Paste) && sent.is_ok() {
                        Adb::connect(cid, Duration::from_secs(5))
                            .and_then(|a| a.shell("input keyevent PASTE"))
                            .map(drop)
                    } else {
                        sent
                    }
                }
            };
            if let Err(e) = result
                && proxy.send_event(Event::Message(e.to_string())).is_err()
            {
                return;
            }
        }
    });
    tx
}

/// Local control socket, used by `halcyon ctl`, the manager window and automated tests.
pub fn listen<E: Send + 'static>(
    path: &Path,
    proxy: EventLoopProxy<E>,
    event: fn(String, ipc::Stream) -> E,
) -> io::Result<()> {
    let l = ipc::listen(path)?;
    std::thread::spawn(move || {
        while let Ok(s) = ipc::accept(&l) {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            if let Ok(r) = s.try_clone()
                && io::BufReader::new(r).read_line(&mut line).is_ok()
                && proxy.send_event(event(line.trim().to_owned(), s)).is_err()
            {
                return;
            }
        }
    });
    Ok(())
}

impl Viewer {
    fn redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = Some((text.into(), Instant::now()));
        self.redraw();
    }

    /// Runs slow work away from the window and reports the result as a message.
    fn background(&self, work: impl FnOnce(u32) -> io::Result<String> + Send + 'static) {
        let (cid, proxy) = (self.instance.config.cid, self.proxy.clone());
        std::thread::spawn(move || {
            let text = work(cid).unwrap_or_else(|e| e.to_string());
            if !text.is_empty() {
                let _ = proxy.send_event(Event::Message(text));
            }
        });
    }

    fn shell(&self, command: String) {
        self.background(move |cid| {
            let out = Adb::connect(cid, Duration::from_secs(10))?.shell(&command)?;
            if out.code == 0 {
                Ok(String::new())
            } else {
                Err(io::Error::other(
                    String::from_utf8_lossy(&out.stderr).trim().to_owned(),
                ))
            }
        });
    }

    fn output_dir(&self, kind: &str) -> io::Result<PathBuf> {
        let d = self.manager.root().join(kind);
        std::fs::create_dir_all(&d)?;
        Ok(d)
    }

    fn stamp(&self, extension: &str) -> String {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        format!("{}-{secs}.{extension}", self.instance.name)
    }

    fn screenshot(&mut self) {
        let result = self.output_dir("screenshots").and_then(|d| {
            let path = d.join(self.stamp("png"));
            let f = self
                .latest
                .get()
                .ok_or_else(|| io::Error::other("there is no picture yet"))?;
            let (bytes, stride) = f.bytes().ok_or_else(|| io::Error::other("invalid frame"))?;
            write_png(&path, f.width, f.height, bytes, stride, !f.red_first())?;
            Ok(path)
        });
        self.say(match result {
            Ok(p) => format!("Saved in screenshots: {}", file_name(&p)),
            Err(e) => format!("Screenshot failed: {e}"),
        });
    }

    /// Leaves a small picture of the screen for the manager window.
    fn save_thumb(&self) {
        if !self.ready || self.working.is_some() {
            return;
        }
        let Some(f) = self.latest.get() else { return };
        let Some((bytes, stride)) = f.bytes() else {
            return;
        };
        let (w, h) = (f.width as usize, f.height as usize);
        let k = (w.min(h) / THUMB).max(1);
        let (tw, th) = (w / k, h / k);
        let mut out = vec![0u8; tw * th * 4];
        for (y, row) in out.chunks_exact_mut(tw * 4).enumerate() {
            for (x, p) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let mut sum = [0usize; 4];
                for line in bytes[y * k * stride..].chunks(stride).take(k) {
                    for px in line[x * k * 4..(x + 1) * k * 4].as_chunks::<4>().0 {
                        for (s, v) in sum.iter_mut().zip(px) {
                            *s += usize::from(*v);
                        }
                    }
                }
                *p = sum.map(|s| (s / (k * k)) as u8);
            }
        }
        // A black screen says nothing, so keep the last good picture.
        if out.iter().step_by(41).filter(|v| **v > 24).count() < out.len() / 41 / 3 {
            return;
        }
        let path = self.instance.spec.dir.join("thumb.png");
        let bgra = !f.red_first();
        std::thread::spawn(move || {
            // Written aside first, so that the manager never reads half a file.
            let part = path.with_extension("part");
            if write_png(&part, tw as u32, th as u32, &out, tw * 4, bgra).is_ok() {
                let _ = std::fs::rename(part, path);
            }
        });
    }

    fn toggle_recording(&mut self) {
        if self.recording.is_some() {
            self.stop_recording();
            return;
        }
        match self.start_recording() {
            Ok(r) => {
                self.recording = Some(r);
                self.say("Recording started");
            }
            Err(e) => self.say(format!("Recording needs ffmpeg: {e}")),
        }
    }

    fn start_recording(&self) -> io::Result<Recording> {
        let path = self.output_dir("recordings")?.join(self.stamp("webm"));
        let c = &self.instance.config;
        let pixels = match self.latest.get() {
            Some(f) if f.red_first() => "rgb0",
            _ => "bgr0",
        };
        let mut child = halcyon_vm::helper("ffmpeg")
            .args(["-loglevel", "error", "-f", "rawvideo", "-pix_fmt", pixels])
            .args([
                "-s",
                &format!("{}x{}", c.width, c.height),
                "-r",
                "30",
                "-i",
                "-",
            ])
            .args([
                "-c:v",
                "libvpx",
                "-deadline",
                "realtime",
                "-cpu-used",
                "8",
                "-b:v",
                "6M",
                "-n",
            ])
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut pipe = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no pipe"))?;
        let stop = Arc::new(AtomicBool::new(false));
        let (latest, stopped) = (self.latest.clone(), stop.clone());
        let (w, h) = (c.width as usize, c.height as usize);
        std::thread::Builder::new()
            .name("recorder".into())
            .spawn(move || {
                let mut buf = vec![0u8; w * h * 4];
                let start = Instant::now();
                for n in 0u32.. {
                    if stopped.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Some(f) = latest.get() {
                        copy_frame(&f, w, h, &mut buf);
                    }
                    if pipe.write_all(&buf).is_err() {
                        break;
                    }
                    let next = Duration::from_secs_f64(f64::from(n + 1) / 30.0);
                    std::thread::sleep(next.saturating_sub(start.elapsed()));
                }
            })?;
        Ok(Recording { child, stop, path })
    }

    fn stop_recording(&mut self) {
        if let Some(mut r) = self.recording.take() {
            r.stop.store(true, Ordering::Relaxed);
            let ok = r.child.wait().is_ok_and(|s| s.success());
            self.say(if ok {
                format!("Saved in recordings: {}", file_name(&r.path))
            } else {
                "The recording could not be saved".into()
            });
        }
    }

    fn rotate(&mut self) {
        let next = (5 - self.turns) & 3;
        self.shell(format!(
            "settings put system accelerometer_rotation 0; settings put system user_rotation {next}"
        ));
    }

    fn fit_window(&self) {
        let Some(w) = &self.window else { return };
        if self.fullscreen {
            return;
        }
        let (gw, gh) = self.guest_size();
        let (mut lw, mut lh) = (f64::from(gw), f64::from(gh));
        let (side, edge) = (f64::from(BAR + 2.0 * EDGE), f64::from(2.0 * EDGE));
        if let Some(m) = w.current_monitor() {
            let s = m.size().to_logical::<f64>(m.scale_factor());
            let k = ((s.width * 0.9 - side) / lw)
                .min((s.height * 0.86 - edge) / lh)
                .min(1.0);
            (lw, lh) = (lw * k, lh * k);
        }
        let _ = w.request_inner_size(LogicalSize::new(lw + side, lh + edge));
    }

    /// Guest size as displayed, after rotation.
    fn guest_size(&self) -> (u32, u32) {
        let c = &self.instance.config;
        if self.turns % 2 == 1 {
            (c.height, c.width)
        } else {
            (c.width, c.height)
        }
    }

    fn toggle_fullscreen(&mut self) {
        self.fullscreen = !self.fullscreen;
        if let Some(w) = &self.window {
            w.set_fullscreen(self.fullscreen.then_some(Fullscreen::Borderless(None)));
        }
    }

    fn set_captured(&mut self, on: bool) {
        self.captured = on;
        if let Some(w) = &self.window {
            let _ = w
                .set_cursor_grab(if on {
                    CursorGrabMode::Locked
                } else {
                    CursorGrabMode::None
                })
                .or_else(|_| {
                    w.set_cursor_grab(if on {
                        CursorGrabMode::Confined
                    } else {
                        CursorGrabMode::None
                    })
                });
            w.set_cursor_visible(!on);
        }
        if !on && let Some(m) = &mut self.mapper {
            let _ = m.reset(&mut self.touch);
        }
    }

    fn release_input(&mut self) {
        if let Some(m) = &mut self.mapper {
            let _ = m.reset(&mut self.touch);
        }
        let _ = self.touch.release_all();
        self.pointer_down = false;
    }

    /// Position on the guest screen, 0 to 1 in its unrotated orientation.
    fn to_guest(&self, p: (f32, f32)) -> (f32, f32) {
        unrotate(
            self.turns,
            (
                (p.0 - self.screen.x) / self.screen.w,
                (p.1 - self.screen.y) / self.screen.h,
            ),
        )
    }

    fn finger(&mut self, slot: usize, at: Option<(f32, f32)>) {
        if let Some(start) = self.macro_start {
            let op = match at {
                Some((x, y)) => Op::Set {
                    slot: slot as u8,
                    x,
                    y,
                },
                None => Op::Lift { slot: slot as u8 },
            };
            self.recorded.record(start.elapsed(), op);
        }
        let _ = match at {
            Some((x, y)) => self.touch.set(slot, x, y),
            None => self.touch.lift(slot),
        };
    }

    fn profile_path(&self, app: &str) -> io::Result<PathBuf> {
        let safe: String = app
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_'))
            .collect();
        Ok(self.output_dir("profiles")?.join(format!(
            "{}.txt",
            if safe.is_empty() { "default" } else { &safe }
        )))
    }

    fn load_profile(&mut self) {
        self.release_input();
        let read = |app: &str| self.profile_path(app).and_then(std::fs::read_to_string);
        let text = read(&self.app).or_else(|_| read(""));
        self.mapper = match text.map(|t| Profile::parse(&t)) {
            Ok(Ok(p)) => Some(Mapper::new(p)),
            Ok(Err(e)) => {
                self.say(format!("Key mapping profile is damaged: {e}"));
                None
            }
            Err(_) => None,
        };
    }

    fn toggle_editor(&mut self) {
        self.set_captured(false);
        self.release_input();
        if let Some(e) = self.editor.take() {
            let saved = self.profile_path(&self.app).and_then(|p| {
                halcyon_core::config::write_atomic(&p, e.profile.to_text().as_bytes())
            });
            self.say(match saved {
                Ok(()) => "Key mapping saved".to_owned(),
                Err(e) => format!("Key mapping could not be saved: {e}"),
            });
            self.load_profile();
        } else {
            let mut profile = self
                .mapper
                .as_ref()
                .map(|m| m.profile().clone())
                .filter(|p| p.package == self.app)
                .unwrap_or_default();
            profile.package.clone_from(&self.app);
            if profile.name.is_empty() {
                profile.name = "Custom".into();
            }
            self.editor = Some(Editor {
                profile,
                tool: Tool::Tap,
                waiting: None,
                drag: None,
            });
        }
        self.redraw();
    }

    fn toggle_macro_recording(&mut self) {
        if self.macro_start.take().is_some() {
            let saved = self.output_dir("macros").and_then(|d| {
                halcyon_core::config::write_atomic(
                    &d.join("last.txt"),
                    self.recorded.to_text().as_bytes(),
                )
            });
            self.say(match saved {
                Ok(()) => format!("Macro saved with {} steps", self.recorded.steps.len()),
                Err(e) => format!("Macro could not be saved: {e}"),
            });
        } else {
            self.recorded = Macro::default();
            self.macro_start = Some(Instant::now());
            self.say("Recording macro. Press Macro again to finish.");
        }
    }

    fn play_macro(&mut self) {
        let text = self
            .output_dir("macros")
            .and_then(|d| std::fs::read_to_string(d.join("last.txt")));
        match text
            .map_err(|_| "Record a macro first".to_owned())
            .and_then(|t| Macro::parse(&t))
        {
            Ok(m) => {
                self.release_input();
                self.player = Some((Player::new(m), Instant::now()));
            }
            Err(e) => self.say(e),
        }
    }

    /// Copies new files from Android's Download folder to this PC.
    fn fetch_files(&mut self) {
        if !self.ready {
            self.say("Wait until Android has started");
            return;
        }
        let dir = match self.output_dir("shared") {
            Ok(d) => d.join(&self.instance.name),
            Err(e) => return self.say(e.to_string()),
        };
        self.say("Copying files from Download\u{2026}");
        self.background(move |cid| {
            std::fs::create_dir_all(&dir)?;
            let folder = dir.file_name().unwrap_or_default().to_string_lossy();
            let at = format!("\u{2026}/shared/{folder}");
            Ok(match halcyon_core::shared::fetch(cid, &dir)? {
                0 => "No new files in Download".into(),
                1 => format!("1 file copied to {at}"),
                n => format!("{n} files copied to {at}"),
            })
        });
    }

    fn dropped(&mut self, path: PathBuf) {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !self.ready {
            self.say("Wait until Android has started");
            return;
        }
        if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("apk"))
        {
            self.say(format!("Installing {name}\u{2026}"));
            self.background(move |cid| {
                Adb::install(cid, Duration::from_secs(120), &path)?;
                Ok(format!("{name} installed"))
            });
        } else if path.is_file() {
            self.say(format!("Copying {name}\u{2026}"));
            self.background(move |cid| {
                Adb::connect(cid, Duration::from_secs(120))?
                    .push(&path, &format!("/sdcard/Download/{name}"))?;
                Ok(format!("{name} is in Download"))
            });
        } else {
            self.say("Drop files, not folders");
        }
    }

    fn clip(&self, job: Clip) {
        if self.ready
            && let Some(c) = &self.clipboard
        {
            let _ = c.send(job);
        }
    }

    fn command(&mut self, line: &str) -> Result<String, String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let number = |s: &str| s.parse::<f32>().map_err(|_| format!("not a number: {s}"));
        match words[..] {
            ["tap", x, y] => {
                let (x, y) = (number(x)?, number(y)?);
                self.finger(POINTER_SLOT, Some((x, y)));
                std::thread::sleep(Duration::from_millis(30));
                self.finger(POINTER_SLOT, None);
            }
            ["touch", x, y] => {
                let at = (number(x)?, number(y)?);
                self.finger(POINTER_SLOT, Some(at));
            }
            ["release"] => self.finger(POINTER_SLOT, None),
            ["key", name, state] => self.key_named(name, state == "down"),
            ["shot", path] => {
                self.shot = Some(path.into());
                self.redraw();
            }
            ["focus"] => {
                if let Some(w) = &self.window {
                    w.set_minimized(false);
                    w.focus_window();
                }
            }
            ["press", action] => self.action(action)?,
            ["drop", ..] => self.dropped(PathBuf::from(line[5..].trim())),
            ["stats"] => {
                self.stats.update(self.instance.vm.pid());
                let audio = self
                    .audio
                    .as_ref()
                    .map_or(0, |a| a.received.load(Ordering::Relaxed));
                return Ok(format!(
                    "{}   ready={} app={} audio_frames={audio} turns={}",
                    self.stats.text, self.ready, self.app, self.turns
                ));
            }
            _ => return Err("unknown command".into()),
        }
        Ok("ok".into())
    }

    fn action(&mut self, name: &str) -> Result<(), String> {
        match name {
            "back" => {
                let _ = self.keyboard.key(keys::BACK, true);
                let _ = self.keyboard.key(keys::BACK, false);
            }
            "home" => self.shell("input keyevent HOME".into()),
            "recents" => self.shell("input keyevent APP_SWITCH".into()),
            "volume-up" | "volume-down" => {
                let code = if name == "volume-up" {
                    keys::VOLUME_UP
                } else {
                    keys::VOLUME_DOWN
                };
                let _ = self.keyboard.key(code, true);
                let _ = self.keyboard.key(code, false);
            }
            "mute" => {
                if let Some(a) = &self.audio {
                    let muted = !a.muted.fetch_xor(true, Ordering::Relaxed);
                    self.say(if muted { "Sound off" } else { "Sound on" });
                }
            }
            "rotate" => self.rotate(),
            "screenshot" => self.screenshot(),
            "record" => self.toggle_recording(),
            "keys" => self.toggle_editor(),
            "macro" => self.toggle_macro_recording(),
            "play" => self.play_macro(),
            "stats" => self.overlay = !self.overlay,
            "fullscreen" => self.toggle_fullscreen(),
            "paste" => self.clip(Clip::Paste),
            "files" => self.fetch_files(),
            _ => return Err(format!("unknown action {name}")),
        }
        self.redraw();
        Ok(())
    }

    /// Sends a mapped key or gamepad button. Returns whether a profile used it.
    fn mapped(&mut self, name: &str, down: bool) -> bool {
        if !self.mapping_on || self.editor.is_some() {
            return false;
        }
        match &mut self.mapper {
            Some(m) => m.key(name, down, &mut self.touch).unwrap_or(false),
            None => false,
        }
    }

    fn key_named(&mut self, name: &str, down: bool) {
        if let Some(e) = &mut self.editor {
            if down && let Some(i) = e.waiting.take() {
                e.profile.bindings[i].key = name.into();
            }
            self.redraw();
            return;
        }
        self.mapped(name, down);
    }

    fn key(&mut self, code: KeyCode, down: bool, repeat: bool) {
        if down && !repeat {
            match code {
                KeyCode::F11 => return self.toggle_fullscreen(),
                KeyCode::F10 => {
                    self.mapping_on = !self.mapping_on;
                    self.release_input();
                    let state = if self.mapping_on { "on" } else { "off" };
                    return self.say(format!("Key mapping {state}"));
                }
                KeyCode::F9 => {
                    self.overlay = !self.overlay;
                    return self.redraw();
                }
                KeyCode::F7 => {
                    let _ = self.action("mute");
                    return;
                }
                KeyCode::F8 => return self.set_captured(!self.captured),
                _ => {}
            }
        }
        if let Some(name) = keys::name(code) {
            if self.editor.is_some() {
                return self.key_named(name, down);
            }
            if self.mapped(name, down) {
                return;
            }
        }
        if let Some(c) = keys::code(code) {
            let _ = self.keyboard.key(c, down);
        }
    }

    fn poll_gamepads(&mut self) {
        while let Some(e) = self.pads.as_mut().and_then(gilrs::Gilrs::next_event) {
            use gilrs::{Axis, Button, EventType};
            let button = |b| {
                Some(match b {
                    Button::South => "PadSouth",
                    Button::East => "PadEast",
                    Button::North => "PadNorth",
                    Button::West => "PadWest",
                    Button::LeftTrigger => "PadL1",
                    Button::RightTrigger => "PadR1",
                    Button::LeftTrigger2 => "PadL2",
                    Button::RightTrigger2 => "PadR2",
                    Button::Select => "PadSelect",
                    Button::Start => "PadStart",
                    Button::DPadUp => "PadUp",
                    Button::DPadDown => "PadDown",
                    Button::DPadLeft => "PadLeft",
                    Button::DPadRight => "PadRight",
                    _ => return None,
                })
            };
            match e.event {
                EventType::ButtonPressed(b, _) | EventType::ButtonReleased(b, _) => {
                    let down = matches!(e.event, EventType::ButtonPressed(..));
                    let Some(name) = button(b) else { continue };
                    if self.editor.is_some() {
                        self.key_named(name, down);
                    } else if !self.mapped(name, down) {
                        // Without a profile, buttons work as Android navigation keys.
                        let code = match b {
                            Button::DPadUp => 103,
                            Button::DPadDown => 108,
                            Button::DPadLeft => 105,
                            Button::DPadRight => 106,
                            Button::South => 28,
                            Button::East => keys::BACK,
                            _ => continue,
                        };
                        let _ = self.keyboard.key(code, down);
                    }
                }
                EventType::AxisChanged(axis, v, _) => {
                    let (minus, plus) = match axis {
                        Axis::LeftStickX => ("PadLeft", "PadRight"),
                        Axis::LeftStickY => ("PadDown", "PadUp"),
                        _ => continue,
                    };
                    self.mapped(minus, v < -0.4);
                    self.mapped(plus, v > 0.4);
                }
                _ => {}
            }
        }
    }

    fn editor_press(&mut self) {
        let p = self.input.pointer;
        if !self.screen.contains(p) {
            return;
        }
        let at = self.to_guest(p);
        let turns = self.turns;
        let (sw, sh) = if turns % 2 == 1 {
            (self.screen.h, self.screen.w)
        } else {
            (self.screen.w, self.screen.h)
        };
        let Some(e) = &mut self.editor else { return };
        let near = |x: f32, y: f32| ((x - at.0) * sw).hypot((y - at.1) * sh) < 26.0;
        let hit = e.profile.bindings.iter().position(|b| {
            let (x, y) = anchor(&b.action);
            near(x, y)
        });
        if e.tool == Tool::Delete {
            if let Some(i) = hit {
                e.profile.bindings.remove(i);
            } else if e.profile.look.is_some_and(|l| near(l.x, l.y)) {
                e.profile.look = None;
            }
            e.waiting = None;
            return;
        }
        if hit.is_some() {
            e.drag = hit;
            return;
        }
        let (x, y) = at;
        let mut add = |key: &str, action| {
            e.profile.bindings.push(Binding {
                key: key.into(),
                action,
            })
        };
        match e.tool {
            Tool::Tap => add("?", Action::Tap { x, y }),
            Tool::Swipe => add(
                "?",
                Action::Swipe {
                    x,
                    y,
                    to_x: x,
                    to_y: (y - 0.3).max(0.02),
                },
            ),
            Tool::Stick => {
                for (key, dx, dy) in [
                    ("W", 0.0, -1.0),
                    ("A", -1.0, 0.0),
                    ("S", 0.0, 1.0),
                    ("D", 1.0, 0.0),
                ] {
                    // Directions follow what the player sees, also when the screen is rotated.
                    let (cx, cy) = unrotate(turns, (0.5 + dx * 0.5, 0.5 + dy * 0.5));
                    add(
                        key,
                        Action::Stick {
                            x,
                            y,
                            radius: 0.12,
                            dx: cx * 2.0 - 1.0,
                            dy: cy * 2.0 - 1.0,
                        },
                    );
                }
                return;
            }
            Tool::Look => {
                e.profile.look = Some(Look {
                    x,
                    y,
                    sensitivity: 1.0,
                });
                return;
            }
            Tool::Delete => return,
        }
        e.waiting = Some(e.profile.bindings.len() - 1);
    }

    fn editor_drag(&mut self) {
        let at = self.to_guest(self.input.pointer);
        let Some(e) = &mut self.editor else { return };
        let Some(i) = e.drag else { return };
        let to = (at.0.clamp(0.0, 1.0), at.1.clamp(0.0, 1.0));
        let from = anchor(&e.profile.bindings[i].action);
        for b in &mut e.profile.bindings {
            // All four directions of a stick move together.
            if anchor(&b.action) == from {
                match &mut b.action {
                    Action::Tap { x, y } | Action::Stick { x, y, .. } => (*x, *y) = to,
                    Action::Swipe { x, y, to_x, to_y } => {
                        (*to_x, *to_y) = (*to_x + to.0 - *x, *to_y + to.1 - *y);
                        (*x, *y) = to;
                    }
                }
            }
        }
        self.redraw();
    }

    fn draw(&mut self) {
        let Some(window) = self.window.clone() else {
            return;
        };
        let Some(mut g) = self.gfx.take() else { return };
        let scale = window.scale_factor() as f32;
        let (w, h) = (g.size.0 as f32, g.size.1 as f32);
        let bar = if self.fullscreen { 0.0 } else { BAR * scale };
        let (gw, gh) = self.guest_size();
        let edge = if self.fullscreen { 0.0 } else { EDGE * scale };
        let k = ((w - bar - 2.0 * edge) / gw as f32)
            .min((h - 2.0 * edge) / gh as f32)
            .max(0.01);
        let (sw, sh) = ((gw as f32 * k).round(), (gh as f32 * k).round());
        self.screen = Rect::new(
            ((w - bar - sw) / 2.0).round(),
            ((h - sh) / 2.0).round(),
            sw,
            sh,
        );
        let frame = self.latest.get();
        if let Some(f) = &frame {
            g.upload(f);
        }
        let mut clicked: Option<&'static str> = None;
        let mut tool = None;
        {
            let input = std::mem::take(&mut self.input);
            let mut u = Ui {
                g: &mut g,
                i: &input,
                scale,
                enabled: true,
            };
            let screen = self.screen;
            let radius = if self.fullscreen {
                0.0
            } else {
                screen.w.min(screen.h) * 0.075
            };
            if !self.fullscreen {
                draw_frame(&mut u, screen, radius);
            }
            if let Some((step, percent)) = &self.working {
                draw_waiting(&mut u, screen, radius, step, Some(*percent));
            } else if frame.is_some() {
                u.g.guest(screen, self.turns, radius);
            } else {
                draw_waiting(&mut u, screen, radius, "Starting Android", None);
            }
            if let Some(e) = &self.editor {
                draw_editor(&mut u, e, self.screen, self.turns, &mut tool);
            }
            if !self.fullscreen {
                draw_bar(&mut u, Rect::new(w - bar, 0.0, bar, h), self, &mut clicked);
            }
            if self.overlay {
                self.stats.update(self.instance.vm.pid());
                let f = u.font(ui::SMALL);
                let tw = u.g.text_width(&self.stats.text, f);
                let r = Rect::new(
                    self.screen.x + 8.0 * scale,
                    self.screen.y + 8.0 * scale,
                    tw + 20.0 * scale,
                    26.0 * scale,
                );
                u.g.fill(r, 6.0 * scale, rgba(0x000000, 0.65));
                u.g.text_centered(r, &self.stats.text, f, ui::ACCENT);
            }
            if let Some((text, at)) = &self.message
                && at.elapsed() < Duration::from_secs(4)
            {
                let f = u.font(ui::BODY);
                let text = u.fit(text, ui::BODY, w - bar - 48.0 * scale);
                let tw = u.g.text_width(&text, f);
                let r = Rect::new(
                    (w - bar - tw) / 2.0 - 16.0 * scale,
                    h - 64.0 * scale,
                    tw + 32.0 * scale,
                    40.0 * scale,
                );
                u.g.shadow(r, 20.0 * scale, 16.0 * scale, rgba(0, 0.5));
                u.g.fill(r, 20.0 * scale, rgba(0x222A3B, 0.97));
                u.g.text_centered(r, &text, f, ui::TEXT);
            }
            self.input = input;
        }
        self.input.end_frame();
        let shot = self.shot.take();
        window.pre_present_notify();
        if let Err(e) = g.present(CLEAR, shot.as_deref()) {
            eprintln!("could not save the window picture: {e}");
        }
        self.gfx = Some(g);
        if let (Some(t), Some(e)) = (tool, &mut self.editor) {
            e.tool = t;
            self.redraw();
        }
        if let Some(name) = clicked {
            let _ = self.action(name);
        }
    }
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn copy_frame(f: &Frame, w: usize, h: usize, out: &mut [u8]) {
    if (f.width as usize, f.height as usize) != (w, h) {
        return;
    }
    if let Some((src, stride)) = f.bytes() {
        for (row, dst) in src.chunks(stride).zip(out.chunks_exact_mut(w * 4)) {
            dst.copy_from_slice(&row[..w * 4]);
        }
    }
}

fn anchor(a: &Action) -> (f32, f32) {
    match *a {
        Action::Tap { x, y } | Action::Stick { x, y, .. } | Action::Swipe { x, y, .. } => (x, y),
    }
}

/// Inverse of `unrotate`: guest position to displayed position.
fn rotate(turns: u8, p: (f32, f32)) -> (f32, f32) {
    unrotate((4 - (turns & 3)) & 3, p)
}

/// The body of the phone around the screen.
fn draw_frame(u: &mut Ui, screen: Rect, radius: f32) {
    let s = u.scale;
    let around = |by: f32| {
        let by = by * s;
        (
            Rect::new(
                screen.x - by,
                screen.y - by,
                screen.w + 2.0 * by,
                screen.h + 2.0 * by,
            ),
            radius + by,
        )
    };
    let (metal, r) = around(7.0);
    u.g.gradient(metal, r, rgb(0x59637A), rgb(0x2A3040));
    let (body, r) = around(5.5);
    u.g.fill(body, r, rgb(0x05070B));
}

/// Covers the screen while the user has to wait.
fn draw_waiting(u: &mut Ui, r: Rect, radius: f32, text: &str, percent: Option<u32>) {
    let s = u.scale;
    u.g.gradient(r, radius, rgb(0x101A2C), rgb(0x0B0E15));
    let size = 72.0 * s;
    let logo = Rect::new(
        r.x + (r.w - size) / 2.0,
        r.y + r.h * 0.38 - size / 2.0,
        size,
        size,
    );
    u.g.shadow(logo, 22.0 * s, 40.0 * s, rgba(0x5B8CFF, 0.35));
    u.g.gradient(logo, 22.0 * s, ui::ACCENT, ui::ACCENT_2);
    u.g.icon(logo, icons::ANDROID, 42.0 * s, ui::ON_ACCENT);
    let line = Rect::new(r.x, logo.y + size + 26.0 * s, r.w, 28.0 * s);
    let f = u.font(ui::HEAD);
    u.g.text_centered(line, text, f, ui::TEXT);
    if let Some(p) = percent {
        let w = (r.w * 0.6).min(260.0 * s);
        let bar = Rect::new(r.x + (r.w - w) / 2.0, line.y + 44.0 * s, w, 5.0 * s);
        u.progress(bar, p as f32 / 100.0);
        let f = u.font(ui::SMALL);
        let note = Rect::new(r.x, bar.y + 18.0 * s, r.w, 20.0 * s);
        u.g.text_centered(note, "This happens only once", f, ui::DIM);
    }
}

fn draw_bar(u: &mut Ui, r: Rect, v: &Viewer, clicked: &mut Option<&'static str>) {
    let s = u.scale;
    let recording = v.recording.is_some();
    let making = v.macro_start.is_some();
    let items: [(&'static str, &str, &'static str, bool); 17] = [
        (icons::ARROW_BACK, "Back", "back", false),
        (icons::HOME, "Home", "home", false),
        (icons::CROP_SQUARE, "Open apps", "recents", false),
        ("", "", "", false),
        (icons::VOLUME_UP, "Louder", "volume-up", false),
        (icons::VOLUME_DOWN, "Quieter", "volume-down", false),
        (icons::SCREEN_ROTATION, "Turn the screen", "rotate", false),
        (icons::FULLSCREEN, "Full screen", "fullscreen", false),
        ("", "", "", false),
        (
            icons::PHOTO_CAMERA,
            "Take a screenshot",
            "screenshot",
            false,
        ),
        if recording {
            (icons::STOP, "Stop recording", "record", true)
        } else {
            (icons::VIDEOCAM, "Record a video", "record", false)
        },
        (
            icons::CONTENT_PASTE,
            "Paste text from this PC",
            "paste",
            false,
        ),
        (icons::FOLDER, "Get files from Android", "files", false),
        if v.editor.is_some() {
            (icons::SAVE, "Save the keys", "keys", true)
        } else {
            (icons::KEYBOARD, "Set up game keys", "keys", false)
        },
        if making {
            (icons::STOP, "Finish the macro", "macro", true)
        } else {
            (icons::FIBER_MANUAL_RECORD, "Record a macro", "macro", false)
        },
        (icons::PLAY_ARROW, "Play the macro", "play", false),
        (icons::SPEED, "Speed and memory", "stats", v.overlay),
    ];
    let pill = Rect::new(
        r.x + 2.0 * s,
        r.y + (EDGE - 7.0) * s,
        r.w - 9.0 * s,
        r.h - 2.0 * (EDGE - 7.0) * s,
    );
    u.g.fill(pill, 18.0 * s, ui::PANEL);
    u.g.outline(pill, 18.0 * s, 1.0, ui::LINE);
    let step = ((pill.h - 12.0 * s) / (items.len() as f32 - 1.0)).min(46.0 * s);
    let mut y = pill.y + 6.0 * s;
    let mut tip = None;
    for (icon, hint, name, on) in items {
        if name.is_empty() {
            u.g.fill(
                Rect::new(pill.x + 14.0 * s, y + step * 0.25, pill.w - 28.0 * s, 1.0),
                0.0,
                ui::LINE,
            );
            y += step * 0.5;
            continue;
        }
        let h = (step - 4.0 * s).min(42.0 * s);
        let b = Rect::new(pill.x + (pill.w - 42.0 * s) / 2.0, y, 42.0 * s, h);
        if u.icon_button(b, icon, on) {
            *clicked = Some(name);
        }
        if u.hover(b) {
            tip = Some((b, hint));
        }
        y += step;
    }
    if let Some((b, hint)) = tip {
        let f = u.font(ui::SMALL);
        let w = u.g.text_width(hint, f) + 24.0 * s;
        let t = Rect::new(
            pill.x - w - 8.0 * s,
            b.y + (b.h - 30.0 * s) / 2.0,
            w,
            30.0 * s,
        );
        u.g.shadow(t, 10.0 * s, 10.0 * s, rgba(0, 0.5));
        u.g.fill(t, 10.0 * s, ui::HOVER);
        u.g.text_centered(t, hint, f, ui::TEXT);
    }
}

fn draw_editor(u: &mut Ui, e: &Editor, screen: Rect, turns: u8, tool: &mut Option<Tool>) {
    let s = u.scale;
    u.g.fill(screen, 0.0, rgba(0x05070B, 0.45));
    let place = |p: (f32, f32)| {
        let (x, y) = rotate(turns, p);
        (screen.x + x * screen.w, screen.y + y * screen.h)
    };
    let small = u.font(ui::STRONG);
    let marker = |u: &mut Ui, (x, y): (f32, f32), text: &str, hot: bool| {
        let r = 19.0 * s;
        let b = Rect::new(x - r, y - r, r * 2.0, r * 2.0);
        u.g.fill(
            b,
            r,
            if hot {
                ui::ACCENT
            } else {
                rgba(0x1E2430, 0.92)
            },
        );
        u.g.outline(b, r, 1.5 * s, ui::ACCENT);
        u.g.text_centered(b, text, small, if hot { ui::ON_ACCENT } else { ui::TEXT });
    };
    if let Some(l) = e.profile.look {
        marker(u, place((l.x, l.y)), "Aim", false);
    }
    for (i, b) in e.profile.bindings.iter().enumerate() {
        let hot = e.waiting == Some(i);
        match b.action {
            Action::Tap { x, y } => marker(u, place((x, y)), &b.key, hot),
            Action::Stick {
                x,
                y,
                radius,
                dx,
                dy,
            } => {
                marker(
                    u,
                    place((x + dx * radius * 0.6, y + dy * radius * 0.6)),
                    &b.key,
                    hot,
                );
            }
            Action::Swipe { x, y, to_x, to_y } => {
                for k in 1..8 {
                    let t = k as f32 / 8.0;
                    let (px, py) = place((x + (to_x - x) * t, y + (to_y - y) * t));
                    u.g.fill(
                        Rect::new(px - 3.0 * s, py - 3.0 * s, 6.0 * s, 6.0 * s),
                        3.0 * s,
                        ui::ACCENT,
                    );
                }
                marker(u, place((x, y)), &b.key, hot);
            }
        }
    }
    let tools = [
        ("Tap", Tool::Tap),
        ("Stick", Tool::Stick),
        ("Aim", Tool::Look),
        ("Swipe", Tool::Swipe),
        ("Delete", Tool::Delete),
    ];
    let bw = 76.0 * s;
    let panel = Rect::new(
        screen.x + (screen.w - bw * 5.0) / 2.0 - 8.0 * s,
        screen.y + 10.0 * s,
        bw * 5.0 + 16.0 * s,
        44.0 * s,
    );
    u.g.fill(
        Rect {
            h: panel.h + 28.0 * s,
            ..panel
        },
        10.0 * s,
        ui::PANEL,
    );
    for (i, (label, t)) in tools.into_iter().enumerate() {
        let r = Rect::new(
            panel.x + 8.0 * s + bw * i as f32,
            panel.y + 6.0 * s,
            bw - 4.0 * s,
            32.0 * s,
        );
        if u.button(
            r,
            label,
            if e.tool == t {
                Kind::Primary
            } else {
                Kind::Quiet
            },
        ) {
            *tool = Some(t);
        }
    }
    let hint = if e.waiting.is_some() {
        "Press the key to use"
    } else {
        "Click the screen to add. Drag to move."
    };
    let f = u.font(ui::SMALL);
    let r = Rect::new(panel.x, panel.y + panel.h + 4.0 * s, panel.w, 24.0 * s);
    u.g.text_centered(r, hint, f, ui::TEXT);
}

impl ApplicationHandler<Event> for Viewer {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = crate::gfx::window_attributes()
            .with_title(format!("{} \u{2013} Halcyon", self.instance.name))
            .with_inner_size(LogicalSize::new(960.0, 540.0));
        let made = el
            .create_window(attrs)
            .map_err(|e| e.to_string())
            .and_then(|w| {
                let w = Arc::new(w);
                Gfx::new(w.clone()).map(|g| (w, g))
            });
        match made {
            Ok((w, g)) => {
                self.window = Some(w);
                self.gfx = Some(g);
                self.fit_window();
                self.redraw();
            }
            Err(e) => {
                eprintln!("halcyon: {e}");
                el.exit();
            }
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, event: Event) {
        match event {
            Event::Frame => {
                self.stats.frame();
                self.redraw();
            }
            Event::Uncover(why) => {
                self.ready = true;
                self.say(&why);
            }
            Event::Ready(took) => {
                self.ready = true;
                println!("ready in {:.1} s", took.as_secs_f32());
                self.redraw();
            }
            Event::Message(m) => self.say(m),
            Event::Thumb => self.save_thumb(),
            Event::Working(w) => {
                self.working = w;
                self.redraw();
            }
            Event::App(app, rotation) => {
                // The picture has to turn against Android's rotation.
                let turns = (4 - rotation) & 3;
                if turns != self.turns {
                    self.turns = turns;
                    let _ = self.touch.release_all();
                    self.fit_window();
                }
                if app == self.app {
                    return self.redraw();
                }
                self.app = app;
                if self.editor.is_none() {
                    self.load_profile();
                }
            }
            Event::Command(line, mut s) => {
                let reply = self
                    .command(&line)
                    .unwrap_or_else(|e| format!("error: {e}"));
                let _ = writeln!(s, "{reply}");
            }
            Event::VmStopped => el.exit(),
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (true, DeviceEvent::MouseMotion { delta }) = (self.captured, event)
            && let Some(m) = &mut self.mapper
        {
            let (dx, dy) = (
                delta.0 as f32 / self.screen.w,
                delta.1 as f32 / self.screen.h,
            );
            let (x, y) = unrotate(self.turns, (0.5 + dx, 0.5 + dy));
            let _ = m.look(x - 0.5, y - 0.5, &mut self.touch);
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                if self.closing {
                    return;
                }
                self.save_thumb();
                self.closing = true;
                self.say("Shutting down Android\u{2026}");
                let (m, name, proxy) = (
                    self.manager.clone(),
                    self.instance.name.clone(),
                    self.proxy.clone(),
                );
                std::thread::spawn(move || {
                    let _ = m.stop(&name);
                    let _ = proxy.send_event(Event::VmStopped);
                });
            }
            WindowEvent::Resized(s) => {
                if let Some(g) = &mut self.gfx {
                    g.resize(s.width, s.height);
                }
                self.redraw();
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::DroppedFile(p) => self.dropped(p),
            WindowEvent::Focused(on) => {
                self.focused = on;
                if !on {
                    self.save_thumb();
                }
                if !on {
                    self.set_captured(false);
                    self.release_input();
                }
                let _ = self.power.send(on);
                self.clip(if on { Clip::ToGuest } else { Clip::ToHost });
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.input.pointer = (position.x as f32, position.y as f32);
                if self.editor.is_some() {
                    if self.input.down {
                        self.editor_drag();
                    }
                    self.redraw();
                } else if self.pointer_down {
                    let p = self.to_guest(self.input.pointer);
                    self.finger(POINTER_SLOT, Some(p));
                } else if !self.screen.contains(self.input.pointer) {
                    self.redraw();
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                let on_screen = self.screen.contains(self.input.pointer);
                if self.captured {
                    let name = match button {
                        MouseButton::Left => "Mouse1",
                        MouseButton::Right => "Mouse2",
                        MouseButton::Middle => "Mouse3",
                        _ => return,
                    };
                    self.mapped(name, down);
                    return;
                }
                match button {
                    MouseButton::Left => {
                        self.input.down = down;
                        if down {
                            (self.input.pressed, self.input.origin) = (true, self.input.pointer);
                            if self.editor.is_some() {
                                let s = self
                                    .window
                                    .as_ref()
                                    .map_or(1.0, |w| w.scale_factor() as f32);
                                // The tool panel sits at the top of the screen.
                                if self.input.pointer.1 > self.screen.y + 60.0 * s {
                                    self.editor_press();
                                }
                            } else if on_screen {
                                self.pointer_down = true;
                                let p = self.to_guest(self.input.pointer);
                                self.finger(POINTER_SLOT, Some(p));
                            }
                        } else {
                            self.input.released = true;
                            if let Some(e) = &mut self.editor {
                                e.drag = None;
                            }
                            if std::mem::take(&mut self.pointer_down) {
                                self.finger(POINTER_SLOT, None);
                            }
                        }
                        self.redraw();
                    }
                    MouseButton::Right if down && on_screen && self.editor.is_none() => {
                        let _ = self.action("back");
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                if self.pointer_down
                    || self.editor.is_some()
                    || !self.screen.contains(self.input.pointer)
                {
                    return;
                }
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => p.y as f32 / 40.0,
                };
                // Android scrolls by finger, so drag one from the pointer.
                let start = self.input.pointer;
                let y = self.scroll.map_or(start.1, |(_, y, _)| y) + lines * 60.0;
                if self.scroll.is_none() {
                    let p = self.to_guest(start);
                    self.finger(POINTER_SLOT, Some(p));
                }
                let x = self.scroll.map_or(start.0, |(x, _, _)| x);
                self.scroll = Some((x, y, Instant::now()));
                let p = self.to_guest((x, y));
                self.finger(POINTER_SLOT, Some(p));
                if y < self.screen.y || y > self.screen.y + self.screen.h {
                    self.scroll = None;
                    self.finger(POINTER_SLOT, None);
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if let PhysicalKey::Code(code) = event.physical_key {
                    self.key(code, event.state == ElementState::Pressed, event.repeat);
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        if !self.instance.vm.is_running() {
            if !self.closing && !self.ready && !self.instance.vm.wants_restart() {
                eprintln!(
                    "halcyon: the virtual machine stopped; see {}",
                    self.instance.spec.dir.join("vmm.log").display()
                );
            }
            el.exit();
            return;
        }
        self.poll_gamepads();
        let mut wait = Duration::from_millis(
            if self
                .pads
                .as_ref()
                .is_some_and(|p| p.gamepads().next().is_some())
            {
                4
            } else {
                250
            },
        );
        if let Some(m) = &mut self.mapper
            && m.busy()
        {
            let _ = m.tick(&mut self.touch);
            wait = Duration::from_millis(8);
        }
        if let Some((p, start)) = &mut self.player {
            match p.advance(start.elapsed(), &mut self.touch) {
                Ok(Some(next)) => wait = wait.min(next.saturating_sub(start.elapsed())),
                _ => {
                    self.player = None;
                    self.say("Macro finished");
                }
            }
        }
        if let Some((_, _, at)) = self.scroll {
            if at.elapsed() > Duration::from_millis(90) {
                self.scroll = None;
                self.finger(POINTER_SLOT, None);
            } else {
                wait = wait.min(Duration::from_millis(20));
            }
        }
        if self
            .message
            .as_ref()
            .is_some_and(|(_, t)| t.elapsed() > Duration::from_secs(4))
        {
            self.message = None;
            self.redraw();
        }
        if self.overlay && self.stats.updated.elapsed() > Duration::from_millis(500) {
            self.redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(Instant::now() + wait));
    }
}

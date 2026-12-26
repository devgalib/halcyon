//! Measures the real program through its command line: start time, idle use, scrolling, disk.
//!
//! Usage: `halcyon-bench [image] [runs]`. It uses a temporary instance and prints Markdown.
#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    linux::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("halcyon-bench: only Linux is supported so far");
    std::process::exit(1);
}

#[cfg(target_os = "linux")]
mod linux {
    use halcyon_core::manager::Manager;
    use std::error::Error;
    use std::f32::consts::TAU;
    use std::fs;
    use std::io::{Read, Write};
    use std::os::unix::fs::MetadataExt;
    use std::os::unix::net::UnixStream;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Command, Stdio};
    use std::thread::sleep;
    use std::time::{Duration, Instant};

    type Res<T> = Result<T, Box<dyn Error>>;
    const NAME: &str = "bench-tmp";

    struct Bench {
        app: PathBuf,
        socket: PathBuf,
        window: Option<Child>,
    }

    impl Bench {
        fn cli(&self, args: &[&str]) -> Res<String> {
            let o = Command::new(&self.app).args(args).output()?;
            if !o.status.success() {
                return Err(String::from_utf8_lossy(&o.stderr).into_owned().into());
            }
            Ok(String::from_utf8_lossy(&o.stdout).into_owned())
        }

        fn ctl(&self, line: &str) -> Res<String> {
            let mut s = UnixStream::connect(&self.socket)?;
            writeln!(s, "{line}")?;
            let mut out = String::new();
            s.read_to_string(&mut out)?;
            Ok(out)
        }

        /// Opens the instance window and returns the seconds until Android is ready.
        fn open(&mut self) -> Res<f32> {
            let start = Instant::now();
            self.window = Some(
                Command::new(&self.app)
                    .args(["view", NAME])
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()?,
            );
            while !self.ctl("stats").is_ok_and(|s| s.contains("ready=true")) {
                if start.elapsed() > Duration::from_secs(120) {
                    return Err("Android was not ready after 120 s".into());
                }
                sleep(Duration::from_millis(50));
            }
            Ok(start.elapsed().as_secs_f32())
        }

        fn close(&mut self) -> Res<f32> {
            let start = Instant::now();
            self.cli(&["stop", NAME])?;
            if let Some(mut w) = self.window.take() {
                w.wait()?;
            }
            Ok(start.elapsed().as_secs_f32())
        }

        /// The process ids of the window and everything it started.
        fn processes(&self) -> Vec<u32> {
            let mut all: Vec<u32> = self.window.iter().map(Child::id).collect();
            let mut n = 0;
            while n < all.len() {
                let tasks = format!("/proc/{}/task", all[n]);
                for t in fs::read_dir(tasks).into_iter().flatten().flatten() {
                    let list = fs::read_to_string(t.path().join("children")).unwrap_or_default();
                    all.extend(
                        list.split_whitespace()
                            .filter_map(|p| p.parse::<u32>().ok()),
                    );
                }
                n += 1;
            }
            all
        }

        /// Proportional memory (shared pages counted once) in MiB: window, everything else.
        fn memory(&self) -> (u64, u64) {
            let pss = |pid: &u32| {
                fs::read_to_string(format!("/proc/{pid}/smaps_rollup"))
                    .unwrap_or_default()
                    .lines()
                    .find_map(|l| {
                        l.strip_prefix("Pss:")?
                            .split_whitespace()
                            .next()?
                            .parse()
                            .ok()
                    })
                    .unwrap_or(0u64)
            };
            let all = self.processes();
            let Some((window, rest)) = all.split_first() else {
                return (0, 0);
            };
            (pss(window) / 1024, rest.iter().map(pss).sum::<u64>() / 1024)
        }

        /// Processor use of everything over some seconds, in percent of one core.
        fn cpu(&self, seconds: u64) -> f32 {
            let ticks = || -> u64 {
                self.processes()
                    .iter()
                    .filter_map(|p| {
                        let s = fs::read_to_string(format!("/proc/{p}/stat")).ok()?;
                        let f: Vec<&str> = s.rsplit_once(')')?.1.split_whitespace().collect();
                        Some(f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?)
                    })
                    .sum()
            };
            let (a, t) = (ticks(), Instant::now());
            sleep(Duration::from_secs(seconds));
            ticks().saturating_sub(a) as f32 / t.elapsed().as_secs_f32()
        }

        /// Scrolls the Settings list with a finger and samples the frame statistics.
        fn scroll(&self, seconds: u64) -> Res<(Vec<f32>, f32, f32)> {
            self.cli(&["shell", NAME, "am start -W -a android.settings.SETTINGS"])?;
            sleep(Duration::from_secs(3));
            let (start, mut next) = (Instant::now(), 2);
            let (mut fps, mut worst) = (Vec::new(), 0f32);
            let (mut cpu, mut samples) = (0.0, 0);
            while start.elapsed().as_secs() < seconds + 2 {
                let t = start.elapsed().as_secs_f32();
                self.ctl(&format!("touch 0.5 {}", 0.55 + 0.3 * (t * TAU / 1.6).sin()))?;
                if start.elapsed().as_secs() >= next {
                    next += 1;
                    let s = self.ctl("stats")?;
                    let number = |before: &str| -> f32 {
                        s.split(before)
                            .next()
                            .and_then(|l| {
                                l.split_whitespace()
                                    .last()?
                                    .trim_end_matches('%')
                                    .parse()
                                    .ok()
                            })
                            .unwrap_or(0.0)
                    };
                    fps.push(number(" FPS"));
                    worst = worst.max(number(" ms"));
                    cpu += number("   RAM");
                    samples += 1;
                }
                sleep(Duration::from_millis(4));
            }
            self.ctl("release")?;
            Ok((fps, worst, cpu / samples.max(1) as f32))
        }
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = self.cli(&["stop", NAME]);
            if let Some(mut w) = self.window.take() {
                let _ = w.wait();
            }
            let _ = self.cli(&["delete", NAME, "--yes"]);
        }
    }

    /// Space really used on disk, in MB.
    fn disk(path: &Path) -> u64 {
        fn blocks(p: &Path) -> u64 {
            let Ok(m) = p.symlink_metadata() else {
                return 0;
            };
            let inside = if m.is_dir() {
                fs::read_dir(p)
                    .into_iter()
                    .flatten()
                    .flatten()
                    .map(|e| blocks(&e.path()))
                    .sum()
            } else {
                0
            };
            m.blocks() + inside
        }
        blocks(path) * 512 / 1_000_000
    }

    fn average(v: &[f32]) -> f32 {
        v.iter().sum::<f32>() / v.len().max(1) as f32
    }

    pub fn run() -> Res<()> {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let image = args.first().map_or("android-17", String::as_str);
        let runs: usize = args.get(1).map_or(Ok(5), |n| n.parse())?;
        let m = Manager::open_default()?;
        let app = std::env::current_exe()?.with_file_name("halcyon");
        let mut b = Bench {
            app,
            socket: m.run_dir().join(format!("{NAME}-app.sock")),
            window: None,
        };
        let image_setting = format!("image={image}");
        b.cli(&["create", NAME, &image_setting, "width=1280", "height=720"])?;

        println!("| Measurement ({image}, 1280x720, 4 CPUs, 3 GB) | Result |\n|---|---|");
        println!("| First start of a new instance | {:.1} s |", b.open()?);
        sleep(Duration::from_secs(15));
        println!("| Stop | {:.1} s |", b.close()?);
        let mut boots = Vec::new();
        for _ in 0..runs {
            boots.push(b.open()?);
            sleep(Duration::from_secs(3));
            b.close()?;
        }
        let (low, high) = boots
            .iter()
            .fold((f32::MAX, 0f32), |(l, h), v| (l.min(*v), h.max(*v)));
        println!(
            "| Start, {runs} runs | average {:.1} s ({low:.1} to {high:.1}) |",
            average(&boots)
        );

        b.open()?;
        sleep(Duration::from_secs(90));
        let (window, vm) = b.memory();
        println!(
            "| Memory when idle | {} MiB (window {window}, Android {vm}) |",
            window + vm
        );
        println!("| Processor when idle | {:.0}% of one core |", b.cpu(20));
        b.close()?;

        for limit in [60, 120, 240] {
            b.cli(&["set", NAME, &format!("fps={limit}")])?;
            b.open()?;
            sleep(Duration::from_secs(20));
            let (fps, worst, cpu) = b.scroll(10)?;
            let low = fps.iter().copied().fold(f32::MAX, f32::min);
            println!(
                "| Scrolling, limit {limit} FPS | average {:.0}, lowest second {low:.0}, longest gap {worst:.1} ms, processor {cpu:.0}% |",
                average(&fps)
            );
            b.close()?;
        }
        println!(
            "| Disk: Android version (shared) | {} MB |",
            disk(&m.root().join("base").join(image))
        );
        println!(
            "| Disk: virtual machine program (shared) | {} MB |",
            disk(&m.root().join("tools"))
        );
        println!(
            "| Disk: this instance after use | {} MB |",
            disk(&m.root().join("instances").join(NAME))
        );
        Ok(())
    }
}

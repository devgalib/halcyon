//! Command line interface.
use halcyon_core::adb::Adb;
use halcyon_core::catalog;
use halcyon_core::config::Config;
use halcyon_core::manager::Manager;
use std::io::{self, Write};
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

const HELP: &str = "\
Halcyon, an Android emulator

  halcyon                               open the manager window
  halcyon list                          show instances
  halcyon images                        show installed Android versions
  halcyon install-android <version>     download and install an Android version: android-17, android-14
  halcyon import-android <name> <zip>   install an Android image zip from this PC
  halcyon check                         check whether this PC is ready
  halcyon version                       show the version of Halcyon
  halcyon create <name> [key=value ...] create an instance
  halcyon set <name> key=value ...      change settings (applies at next start)
  halcyon show <name>                   show settings
  halcyon start <name>                  start in the background
  halcyon run <name>                    start in the foreground, without a window
  halcyon view <name>                   start in a window
  halcyon ctl <name> <command>          control an open window: tap, key, press, shot, stats
  halcyon stop|restart <name>
  halcyon clone <name> <new name>
  halcyon delete <name> --yes
  halcyon install <name> <file.apk>
  halcyon push <name> <file> <android path>
  halcyon pull <name> <android path> <file>
  halcyon shell <name> <command ...>
  halcyon screenshot <name> <file.png>";

fn show_progress(step: &str, percent: u32) -> bool {
    print!("\r{step} {percent}%        ");
    let _ = io::stdout().flush();
    true
}

const BOOT_TIMEOUT: Duration = Duration::from_secs(120);

fn apply(config: &mut Config, settings: &[String]) -> io::Result<()> {
    for s in settings {
        let (k, v) = s
            .split_once('=')
            .ok_or_else(|| io::Error::other(format!("expected key=value, not {s:?}")))?;
        if k == "cid" {
            return Err(io::Error::other("cid is assigned automatically"));
        }
        config.set(k, v).map_err(io::Error::other)?;
    }
    Ok(())
}

pub fn run(args: &[String]) -> io::Result<()> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    if matches!(words[..], ["version" | "--version" | "-V"]) {
        println!("halcyon {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if matches!(words[..], ["help" | "--help" | "-h"]) {
        println!("{HELP}");
        return Ok(());
    }
    let m = Manager::open_default()?;
    match words[..] {
        [] => crate::manager_ui::run(m).map_err(io::Error::other),
        ["list"] => {
            for n in m.list()? {
                let c = m.config(&n)?;
                let state = if m.is_running(&n) {
                    "running"
                } else {
                    "stopped"
                };
                println!(
                    "{n:<20} {state:<8} {} {}x{} {} MiB",
                    c.image, c.width, c.height, c.memory_mib
                );
            }
            Ok(())
        }
        ["images"] => {
            m.images().iter().for_each(|i| println!("{i}"));
            Ok(())
        }
        ["install-android", id] => {
            catalog::install(&m, id, &mut show_progress)?;
            println!();
            Ok(())
        }
        ["import-android", id, zip] => {
            catalog::import(&m, id, Path::new(zip), &mut show_progress)?;
            println!();
            Ok(())
        }
        ["remove-android", id] => catalog::uninstall(&m, id),
        ["check"] => {
            for c in halcyon_core::check::run(&m) {
                let mark = match c.ok {
                    Some(true) => "ok     ",
                    Some(false) => "PROBLEM",
                    None => "limited",
                };
                println!("{mark}  {:<22} {}", c.name, c.detail);
            }
            Ok(())
        }
        ["create", name, ..] => {
            let mut c = Config::default();
            apply(&mut c, &args[2..])?;
            m.create(name, c)
        }
        ["set", name, _, ..] => {
            let mut c = m.config(name)?;
            let disk = c.disk_gib;
            apply(&mut c, &args[2..])?;
            if c.disk_gib != disk {
                return Err(io::Error::other(
                    "disk size can only be chosen when creating an instance",
                ));
            }
            m.save_config(name, &c)
        }
        ["show", name] => {
            print!("{}", m.config(name)?.to_text());
            Ok(())
        }
        ["start", name] => start(&m, name),
        ["view", name] => crate::viewer::run(m, name).map_err(io::Error::other),
        ["ctl", name, _, ..] => {
            let mut s = halcyon_core::ipc::connect(&m.run_dir().join(format!("{name}-app.sock")))
                .map_err(|_| io::Error::other(format!("{name:?} has no open window")))?;
            writeln!(s, "{}", args[2..].join(" "))?;
            io::copy(&mut s, &mut io::stdout())?;
            Ok(())
        }
        ["run", name] => foreground(&m, name),
        ["stop", name] => m.stop(name),
        ["restart", name] => {
            m.stop(name)?;
            start(&m, name)
        }
        ["clone", name, new] => m.clone_instance(name, new),
        ["delete", name, "--yes"] => m.delete(name),
        ["delete", ..] => Err(io::Error::other(
            "this erases the instance's data; add --yes to confirm",
        )),
        ["install", name, apk] => Adb::install(
            m.config(name)?.cid,
            Duration::from_secs(1800),
            Path::new(apk),
        ),
        ["push", name, file, target] => m.patient_adb(name)?.push(Path::new(file), target),
        ["pull", name, source, file] => m.patient_adb(name)?.pull(source, Path::new(file)),
        ["screenshot", name, file] => {
            let png = m.adb(name)?.exec("screencap -p")?;
            if !png.starts_with(b"\x89PNG") {
                return Err(io::Error::other("Android did not return a screenshot"));
            }
            std::fs::write(file, png)
        }
        ["shell", name, ref command @ ..] if !command.is_empty() => {
            let out = m.patient_adb(name)?.shell(&command.join(" "))?;
            io::stdout().write_all(&out.stdout)?;
            io::stderr().write_all(&out.stderr)?;
            if out.code != 0 {
                std::process::exit(out.code.into());
            }
            Ok(())
        }
        _ => Err(io::Error::other(format!(
            "unknown command; try `halcyon help`\n\n{HELP}"
        ))),
    }
}

/// Starts the VM in a separate process that outlives this one, and waits until Android is ready.
fn start(m: &Manager, name: &str) -> io::Result<()> {
    if m.is_running(name) {
        return Err(io::Error::other(format!("{name:?} is already running")));
    }
    let log_path = m.dir(name).join("halcyon.log");
    let log = std::fs::File::create(&log_path)?;
    let mut cmd = halcyon_vm::helper(std::env::current_exe()?);
    cmd.args(["run", name])
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log);
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd.spawn()?;
    let begin = Instant::now();
    while begin.elapsed() < BOOT_TIMEOUT {
        if child.try_wait()?.is_some() {
            let text = std::fs::read_to_string(&log_path)?;
            return Err(io::Error::other(format!("start failed: {}", text.trim())));
        }
        if std::fs::read_to_string(&log_path)?.contains("ready") {
            println!(
                "{name} is ready after {:.1} s",
                begin.elapsed().as_secs_f32()
            );
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(io::Error::other("Android did not finish booting in time"))
}

fn foreground(m: &Manager, name: &str) -> io::Result<()> {
    let mut i = m.start(name, None)?;
    let took = i.wait_ready(BOOT_TIMEOUT)?;
    println!("ready in {:.1} s", took.as_secs_f32());
    while i.vm.is_running() {
        std::thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

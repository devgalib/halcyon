#[cfg_attr(windows, path = "no_audio.rs")]
mod audio;
mod cli;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
mod compat;
mod gfx;
mod icons;
mod keys;
mod manager_ui;
mod pick;
mod ui;
mod viewer;

/// Closes the console window that Windows opens when the program is started from the desktop.
#[cfg(windows)]
fn hide_own_console() {
    use windows_sys::Win32::System::Console::{FreeConsole, GetConsoleProcessList};
    let mut ids = [0; 2];
    // SAFETY: the buffer has the stated length. Being alone means nobody typed our command there.
    unsafe {
        if GetConsoleProcessList(ids.as_mut_ptr(), 2) == 1 {
            FreeConsole();
        }
    }
}

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    hide_own_console();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("halcyon: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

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

/// The program file, for starting ourselves again. After an update under a running window, Linux
/// reports the old, deleted file; the new one is at the same place.
fn own_program() -> std::io::Result<std::path::PathBuf> {
    let path = std::env::current_exe()?;
    if cfg!(target_os = "linux") && !path.exists() {
        return Ok(without_deleted_mark(path));
    }
    Ok(path)
}

fn without_deleted_mark(path: std::path::PathBuf) -> std::path::PathBuf {
    match path.to_str().and_then(|p| p.strip_suffix(" (deleted)")) {
        Some(p) => p.into(),
        None => path,
    }
}

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    hide_own_console();
    halcyon_vm::raise_file_limit();
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("halcyon: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn finds_the_new_program_after_an_update() {
        let clean = |p: &str| super::without_deleted_mark(p.into());
        assert_eq!(clean("/a/halcyon (deleted)").to_str(), Some("/a/halcyon"));
        assert_eq!(clean("/a/halcyon").to_str(), Some("/a/halcyon"));
    }
}

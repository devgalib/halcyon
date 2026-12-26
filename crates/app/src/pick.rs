//! Asks for a file with the desktop's own file window.
use std::io;
use std::path::PathBuf;
use std::process::Stdio;

/// Returns `None` when the user cancels.
#[cfg(not(windows))]
pub fn zip(title: &str) -> io::Result<Option<PathBuf>> {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let kde = ["--title", title, "--getopenfilename", &home, "*.zip"];
    let title = format!("--title={title}");
    let gnome = ["--file-selection", &title, "--file-filter=*.zip"];
    for (program, args) in [("kdialog", &kde[..]), ("zenity", &gnome[..])] {
        match run(program, args) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            other => return other,
        }
    }
    Err(io::Error::other(
        "no file window available; install kdialog or zenity, or use: halcyon import-android <name> <file.zip>",
    ))
}

#[cfg(windows)]
pub fn zip(title: &str) -> io::Result<Option<PathBuf>> {
    let script = format!(
        "[Console]::OutputEncoding = [Text.Encoding]::UTF8; Add-Type -AssemblyName System.Windows.Forms; \
         $d = New-Object System.Windows.Forms.OpenFileDialog; $d.Title = '{title}'; $d.Filter = 'Zip|*.zip'; \
         if ($d.ShowDialog() -eq 'OK') {{ $d.FileName }}"
    );
    run(
        "powershell.exe",
        &["-NoProfile", "-STA", "-Command", &script],
    )
}

fn run(program: &str, args: &[&str]) -> io::Result<Option<PathBuf>> {
    let out = halcyon_vm::helper(program)
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()?;
    let path = String::from_utf8_lossy(&out.stdout);
    let path = path.trim_end_matches(['\r', '\n']);
    Ok((!path.is_empty()).then(|| path.into()))
}

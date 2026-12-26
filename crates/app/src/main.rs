mod audio;
mod cli;
mod gfx;
mod keys;
mod manager_ui;
mod ui;
mod viewer;

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match cli::run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("halcyon: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

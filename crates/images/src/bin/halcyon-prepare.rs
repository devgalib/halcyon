//! `halcyon-prepare <images> <out>`: builds the shared base files for one Android version.
use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [images, out] = &args[..] else {
        eprintln!("usage: halcyon-prepare <directory with *.img> <output directory>");
        return ExitCode::from(2);
    };
    match halcyon_images::prepare::prepare_base(Path::new(images), Path::new(out)) {
        Ok(b) => {
            println!("ready: {}", b.dir.display());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("could not prepare the Android image: {e}");
            ExitCode::FAILURE
        }
    }
}

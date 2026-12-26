//! `halcyon-mkinstance <base> <instance dir> <data GiB> [key=value ...]`: instance disk and initrd.
use halcyon_images::prepare::{Base, create_data_disk};
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [base, dir, gib, settings @ ..] = &args[..] else {
        return Err(
            "usage: halcyon-mkinstance <base> <instance dir> <data GiB> [key=value ...]".into(),
        );
    };
    let dir = PathBuf::from(dir);
    std::fs::create_dir_all(&dir)?;
    let settings: Vec<_> = settings
        .iter()
        .filter_map(|s| s.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect();
    Base { dir: base.into() }.write_initrd(&dir.join("initrd"), &settings)?;
    let disk = dir.join("data.img");
    if !disk.exists() {
        create_data_disk(
            &disk,
            gib.parse::<u64>()? << 30,
            u64::from(std::process::id()),
        )?;
    }
    Ok(())
}

//! Prints what the VM monitor sends to our display server: `probe <socket> <seconds>`.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use halcyon_display::{Pixels, wayland::*};
    use std::sync::{Arc, atomic::*};
    let a: Vec<String> = std::env::args().collect();
    let n = Arc::new(AtomicU64::new(0));
    let c = n.clone();
    let formats = [FOURCC_AR24, FOURCC_XR24, FOURCC_AB24, FOURCC_XB24].map(|f| (f, 0));
    let s = Server::start(a[1].as_ref(), formats.into(), move || {
        c.fetch_add(1, Ordering::Relaxed);
    })?;
    let mut last = 0;
    for t in 0..a[2].parse::<u32>()? {
        std::thread::sleep(std::time::Duration::from_secs(1));
        let now = n.load(Ordering::Relaxed);
        if let Some(f) = s.latest.get() {
            let kind = match &f.pixels {
                Pixels::Shm(p) => format!("shm stride {}", p.stride),
                Pixels::Dmabuf(d) => {
                    format!("dmabuf stride {} modifier {:#x}", d.stride, d.modifier)
                }
            };
            let code = String::from_utf8_lossy(&f.fourcc.to_le_bytes()).into_owned();
            println!(
                "{t}s fps={} {}x{} {code} {kind}",
                now - last,
                f.width,
                f.height
            );
        } else {
            println!("{t}s no frame yet");
        }
        last = now;
    }
    Ok(())
}

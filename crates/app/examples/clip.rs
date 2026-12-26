//! Test helper: `clip get` prints the clipboard, `clip set <text> <seconds>` offers a text for a while.
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut c = arboard::Clipboard::new()?;
    match a.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["get"] => println!("{}", c.get_text()?),
        ["set", text, seconds] => {
            c.set_text(text)?;
            std::thread::sleep(std::time::Duration::from_secs(seconds.parse()?));
        }
        _ => return Err("usage: clip get | clip set <text> <seconds>".into()),
    }
    Ok(())
}

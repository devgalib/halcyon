//! Reads and writes Android's clipboard through its system service.
//!
//! Android has no clipboard shell command, so this speaks the service's own data format (checked on Android 14 and 17).
//! If a later version changes the format, reading returns an error instead of wrong text.
use crate::adb::Adb;
use std::fmt::Write;
use std::io;
use std::time::Duration;

const SET: u32 = 1;
const GET: u32 = 4;
/// Every four bytes become one command argument, so very long texts are refused.
pub const MAX_TEXT: usize = 64 * 1024;
const CALLER: &str = "s16 com.android.shell i32 -1 i32 0 i32 0";

/// API level of the last version with the shorter format.
const SHORT_FORMAT: u32 = 34;

fn is_short(cid: u32) -> io::Result<bool> {
    let api = Adb::connect(cid, Duration::from_secs(10))?.shell("getprop ro.build.version.sdk")?;
    Ok(api
        .text()
        .trim()
        .parse()
        .is_ok_and(|v: u32| v <= SHORT_FORMAT))
}

pub fn set(cid: u32, text: &str) -> io::Result<()> {
    let command = set_command(text, is_short(cid)?)?;
    let out = Adb::connect(cid, Duration::from_secs(10))?.shell(&command)?;
    match words(&out.text()).first() {
        Some(0) => Ok(()),
        _ => Err(io::Error::other("Android refused the clipboard text")),
    }
}

/// Text on the clipboard, or `None` if it is empty or holds something else.
pub fn get(cid: u32) -> io::Result<Option<String>> {
    let command = format!("service call clipboard {GET} {CALLER}");
    let out = Adb::connect(cid, Duration::from_secs(10))?.shell(&command)?;
    Ok(parse(&words(&out.text()), is_short(cid)?))
}

fn set_command(text: &str, short: bool) -> io::Result<String> {
    if text.len() > MAX_TEXT {
        return Err(io::Error::other(
            "this text is too long to share with Android (limit 64 KB)",
        ));
    }
    let mut c = format!("service call clipboard {SET}");
    let mut put = |v: i32| {
        let _ = write!(c, " i32 {v}");
    };
    // ClipData present; label: plain text, null.
    [1, 1, -1].into_iter().for_each(&mut put);
    // One MIME type, as UTF-16 with terminator and padding.
    [1, 10].into_iter().for_each(&mut put);
    let mut mime: Vec<u8> = "text/plain"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    mime.resize(24, 0);
    le_words(&mime).for_each(&mut put);
    // No extras, time stamp, not styled, not classified, no confidences.
    [-1, 0, 0, 0, 3, 0].into_iter().for_each(&mut put);
    if !short {
        [0, 0, 0, -1].into_iter().for_each(&mut put);
    }
    // No icon.
    put(0);
    // One item with plain text.
    [1, 1, text.len() as i32].into_iter().for_each(&mut put);
    let mut bytes = text.as_bytes().to_vec();
    bytes.resize((text.len() + 1).next_multiple_of(4), 0);
    le_words(&bytes).for_each(&mut put);
    // No HTML, intent, link, activity or text links; newer versions also have an intent sender.
    put(-1);
    (0..if short { 4 } else { 5 }).for_each(|_| put(0));
    c.push(' ');
    c.push_str(CALLER);
    Ok(c)
}

fn le_words(b: &[u8]) -> impl Iterator<Item = i32> + '_ {
    b.as_chunks::<4>().0.iter().map(|w| i32::from_le_bytes(*w))
}

/// Extracts the 32-bit words from the output of `service call`.
fn words(dump: &str) -> Vec<u32> {
    dump.split_once("Parcel(")
        .map_or("", |(_, d)| d)
        .lines()
        .flat_map(|l| {
            let l = l.split_once(": ").map_or(l, |(_, r)| r);
            l.split_once('\'').map_or(l, |(l, _)| l).split_whitespace()
        })
        .filter(|w| w.len() == 8)
        .map_while(|w| u32::from_str_radix(w, 16).ok())
        .collect()
}

struct Reader<'a>(&'a [u32]);

impl Reader<'_> {
    fn next(&mut self) -> Option<u32> {
        let (first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(*first)
    }
    fn skip_bytes(&mut self, n: usize) -> Option<()> {
        self.0 = self.0.get(n.div_ceil(4)..)?;
        Some(())
    }
    fn bundle(&mut self) -> Option<()> {
        match self.next()? {
            0 | u32::MAX => Some(()),
            n => self.skip_bytes((n as usize).checked_add(4)?),
        }
    }
    fn string8(&mut self) -> Option<Option<String>> {
        let len = self.next()?;
        if len == u32::MAX {
            return Some(None);
        }
        let len = len as usize;
        let n = (len.checked_add(1)?).div_ceil(4);
        let mut bytes: Vec<u8> = self
            .0
            .get(..n)?
            .iter()
            .flat_map(|w| w.to_le_bytes())
            .collect();
        self.0 = &self.0[n..];
        bytes.truncate(len);
        Some(String::from_utf8(bytes).ok())
    }
}

fn parse(w: &[u32], short: bool) -> Option<String> {
    let mut r = Reader(w);
    // No exception, value present.
    if (r.next()?, r.next()?) != (0, 1) {
        return None;
    }
    // A formatted label would be followed by style records we do not decode.
    if r.next()? != 1 {
        return None;
    }
    r.string8()?;
    for _ in 0..r.next()? {
        let units = r.next()? as usize;
        r.skip_bytes(units.checked_add(1)?.checked_mul(2)?)?;
    }
    r.bundle()?;
    r.skip_bytes(4 * 4)?;
    r.bundle()?;
    r.skip_bytes(if short { 1 } else { 5 } * 4)?;
    if r.next()? == 0 || r.next()? > 1 {
        return None;
    }
    r.string8()?
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = "Result: Parcel(\t
0x00000000: 00000000 00000001 00000001 ffffffff '................'
0x00000010: 00000001 0000000a 00650074 00740078 '........t.e.x.t.'
0x00000020: 0070002f 0061006c 006e0069 00000000 '/.p.l.a.i.n.....'
0x00000030: ffffffff b2407b11 000001a2 00000000 '.....{@.........'
0x00000040: 00000003 00000000 00000000 00000000 '................'
0x00000050: 00000000 ffffffff 00000000 00000001 '................'
0x00000060: 00000000 00000004 35206948 00000000 '........Hi 5....'
0x00000070: 00000000 ffffffff 00000000 00000000 '................'
0x00000080: 00000000 00000000 00000000          '............    ')";

    #[test]
    fn reads_a_real_reply() {
        assert_eq!(parse(&words(DUMP), false).as_deref(), Some("Hi 5"));
    }

    #[test]
    fn written_text_reads_back() {
        for (text, short) in ["", "abc", "সালাম 👋", "a'b\n$(c)"]
            .into_iter()
            .flat_map(|t| [(t, false), (t, true)])
        {
            let c = set_command(text, short).unwrap();
            let c = c.strip_suffix(CALLER).unwrap();
            let mut w = vec![0];
            w.extend(
                c.split_whitespace()
                    .skip(4)
                    .filter(|v| *v != "i32")
                    .map(|v| v.parse::<i32>().unwrap() as u32),
            );
            assert_eq!(parse(&w, short).as_deref(), Some(text));
        }
    }

    #[test]
    fn damaged_replies_give_nothing() {
        let all = words(DUMP);
        (0..26).for_each(|n| assert_eq!(parse(&all[..n], false), None));
        assert_eq!(
            parse(&words("Result: Parcel(ffffffff 00000000 '....')"), false),
            None
        );
    }
}

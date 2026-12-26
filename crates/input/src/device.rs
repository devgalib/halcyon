//! Linux input events sent to the guest over a stream (virtio-input wire format).
use std::io::{self, Write};

pub const MAX_TOUCHES: usize = 10;

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const ABS_MT_SLOT: u16 = 47;
const ABS_MT_POSITION_X: u16 = 53;
const ABS_MT_POSITION_Y: u16 = 54;
const ABS_MT_TRACKING_ID: u16 = 57;
const BTN_TOUCH: u16 = 330;

/// Fixed-size event batch, so sending input never allocates.
struct Batch {
    buf: [u8; 8 * 8],
    len: usize,
}

impl Batch {
    fn new() -> Self {
        Self {
            buf: [0; 64],
            len: 0,
        }
    }
    fn push(&mut self, kind: u16, code: u16, value: i32) -> &mut Self {
        let b = &mut self.buf[self.len..self.len + 8];
        b[..2].copy_from_slice(&kind.to_le_bytes());
        b[2..4].copy_from_slice(&code.to_le_bytes());
        b[4..].copy_from_slice(&value.to_le_bytes());
        self.len += 8;
        self
    }
    fn send(&mut self, out: &mut impl Write) -> io::Result<()> {
        self.push(EV_SYN, 0, 0);
        out.write_all(&self.buf[..self.len])
    }
}

/// Multi-touch screen. Positions run from 0.0 to 1.0 so profiles survive resolution changes.
pub struct Touch<W> {
    out: W,
    size: (f32, f32),
    down: [bool; MAX_TOUCHES],
    next_id: i32,
}

impl<W: Write> Touch<W> {
    pub fn new(out: W, width: u32, height: u32) -> Self {
        Self {
            out,
            size: (width as f32, height as f32),
            down: [false; MAX_TOUCHES],
            next_id: 0,
        }
    }

    fn scale(v: f32, size: f32) -> i32 {
        (v.clamp(0.0, 1.0) * (size - 1.0)).round() as i32
    }

    /// Presses or moves a finger.
    pub fn set(&mut self, slot: usize, x: f32, y: f32) -> io::Result<()> {
        if slot >= MAX_TOUCHES {
            return Ok(());
        }
        let first = !self.down.contains(&true);
        let mut b = Batch::new();
        b.push(EV_ABS, ABS_MT_SLOT, slot as i32);
        if !self.down[slot] {
            self.down[slot] = true;
            self.next_id = (self.next_id + 1) & 0xFFFF;
            b.push(EV_ABS, ABS_MT_TRACKING_ID, self.next_id);
        }
        b.push(EV_ABS, ABS_MT_POSITION_X, Self::scale(x, self.size.0));
        b.push(EV_ABS, ABS_MT_POSITION_Y, Self::scale(y, self.size.1));
        if first {
            b.push(EV_KEY, BTN_TOUCH, 1);
        }
        b.send(&mut self.out)
    }

    pub fn lift(&mut self, slot: usize) -> io::Result<()> {
        if slot >= MAX_TOUCHES || !self.down[slot] {
            return Ok(());
        }
        self.down[slot] = false;
        let mut b = Batch::new();
        b.push(EV_ABS, ABS_MT_SLOT, slot as i32)
            .push(EV_ABS, ABS_MT_TRACKING_ID, -1);
        if !self.down.contains(&true) {
            b.push(EV_KEY, BTN_TOUCH, 0);
        }
        b.send(&mut self.out)
    }

    /// Lifts every finger, for example when the window loses focus.
    pub fn release_all(&mut self) -> io::Result<()> {
        (0..MAX_TOUCHES).try_for_each(|s| self.lift(s))
    }
}

/// Keyboard using Linux key codes.
pub struct Keyboard<W>(pub W);

impl<W: Write> Keyboard<W> {
    pub fn key(&mut self, code: u16, pressed: bool) -> io::Result<()> {
        Batch::new()
            .push(EV_KEY, code, i32::from(pressed))
            .send(&mut self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn events(b: &[u8]) -> Vec<(u16, u16, i32)> {
        b.as_chunks::<8>()
            .0
            .iter()
            .map(|e| {
                (
                    u16::from_le_bytes([e[0], e[1]]),
                    u16::from_le_bytes([e[2], e[3]]),
                    i32::from_le_bytes([e[4], e[5], e[6], e[7]]),
                )
            })
            .collect()
    }

    #[test]
    fn button_state_follows_first_and_last_finger() {
        let mut out = Vec::new();
        let mut t = Touch::new(&mut out, 101, 201);
        t.set(0, 0.5, 0.5).unwrap();
        t.set(1, 1.0, 2.0).unwrap();
        t.lift(0).unwrap();
        t.lift(0).unwrap();
        t.release_all().unwrap();
        let ev = events(&out);
        let touch: Vec<_> = ev
            .iter()
            .filter(|e| e.1 == BTN_TOUCH)
            .map(|e| e.2)
            .collect();
        assert_eq!(touch, [1, 0]);
        assert!(ev.contains(&(EV_ABS, ABS_MT_POSITION_X, 50)));
        assert!(
            ev.contains(&(EV_ABS, ABS_MT_POSITION_Y, 200)),
            "positions are clamped"
        );
        assert_eq!(
            ev.iter()
                .filter(|e| e.1 == ABS_MT_TRACKING_ID && e.2 == -1)
                .count(),
            2
        );
    }
}

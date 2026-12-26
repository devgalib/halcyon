//! Maps keyboard, mouse and gamepad input to touches, using per-game profiles.
use crate::device::{MAX_TOUCHES, Touch};
use std::fmt::Write as _;
use std::io::{self, Write};

/// What a control does on the touch screen. Positions are fractions of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    /// Holds a finger at a point while the key is down.
    Tap { x: f32, y: f32 },
    /// One direction of a virtual joystick; sticks with the same centre share a finger.
    Stick {
        x: f32,
        y: f32,
        radius: f32,
        dx: f32,
        dy: f32,
    },
    /// Swipes from one point to another when pressed.
    Swipe {
        x: f32,
        y: f32,
        to_x: f32,
        to_y: f32,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    /// Key, mouse button or gamepad button name, such as `W`, `Mouse2` or `PadSouth`.
    pub key: String,
    pub action: Action,
}

/// Mouse look: moving the mouse drags a finger around a centre point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub x: f32,
    pub y: f32,
    pub sensitivity: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profile {
    pub name: String,
    /// Android package this profile belongs to; empty applies to every app.
    pub package: String,
    pub bindings: Vec<Binding>,
    pub look: Option<Look>,
}

impl Profile {
    /// Text form, one item per line, so profiles are easy to read, edit and share.
    pub fn to_text(&self) -> String {
        let mut s = format!("name = {}\npackage = {}\n", self.name, self.package);
        if let Some(l) = self.look {
            let _ = writeln!(s, "look {} {} {}", l.x, l.y, l.sensitivity);
        }
        for b in &self.bindings {
            let _ = match b.action {
                Action::Tap { x, y } => writeln!(s, "tap {} {x} {y}", b.key),
                Action::Stick {
                    x,
                    y,
                    radius,
                    dx,
                    dy,
                } => {
                    writeln!(s, "stick {} {x} {y} {radius} {dx} {dy}", b.key)
                }
                Action::Swipe { x, y, to_x, to_y } => {
                    writeln!(s, "swipe {} {x} {y} {to_x} {to_y}", b.key)
                }
            };
        }
        s
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut p = Self::default();
        for (i, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fail = |why: &str| format!("line {}: {why}", i + 1);
            if let Some((k, v)) = line.split_once('=') {
                match k.trim() {
                    "name" => p.name = v.trim().into(),
                    "package" => p.package = v.trim().into(),
                    _ => return Err(fail("unknown setting")),
                }
                continue;
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            let numbers = |from: usize| -> Result<Vec<f32>, String> {
                words[from.min(words.len())..]
                    .iter()
                    .map(|w| w.parse::<f32>().ok().filter(|v| v.is_finite()))
                    .collect::<Option<_>>()
                    .ok_or_else(|| fail("expected numbers"))
            };
            if words[0] == "look" {
                let [x, y, sensitivity] = numbers(1)?[..] else {
                    return Err(fail("look needs x, y and sensitivity"));
                };
                p.look = Some(Look { x, y, sensitivity });
                continue;
            }
            let action = match (words[0], &numbers(2)?[..]) {
                ("tap", &[x, y]) => Action::Tap { x, y },
                ("stick", &[x, y, radius, dx, dy]) => Action::Stick {
                    x,
                    y,
                    radius,
                    dx,
                    dy,
                },
                ("swipe", &[x, y, to_x, to_y]) => Action::Swipe { x, y, to_x, to_y },
                _ => return Err(fail("unknown or incomplete binding")),
            };
            p.bindings.push(Binding {
                key: words[1].into(),
                action,
            });
        }
        if p.bindings.len() > MAX_BINDINGS {
            return Err(format!(
                "a profile can hold at most {MAX_BINDINGS} bindings"
            ));
        }
        Ok(p)
    }
}

const MAX_BINDINGS: usize = 128;
/// Slot 0 is the mouse pointer and slot 1 is mouse look, so mapped fingers never collide with them.
/// How far the look finger moves from its centre, as a fraction of the screen.
const LOOK_REACH: f32 = 0.25;
/// Most drags for one mouse movement.
const LOOK_DRAGS: usize = 8;
const LOOK_SLOT: usize = 1;
const FIRST_SLOT: usize = 2;
const SWIPE_STEPS: u8 = 8;

#[derive(Clone, Copy)]
struct Swipe {
    slot: usize,
    from: (f32, f32),
    to: (f32, f32),
    step: u8,
}

/// Runs one profile. Handling an event never allocates.
pub struct Mapper {
    profile: Profile,
    held: [bool; MAX_BINDINGS],
    slot_of: [Option<usize>; MAX_BINDINGS],
    used: [bool; MAX_TOUCHES],
    swipes: [Option<Swipe>; MAX_TOUCHES],
    look_at: Option<(f32, f32)>,
}

impl Mapper {
    pub fn new(mut profile: Profile) -> Self {
        profile.bindings.truncate(MAX_BINDINGS);
        Self {
            profile,
            held: [false; MAX_BINDINGS],
            slot_of: [None; MAX_BINDINGS],
            used: [false; MAX_TOUCHES],
            swipes: [None; MAX_TOUCHES],
            look_at: None,
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    fn claim(&mut self) -> Option<usize> {
        let slot = (FIRST_SLOT..MAX_TOUCHES).find(|s| !self.used[*s])?;
        self.used[slot] = true;
        Some(slot)
    }

    /// Returns whether the key belongs to this profile.
    pub fn key<W: Write>(
        &mut self,
        key: &str,
        pressed: bool,
        touch: &mut Touch<W>,
    ) -> io::Result<bool> {
        let mut found = false;
        for i in 0..self.profile.bindings.len() {
            if self.profile.bindings[i].key != key {
                continue;
            }
            found = true;
            if self.held[i] == pressed {
                continue; // key repeat
            }
            self.held[i] = pressed;
            match self.profile.bindings[i].action {
                Action::Tap { x, y } if pressed => {
                    if let Some(slot) = self.claim() {
                        self.slot_of[i] = Some(slot);
                        touch.set(slot, x, y)?;
                    }
                }
                Action::Tap { .. } => {
                    if let Some(slot) = self.slot_of[i].take() {
                        self.used[slot] = false;
                        touch.lift(slot)?;
                    }
                }
                Action::Stick { x, y, .. } => self.stick((x, y), touch)?,
                Action::Swipe { x, y, to_x, to_y } if pressed => {
                    if let Some(slot) = self.claim() {
                        self.swipes[slot] = Some(Swipe {
                            slot,
                            from: (x, y),
                            to: (to_x, to_y),
                            step: 0,
                        });
                        touch.set(slot, x, y)?;
                    }
                }
                Action::Swipe { .. } => {}
            }
        }
        Ok(found)
    }

    fn stick<W: Write>(&mut self, centre: (f32, f32), touch: &mut Touch<W>) -> io::Result<()> {
        let (mut dx, mut dy, mut r, mut any) = (0.0f32, 0.0f32, 0.0f32, false);
        let (mut slot, mut owner) = (None, None);
        for (i, b) in self.profile.bindings.iter().enumerate() {
            if let Action::Stick {
                x,
                y,
                radius,
                dx: bx,
                dy: by,
            } = b.action
                && (x, y) == centre
            {
                owner.get_or_insert(i);
                slot = slot.or(self.slot_of[i]);
                if self.held[i] {
                    any = true;
                    (dx, dy, r) = (dx + bx, dy + by, radius);
                }
            }
        }
        let Some(owner) = owner else { return Ok(()) };
        if !any {
            if let Some(s) = slot {
                self.slot_of[owner] = None;
                self.used[s] = false;
                touch.lift(s)?;
            }
            return Ok(());
        }
        let s = match slot {
            Some(s) => s,
            None => {
                let Some(s) = self.claim() else { return Ok(()) };
                self.slot_of[owner] = Some(s);
                // Games centre the stick where the finger lands, so land in the middle first.
                touch.set(s, centre.0, centre.1)?;
                s
            }
        };
        let len = dx.hypot(dy).max(1.0);
        touch.set(s, centre.0 + dx / len * r, centre.1 + dy / len * r)
    }

    /// Relative mouse movement, as fractions of the screen.
    pub fn look<W: Write>(&mut self, dx: f32, dy: f32, touch: &mut Touch<W>) -> io::Result<()> {
        let Some(l) = self.profile.look else {
            return Ok(());
        };
        let (mut dx, mut dy) = (dx * l.sensitivity, dy * l.sensitivity);
        // A fast movement can need more room than there is: drag to the edge of the area, lift,
        // and drag the rest from the centre.
        for _ in 0..LOOK_DRAGS {
            let (x, y) = match self.look_at {
                Some(p) => p,
                None => {
                    touch.set(LOOK_SLOT, l.x, l.y)?;
                    (l.x, l.y)
                }
            };
            let part = room(x, dx, l.x).min(room(y, dy, l.y));
            let to = (x + dx * part, y + dy * part);
            touch.set(LOOK_SLOT, to.0, to.1)?;
            self.look_at = Some(to);
            if part >= 1.0 {
                break;
            }
            touch.lift(LOOK_SLOT)?;
            self.look_at = None;
            dx *= 1.0 - part;
            dy *= 1.0 - part;
        }
        Ok(())
    }

    /// Advances running swipes; call about every 8 ms while `busy` is true.
    pub fn tick<W: Write>(&mut self, touch: &mut Touch<W>) -> io::Result<()> {
        for i in 0..MAX_TOUCHES {
            let Some(mut s) = self.swipes[i] else {
                continue;
            };
            s.step += 1;
            if s.step > SWIPE_STEPS {
                self.swipes[i] = None;
                self.used[s.slot] = false;
                touch.lift(s.slot)?;
                continue;
            }
            let t = f32::from(s.step) / f32::from(SWIPE_STEPS);
            self.swipes[i] = Some(s);
            touch.set(
                s.slot,
                s.from.0 + (s.to.0 - s.from.0) * t,
                s.from.1 + (s.to.1 - s.from.1) * t,
            )?;
        }
        Ok(())
    }

    pub fn busy(&self) -> bool {
        self.swipes.iter().any(Option::is_some)
    }

    /// Lets go of everything, for example when the window loses focus.
    pub fn reset<W: Write>(&mut self, touch: &mut Touch<W>) -> io::Result<()> {
        self.held.fill(false);
        self.slot_of.fill(None);
        self.used.fill(false);
        self.swipes.fill(None);
        self.look_at = None;
        touch.release_all()
    }
}

/// Which share of the movement `d` from `at` fits into the look area around `centre`.
fn room(at: f32, d: f32, centre: f32) -> f32 {
    let edge = if d > 0.0 {
        (centre + LOOK_REACH).min(1.0)
    } else {
        (centre - LOOK_REACH).max(0.0)
    };
    if d == 0.0 {
        1.0
    } else {
        ((edge - at) / d).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "name = Demo\npackage = com.example\nlook 0.7 0.5 1.5\ntap Space 0.9 0.8\n\
        stick W 0.2 0.7 0.1 0 -1\nstick D 0.2 0.7 0.1 1 0\nswipe Q 0.5 0.8 0.5 0.2\n";

    /// Replays the wire format into final finger positions.
    fn fingers(b: &[u8]) -> Vec<Option<(i32, i32)>> {
        let mut f = vec![None; MAX_TOUCHES];
        let (mut slot, mut x) = (0, 0);
        for e in b.as_chunks::<8>().0 {
            let v = i32::from_le_bytes([e[4], e[5], e[6], e[7]]);
            match u16::from_le_bytes([e[2], e[3]]) {
                47 => slot = v as usize,
                57 if v < 0 => f[slot] = None,
                53 => x = v,
                54 => f[slot] = Some((x, v)),
                _ => {}
            }
        }
        f
    }

    #[test]
    fn text_round_trip() {
        let p = Profile::parse(TEXT).unwrap();
        assert_eq!(p.bindings.len(), 4);
        assert_eq!(Profile::parse(&p.to_text()).unwrap(), p);
        for bad in [
            "tap A 1",
            "fly A 1 2",
            "tap A x y",
            "look 1",
            "zoom = 3",
            "tap A NaN 0",
        ] {
            assert!(Profile::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn stick_keys_combine_into_one_finger() {
        let mut out = Vec::new();
        let mut t = Touch::new(&mut out, 1001, 1001);
        let mut m = Mapper::new(Profile::parse(TEXT).unwrap());
        for k in ["W", "D", "Space"] {
            assert!(m.key(k, true, &mut t).unwrap());
        }
        assert!(!m.key("Z", true, &mut t).unwrap());
        m.key("D", false, &mut t).unwrap();
        let down: Vec<_> = fingers(&out).into_iter().flatten().collect();
        assert_eq!(down, [(200, 600), (900, 800)]);
    }

    #[test]
    fn look_keeps_all_of_a_fast_movement() {
        let mut out = Vec::new();
        let mut t = Touch::new(&mut out, 1001, 1001);
        let mut m = Mapper::new(Profile::parse(TEXT).unwrap());
        // 0.1 fits; 0.4 more (both times the sensitivity of 1.5) needs several drags.
        m.look(0.1, 0.0, &mut t).unwrap();
        m.look(0.4, 0.0, &mut t).unwrap();
        m.look(0.0, 0.0, &mut t).unwrap();
        let (mut last, mut moved) = (None, 0);
        for e in out.as_chunks::<8>().0 {
            let v = i32::from_le_bytes([e[4], e[5], e[6], e[7]]);
            match u16::from_le_bytes([e[2], e[3]]) {
                57 if v < 0 => last = None,
                53 => {
                    moved += last.map_or(0, |l| v - l);
                    last = Some(v);
                }
                _ => {}
            }
        }
        assert!((745..=755).contains(&moved), "{moved}");
        assert!(last.is_some());
    }

    #[test]
    fn everything_is_released() {
        let mut out = Vec::new();
        let mut t = Touch::new(&mut out, 1001, 1001);
        let mut m = Mapper::new(Profile::parse(TEXT).unwrap());
        m.key("W", true, &mut t).unwrap();
        m.key("W", false, &mut t).unwrap();
        m.key("Q", true, &mut t).unwrap();
        while m.busy() {
            m.tick(&mut t).unwrap();
        }
        m.key("Space", true, &mut t).unwrap();
        m.look(0.01, 0.0, &mut t).unwrap();
        m.reset(&mut t).unwrap();
        assert!(fingers(&out).iter().all(Option::is_none));
    }
}

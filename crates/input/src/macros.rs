//! Records touch input with timing and plays it back.
use crate::device::Touch;
use std::io::{self, Write};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    Set { slot: u8, x: f32, y: f32 },
    Lift { slot: u8 },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub at: Duration,
    pub op: Op,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Macro {
    pub steps: Vec<Step>,
}

impl Macro {
    pub fn record(&mut self, at: Duration, op: Op) {
        self.steps.push(Step { at, op });
    }

    pub fn to_text(&self) -> String {
        self.steps
            .iter()
            .map(|s| {
                let ms = s.at.as_millis();
                match s.op {
                    Op::Set { slot, x, y } => format!("{ms} set {slot} {x} {y}\n"),
                    Op::Lift { slot } => format!("{ms} lift {slot}\n"),
                }
            })
            .collect()
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut m = Self::default();
        for (i, line) in text
            .lines()
            .enumerate()
            .filter(|(_, l)| !l.trim().is_empty())
        {
            let step = parse_step(line).ok_or_else(|| format!("line {}: invalid step", i + 1))?;
            if m.steps.last().is_some_and(|p| p.at > step.at) {
                return Err(format!("line {}: steps are out of order", i + 1));
            }
            m.steps.push(step);
        }
        Ok(m)
    }
}

fn parse_step(line: &str) -> Option<Step> {
    let mut w = line.split_whitespace();
    let at = Duration::from_millis(w.next()?.parse().ok()?);
    let kind = w.next()?;
    let slot = w.next()?.parse().ok()?;
    let op = match kind {
        "set" => Op::Set {
            slot,
            x: w.next()?.parse().ok()?,
            y: w.next()?.parse().ok()?,
        },
        "lift" => Op::Lift { slot },
        _ => return None,
    };
    w.next().is_none().then_some(Step { at, op })
}

/// Plays a macro against a clock supplied by the caller.
pub struct Player {
    recording: Macro,
    next: usize,
}

impl Player {
    pub fn new(recording: Macro) -> Self {
        Self { recording, next: 0 }
    }

    /// Runs every step due at `elapsed`. Returns when the next one is due, or `None` when finished.
    pub fn advance<W: Write>(
        &mut self,
        elapsed: Duration,
        touch: &mut Touch<W>,
    ) -> io::Result<Option<Duration>> {
        while let Some(s) = self.recording.steps.get(self.next) {
            if s.at > elapsed {
                return Ok(Some(s.at));
            }
            self.next += 1;
            match s.op {
                Op::Set { slot, x, y } => touch.set(slot.into(), x, y)?,
                Op::Lift { slot } => touch.lift(slot.into())?,
            }
        }
        touch.release_all()?;
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_timing() {
        let ms = Duration::from_millis;
        let mut m = Macro::default();
        m.record(
            ms(0),
            Op::Set {
                slot: 0,
                x: 0.25,
                y: 0.5,
            },
        );
        m.record(ms(40), Op::Lift { slot: 0 });
        assert_eq!(Macro::parse(&m.to_text()).unwrap(), m);
        assert!(Macro::parse("5 lift 0\n1 lift 0").is_err());
        assert!(Macro::parse("5 lift 0 9").is_err());
        let mut out = Vec::new();
        let mut t = Touch::new(&mut out, 100, 100);
        let mut p = Player::new(m);
        assert_eq!(p.advance(ms(10), &mut t).unwrap(), Some(ms(40)));
        assert_eq!(p.advance(ms(41), &mut t).unwrap(), None);
    }
}

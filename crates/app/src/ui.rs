//! Small immediate-mode widget set. Widgets draw themselves and report clicks in the same call.
use crate::gfx::{Color, Font, Gfx, Rect, rgb, rgba};

pub const BG: Color = rgb(0x0B0E15);
pub const PANEL: Color = rgb(0x10141E);
pub const CARD: Color = rgb(0x171C29);
pub const HOVER: Color = rgb(0x222A3B);
pub const LINE: Color = rgba(0xFFFFFF, 0.07);
pub const TEXT: Color = rgb(0xEEF1F8);
pub const DIM: Color = rgb(0x8F9AB2);
pub const ACCENT: Color = rgb(0x66DCC0);
/// The other end of the brand gradient.
pub const ACCENT_2: Color = rgb(0x5B8CFF);
pub const ON_ACCENT: Color = rgb(0x061018);
pub const DANGER: Color = rgb(0xFF7B78);
pub const WARN: Color = rgb(0xF2C063);

pub const BODY: Font = Font {
    px: 15,
    bold: false,
};
pub const STRONG: Font = Font { px: 15, bold: true };
pub const SMALL: Font = Font {
    px: 13,
    bold: false,
};
pub const TITLE: Font = Font { px: 26, bold: true };
pub const HEAD: Font = Font { px: 18, bold: true };

/// Input since the last frame, in physical pixels.
#[derive(Default)]
pub struct Input {
    pub pointer: (f32, f32),
    pub down: bool,
    pub pressed: bool,
    pub released: bool,
    pub typed: String,
    pub backspace: bool,
    pub enter: bool,
    /// Where the current press began.
    pub origin: (f32, f32),
}

impl Input {
    pub fn end_frame(&mut self) {
        self.pressed = false;
        self.released = false;
        self.typed.clear();
        self.backspace = false;
        self.enter = false;
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Normal,
    Primary,
    Danger,
    Quiet,
}

pub struct Ui<'a> {
    pub g: &'a mut Gfx,
    pub i: &'a Input,
    pub scale: f32,
    /// While a dialog is open, widgets behind it ignore input.
    pub enabled: bool,
}

impl Ui<'_> {
    pub fn font(&self, f: Font) -> Font {
        Font {
            px: (f.px as f32 * self.scale).round() as u32,
            ..f
        }
    }

    pub fn hover(&self, r: Rect) -> bool {
        self.enabled && r.contains(self.i.pointer)
    }

    pub fn clicked(&self, r: Rect) -> bool {
        self.hover(r) && self.i.released && r.contains(self.i.origin)
    }

    pub fn label(&mut self, x: f32, y: f32, text: &str, font: Font, color: Color) {
        let f = self.font(font);
        self.g.text(x, y, text, f, color);
    }

    /// Shortens a text with an ellipsis so it fits.
    pub fn fit(&mut self, text: &str, font: Font, width: f32) -> String {
        let f = self.font(font);
        if self.g.text_width(text, f) <= width {
            return text.to_owned();
        }
        let mut t = text.to_owned();
        while t.pop().is_some() {
            let short = format!("{}\u{2026}", t.trim_end());
            if self.g.text_width(&short, f) <= width {
                return short;
            }
        }
        t
    }

    pub fn button(&mut self, r: Rect, text: &str, kind: Kind) -> bool {
        let hot = self.hover(r);
        let held = hot && self.i.down && r.contains(self.i.origin);
        let (mut fill, color) = match kind {
            Kind::Normal => (HOVER, TEXT),
            Kind::Primary => (ACCENT, ON_ACCENT),
            Kind::Danger => (rgba(0xFF7B78, 0.12), DANGER),
            Kind::Quiet => (rgba(0, 0.0), DIM),
        };
        if hot {
            fill = match kind {
                Kind::Danger => rgba(0xFF7B78, 0.24),
                Kind::Normal => rgb(0x2D374D),
                _ => HOVER,
            };
        }
        if held {
            fill[3] *= 0.75;
        }
        let radius = r.h / 2.0;
        if kind == Kind::Primary {
            if hot {
                self.g
                    .shadow(r, radius, 14.0 * self.scale, rgba(0x66DCC0, 0.45));
            }
            let mut ends = [ACCENT, ACCENT_2];
            if held {
                ends.iter_mut().for_each(|c| c[3] = 0.8);
            }
            self.g.gradient(r, radius, ends[0], ends[1]);
        } else {
            self.g.fill(r, radius, fill);
        }
        let f = self.font(STRONG);
        self.g.text_centered(
            r,
            text,
            f,
            if hot && kind == Kind::Quiet {
                TEXT
            } else {
                color
            },
        );
        self.clicked(r)
    }

    /// Round button that shows only an icon.
    pub fn icon_button(&mut self, r: Rect, icon: &'static str, on: bool) -> bool {
        let hot = self.hover(r);
        let held = hot && self.i.down && r.contains(self.i.origin);
        let radius = 12.0 * self.scale;
        let size = 22.0 * self.scale;
        if on {
            self.g.gradient(r, radius, ACCENT, ACCENT_2);
        } else if hot {
            self.g.fill(r, radius, if held { CARD } else { HOVER });
        }
        let color = match (on, hot) {
            (true, _) => ON_ACCENT,
            (_, true) => TEXT,
            _ => DIM,
        };
        self.g.icon(r, icon, size, color);
        self.clicked(r)
    }

    /// Progress from 0 to 1.
    pub fn progress(&mut self, r: Rect, part: f32) {
        self.g.fill(r, r.h, HOVER);
        let w = (r.w * part.clamp(0.0, 1.0)).max(r.h);
        self.g.gradient(Rect { w, ..r }, r.h, ACCENT, ACCENT_2);
    }

    /// Number with minus and plus buttons. Returns the change direction.
    pub fn stepper(&mut self, r: Rect, value: &str) -> i32 {
        self.g.fill(r, 12.0 * self.scale, BG);
        let side = Rect::new(r.x, r.y, r.h, r.h);
        let minus = self.button(side, "\u{2039}", Kind::Quiet);
        let plus = self.button(
            Rect {
                x: r.x + r.w - r.h,
                ..side
            },
            "\u{203a}",
            Kind::Quiet,
        );
        let f = self.font(BODY);
        self.g.text_centered(r, value, f, TEXT);
        i32::from(plus) - i32::from(minus)
    }

    pub fn toggle(&mut self, r: Rect, on: bool) -> bool {
        let track = Rect::new(
            r.x + r.w - 44.0 * self.scale,
            r.y + (r.h - 24.0 * self.scale) / 2.0,
            44.0 * self.scale,
            24.0 * self.scale,
        );
        if on {
            self.g.gradient(track, track.h, ACCENT, ACCENT_2);
        } else {
            self.g.fill(track, track.h, HOVER);
        }
        let d = track.h - 6.0 * self.scale;
        let x = if on {
            track.x + track.w - d - 3.0 * self.scale
        } else {
            track.x + 3.0 * self.scale
        };
        self.g.fill(
            Rect::new(x, track.y + 3.0 * self.scale, d, d),
            d,
            if on { ON_ACCENT } else { DIM },
        );
        self.clicked(track)
    }

    /// Single line text entry; always focused while shown.
    pub fn text_field(&mut self, r: Rect, value: &mut String, hint: &str) {
        for c in self.i.typed.chars().filter(|c| !c.is_control()) {
            value.push(c);
        }
        if self.i.backspace {
            value.pop();
        }
        self.g.fill(r, 12.0 * self.scale, BG);
        self.g.outline(r, 12.0 * self.scale, 1.5, ACCENT);
        let f = self.font(BODY);
        let (x, y) = (
            r.x + 12.0 * self.scale,
            r.y + (r.h - f.px as f32 * 1.3) / 2.0,
        );
        if value.is_empty() {
            self.g.text(x + 4.0, y, hint, f, DIM);
        }
        self.g.text(x, y, value, f, TEXT);
        let w = self.g.text_width(value, f);
        self.g.fill(
            Rect::new(x + w + 1.0, y, 1.5, f.px as f32 * 1.3),
            0.0,
            ACCENT,
        );
    }
}

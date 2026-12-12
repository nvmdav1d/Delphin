//! Terminal color palette and ANSI/256/TrueColor resolution.

use alacritty_terminal::vte::ansi::{Color, NamedColor};
use gpui::{Hsla, Rgba, rgba};

#[derive(Debug, Clone)]
pub struct TerminalPalette {
    pub foreground: Hsla,
    pub background: Hsla,
    pub cursor: Hsla,
    pub selection: Hsla,
    pub ansi: [Hsla; 16],
}

impl Default for TerminalPalette {
    /// Catppuccin Mocha default palette.
    fn default() -> Self {
        Self::catppuccin_mocha()
    }
}

impl TerminalPalette {
    pub fn catppuccin_mocha() -> Self {
        Self {
            foreground: hex(0xcdd6f4),
            background: hex(0x1e1e2e),
            cursor: hex(0xf5e0dc),
            selection: hex_alpha(0x585b70, 0.45),
            ansi: [
                hex(0x45475a), // 0 black
                hex(0xf38ba8), // 1 red
                hex(0xa6e3a1), // 2 green
                hex(0xf9e2af), // 3 yellow
                hex(0x89b4fa), // 4 blue
                hex(0xf5c2e7), // 5 magenta
                hex(0x94e2d5), // 6 cyan
                hex(0xbac2de), // 7 white
                hex(0x585b70), // 8 bright black
                hex(0xf38ba8), // 9 bright red
                hex(0xa6e3a1), // 10 bright green
                hex(0xf9e2af), // 11 bright yellow
                hex(0x89b4fa), // 12 bright blue
                hex(0xf5c2e7), // 13 bright magenta
                hex(0x94e2d5), // 14 bright cyan
                hex(0xa6adc8), // 15 bright white
            ],
        }
    }

    pub fn resolve(&self, color: Color) -> Hsla {
        match color {
            Color::Spec(rgb) => Rgba {
                r: rgb.r as f32 / 255.0,
                g: rgb.g as f32 / 255.0,
                b: rgb.b as f32 / 255.0,
                a: 1.0,
            }
            .into(),
            Color::Indexed(idx) => self.resolve_indexed(idx),
            Color::Named(named) => self.resolve_named(named),
        }
    }

    fn resolve_named(&self, named: NamedColor) -> Hsla {
        match named {
            NamedColor::Black => self.ansi[0],
            NamedColor::Red => self.ansi[1],
            NamedColor::Green => self.ansi[2],
            NamedColor::Yellow => self.ansi[3],
            NamedColor::Blue => self.ansi[4],
            NamedColor::Magenta => self.ansi[5],
            NamedColor::Cyan => self.ansi[6],
            NamedColor::White => self.ansi[7],
            NamedColor::BrightBlack => self.ansi[8],
            NamedColor::BrightRed => self.ansi[9],
            NamedColor::BrightGreen => self.ansi[10],
            NamedColor::BrightYellow => self.ansi[11],
            NamedColor::BrightBlue => self.ansi[12],
            NamedColor::BrightMagenta => self.ansi[13],
            NamedColor::BrightCyan => self.ansi[14],
            NamedColor::BrightWhite => self.ansi[15],
            NamedColor::Foreground | NamedColor::BrightForeground => self.foreground,
            NamedColor::DimForeground => self.foreground.opacity(0.65),
            NamedColor::Background => self.background,
            NamedColor::Cursor => self.cursor,
            NamedColor::DimBlack => self.ansi[0].opacity(0.65),
            NamedColor::DimRed => self.ansi[1].opacity(0.65),
            NamedColor::DimGreen => self.ansi[2].opacity(0.65),
            NamedColor::DimYellow => self.ansi[3].opacity(0.65),
            NamedColor::DimBlue => self.ansi[4].opacity(0.65),
            NamedColor::DimMagenta => self.ansi[5].opacity(0.65),
            NamedColor::DimCyan => self.ansi[6].opacity(0.65),
            NamedColor::DimWhite => self.ansi[7].opacity(0.65),
        }
    }

    fn resolve_indexed(&self, idx: u8) -> Hsla {
        if idx < 16 {
            return self.ansi[idx as usize];
        }
        if idx < 232 {
            let v = idx - 16;
            let r = v / 36;
            let g = (v % 36) / 6;
            let b = v % 6;
            let c = |n: u8| {
                if n == 0 {
                    0.0
                } else {
                    (55.0 + 40.0 * n as f32) / 255.0
                }
            };
            return Rgba {
                r: c(r),
                g: c(g),
                b: c(b),
                a: 1.0,
            }
            .into();
        }
        let gray = (8 + (idx - 232) * 10) as f32 / 255.0;
        Rgba {
            r: gray,
            g: gray,
            b: gray,
            a: 1.0,
        }
        .into()
    }
}

pub fn hex(rgb: u32) -> Hsla {
    rgba((rgb << 8) | 0xff).into()
}

pub fn hex_alpha(rgb: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = hex(rgb);
    c.a = alpha;
    c
}

pub fn parse_hex_color(s: &str) -> Option<Hsla> {
    let s = s.trim().trim_start_matches('#');
    match s.len() {
        6 => u32::from_str_radix(s, 16).ok().map(hex),
        8 => u32::from_str_radix(s, 16).ok().map(|v| rgba(v).into()),
        _ => None,
    }
}

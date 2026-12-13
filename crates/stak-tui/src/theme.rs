use ratatui::style::{Color, Modifier, Style};

/// How many colours the terminal can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    Ansi256,
    Ansi16,
    /// `NO_COLOR` is set, or the terminal is dumb: bold, dim and reverse only.
    None,
}

/// Forces a colour mode: `truecolor`, `256`, `16` or `none`.
pub const COLOR_ENV: &str = "STAK_COLOR";

impl ColorMode {
    pub fn detect() -> Self {
        Self::from_env(|key| std::env::var(key).ok())
    }

    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Self {
        // https://no-color.org: any non-empty value turns colour off.
        if get("NO_COLOR").is_some_and(|v| !v.is_empty()) {
            return Self::None;
        }
        if let Some(forced) = get(COLOR_ENV) {
            match forced.trim().to_ascii_lowercase().as_str() {
                "truecolor" | "24bit" => return Self::TrueColor,
                "256" => return Self::Ansi256,
                "16" => return Self::Ansi16,
                "none" | "0" => return Self::None,
                _ => {}
            }
        }
        let colorterm = get("COLORTERM").unwrap_or_default().to_ascii_lowercase();
        if colorterm == "truecolor" || colorterm == "24bit" || get("WT_SESSION").is_some() {
            return Self::TrueColor;
        }
        let term = get("TERM").unwrap_or_default();
        if term == "dumb" {
            Self::None
        } else if term.contains("256color") {
            Self::Ansi256
        } else {
            Self::Ansi16
        }
    }
}

/// The design's palette as (true colour, 16-colour fallback). 256-colour mode
/// picks the nearest xterm colour to the first.
mod palette {
    use ratatui::style::Color;

    pub type Pair = ((u8, u8, u8), Option<Color>);

    pub const BG: Pair = ((0x0F, 0x11, 0x15), None);
    pub const FG: Pair = ((0xD6, 0xDA, 0xE0), None);
    pub const DIM: Pair = ((0x7D, 0x85, 0x90), Some(Color::DarkGray));
    pub const LINE: Pair = ((0x3A, 0x40, 0x4B), Some(Color::DarkGray));
    pub const BLUE: Pair = ((0x7C, 0x9B, 0xFF), Some(Color::LightBlue));
    pub const ORANGE: Pair = ((0xF0, 0xA3, 0x5E), Some(Color::Yellow));
    pub const GREEN: Pair = ((0x5F, 0xCB, 0x8A), Some(Color::Green));
    pub const RED: Pair = ((0xF2, 0x76, 0x7A), Some(Color::LightRed));
    pub const WHITE: Pair = ((0xFF, 0xFF, 0xFF), Some(Color::White));
    pub const SEL: Pair = ((0x1C, 0x28, 0x47), None);
    pub const GRAB: Pair = ((0x24, 0x33, 0x5E), None);
    pub const BAR: Pair = ((0x1A, 0x1D, 0x23), None);
    pub const KEY: Pair = ((0x2A, 0x2F, 0x38), Some(Color::DarkGray));
    pub const WARN_BG: Pair = ((0x3A, 0x24, 0x10), None);
    pub const DIALOG: Pair = ((0x16, 0x1A, 0x21), None);
    pub const INPUT: Pair = ((0x0B, 0x0D, 0x10), None);
    pub const SHADE: Pair = ((0x3E, 0x44, 0x4F), Some(Color::DarkGray));
    pub const DISABLED: Pair = ((0x1E, 0x22, 0x29), None);
}

/// Colours and text styles for every role on screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Theme {
    pub mode: ColorMode,
    pub bg: Color,
    pub fg: Color,
    pub dim: Color,
    pub line: Color,
    pub accent: Color,
    pub warn: Color,
    pub ok: Color,
    pub err: Color,
    pub white: Color,
    pub sel_bg: Color,
    pub grab_bg: Color,
    pub bar_bg: Color,
    pub key_bg: Color,
    pub warn_bg: Color,
    pub dialog_bg: Color,
    pub input_bg: Color,
    pub shade: Color,
    pub disabled_bg: Color,
}

impl Theme {
    pub fn new(mode: ColorMode) -> Self {
        let c = |pair: palette::Pair| resolve(mode, pair);
        Self {
            mode,
            bg: c(palette::BG),
            fg: c(palette::FG),
            dim: c(palette::DIM),
            line: c(palette::LINE),
            accent: c(palette::BLUE),
            warn: c(palette::ORANGE),
            ok: c(palette::GREEN),
            err: c(palette::RED),
            white: c(palette::WHITE),
            sel_bg: c(palette::SEL),
            grab_bg: c(palette::GRAB),
            bar_bg: c(palette::BAR),
            key_bg: c(palette::KEY),
            warn_bg: c(palette::WARN_BG),
            dialog_bg: c(palette::DIALOG),
            input_bg: c(palette::INPUT),
            shade: c(palette::SHADE),
            disabled_bg: c(palette::DISABLED),
        }
    }

    pub fn has_color(&self) -> bool {
        self.mode != ColorMode::None
    }

    /// The screen's base style.
    pub fn base(&self) -> Style {
        Style::new().fg(self.fg).bg(self.bg)
    }
    pub fn text(&self) -> Style {
        Style::new().fg(self.fg)
    }
    pub fn dim(&self) -> Style {
        if self.has_color() {
            Style::new().fg(self.dim)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }
    pub fn border(&self) -> Style {
        if self.has_color() {
            Style::new().fg(self.line)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }
    pub fn strong(&self) -> Style {
        Style::new().fg(self.white).add_modifier(Modifier::BOLD)
    }
    pub fn accent(&self) -> Style {
        Style::new().fg(self.accent)
    }
    pub fn accent_bold(&self) -> Style {
        self.accent().add_modifier(Modifier::BOLD)
    }
    pub fn warn(&self) -> Style {
        Style::new().fg(self.warn)
    }
    pub fn warn_bold(&self) -> Style {
        self.warn().add_modifier(Modifier::BOLD)
    }
    pub fn ok(&self) -> Style {
        Style::new().fg(self.ok)
    }
    pub fn ok_bold(&self) -> Style {
        self.ok().add_modifier(Modifier::BOLD)
    }
    pub fn err(&self) -> Style {
        Style::new().fg(self.err)
    }
    pub fn err_bold(&self) -> Style {
        self.err().add_modifier(Modifier::BOLD)
    }
    /// A key name in the hint bar and on buttons.
    pub fn key(&self) -> Style {
        if self.has_color() {
            Style::new()
                .fg(self.white)
                .bg(self.key_bg)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        }
    }
    /// A primary button or badge: dark text on `color`.
    pub fn filled(&self, color: Color) -> Style {
        if self.has_color() {
            Style::new()
                .fg(if self.mode == ColorMode::Ansi16 {
                    Color::Black
                } else {
                    self.bg
                })
                .bg(color)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::new().add_modifier(Modifier::REVERSED | Modifier::BOLD)
        }
    }
    /// A button that can't be pressed yet.
    pub fn disabled(&self) -> Style {
        self.dim().bg(self.disabled_bg)
    }
    /// Background of the selected row.
    pub fn selected(&self) -> Style {
        Style::new().bg(self.sel_bg)
    }
    /// Background of the row being moved in reorder.
    pub fn grabbed(&self) -> Style {
        Style::new().bg(self.grab_bg)
    }
    /// Header and status bars.
    pub fn bar(&self) -> Style {
        Style::new().bg(self.bar_bg)
    }
    pub fn warn_bar(&self) -> Style {
        Style::new().bg(self.warn_bg)
    }
    pub fn dialog(&self) -> Style {
        Style::new().fg(self.fg).bg(self.dialog_bg)
    }
    pub fn input(&self) -> Style {
        Style::new().fg(self.fg).bg(self.input_bg)
    }
    /// The screen behind a dialog.
    pub fn shaded(&self) -> Style {
        if self.has_color() {
            Style::new().fg(self.shade).bg(self.bg)
        } else {
            Style::new().add_modifier(Modifier::DIM)
        }
    }
}

impl Default for Theme {
    fn default() -> Self {
        Self::new(ColorMode::TrueColor)
    }
}

fn resolve(mode: ColorMode, (rgb, fallback): palette::Pair) -> Color {
    let (r, g, b) = rgb;
    match mode {
        ColorMode::TrueColor => Color::Rgb(r, g, b),
        ColorMode::Ansi256 => Color::Indexed(nearest_256(r, g, b)),
        ColorMode::Ansi16 => fallback.unwrap_or(Color::Reset),
        ColorMode::None => Color::Reset,
    }
}

/// The closest colour in xterm's 6×6×6 cube or grey ramp.
pub fn nearest_256(r: u8, g: u8, b: u8) -> u8 {
    const STEPS: [u8; 6] = [0, 95, 135, 175, 215, 255];
    let level = |v: u8| -> usize {
        STEPS
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| (i32::from(**s) - i32::from(v)).abs())
            .map_or(0, |(i, _)| i)
    };
    let (ri, gi, bi) = (level(r), level(g), level(b));
    let cube = (STEPS[ri], STEPS[gi], STEPS[bi]);
    let cube_index = 16 + 36 * ri + 6 * gi + bi;

    let avg = (u32::from(r) + u32::from(g) + u32::from(b)) / 3;
    let grey_index = if avg < 8 {
        0
    } else {
        ((avg - 8) / 10).min(23) as usize
    };
    let grey = (8 + 10 * grey_index) as u8;

    let dist = |(cr, cg, cb): (u8, u8, u8)| {
        let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2);
        d(r, cr) + d(g, cg) + d(b, cb)
    };
    if dist((grey, grey, grey)) < dist(cube) {
        (232 + grey_index) as u8
    } else {
        cube_index as u8
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let pairs: Vec<(String, String)> = pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        move |key| pairs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
    }

    #[test]
    fn picks_the_mode_from_the_environment() {
        let mode = |pairs: &[(&str, &str)]| ColorMode::from_env(env(pairs));
        assert_eq!(mode(&[("COLORTERM", "truecolor")]), ColorMode::TrueColor);
        assert_eq!(mode(&[("TERM", "xterm-256color")]), ColorMode::Ansi256);
        assert_eq!(mode(&[("TERM", "xterm")]), ColorMode::Ansi16);
        assert_eq!(mode(&[("TERM", "dumb")]), ColorMode::None);
        assert_eq!(
            mode(&[("COLORTERM", "truecolor"), ("NO_COLOR", "1")]),
            ColorMode::None
        );
        // An empty NO_COLOR doesn't count.
        assert_eq!(
            mode(&[("COLORTERM", "truecolor"), ("NO_COLOR", "")]),
            ColorMode::TrueColor
        );
        assert_eq!(
            mode(&[("COLORTERM", "truecolor"), ("STAK_COLOR", "16")]),
            ColorMode::Ansi16
        );
    }

    #[test]
    fn nearest_256_matches_known_colours() {
        assert_eq!(nearest_256(0, 0, 0), 16);
        assert_eq!(nearest_256(255, 255, 255), 231);
        assert_eq!(nearest_256(0x80, 0x80, 0x80), 244);
        assert_eq!(nearest_256(255, 0, 0), 196);
    }

    #[test]
    fn no_colour_mode_uses_no_colours() {
        let theme = Theme::new(ColorMode::None);
        for color in [theme.bg, theme.fg, theme.accent, theme.warn, theme.sel_bg] {
            assert_eq!(color, Color::Reset);
        }
        assert!(theme.key().add_modifier.contains(Modifier::REVERSED));
    }

    #[test]
    fn sixteen_colour_mode_uses_named_colours() {
        let theme = Theme::new(ColorMode::Ansi16);
        assert_eq!(theme.accent, Color::LightBlue);
        assert_eq!(theme.warn, Color::Yellow);
        assert_eq!(theme.fg, Color::Reset);
    }
}

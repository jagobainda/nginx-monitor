use ratatui::style::Color;

use crate::args::ColorChoice;

const GRADIENT: [[f64; 3]; 3] = [
    [123.0, 216.0, 143.0],
    [242.0, 204.0, 96.0],
    [229.0, 120.0, 109.0],
];
const GRADIENT_256: [u8; 8] = [78, 114, 150, 186, 221, 215, 209, 167];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorMode {
    TrueColor,
    Ansi256,
    Monochrome,
}

pub fn detect(choice: ColorChoice, env: impl Fn(&str) -> Option<String>) -> ColorMode {
    let is_set = |name| env(name).is_some_and(|value| !value.is_empty());
    match choice {
        ColorChoice::TrueColor => ColorMode::TrueColor,
        ColorChoice::Ansi256 => ColorMode::Ansi256,
        ColorChoice::Auto if is_set("NO_COLOR") => ColorMode::Monochrome,
        ColorChoice::Auto if is_set("WT_SESSION") => ColorMode::TrueColor,
        ColorChoice::Auto => match env("COLORTERM").as_deref() {
            Some("truecolor" | "24bit") => ColorMode::TrueColor,
            _ => ColorMode::Ansi256,
        },
    }
}

#[derive(Debug)]
pub struct Palette {
    pub text: Color,
    pub muted: Color,
    pub border: Color,
    pub requests: Color,
    pub connections: Color,
    pub new_connections: Color,
    pub settings: Color,
    pub error: Color,
    pub live: Color,
    pub paused: Color,
    mode: ColorMode,
}

impl Palette {
    pub fn new(mode: ColorMode) -> Self {
        let color = |rgb, index| match mode {
            ColorMode::TrueColor => Color::from_u32(rgb),
            ColorMode::Ansi256 => Color::Indexed(index),
            ColorMode::Monochrome => Color::Reset,
        };
        Self {
            text: color(0xc8d3f5, 189),
            muted: color(0x7f88b0, 103),
            border: color(0x545c7e, 60),
            requests: color(0x82aaff, 111),
            connections: color(0xc099ff, 141),
            new_connections: color(0x4fd6be, 79),
            settings: color(0x86e1fc, 81),
            error: color(0xff3b4e, 196),
            live: color(0x7bd88f, 78),
            paused: color(0xf2cc60, 221),
            mode,
        }
    }

    pub fn gradient(&self, height: f64) -> Color {
        match self.mode {
            ColorMode::TrueColor => {
                let position = height.clamp(0.0, 1.0) * 2.0;
                let start = if position < 1.0 { 0 } else { 1 };
                let [red, green, blue] = [0, 1, 2].map(|channel| {
                    let (from, to) = (GRADIENT[start][channel], GRADIENT[start + 1][channel]);
                    (from + (to - from) * (position - start as f64)).round() as u8
                });
                Color::Rgb(red, green, blue)
            }
            ColorMode::Ansi256 => {
                let last = GRADIENT_256.len() - 1;
                let step = (height.clamp(0.0, 1.0) * last as f64).round() as usize;
                Color::Indexed(GRADIENT_256[step])
            }
            ColorMode::Monochrome => Color::Reset,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detected(choice: ColorChoice, variables: &[(&str, &str)]) -> ColorMode {
        detect(choice, |name| {
            let (_, value) = variables.iter().find(|(key, _)| *key == name)?;
            Some(value.to_string())
        })
    }

    #[test]
    fn detects_the_color_mode() {
        for (variables, mode) in [
            (&[][..], ColorMode::Ansi256),
            (&[("COLORTERM", "truecolor")], ColorMode::TrueColor),
            (&[("COLORTERM", "24bit")], ColorMode::TrueColor),
            (&[("COLORTERM", "yes")], ColorMode::Ansi256),
            (&[("WT_SESSION", "id")], ColorMode::TrueColor),
            (&[("NO_COLOR", "1")], ColorMode::Monochrome),
            (&[("NO_COLOR", "")], ColorMode::Ansi256),
            (
                &[("NO_COLOR", "1"), ("COLORTERM", "truecolor")],
                ColorMode::Monochrome,
            ),
        ] {
            assert_eq!(
                detected(ColorChoice::Auto, variables),
                mode,
                "{variables:?}"
            );
        }
    }

    #[test]
    fn an_explicit_choice_prevails() {
        let variables = [("NO_COLOR", "1"), ("COLORTERM", "truecolor")];

        assert_eq!(
            detected(ColorChoice::Ansi256, &variables),
            ColorMode::Ansi256
        );
        assert_eq!(
            detected(ColorChoice::TrueColor, &variables),
            ColorMode::TrueColor
        );
    }

    #[test]
    fn the_gradient_goes_from_green_to_soft_red() {
        let palette = Palette::new(ColorMode::TrueColor);

        assert_eq!(palette.gradient(0.0), Color::from_u32(0x7bd88f));
        assert_eq!(palette.gradient(0.5), Color::from_u32(0xf2cc60));
        assert_eq!(palette.gradient(1.0), Color::from_u32(0xe5786d));
    }

    #[test]
    fn monochrome_has_no_color() {
        let palette = Palette::new(ColorMode::Monochrome);

        assert_eq!(palette.gradient(1.0), Color::Reset);
        assert_eq!(palette.error, Color::Reset);
    }
}

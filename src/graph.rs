use ratatui::{buffer::Buffer, layout::Rect};

use crate::palette::Palette;

const LEFT: [u32; 5] = [0x00, 0x40, 0x44, 0x46, 0x47];
const RIGHT: [u32; 5] = [0x00, 0x80, 0xa0, 0xb0, 0xb8];
const LOWEST_TOP: f64 = 10.0;

pub fn top(samples: &[Option<f64>]) -> f64 {
    samples.iter().flatten().copied().fold(LOWEST_TOP, f64::max)
}

pub fn draw(
    newest_first: &[Option<f64>],
    top: f64,
    palette: &Palette,
    area: Rect,
    buffer: &mut Buffer,
) {
    let dots = |sample: Option<f64>| match sample? {
        value if value > 0.0 => {
            let height = value / top * f64::from(area.height) * 4.0;
            Some(height.round().max(1.0) as u16)
        }
        _ => Some(0),
    };
    for (x, pair) in area
        .columns()
        .rev()
        .map(|c| c.x)
        .zip(newest_first.chunks(2))
    {
        let right = dots(pair[0]);
        let left = pair.get(1).copied().and_then(dots);
        for row in 0..area.height {
            let level = |dots| match dots {
                Some(0) => usize::from(row == 0),
                Some(dots) => usize::from(u16::saturating_sub(dots, row * 4).min(4)),
                None => 0,
            };
            let bits = LEFT[level(left)] | RIGHT[level(right)];
            let Some(symbol) = char::from_u32(0x2800 | bits).filter(|_| bits > 0) else {
                break;
            };
            let color = if left.max(right) > Some(0) {
                palette.gradient(f64::from(row) / f64::from(area.height.max(2) - 1))
            } else {
                palette.muted
            };
            buffer[(x, area.bottom() - 1 - row)]
                .set_char(symbol)
                .set_fg(color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::palette::ColorMode;

    fn drawn(newest_first: &[Option<f64>], width: u16, height: u16) -> Buffer {
        let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
        let palette = Palette::new(ColorMode::TrueColor);

        draw(
            newest_first,
            top(newest_first),
            &palette,
            buffer.area,
            &mut buffer,
        );
        buffer
    }

    fn rows(buffer: &Buffer) -> Vec<String> {
        let width = usize::from(buffer.area.width);
        buffer
            .content
            .chunks(width)
            .map(|row| row.iter().map(|cell| cell.symbol()).collect())
            .collect()
    }

    #[test]
    fn the_top_is_never_below_ten() {
        assert_eq!(top(&[]), 10.0);
        assert_eq!(top(&[None, Some(3.0)]), 10.0);
        assert_eq!(top(&[Some(25.0), None, Some(40.0)]), 40.0);
    }

    #[test]
    fn the_newest_sample_is_on_the_right() {
        let buffer = drawn(&[Some(10.0)], 3, 2);

        assert_eq!(rows(&buffer), ["  ⢸", "  ⢸"]);
    }

    #[test]
    fn two_samples_share_a_cell() {
        let buffer = drawn(&[Some(10.0), Some(5.0), Some(2.5)], 2, 1);

        assert_eq!(rows(&buffer), ["⢀⣼"]);
    }

    #[test]
    fn zero_is_a_muted_dot() {
        let buffer = drawn(&[Some(0.0), Some(0.0)], 1, 2);

        assert_eq!(rows(&buffer), [" ", "⣀"]);
        assert_eq!(buffer[(0, 1)].fg, Palette::new(ColorMode::TrueColor).muted);
    }

    #[test]
    fn a_positive_sample_is_at_least_one_dot() {
        let buffer = drawn(&[Some(0.001), None], 1, 2);

        assert_eq!(rows(&buffer), [" ", "⢀"]);
        assert_eq!(
            buffer[(0, 1)].fg,
            Palette::new(ColorMode::TrueColor).gradient(0.0)
        );
    }

    #[test]
    fn a_missing_sample_is_a_gap() {
        let buffer = drawn(&[Some(10.0), Some(10.0), None, None, Some(10.0)], 3, 1);

        assert_eq!(rows(&buffer), ["⢸ ⣿"]);
    }

    #[test]
    fn the_color_depends_on_the_row() {
        let buffer = drawn(&[Some(10.0)], 1, 3);
        let palette = Palette::new(ColorMode::TrueColor);

        for (y, height) in [(0, 1.0), (1, 0.5), (2, 0.0)] {
            assert_eq!(buffer[(0, y)].fg, palette.gradient(height));
        }
    }

    #[test]
    fn extra_samples_and_empty_areas_are_ignored() {
        drawn(&[Some(1.0); 100], 2, 2);
        drawn(&[Some(1.0); 100], 0, 0);
        drawn(&[Some(1.0); 100], 2, 0);
        drawn(&[Some(1.0); 100], 0, 2);
    }
}

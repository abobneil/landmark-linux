//! From rows of text to dots of light.
//!
//! The dots are made one line at a time, from top to bottom, each with its last
//! color at once. So the whole picture is never in the shell's memory, and
//! nothing flickers on the screen while it is drawn.

use crate::letters;
use crate::picture::{Picture, Row, Style};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Color {
    Black,
    White,
    Yellow,
    /// Behind a caption.
    Dark,
    /// Around a caption.
    Gray,
}

impl Color {
    pub const ALL: [Self; 5] = [
        Self::Black,
        Self::White,
        Self::Yellow,
        Self::Dark,
        Self::Gray,
    ];

    /// Red, green and blue.
    pub fn light(self) -> [u8; 3] {
        match self {
            Self::Black => [0, 0, 0],
            Self::White => [255, 255, 255],
            Self::Yellow => [255, 255, 0],
            Self::Dark => [32, 32, 32],
            Self::Gray => [144, 144, 144],
        }
    }
}

/// With more rows than this on the screen, the letters are too small. A screen
/// with 768 to 1280 lines gets letters of 32 by 64 dots, one with 2160 twice that.
const MOST_ROWS: usize = 20;

/// Letters that leave room for fewer than this in a row are too large.
const LEAST_COLUMNS: usize = 24;

/// A caption is no wider, so that one look takes in a line.
pub const CAPTION_COLUMNS: usize = 60;

/// Where letters go, and how large they are.
#[derive(Clone, Copy)]
struct Text {
    left: usize,
    top: usize,
    /// How many dots of the screen make one dot of a letter.
    dot: usize,
}

impl Text {
    /// The row at a line of the screen, and the line of its letters there.
    fn at(self, y: usize) -> Option<(usize, usize)> {
        let y = y.checked_sub(self.top)? / self.dot;
        Some((y / letters::HEIGHT, y % letters::HEIGHT))
    }

    fn draw(self, text: &str, letter_line: usize, color: Color, line: &mut [Color]) {
        let Some(line) = line.get_mut(self.left..) else {
            return;
        };
        let places = line.chunks_mut(letters::WIDTH * self.dot);
        for (letter, place) in text.chars().zip(places) {
            let dots = letters::row(letter, letter_line);
            for (x, dot) in place.chunks_mut(self.dot).enumerate() {
                if dots & (0x8000 >> x) != 0 {
                    dot.fill(color);
                }
            }
        }
    }
}

/// How a screen of some size is used.
pub struct Layout {
    width: usize,
    height: usize,
    text: Text,
    columns: usize,
    rows: usize,
    /// Of a dot in a caption. Captions are half as large as the rest.
    caption_dot: usize,
}

impl Layout {
    pub fn new(width: usize, height: usize) -> Self {
        let most = width / (LEAST_COLUMNS * letters::WIDTH);
        let dot = height
            .div_ceil(MOST_ROWS * letters::HEIGHT)
            .min(most)
            .max(1);
        let (letter, row) = (letters::WIDTH * dot, letters::HEIGHT * dot);
        // At least half a letter stays free on both sides.
        let columns = (width / letter).saturating_sub(1);
        let rows = height / row;
        Self {
            width,
            height,
            text: Text {
                left: (width - columns * letter) / 2,
                top: (height - rows * row) / 2,
                dot,
            },
            columns,
            rows,
            caption_dot: dot.div_ceil(2),
        }
    }

    /// How many letters fit in a line of a caption.
    pub fn caption_columns(&self) -> usize {
        let fit = self.width / (letters::WIDTH * self.caption_dot);
        fit.saturating_sub(4).min(CAPTION_COLUMNS)
    }

    /// `caption` are the lines to show over the picture now.
    pub fn draw<'a>(&self, picture: &Picture, caption: &'a [String]) -> Drawing<'a> {
        Drawing {
            width: self.width,
            height: self.height,
            text: self.text,
            rows: picture.rows(self.columns, self.rows),
            caption: (!caption.is_empty()).then(|| self.caption(caption)),
        }
    }

    /// A box in the middle near the bottom, just large enough.
    fn caption<'a>(&self, lines: &'a [String]) -> Caption<'a> {
        let dot = self.caption_dot;
        let (letter, row) = (letters::WIDTH * dot, letters::HEIGHT * dot);
        let longest = lines.iter().map(|line| line.chars().count()).max();
        // One letter free on both sides, and half a row above and below.
        let width = (longest.unwrap_or(0) + 2) * letter;
        let height = (lines.len() + 1) * row;
        let left = self.width.saturating_sub(width) / 2;
        let top = self.height.saturating_sub(height + row);
        Caption {
            lines,
            left,
            right: (left + width).min(self.width),
            top,
            bottom: (top + height).min(self.height),
            edge: 2 * dot,
            text: Text {
                left: (left + letter).min(self.width),
                top: top + row / 2,
                dot,
            },
        }
    }
}

/// A picture of exactly the size of the screen.
pub struct Drawing<'a> {
    width: usize,
    height: usize,
    text: Text,
    rows: Vec<Row>,
    caption: Option<Caption<'a>>,
}

struct Caption<'a> {
    lines: &'a [String],
    left: usize,
    right: usize,
    top: usize,
    bottom: usize,
    edge: usize,
    text: Text,
}

impl Drawing<'_> {
    /// Gives each line of dots to `take`, from the top, until it has had enough.
    pub fn lines<E>(
        &self,
        mut take: impl FnMut(usize, &[Color]) -> Result<(), E>,
    ) -> Result<(), E> {
        let mut line = vec![Color::Black; self.width];
        for y in 0..self.height {
            self.line(y, &mut line);
            take(y, &line)?;
        }
        Ok(())
    }

    fn line(&self, y: usize, line: &mut [Color]) {
        line.fill(Color::Black);
        if let Some((row, letter_line)) = self.text.at(y)
            && let Some(row) = self.rows.get(row)
        {
            let color = match row.style {
                Style::Plain => Color::White,
                Style::Current => {
                    line.fill(Color::Yellow);
                    Color::Black
                }
            };
            self.text.draw(&row.text, letter_line, color, line);
        }
        if let Some(caption) = &self.caption {
            caption.line(y, line);
        }
    }
}

impl Caption<'_> {
    fn line(&self, y: usize, line: &mut [Color]) {
        if !(self.top..self.bottom).contains(&y) {
            return;
        }
        let on_edge = y < self.top + self.edge || y >= self.bottom - self.edge;
        line[self.left..self.right].fill(Color::Gray);
        if on_edge {
            return;
        }
        // On an extremely narrow screen there is only the edge.
        let right = self.right.saturating_sub(self.edge);
        let Some(inside) = line.get_mut(self.left + self.edge..right) else {
            return;
        };
        inside.fill(Color::Dark);
        if let Some((row, letter_line)) = self.text.at(y)
            && let Some(text) = self.lines.get(row)
        {
            self.text
                .draw(text, letter_line, Color::White, &mut line[..right]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::picture::tests::launcher;

    const SIZES: [(usize, usize); 9] = [
        (640, 480),
        (800, 600),
        (1024, 768),
        (1366, 768),
        (1280, 800),
        (1920, 1080),
        (2560, 1440),
        (3840, 2160),
        (1080, 1920),
    ];

    fn dots(width: usize, height: usize, caption: &[String]) -> Vec<Vec<Color>> {
        let mut dots = Vec::new();
        let layout = Layout::new(width, height);
        let drawing = layout.draw(&launcher(), caption);
        let take = |y, line: &[Color]| {
            assert_eq!((y, line.len()), (dots.len(), width));
            dots.push(line.to_vec());
            Ok::<_, ()>(())
        };
        drawing.lines(take).unwrap();
        assert_eq!(dots.len(), height);
        dots
    }

    fn has(line: &[Color], color: Color) -> bool {
        line.contains(&color)
    }

    #[test]
    fn fills_screens_of_every_size() {
        for (width, height) in SIZES {
            let dots = dots(width, height, &[]);
            let rows = Layout::new(width, height).rows;
            let most = if width > height { MOST_ROWS } else { 30 };
            assert!((11..=most).contains(&rows), "{height}: {rows}");
            // The name near the top, the keys near the bottom.
            let drawn = |line: &Vec<Color>| has(line, Color::White);
            let first = dots.iter().position(drawn).unwrap();
            let last = dots.iter().rposition(drawn).unwrap();
            assert!(first < height / 12, "{height}: {first}");
            assert!(last > height - height / 12, "{height}: {last}");
            // One bar right across, with black letters on it.
            let bar = dots.iter().filter(|line| has(line, Color::Yellow));
            let letter = Layout::new(width, height).text.dot * letters::HEIGHT;
            assert_eq!(bar.clone().count(), letter, "{height}");
            for line in bar {
                assert_eq!((line[0], line[width - 1]), (Color::Yellow, Color::Yellow));
                assert!(!has(line, Color::White));
            }
        }
    }

    #[test]
    fn a_caption_floats_over_the_bottom_and_changes_nothing_else() {
        let caption = ["M".repeat(CAPTION_COLUMNS / 2), "Settings, 2 of 4".into()];
        for (width, height) in SIZES {
            let (without, with) = (dots(width, height, &[]), dots(width, height, &caption));
            let in_box = |color: &Color| matches!(color, Color::Dark | Color::Gray);
            let box_lines: Vec<usize> = (0..height)
                .filter(|y| with[*y].iter().any(in_box))
                .collect();
            let (top, bottom) = (box_lines[0], box_lines[box_lines.len() - 1]);
            assert_eq!(box_lines.len(), bottom - top + 1);
            assert!(top > height * 7 / 10 && bottom < height, "{width}: {top}");
            for y in 0..height {
                let left = with[y].iter().position(in_box).unwrap_or(width);
                let right = with[y].iter().rposition(in_box).map_or(width, |x| x + 1);
                assert_eq!(with[y][..left], without[y][..left]);
                assert_eq!(with[y][right..], without[y][right..]);
            }
            let middle = &with[(top + bottom) / 2];
            assert!(has(middle, Color::Dark));
        }
    }

    #[test]
    fn no_size_and_no_caption_is_too_much() {
        let long = vec!["W".repeat(500); 50];
        let tiny = (0..70).flat_map(|width| (0..140).step_by(7).map(move |height| (width, height)));
        for (width, height) in tiny.chain([(100, 20), (20, 400)]) {
            dots(width, height, &[]);
            dots(width, height, &long);
            dots(width, height, &["Notes".into()]);
            Layout::new(width, height).caption_columns();
        }
    }
}

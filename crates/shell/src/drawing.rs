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
}

impl Color {
    pub const ALL: [Self; 3] = [Self::Black, Self::White, Self::Yellow];

    /// Red, green and blue.
    pub fn light(self) -> [u8; 3] {
        match self {
            Self::Black => [0, 0, 0],
            Self::White => [255, 255, 255],
            Self::Yellow => [255, 255, 0],
        }
    }
}

/// With more rows than this on the screen, the letters are too small. A screen
/// with 768 to 1280 lines gets letters of 32 by 64 dots, one with 2160 twice that.
const MOST_ROWS: usize = 20;

/// Letters that leave room for fewer than this in a row are too large.
const LEAST_COLUMNS: usize = 24;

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
        }
    }

    pub fn draw(&self, picture: &Picture) -> Drawing {
        Drawing {
            width: self.width,
            height: self.height,
            text: self.text,
            rows: picture.rows(self.columns, self.rows),
        }
    }
}

/// A picture of exactly the size of the screen.
pub struct Drawing {
    width: usize,
    height: usize,
    text: Text,
    rows: Vec<Row>,
}

impl Drawing {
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

    fn dots(width: usize, height: usize) -> Vec<Vec<Color>> {
        let mut dots = Vec::new();
        let layout = Layout::new(width, height);
        let drawing = layout.draw(&launcher());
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
            let dots = dots(width, height);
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
    fn no_size_is_too_much() {
        let tiny = (0..70).flat_map(|width| (0..140).step_by(7).map(move |height| (width, height)));
        for (width, height) in tiny.chain([(100, 20), (20, 400)]) {
            dots(width, height);
        }
    }
}

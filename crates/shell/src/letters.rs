//! The letters of the picture, part of the program. They are made from the font
//! in the folder font, whose license comes with every copy of the program. They
//! are 16 dots wide and 32 high, and get larger by making each dot larger.

pub const WIDTH: usize = 16;
pub const HEIGHT: usize = 32;

/// Made by build.rs.
static LETTERS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/letters"));

/// The number of a letter and its rows, two bytes each.
const SIZE: usize = 2 + 2 * HEIGHT;

/// One row of dots of a letter. The top bit is on the left. What the font does
/// not have looks like a question mark in a diamond.
pub fn row(letter: char, row: usize) -> u16 {
    let letter = find(letter)
        .or_else(|| find(char::REPLACEMENT_CHARACTER))
        .expect("the font has it");
    number(&letter[2 + 2 * row..])
}

fn find(letter: char) -> Option<&'static [u8]> {
    let (letters, _) = LETTERS.as_chunks::<SIZE>();
    let wanted = u16::try_from(u32::from(letter)).ok()?;
    let index = letters
        .binary_search_by_key(&wanted, |letter| number(letter))
        .ok()?;
    Some(&letters[index])
}

fn number(bytes: &[u8]) -> u16 {
    u16::from_le_bytes([bytes[0], bytes[1]])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn knows_its_letters() {
        for letter in (' '..='~').chain("äéßñøłжΩ€’“”–…".chars()) {
            assert!(find(letter).is_some(), "{letter}");
        }
        assert!((0..HEIGHT).all(|y| row(' ', y) == 0));
        // The stem of an L, and its foot to the right.
        let rows: Vec<u16> = (0..HEIGHT).map(|y| row('L', y)).collect();
        let (top, foot) = (rows.iter().find(|r| **r != 0), rows.iter().max());
        assert!(top.unwrap().count_ones() < 6 && foot.unwrap().count_ones() > 8);
        assert!((0..HEIGHT).all(|y| row('\u{1f600}', y) == row('\u{fffd}', y)));
    }
}

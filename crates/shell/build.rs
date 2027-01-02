//! Turns the font into what `letters.rs` reads: for each letter its number in
//! Unicode and then its 32 rows of 16 dots, all as two bytes, in order.

use std::path::Path;

fn main() {
    let font = "font/ter-u32b.bdf";
    println!("cargo::rerun-if-changed={font}");
    let text = std::fs::read_to_string(font).expect("no font");
    let mut letters = Vec::new();
    for letter in text.split("STARTCHAR").skip(1) {
        let (about, dots) = letter.split_once("BITMAP\n").expect("no dots");
        let number = about
            .lines()
            .find_map(|line| line.strip_prefix("ENCODING "));
        let number: u16 = number.expect("no number").parse().expect("wrong number");
        // Patterns of braille dots mean nothing to a helper, and they would be
        // a fifth of the font.
        if (0x2800..0x2900).contains(&number) {
            continue;
        }
        assert!(
            about.contains("BBX 16 32 0 -6\n"),
            "{number} has another size"
        );
        let rows = dots.lines().take_while(|line| *line != "ENDCHAR");
        let rows: Vec<u16> = rows
            .map(|row| u16::from_str_radix(row, 16).expect("wrong dots"))
            .collect();
        assert_eq!(rows.len(), 32, "{number} has another height");
        letters.push((number, rows));
    }
    letters.sort();
    let bytes: Vec<u8> = letters
        .into_iter()
        .flat_map(|(number, rows)| std::iter::once(number).chain(rows))
        .flat_map(u16::to_le_bytes)
        .collect();
    let out = std::env::var_os("OUT_DIR").expect("cargo sets it");
    std::fs::write(Path::new(&out).join("letters"), bytes).expect("cannot write the letters");
}

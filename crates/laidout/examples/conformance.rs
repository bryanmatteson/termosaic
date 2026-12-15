//! Run with scripts/check-unicode.sh. Compare the UTF-8 and grapheme based
//! public API with code point based reference files at matching boundaries.
use laidout::text::{hard_break, segments};
use laidout::{Bidi, ClusterSlot, Direction, IngestOptions, Paragraph, VisualSlot, WrapMode};
use std::{num::NonZeroU32, path::PathBuf};

fn scalar(token: &str) -> char {
    char::from_u32(u32::from_str_radix(token, 16).unwrap()).unwrap()
}

fn breaks(row: &str, graphemes: bool) -> bool {
    let mut text = String::new();
    let mut expected = vec![];
    for token in row.split_whitespace() {
        match token {
            "÷" => expected.push(text.len()),
            "×" => (),
            ch => text.push(scalar(ch)),
        }
    }
    if graphemes {
        return segments(&text, WrapMode::NoWrap)
            .map(|(i, _, _)| i)
            .chain([text.len()])
            .eq(expected);
    }
    // Project optional breaks onto indivisible graphemes. Laidout owns
    // physical lines, keeps space runs together and expands ASCII tabs.
    let matched = segments(&text, WrapMode::Unicode).all(|(byte, g, actual)| {
        let end = byte + g.len();
        let rest = &text[end..];
        let want = !rest.is_empty()
            && !rest.starts_with([' ', '\t', '\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'])
            && (g == "\t" || expected.contains(&end));
        (hard_break(g) && expected.contains(&end)) || actual == want
    });
    matched
}

fn bidi(row: &str) -> bool {
    let mut fields = row.split(';');
    let text: String = fields
        .next()
        .unwrap()
        .split_whitespace()
        .map(scalar)
        .collect();
    let direction = |field: &str| match field {
        "0" => Some(Direction::LeftToRight),
        "1" => Some(Direction::RightToLeft),
        "2" => None,
        _ => unreachable!(),
    };
    let resolved = Bidi::new(&text, direction(fields.next().unwrap()));
    if resolved.base_direction(0) != direction(fields.next().unwrap()) {
        return false;
    }
    let levels: Vec<Option<u8>> = fields
        .next()
        .unwrap()
        .split_whitespace()
        .map(|s| (s != "x").then(|| s.parse().unwrap()))
        .collect();
    let offsets: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
    let mut storage = vec![ClusterSlot::default(); offsets.len()];
    let mut scratch = vec![VisualSlot::default(); offsets.len()];
    let p = Paragraph::with_measure(
        &text,
        IngestOptions::default(),
        WrapMode::NoWrap,
        &mut storage,
        |_, _| 1,
    )
    .unwrap();
    let line = p.lines_from(NonZeroU32::MAX, 0).unwrap().next().unwrap();
    let visual = line.visual(&resolved, &mut scratch).unwrap();
    // UAX #9 X9 removes explicit controls. Compare L1 levels and L2
    // ordering for the leading scalar of every extended grapheme.
    let mut starts = vec![false; text.len()];
    for g in line.clusters() {
        starts[g.byte] = true;
    }
    let expected = fields
        .next()
        .unwrap()
        .split_whitespace()
        .map(|i| i.parse::<usize>().unwrap())
        .filter(|&i| starts[offsets[i]])
        .map(|i| (offsets[i], levels[i].unwrap()));
    visual
        .clusters()
        .iter()
        .filter_map(|g| {
            let byte = g.byte_range().start;
            let i = offsets.binary_search(&byte).unwrap();
            levels[i].map(|_| (byte, g.level()))
        })
        .eq(expected)
}

fn main() {
    let dir = PathBuf::from(std::env::args_os().nth(1).expect("Unicode data directory"));
    let mut mismatches = 0;
    for (name, total) in [
        ("GraphemeBreakTest", 766),
        ("LineBreakTest", 7654),
        ("BidiCharacterTest", 91707),
    ] {
        let data = std::fs::read_to_string(dir.join(format!("{name}.txt"))).unwrap();
        let mut count = 0;
        let mut bad = 0;
        for (index, line) in data.lines().enumerate() {
            let row = line.split('#').next().unwrap().trim();
            if row.is_empty() {
                continue;
            }
            count += 1;
            if !match name {
                "BidiCharacterTest" => bidi(row),
                _ => breaks(row, name == "GraphemeBreakTest"),
            } {
                if bad < 16 {
                    eprintln!("{name} line {} mismatch {row}", index + 1);
                }
                bad += 1;
            }
        }
        println!("{name}  {} / {count} matched", count - bad);
        assert_eq!(count, total, "unexpected corpus size");
        mismatches += bad;
    }
    assert_eq!(mismatches, 0);
}

//! The masked form of a payment card number (agent browsing, contract E):
//! how the loop finds each number in the person's words and replaces it, and
//! how the audit finds that no record holds one (AGENT-59).

/// A payment card number found in some words, and where it stands in them.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardNumber {
    /// The number's digits, in ASCII.
    pub digits: String,
    /// Where the number starts in the words, in bytes.
    pub start: usize,
    /// Where it ends, exclusive.
    pub end: usize,
}

/// What the words that name a card number start with.
pub const DESCRIBED_PREFIX: &str = "[the payment card number the person wrote, ending ";

/// The words that name a card number by its last four digits alone, as every
/// holder of the person's words writes them (contract E).
#[must_use]
pub fn described(digits: &str) -> String {
    format!(
        "{DESCRIBED_PREFIX}{}]",
        &digits[digits.len().saturating_sub(4)..]
    )
}

/// `text` with each card number in it replaced by what `replace` returns for
/// its digits. Numbers that overlap are replaced together: from where the
/// first starts to where the last ends, by what `replace` returns for each,
/// in order, with a space between, so no digit of any of them stays.
#[must_use]
pub fn replaced(text: &str, mut replace: impl FnMut(&str) -> String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    let numbers = numbers_in(text);
    let mut at = 0;
    while at < numbers.len() {
        let start = numbers[at].start;
        let mut end = numbers[at].end;
        let mut words = vec![replace(&numbers[at].digits)];
        at += 1;
        while at < numbers.len() && numbers[at].start < end {
            end = end.max(numbers[at].end);
            words.push(replace(&numbers[at].digits));
            at += 1;
        }
        out.push_str(&text[from..start]);
        out.push_str(&words.join(" "));
        from = end;
    }
    out + &text[from..]
}

/// The card numbers in `text`, in the order they start. A number is 13 to 19
/// decimal digits, of any script, that start with a digit from 2 to 9 and
/// pass the Luhn check, written as cards print them: in one unbroken group;
/// in groups of four, the last of one to four digits; or in groups of four,
/// six, and five or four digits, with separators of one kind between every
/// two groups. A number is looked for at every group of a run of groups, so
/// one written after another number is found, and numbers found may overlap.
/// Of a card printed in five groups, the shortest number is taken, since a
/// security code written after a card is the commoner.
#[must_use]
pub fn numbers_in(text: &str) -> Vec<CardNumber> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if digit(chars[at].1).is_none() {
            at += 1;
            continue;
        }
        let before = at.checked_sub(1).map(|i| chars[i].1);
        let (mut groups, next) = run(text, &chars, at);
        at = next;
        // A run against a letter or a digit is not taken whole: the regular
        // expression this follows starts after the separator that ends the
        // group beside it, and ends before the one that starts the group.
        if before.is_some_and(beside) {
            groups.remove(0);
        }
        if chars.get(next).is_some_and(|&(_, c)| beside(c)) {
            groups.pop();
        }
        for start in 0..groups.len() {
            if let Some(end) = ending(&groups, start) {
                found.push(CardNumber {
                    digits: groups[start..=end]
                        .iter()
                        .map(|g| g.digits.as_str())
                        .collect(),
                    start: groups[start].start,
                    end: groups[end].end,
                });
            }
        }
    }
    found
}

/// One group of a run's digits, and the kind of the separator after it.
struct Group {
    digits: String,
    separator: Separator,
    start: usize,
    end: usize,
}

#[derive(Clone, PartialEq, Eq)]
enum Separator {
    None,
    Space,
    Dash,
    Marks(String),
}

/// The groups of the run of digits and separators that starts at `at`, and
/// the index just after its last digit.
fn run(text: &str, chars: &[(usize, char)], mut at: usize) -> (Vec<Group>, usize) {
    let mut groups: Vec<Group> = Vec::new();
    loop {
        let start = chars[at].0;
        let mut digits = String::new();
        while let Some(d) = chars.get(at).and_then(|&(_, c)| digit(c)) {
            digits.push(d);
            at += 1;
        }
        let end = chars.get(at).map_or(text.len(), |&(i, _)| i);
        let mut gap = at;
        while chars.get(gap).is_some_and(|&(_, c)| separator(c)) {
            gap += 1;
        }
        let continues = gap > at && chars.get(gap).is_some_and(|&(_, c)| digit(c).is_some());
        let separator = if continues {
            kind(chars[at..gap].iter().map(|&(_, c)| c))
        } else {
            Separator::None
        };
        groups.push(Group {
            digits,
            separator,
            start,
            end,
        });
        if !continues {
            return (groups, at);
        }
        at = gap;
    }
}

/// The index of the group that ends the shortest card number starting at
/// `groups[start]`, if one does.
fn ending(groups: &[Group], start: usize) -> Option<usize> {
    if !groups[start]
        .digits
        .starts_with(['2', '3', '4', '5', '6', '7', '8', '9'])
    {
        return None;
    }
    let mut digits = String::new();
    for end in start..groups.len() {
        digits.push_str(&groups[end].digits);
        if digits.len() > 19 {
            return None;
        }
        let lengths: Vec<usize> = groups[start..=end].iter().map(|g| g.digits.len()).collect();
        let one_kind = groups[start..end]
            .windows(2)
            .all(|pair| pair[0].separator == pair[1].separator);
        if digits.len() >= 13 && one_kind && grouped(&lengths) && luhn(&digits) {
            return Some(end);
        }
    }
    None
}

/// Whether groups of these lengths are grouped as cards print their numbers.
fn grouped(lengths: &[usize]) -> bool {
    let (last, rest) = lengths.split_last().expect("a run has a group");
    lengths.len() == 1
        || (rest.iter().all(|&l| l == 4) && *last <= 4)
        || (lengths == [4, 6, 4] || lengths == [4, 6, 5])
}

fn luhn(digits: &str) -> bool {
    let sum: u32 = digits
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| {
            let d = u32::from(b - b'0');
            if i % 2 == 0 {
                d
            } else if d > 4 {
                d * 2 - 9
            } else {
                d * 2
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// The first code point of each run of ten decimal digits Unicode defines
/// (general category Nd), in order, as of Unicode 15.1.
const ZEROS: &[u32] = &[
    0x0030, 0x0660, 0x06f0, 0x07c0, 0x0966, 0x09e6, 0x0a66, 0x0ae6, 0x0b66, 0x0be6, 0x0c66, 0x0ce6,
    0x0d66, 0x0de6, 0x0e50, 0x0ed0, 0x0f20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80,
    0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
    0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0, 0x112f0, 0x11450, 0x114d0,
    0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50, 0x16a60,
    0x16ac0, 0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0,
    0x1e950, 0x1fbf0,
];

/// The ASCII form of a decimal digit of any script.
fn digit(c: char) -> Option<char> {
    let c = c as u32;
    let at = ZEROS.partition_point(|&zero| zero <= c).checked_sub(1)?;
    let value = c - ZEROS[at];
    (value < 10).then(|| char::from(b'0' + value as u8))
}

/// What may not stand just before or after a number: an ASCII letter or a
/// decimal digit. A number written against Chinese, Japanese or Korean words,
/// which put no space around it, is still found.
fn beside(c: char) -> bool {
    c.is_ascii_alphabetic() || digit(c).is_some()
}

/// What a separator mark is, whatever form it is written in: white space of
/// any kind, a zero-width space or joiner, a dash, a dot or a slash, each in
/// its ASCII, fullwidth, ideographic or other forms.
fn normal(c: char) -> Option<char> {
    match c {
        _ if c.is_whitespace() => Some(' '),
        '\u{feff}' | '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{180e}' => Some(' '),
        '-'
        | '\u{058a}'
        | '\u{05be}'
        | '\u{1400}'
        | '\u{1806}'
        | '\u{2010}'..='\u{2015}'
        | '\u{2212}'
        | '\u{2e17}'
        | '\u{2e1a}'
        | '\u{2e3a}'
        | '\u{2e3b}'
        | '\u{2e40}'
        | '\u{301c}'
        | '\u{3030}'
        | '\u{30a0}'
        | '\u{30fc}'
        | '\u{fe31}'
        | '\u{fe32}'
        | '\u{fe58}'
        | '\u{fe63}'
        | '\u{ff0d}'
        | '\u{ff70}' => Some('-'),
        '.' | '\u{00b7}' | '\u{2024}' | '\u{3002}' | '\u{30fb}' | '\u{fe52}' | '\u{ff0e}'
        | '\u{ff61}' | '\u{ff65}' => Some('.'),
        '/' | '\u{2044}' | '\u{2215}' | '\u{ff0f}' => Some('/'),
        _ => None,
    }
}

fn separator(c: char) -> bool {
    normal(c).is_some()
}

/// The kind of a separator, which white space around a dot, a slash or a
/// dash, and the form each is written in, do not change.
fn kind(separator: impl Iterator<Item = char>) -> Separator {
    let marks: String = separator.filter_map(normal).filter(|&c| c != ' ').collect();
    if marks.is_empty() {
        Separator::Space
    } else if marks.chars().all(|c| c == '-') {
        Separator::Dash
    } else {
        Separator::Marks(marks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How a card number may be written, each found: the cases every holder
    /// of the person's words runs (contract E).
    const WRITTEN: &[&str] = &[
        "4111111111111111",
        "4111 1111 1111 1111",
        "4111-1111-1111-1111",
        "4111.1111.1111.1111",
        "4111/1111/1111/1111",
        "4111\n1111\n1111\n1111",
        "4111 - 1111 - 1111 - 1111",
        "4111\u{2013}1111\u{2013}1111\u{2013}1111",
        "4111\u{2212}1111\u{2212}1111\u{2212}1111",
        "4111\u{a0}1111\u{a0}1111\u{a0}1111",
        "4111 1111  1111 1111",
        "4111 - 1111 -1111 - 1111",
        "4111\u{2060}1111\u{2060}1111\u{2060}1111",
    ];

    /// Numbers that are no card's, from the same cases.
    const NOT_CARDS: &[&str] = &[
        "order 1234567812345678",
        "order 1234-5678-1234-5678",
        "order 114-2948571-6619302",
        "a 1 000 000 000 000 000 dollar coin",
        "flight 4111 1111 1111",
        "tracking 94001118992231974284900",
        "on 2026-12-03 at 10:30",
        "hotel 2026-03-05 2026-12-31",
        "prices 24.99 18.50 39.95 12.00",
        "call 415 555 2671 650 555 1234",
        "4111 1111-1111 1111",
        "4111.1111/1111.1111",
    ];

    fn digits(text: &str) -> Vec<String> {
        numbers_in(text).into_iter().map(|n| n.digits).collect()
    }

    #[test]
    fn a_card_number_written_with_one_kind_of_separator_is_found() {
        for written in WRITTEN {
            let text = format!("pay with {written}, thanks");
            assert_eq!(
                numbers_in(&text),
                vec![CardNumber {
                    digits: "4111111111111111".into(),
                    start: 9,
                    end: 9 + written.len()
                }],
                "{written:?}"
            );
        }
    }

    #[test]
    fn numbers_that_are_no_cards_are_not_found() {
        for written in NOT_CARDS {
            assert_eq!(numbers_in(written), vec![], "{written:?}");
        }
    }

    #[test]
    fn every_networks_grouping_fullwidth_digits_and_a_trailing_security_code() {
        assert_eq!(
            digits(
                "amex 378282246310005 or 3782 822463 10005, mastercard \
                 \u{ff15}\u{ff15}\u{ff15}\u{ff15} \u{ff15}\u{ff15}\u{ff15}\u{ff15} \
                 \u{ff15}\u{ff15}\u{ff15}\u{ff15} \u{ff14}\u{ff14}\u{ff14}\u{ff14}"
            ),
            ["378282246310005", "378282246310005", "5555555555554444"]
        );
        assert_eq!(
            numbers_in("size 10 4111 1111 1111 1111 123"),
            vec![CardNumber {
                digits: "4111111111111111".into(),
                start: 8,
                end: 27
            }]
        );
    }

    #[test]
    fn a_number_before_a_card_does_not_take_its_first_groups() {
        assert_eq!(numbers_in("size 20 5555 5555 5555 4444")[0].start, 8);
        assert_eq!(
            digits("4111 1111 1111 1111 5555 5555 5555 4444"),
            ["4111111111111111", "5555555555554444"]
        );
        assert_eq!(numbers_in("room 6 4111 1111 1111 1111")[0].start, 7);
    }

    #[test]
    fn digits_beside_a_letter_or_digit_are_not_found_and_the_same_digits_alone_are() {
        assert!(
            numbers_in("c3735d86f55b599c3e1979c95b6a622f41510699825715689aaef8455fbc0daa")
                .is_empty()
        );
        assert!(numbers_in("id x4111111111111111 or 4111111111111111z").is_empty());
        assert_eq!(digits("f 41510699825715689 a"), ["41510699825715689"]);
    }

    #[test]
    fn a_number_written_against_chinese_japanese_or_korean_words_is_found() {
        for (text, chars_before) in [
            ("卡号4111111111111111", 2),
            ("카드번호 4111111111111111로", 5),
            ("カード4111 1111 1111 1111で払って", 3),
        ] {
            let found = numbers_in(text);
            assert_eq!(digits(text), ["4111111111111111"], "{text}");
            assert_eq!(
                text[..found[0].start].chars().count(),
                chars_before,
                "{text}"
            );
        }
        assert_eq!(
            digits("番号４１１１１１１１１１１１１１１１"),
            ["4111111111111111"]
        );
    }

    #[test]
    fn a_number_with_separators_of_any_form_or_digits_of_any_script_is_found() {
        for written in [
            "\u{ff14}\u{ff11}\u{ff11}\u{ff11}\u{ff0d}\u{ff11}\u{ff11}\u{ff11}\u{ff11}\u{ff0d}\u{ff11}\u{ff11}\u{ff11}\u{ff11}\u{ff0d}\u{ff11}\u{ff11}\u{ff11}\u{ff11}",
            "4111\u{3002}1111\u{3002}1111\u{3002}1111",
            "4111\u{ff0e}1111\u{ff0e}1111\u{ff0e}1111",
            "4111\u{ff0f}1111\u{ff0f}1111\u{ff0f}1111",
            "4111\u{3000}1111\u{3000}1111\u{3000}1111",
            "4111\u{30fc}1111\u{30fc}1111\u{30fc}1111",
            "4111\u{30fb}1111\u{30fb}1111\u{30fb}1111",
            "4111-1111\u{ff0d}1111\u{2010}1111",
            "4111\u{202f}1111\u{2007}1111\u{00a0}1111",
            "\u{0664}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}\u{0661}",
            "\u{096a}\u{0967}\u{0967}\u{0967} \u{0967}\u{0967}\u{0967}\u{0967} \u{0967}\u{0967}\u{0967}\u{0967} \u{0967}\u{0967}\u{0967}\u{0967}",
        ] {
            assert_eq!(
                digits(&format!("pay {written} now")),
                ["4111111111111111"],
                "{written:?}"
            );
        }
    }

    #[test]
    fn numbers_of_any_form_that_are_no_cards_are_not_found() {
        for written in [
            "4111-1111\u{ff0f}1111-1111",
            "4111\u{3002}1111-1111\u{3002}1111",
            "\u{ff12}\u{ff10}\u{ff12}\u{ff16}\u{ff0d}\u{ff11}\u{ff12}\u{ff0d}\u{ff10}\u{ff13}",
            "\u{ff10}\u{ff13}\u{ff0d}\u{ff11}\u{ff12}\u{ff13}\u{ff14}\u{ff0d}\u{ff15}\u{ff16}\u{ff17}\u{ff18}",
            "\u{0661}\u{0662}\u{0663}\u{0664}\u{0665}\u{0666}\u{0667}\u{0668}\u{0661}\u{0662}\u{0663}\u{0664}\u{0665}\u{0666}\u{0667}\u{0668}",
        ] {
            assert_eq!(numbers_in(written), vec![], "{written:?}");
        }
    }

    #[test]
    fn a_card_after_another_number_is_found_wherever_it_starts() {
        // A number before the card that makes no card with it stays.
        assert_eq!(
            replaced("room 2024 4111 1111 1111 1111", described),
            "room 2024 [the payment card number the person wrote, ending 1111]"
        );
        // One that does is replaced with it, so no digit of either stays.
        assert_eq!(
            digits("room 2028 4111 1111 1111 1111"),
            ["2028411111111111", "4111111111111111"]
        );
        assert_eq!(
            replaced("room 2028 4111 1111 1111 1111, thanks", described),
            "room [the payment card number the person wrote, ending 1111] \
             [the payment card number the person wrote, ending 1111], thanks"
        );
    }

    #[test]
    fn described_shows_only_the_last_four_digits_and_keeps_every_other_word() {
        assert_eq!(
            replaced(
                "use 4111 1111 1111 1111 or 5555-5555-5555-4444, exp 12/29",
                described
            ),
            "use [the payment card number the person wrote, ending 1111] or \
             [the payment card number the person wrote, ending 4444], exp 12/29"
        );
        let once = replaced(
            "pay with 4111 1111 1111 1111, exp 12/29, order 1234567",
            described,
        );
        assert_eq!(
            replaced(&once, described),
            once,
            "described again, unchanged"
        );
        assert_eq!(
            replaced("buy 2 pairs, size 10", described),
            "buy 2 pairs, size 10"
        );
    }
}

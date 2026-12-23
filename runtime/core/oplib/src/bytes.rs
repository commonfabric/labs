//! Conversions between bytes and text, with the results that JavaScript gives.

use crate::{
    Fuel,
    collections::{Data, Error},
    text::MAX_STRING_UNITS,
    value::ScalarValue,
};

type Result<T> = std::result::Result<T, Error>;

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const HEX: &[u8; 16] = b"0123456789abcdef";

/// `Uint8Array.fromBase64(text, { alphabet })`. Spaces and line breaks between
/// the characters are allowed, and the padding at the end can be left out.
pub(crate) fn from_base64(args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [text, url] = operands(args)?;
    let (text, url) = (units(&text, fuel)?, flag(&url)?);
    decode_base64(text, url)
        .map(Data::Bytes)
        .ok_or(Error::Refused(
            "Uint8Array.fromBase64 expects base64 text in the given alphabet",
        ))
}

fn decode_base64(text: &[u16], url: bool) -> Option<Vec<u8>> {
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3 + 2);
    // The characters of the last group, which can have fewer than four.
    let (mut group, mut count, mut padding) = (0, 0, 0);
    for &unit in text {
        let character = u8::try_from(unit).ok()?;
        let sextet = match character {
            b'\t' | b'\n' | b'\x0c' | b'\r' | b' ' => continue,
            b'=' => {
                padding += 1;
                continue;
            }
            b'A'..=b'Z' => character - b'A',
            b'a'..=b'z' => character - b'a' + 26,
            b'0'..=b'9' => character - b'0' + 52,
            b'-' if url => 62,
            b'_' if url => 63,
            b'+' if !url => 62,
            b'/' if !url => 63,
            _ => return None,
        };
        if padding > 0 {
            return None;
        }
        group = group << 6 | u32::from(sextet);
        count += 1;
        if count == 4 {
            bytes.extend_from_slice(&group.to_be_bytes()[1..]);
            (group, count) = (0, 0);
        }
    }
    match (count, padding) {
        (0, 0) => {}
        (2, 0 | 2) => bytes.push((group >> 4) as u8),
        (3, 0 | 1) => bytes.extend_from_slice(&((group >> 2) as u16).to_be_bytes()),
        _ => return None,
    }
    Some(bytes)
}

/// `Uint8Array.fromHex(text)`.
pub(crate) fn from_hex(args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [text] = operands(args)?;
    let (pairs, rest) = units(&text, fuel)?.as_chunks::<2>();
    let digit = |unit: u16| char::from_u32(unit.into())?.to_digit(16);
    pairs
        .iter()
        .map(|&[high, low]| Some((digit(high)? << 4 | digit(low)?) as u8))
        .collect::<Option<Vec<_>>>()
        .filter(|_| rest.is_empty())
        .map(Data::Bytes)
        .ok_or(Error::Refused(
            "Uint8Array.fromHex expects two hexadecimal digits for each byte",
        ))
}

/// `bytes.toBase64({ alphabet, omitPadding })`.
pub(crate) fn to_base64(args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [value, url, omit] = operands(args)?;
    let (bytes, url, omit) = (bytes(&value, fuel)?, flag(&url)?, flag(&omit)?);
    let length = if omit {
        (bytes.len() * 4).div_ceil(3)
    } else {
        bytes.len().div_ceil(3) * 4
    };
    if length > MAX_STRING_UNITS {
        return Err(Error::Refused(
            "toBase64 can write 1,048,576 characters, which is 786,432 bytes",
        ));
    }
    let mut text = Vec::with_capacity(length);
    for part in bytes.chunks(3) {
        let mut group = [0; 4];
        group[1..=part.len()].copy_from_slice(part);
        let group = u32::from_be_bytes(group);
        text.extend((0..=part.len()).map(|index| {
            u16::from(match BASE64[(group >> (18 - 6 * index) & 63) as usize] {
                b'+' if url => b'-',
                b'/' if url => b'_',
                character => character,
            })
        }));
    }
    if !omit {
        text.resize(length, b'='.into());
    }
    Ok(Data::Scalar(ScalarValue::String(text)))
}

/// `bytes.toHex()`.
pub(crate) fn to_hex(args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [value] = operands(args)?;
    let bytes = bytes(&value, fuel)?;
    if bytes.len() > MAX_STRING_UNITS / 2 {
        return Err(Error::Refused(
            "toHex can write 1,048,576 characters, which is 524,288 bytes",
        ));
    }
    let digit = |index: u8| u16::from(HEX[usize::from(index)]);
    Ok(Data::Scalar(ScalarValue::String(
        bytes
            .iter()
            .flat_map(|byte| [digit(byte >> 4), digit(byte & 15)])
            .collect(),
    )))
}

/// `new TextEncoder().encode(text)`. A surrogate without its pair becomes U+FFFD.
pub(crate) fn encode(args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [text] = operands(args)?;
    let text = String::from_utf16_lossy(units(&text, fuel)?);
    Ok(Data::Bytes(text.into_bytes()))
}

/// `new TextDecoder("utf-8", { fatal, ignoreBOM }).decode(bytes)`.
pub(crate) fn decode(args: Vec<Data>, fuel: &mut Fuel) -> Result<Data> {
    let [value, fatal, ignore_bom] = operands(args)?;
    let mut bytes = bytes(&value, fuel)?;
    if !flag(&ignore_bom)? {
        bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    }
    let text = String::from_utf8_lossy(bytes);
    // Only bytes that are not UTF-8 make a copy.
    if flag(&fatal)? && matches!(text, std::borrow::Cow::Owned(_)) {
        return Err(Error::Refused(
            "TextDecoder with fatal: true expects UTF-8 text",
        ));
    }
    let units: Vec<_> = text.encode_utf16().take(MAX_STRING_UNITS + 1).collect();
    if units.len() > MAX_STRING_UNITS {
        return Err(Error::Refused("TextDecoder can write 1,048,576 characters"));
    }
    Ok(Data::Scalar(ScalarValue::String(units)))
}

fn operands<const N: usize>(args: Vec<Data>) -> Result<[Data; N]> {
    args.try_into().map_err(|_| Error::InvalidOperands)
}

/// Returns the code units of a string after paying for a pass over them.
fn units<'a>(value: &'a Data, fuel: &mut Fuel) -> Result<&'a [u16]> {
    let Data::Scalar(ScalarValue::String(units)) = value else {
        return Err(Error::InvalidOperands);
    };
    fuel.charge(units.len() as u64)?;
    Ok(units)
}

fn bytes<'a>(value: &'a Data, fuel: &mut Fuel) -> Result<&'a [u8]> {
    let Data::Bytes(bytes) = value else {
        return Err(Error::InvalidOperands);
    };
    fuel.charge(bytes.len() as u64)?;
    Ok(bytes)
}

fn flag(value: &Data) -> Result<bool> {
    match value {
        Data::Scalar(ScalarValue::Bool(value)) => Ok(*value),
        _ => Err(Error::InvalidOperands),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Operation = fn(Vec<Data>, &mut Fuel) -> Result<Data>;

    fn flags(values: &[bool]) -> impl Iterator<Item = Data> {
        values
            .iter()
            .map(|value| Data::Scalar(ScalarValue::Bool(*value)))
    }

    fn run(operation: Operation, value: Data, options: &[bool]) -> Result<Data> {
        let args = [value].into_iter().chain(flags(options)).collect();
        operation(args, &mut Fuel::new(100_000_000))
    }

    fn refused(result: Result<Data>) -> &'static str {
        match result {
            Err(Error::Refused(message)) => message,
            result => panic!("{result:?}"),
        }
    }

    // The expected values of the four tables come from V8 14.
    #[test]
    fn base64_text_gives_the_bytes_that_javascript_gives() {
        for (text, standard, url) in [
            ("", Some(&[][..]), Some(&[][..])),
            ("AA==", Some(&[0]), Some(&[0])),
            ("AA", Some(&[0]), Some(&[0])),
            ("AA=", None, None),
            ("A", None, None),
            ("AB==", Some(&[0]), Some(&[0])),
            ("AAA=", Some(&[0, 0]), Some(&[0, 0])),
            ("AAAA", Some(&[0, 0, 0]), Some(&[0, 0, 0])),
            ("AAAA=", None, None),
            ("A A\n=\t=", Some(&[0]), Some(&[0])),
            ("AA== ", Some(&[0]), Some(&[0])),
            ("AA==A", None, None),
            ("AA=A", None, None),
            ("=", None, None),
            ("====", None, None),
            ("-_8=", None, Some(&[251, 255])),
            ("+/8=", Some(&[251, 255]), None),
            ("AAA==", None, None),
            ("AAB", Some(&[0, 0]), Some(&[0, 0])),
            ("\u{a0}AA=", None, None),
            ("\u{141}A==", None, None),
            ("AAAA\r\n\x0cAA", Some(&[0; 4]), Some(&[0; 4])),
            ("AAAAA", None, None),
            ("Zm9vYmFy", Some(b"foobar"), Some(b"foobar")),
        ] {
            for (expected, url) in [(standard, false), (url, true)] {
                let result = run(from_base64, Data::text(text), &[url]);
                match expected {
                    Some(bytes) => assert_eq!(result, Ok(Data::Bytes(bytes.into())), "{text:?}"),
                    None => assert!(refused(result).contains("expects base64"), "{text:?}"),
                }
            }
        }
    }

    #[test]
    fn hexadecimal_text_gives_the_bytes_that_javascript_gives() {
        for (text, expected) in [
            ("", Some(&[][..])),
            ("00fF", Some(&[0, 255])),
            ("0", None),
            ("0g", None),
            ("00 ff", None),
            ("\u{ff10}0", None),
        ] {
            let result = run(from_hex, Data::text(text), &[]);
            match expected {
                Some(bytes) => assert_eq!(result, Ok(Data::Bytes(bytes.into())), "{text:?}"),
                None => assert!(refused(result).contains("two hexadecimal"), "{text:?}"),
            }
        }
    }

    #[test]
    fn bytes_give_the_text_that_javascript_gives() {
        let bytes = Data::Bytes(vec![251, 255, 0, 16]);
        for (operation, options, expected) in [
            (to_base64 as Operation, &[false, false][..], "+/8AEA=="),
            (to_base64, &[true, false], "-_8AEA=="),
            (to_base64, &[false, true], "+/8AEA"),
            (to_hex, &[], "fbff0010"),
        ] {
            let result = run(operation, bytes.clone(), options);
            assert_eq!(result, Ok(Data::text(expected)));
        }
    }

    #[test]
    fn utf8_replaces_what_is_not_text_unless_it_is_fatal() {
        let units = Data::Scalar(ScalarValue::String(vec![97, 0xd800, 233, 0xd83d, 0xde00]));
        assert_eq!(
            run(encode, units, &[]),
            Ok(Data::Bytes("a\u{fffd}é😀".into()))
        );
        for (bytes, expected, valid) in [
            (&b"\xef\xbb\xbfA"[..], "A", true),
            (b"\xe2\x82A", "\u{fffd}A", false),
            (b"\xf0\x9f\x98", "\u{fffd}", false),
            (b"\xed\xa0\x80", "\u{fffd}\u{fffd}\u{fffd}", false),
            (b"\xc0\x80", "\u{fffd}\u{fffd}", false),
            (b"A\xff", "A\u{fffd}", false),
        ] {
            let bytes = Data::Bytes(bytes.into());
            let expected = Data::text(expected);
            assert_eq!(
                run(decode, bytes.clone(), &[false; 2]),
                Ok(expected.clone())
            );
            let fatal = run(decode, bytes, &[true, false]);
            if valid {
                assert_eq!(fatal, Ok(expected));
            } else {
                assert!(refused(fatal).contains("fatal: true"));
            }
        }
        let marked = Data::Bytes(b"\xef\xbb\xbfA".into());
        assert_eq!(
            run(decode, marked, &[false, true]),
            Ok(Data::text("\u{feff}A"))
        );
    }

    #[test]
    fn every_length_survives_both_directions() {
        let all: Vec<u8> = (0..=255).rev().collect();
        for length in 0..=all.len() {
            let bytes = Data::Bytes(all[..length].into());
            for url in [false, true] {
                for omit in [false, true] {
                    let text = run(to_base64, bytes.clone(), &[url, omit]).unwrap();
                    assert_eq!(run(from_base64, text, &[url]), Ok(bytes.clone()));
                }
            }
            let text = run(to_hex, bytes.clone(), &[]).unwrap();
            assert_eq!(run(from_hex, text, &[]), Ok(bytes));
        }
    }

    #[test]
    fn a_text_stops_at_its_limit() {
        for (operation, options, most) in [
            (to_base64 as Operation, &[false, false][..], 786_432),
            (to_base64, &[false, true], 786_432),
            (to_hex, &[], 524_288),
            (decode, &[false, false], 1_048_576),
        ] {
            assert!(run(operation, Data::Bytes(vec![65; most]), options).is_ok());
            let long = run(operation, Data::Bytes(vec![65; most + 1]), options);
            assert!(refused(long).contains("1,048,576 characters"));
        }
    }

    #[test]
    fn a_conversion_pays_for_its_input_and_checks_its_operands() {
        for (operation, value, options) in [
            (from_base64 as Operation, Data::text("AAAAAAAA"), 1),
            (from_hex, Data::text("AAAAAAAA"), 0),
            (encode, Data::text("AAAAAAAA"), 0),
            (to_base64, Data::Bytes(vec![0; 8]), 2),
            (to_hex, Data::Bytes(vec![0; 8]), 0),
            (decode, Data::Bytes(vec![0; 8]), 2),
        ] {
            let args = |value: &Data| -> Vec<_> {
                [value.clone()]
                    .into_iter()
                    .chain(flags(&vec![false; options]))
                    .collect()
            };
            assert!(operation(args(&value), &mut Fuel::new(8)).is_ok());
            let poor = operation(args(&value), &mut Fuel::new(7));
            assert_eq!(poor, Err(crate::Fault::Fuel.into()));
            for wrong in [vec![], args(&Data::Null), vec![value.clone(); options + 1]] {
                if wrong != args(&value) {
                    let result = operation(wrong, &mut Fuel::new(8));
                    assert_eq!(result, Err(Error::InvalidOperands));
                }
            }
        }
    }
}

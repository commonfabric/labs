//! Normalization of UTF-16 text using the pinned unicode-normalization crate's Unicode 17 tables.

#[cfg(any(not(feature = "browser"), feature = "server"))]
use unicode_normalization::UnicodeNormalization;

use crate::{Fault, Fuel, value::ScalarValue};

use super::{Data, Result, text};

const MAX_INPUT_UNITS: usize = 4096;
const MAX_OUTPUT_UNITS: usize = 32768;

enum Form {
    Nfc,
    Nfd,
    Nfkc,
    Nfkd,
}

impl Form {
    fn parse(value: &Data) -> Result<Self> {
        Ok(match text(value)? {
            [78, 70, 67] => Self::Nfc,
            [78, 70, 68] => Self::Nfd,
            [78, 70, 75, 67] => Self::Nfkc,
            [78, 70, 75, 68] => Self::Nfkd,
            _ => return Err(Fault::Range.into()),
        })
    }

    #[cfg(all(feature = "browser", not(feature = "server")))]
    fn write(&self, segment: &str, output: &mut Vec<u16>, fuel: &mut Fuel) -> Result<()> {
        let compatibility = matches!(self, Self::Nfkc | Self::Nfkd);
        let compose = matches!(self, Self::Nfc | Self::Nfkc);
        for c in crate::compact::normalize(segment, compatibility, compose) {
            append(output, c.encode_utf16(&mut [0; 2]), fuel)?;
        }
        Ok(())
    }

    #[cfg(any(not(feature = "browser"), feature = "server"))]
    fn write(&self, segment: &str, output: &mut Vec<u16>, fuel: &mut Fuel) -> Result<()> {
        fn emit(
            chars: impl Iterator<Item = char>,
            output: &mut Vec<u16>,
            fuel: &mut Fuel,
        ) -> Result<()> {
            let mut buffer = [0; 2];
            for c in chars {
                append(output, c.encode_utf16(&mut buffer), fuel)?;
            }
            Ok(())
        }
        match self {
            Self::Nfc => emit(segment.nfc(), output, fuel),
            Self::Nfd => emit(segment.nfd(), output, fuel),
            Self::Nfkc => emit(segment.nfkc(), output, fuel),
            Self::Nfkd => emit(segment.nfkd(), output, fuel),
        }
    }
}

fn append(output: &mut Vec<u16>, units: &[u16], fuel: &mut Fuel) -> Result<()> {
    if output.len() + units.len() > MAX_OUTPUT_UNITS {
        return Err(Fault::Range.into());
    }
    fuel.charge((units.len() * 2) as u64)?;
    output.extend_from_slice(units);
    Ok(())
}

pub(super) fn run(source: &Data, form: &Data, fuel: &mut Fuel) -> Result<Data> {
    let units = text(source)?;
    let form = Form::parse(form)?;
    if units.len() > MAX_INPUT_UNITS {
        return Err(Fault::Range.into());
    }
    // Budget decomposition and combining-class reordering before normalizing.
    // Canonical and compatibility decompositions are bounded to 18 scalars per
    // input in the pinned tables. Input length also bounds the scratch segment.
    fuel.charge((units.len().max(1) * 256) as u64)?;
    let mut segment = String::new();
    let mut output = Vec::new();
    for point in char::decode_utf16(units.iter().copied()) {
        match point {
            Ok(c) => segment.push(c),
            Err(unpaired) => {
                form.write(&segment, &mut output, fuel)?;
                // A lone surrogate is a normalization boundary, not a
                // replacement character and not part of a neighboring pair.
                append(&mut output, &[unpaired.unpaired_surrogate()], fuel)?;
                segment.clear();
            }
        }
    }
    form.write(&segment, &mut output, fuel)?;
    Ok(Data::Scalar(ScalarValue::String(output)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reorders_combining_classes_without_crossing_a_lone_surrogate() {
        assert_eq!(unicode_normalization::UNICODE_VERSION, (17, 0, 0));
        let source = Data::Scalar(ScalarValue::String(vec![
            65, 0x0315, 0x0300, 0xd800, 0x0301,
        ]));
        assert_eq!(
            run(&source, &Data::text("NFC"), &mut Fuel::new(10_000)),
            Ok(Data::Scalar(ScalarValue::String(vec![
                0x00c0, 0x0315, 0xd800, 0x0301
            ])))
        );
        assert_eq!(
            run(&source, &Data::text("NFD"), &mut Fuel::new(0)),
            Err(super::super::Error::Fault(Fault::Fuel))
        );
    }
}

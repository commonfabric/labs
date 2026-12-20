//! Canonical integer encoding shared by the plan and scalar function formats.

pub(crate) fn write_unsigned<E>(
    mut value: u64,
    mut write: impl FnMut(u8) -> Result<(), E>,
) -> Result<(), E> {
    while value >= 128 {
        write((value as u8 & 127) | 128)?;
        value >>= 7;
    }
    write(value as u8)
}

pub(crate) fn read_unsigned<E>(
    mut read: impl FnMut() -> Result<u8, E>,
    invalid: E,
) -> Result<u64, E> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let byte = read()?;
        if (shift == 63 && byte > 1) || (shift > 0 && byte == 0) {
            return Err(invalid);
        }
        value |= u64::from(byte & 127) << shift;
        if byte < 128 {
            return Ok(value);
        }
    }
    Err(invalid)
}

pub(crate) fn zigzag_encode(value: i64) -> u64 {
    ((value as u64) << 1) ^ ((value >> 63) as u64)
}

pub(crate) fn zigzag_decode(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

//! Reversible encoding for non-module binary assets carried inside string maps.

/// Errors produced when encoding or decoding non-module asset bytes in string maps.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceEncodingError {
    InvalidText,
    InvalidEncoding,
}

/// Keeps binary assets in the compiler's string map. Only non-module files
/// use this reversible escape. Wire frames and the store carry the raw bytes.
pub fn source_text(path: &str, bytes: &[u8]) -> Result<String, SourceEncodingError> {
    let text = str::from_utf8(bytes);
    if path.ends_with(".ts") || path.ends_with(".tsx") {
        return text
            .map(str::to_owned)
            .map_err(|_| SourceEncodingError::InvalidText);
    }
    if let Ok(s) = text
        && !s.starts_with('\0')
    {
        return Ok(s.to_owned());
    }
    Ok(std::iter::once('\0')
        .chain(bytes.iter().copied().map(char::from))
        .collect())
}

/// Recovers the exact bytes used to compute a file's digest.
pub fn source_bytes(path: &str, text: &str) -> Result<Vec<u8>, SourceEncodingError> {
    if !path.ends_with(".ts")
        && !path.ends_with(".tsx")
        && let Some(payload) = text.strip_prefix('\0')
    {
        let bytes = payload
            .chars()
            .map(|c| u8::try_from(c).map_err(|_| SourceEncodingError::InvalidText))
            .collect::<Result<Vec<_>, _>>()?;
        if str::from_utf8(&bytes).is_ok_and(|s| !s.starts_with('\0')) {
            return Err(SourceEncodingError::InvalidEncoding);
        }
        return Ok(bytes);
    }
    Ok(text.as_bytes().to_vec())
}

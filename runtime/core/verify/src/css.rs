//! Validates style declarations against the row renderer’s CSS subset.

use crate::plan::is_svg_number;

fn property(name: &str) -> bool {
    const PROPERTIES: &[&str] = &[
        "align-items",
        "align-self",
        "aspect-ratio",
        "background-color",
        "border",
        "border-bottom",
        "border-color",
        "border-left",
        "border-radius",
        "border-right",
        "border-style",
        "border-top",
        "border-width",
        "bottom",
        "box-shadow",
        "box-sizing",
        "color",
        "column-gap",
        "contain",
        "cursor",
        "display",
        "flex",
        "flex-basis",
        "flex-direction",
        "flex-grow",
        "flex-shrink",
        "flex-wrap",
        "font-family",
        "font-size",
        "font-style",
        "font-weight",
        "gap",
        "grid-column",
        "grid-row",
        "grid-template-columns",
        "grid-template-rows",
        "height",
        "inset",
        "justify-content",
        "justify-items",
        "justify-self",
        "left",
        "letter-spacing",
        "line-height",
        "margin",
        "margin-bottom",
        "margin-left",
        "margin-right",
        "margin-top",
        "max-height",
        "max-width",
        "min-height",
        "min-width",
        "object-fit",
        "opacity",
        "overflow",
        "overflow-wrap",
        "overflow-x",
        "overflow-y",
        "padding",
        "padding-bottom",
        "padding-left",
        "padding-right",
        "padding-top",
        "place-items",
        "position",
        "right",
        "row-gap",
        "text-align",
        "text-decoration",
        "text-overflow",
        "text-transform",
        "top",
        "transform",
        "transform-origin",
        "transition",
        "user-select",
        "vertical-align",
        "visibility",
        "white-space",
        "width",
        "word-break",
        "z-index",
    ];
    PROPERTIES.binary_search(&name).is_ok()
}

fn identifier(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

fn custom(name: &str) -> bool {
    name.starts_with("--") && name.len() > 2 && name.bytes().all(identifier)
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn number(s: &str) -> bool {
    match s.split_once('.') {
        Some((left, right)) => (left.is_empty() || digits(left)) && digits(right),
        None => digits(s),
    }
}

fn arithmetic(mut s: &str) -> bool {
    loop {
        s = s.trim_start();
        s = s.strip_prefix('-').unwrap_or(s);
        let end = s
            .find(|c: char| !c.is_ascii_digit() && c != '.')
            .unwrap_or(s.len());
        if !number(&s[..end]) {
            return false;
        }
        s = &s[end..];
        let end = s
            .find(|c: char| !c.is_ascii_alphabetic() && c != '%')
            .unwrap_or(s.len());
        if !matches!(
            s[..end].to_ascii_lowercase().as_str(),
            "" | "%"
                | "px"
                | "em"
                | "rem"
                | "ch"
                | "ex"
                | "vw"
                | "vh"
                | "vmin"
                | "vmax"
                | "dvh"
                | "dvw"
                | "pt"
        ) {
            return false;
        }
        let rest = &s[end..];
        s = rest.trim_start();
        match s.as_bytes().first() {
            None => return true,
            Some(b'*' | b'/') => {}
            Some(b'+' | b'-')
                if rest.len() != s.len() && s[1..].starts_with(char::is_whitespace) => {}
            _ => return false,
        }
        s = &s[1..];
    }
}

/// Accepts a number with one of the units. Zero needs no unit.
fn quantity(s: &str, units: &[&str]) -> bool {
    let unit = |unit: &&str| {
        let (number, end) = s.split_at_checked(s.len().wrapping_sub(unit.len()))?;
        (end.eq_ignore_ascii_case(unit) && is_svg_number(number)).then_some(())
    };
    units.iter().find_map(unit).is_some()
        || is_svg_number(s)
            && s.split(['e', 'E'])
                .next()
                .is_some_and(|digits| !digits.contains(|c: char| matches!(c, '1'..='9')))
}

fn length(s: &str) -> bool {
    const UNITS: &[&str] = &[
        "%", "px", "em", "rem", "ch", "ex", "vw", "vh", "vmin", "vmax", "dvh", "dvw", "pt",
    ];
    quantity(s, UNITS)
}

/// Accepts a length or a calculation of one.
fn distance(s: &str) -> bool {
    length(s)
        || s.starts_with("calc(")
            && !s.contains("var(")
            && reduce(s, false, false, 0).as_deref() == Some("1")
}

/// Whether `text` is one to eight calls that `accepts` knows by the name and
/// the text of the arguments.
pub(crate) fn calls(
    mut text: &str,
    separator: fn(char) -> bool,
    accepts: fn(&str, &str) -> bool,
) -> bool {
    for count in 0..=8 {
        text = text.trim_start_matches(separator);
        if text.is_empty() {
            return count > 0;
        }
        let Some((name, rest)) = text.split_once('(') else {
            return false;
        };
        let mut nesting = 1;
        let Some(end) = rest.bytes().position(|b| {
            nesting += i32::from(b == b'(') - i32::from(b == b')');
            nesting == 0
        }) else {
            return false;
        };
        if !accepts(name, &rest[..end]) {
            return false;
        }
        text = &rest[end + 1..];
    }
    false
}

fn space(c: char) -> bool {
    c.is_ascii_whitespace()
}

/// Accepts moving, scaling and turning in the plane.
fn transform(s: &str) -> bool {
    s == "none"
        || calls(s, space, |name, arguments| {
            let (most, accepts): (_, fn(&str) -> bool) = match name {
                "translate" => (2, distance),
                "translateX" | "translateY" => (1, distance),
                "scale" => (2, is_svg_number),
                "scaleX" | "scaleY" => (1, is_svg_number),
                "rotate" => (1, |s| quantity(s, &["deg", "turn", "rad"])),
                _ => return false,
            };
            let mut arguments = arguments.split(',').map(|s| s.trim_matches(space));
            arguments.by_ref().take(most).all(accepts) && arguments.next().is_none()
        })
}

/// Accepts one or two places. A keyword names the axis it belongs to.
fn transform_origin(s: &str) -> bool {
    let across = |s: &str| matches!(s, "left" | "center" | "right");
    let down = |s: &str| matches!(s, "top" | "center" | "bottom");
    let mut words = s.split_ascii_whitespace();
    match (words.next(), words.next(), words.next()) {
        (Some(one), None, None) => across(one) || down(one) || length(one),
        (Some(a), Some(b), None) => {
            (across(a) || length(a)) && (down(b) || length(b)) || down(a) && across(b)
        }
        _ => false,
    }
}

fn transition(s: &str) -> bool {
    let time = |v: &str| {
        v.strip_suffix("ms")
            .or_else(|| v.strip_suffix('s'))
            .is_some_and(number)
    };
    s.split(',').all(|part| {
        let mut words = part.split_ascii_whitespace();
        let Some(name) = words.next() else {
            return false;
        };
        property(name)
            && !matches!(
                name,
                "position" | "z-index" | "transition" | "cursor" | "display" | "visibility"
            )
            && words.next().is_some_and(time)
            && words.next().is_none_or(|e| {
                matches!(
                    e,
                    "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out"
                )
            })
            && words.next().is_none_or(time)
            && words.next().is_none()
    })
}

fn font_stack(s: &str) -> bool {
    s.split(',').all(|part| {
        let name = part.trim();
        let name = ['"', '\'']
            .into_iter()
            .find_map(|q| name.strip_prefix(q)?.strip_suffix(q))
            .unwrap_or(name);
        !name.starts_with(' ')
            && !name.ends_with(' ')
            && name.split(' ').filter(|w| !w.is_empty()).all(|word| {
                let word = word.strip_prefix('-').unwrap_or(word);
                word.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                    && word.bytes().all(identifier)
            })
            && !name.is_empty()
    })
}

fn track(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b".% -".contains(&b))
}

// The DOM writer checks the definition of each custom property on this
// element or its ancestors. A transport check can validate only the name.
fn reduce(value: &str, grid: bool, font: bool, depth: u8) -> Option<String> {
    if depth >= 8 && value.contains('(') {
        return None;
    }
    let mut result = String::new();
    let mut start = 0;
    let mut nesting = 0u32;
    let mut open = 0;
    for (i, b) in value.bytes().enumerate() {
        match b {
            b'(' => {
                if nesting == 0 {
                    open = i;
                }
                nesting += 1;
            }
            b')' => {
                nesting = nesting.checked_sub(1)?;
                if nesting != 0 {
                    continue;
                }
                let prefix = &value[start..open];
                let before = prefix.trim_end_matches(|c: char| identifier(c as u8));
                let function = &prefix[before.len()..];
                let body = &value[open + 1..i];
                result.push_str(before);
                if function == "var" && custom(body) {
                    result.push_str(if font { "serif" } else { "1" });
                } else {
                    if font {
                        return None;
                    }
                    let body = reduce(body, grid, false, depth + 1)?;
                    result.push_str(match function {
                        "calc" if arithmetic(&body) => "1",
                        "" if depth > 0
                            && (prefix.trim().is_empty()
                                || prefix.trim_end().ends_with(['*', '/', '+', '-']))
                            && arithmetic(&body) =>
                        {
                            "1"
                        }
                        "rgb" | "rgba" | "hsl" | "hsla"
                            if !body.is_empty()
                                && body
                                    .bytes()
                                    .all(|b| b.is_ascii_digit() || b".,% /+-".contains(&b)) =>
                        {
                            "red"
                        }
                        "minmax" | "repeat" if grid => {
                            let (a, b) = body.split_once(',')?;
                            if !track(b)
                                || if function == "minmax" {
                                    !track(a)
                                } else {
                                    !matches!(a, "auto-fit" | "auto-fill")
                                        && (!digits(a) || a.len() > 3 || a.starts_with('0'))
                                }
                            {
                                return None;
                            }
                            "1fr"
                        }
                        _ => return None,
                    });
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    result.push_str(&value[start..]);
    (nesting == 0).then_some(result)
}

fn safe_value(name: &str, value: &str) -> bool {
    if value.is_empty()
        || value.len() > 4096
        || value.contains("/*")
        || !value
            .bytes()
            .all(|b| identifier(b) || b" #.,%+*/()'\"\t\r\n".contains(&b))
    {
        return false;
    }
    match name {
        "position" => return matches!(value, "relative" | "sticky" | "static" | "absolute"),
        "z-index" => {
            let magnitude = value.strip_prefix('-').unwrap_or(value);
            return digits(magnitude) && magnitude.parse::<u16>().is_ok_and(|n| n <= 1000);
        }
        "transition" => return transition(value),
        "transform" => return transform(value),
        "transform-origin" => return transform_origin(value),
        "cursor" => {
            return matches!(
                value,
                "auto"
                    | "default"
                    | "pointer"
                    | "text"
                    | "move"
                    | "grab"
                    | "grabbing"
                    | "help"
                    | "wait"
                    | "not-allowed"
                    | "crosshair"
                    | "progress"
                    | "zoom-in"
                    | "zoom-out"
            ) || value
                .strip_suffix("-resize")
                .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b"ewns".contains(&b)));
        }
        _ => {}
    }
    let font = name == "font-family" || custom(name) && value.contains(['"', '\'']);
    let grid = matches!(name, "grid-template-columns" | "grid-template-rows");
    let reduced;
    let value = if value.contains(['(', ')']) {
        let Some(text) = reduce(value, grid, font, 0) else {
            return false;
        };
        reduced = text;
        reduced.as_str()
    } else {
        value
    };
    if font {
        return font_stack(value);
    }
    match name {
        "opacity" => {
            let (whole, fraction) = value.split_once('.').unwrap_or((value, ""));
            number(value)
                && match whole.trim_start_matches('0') {
                    "" => true,
                    "1" => fraction.bytes().all(|b| b == b'0'),
                    _ => false,
                }
        }
        "aspect-ratio" | "grid-row" | "grid-column" => {
            if value == "auto" {
                return true;
            }
            let term = |s: &str| {
                if name == "aspect-ratio" {
                    !s.starts_with('.') && number(s)
                } else {
                    let s = s
                        .strip_prefix("span ")
                        .map_or(s, |n| n.trim_start_matches(' '));
                    digits(s.strip_prefix('-').unwrap_or(s))
                }
            };
            match value.split_once('/') {
                None => term(value),
                Some((a, b)) => [a.trim_end_matches(' '), b.trim_start_matches(' ')]
                    .into_iter()
                    .all(|v| term(v) || name != "aspect-ratio" && v == "auto"),
            }
        }
        _ => !value.contains(['*', '/', '"', '\'']),
    }
}

fn declarations(text: &str) -> impl Iterator<Item = &str> {
    text.split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
}

fn safe_declaration(part: &str) -> bool {
    let Some((name, value)) = part.split_once(':') else {
        return false;
    };
    let name = name.trim().to_ascii_lowercase();
    let value = value.trim();
    match name.as_str() {
        "background" => literal_color(value),
        "font-variant-numeric" => {
            matches!(value, "normal" | "tabular-nums" | "proportional-nums")
        }
        _ => (property(&name) || custom(&name)) && safe_value(&name, value),
    }
}

/// Checks literal declarations and the syntax of custom property references.
pub fn safe_style(text: &str) -> bool {
    declarations(text).all(safe_declaration)
}

/// Returns the first declaration that `safe_style()` does not accept, for the
/// compiler and `cf test` to name. The browser does not call this.
pub fn refused_declaration(text: &str) -> Option<&str> {
    declarations(text).find(|part| !safe_declaration(part))
}

fn literal_color(value: &str) -> bool {
    matches!(
        value.to_ascii_lowercase().as_str(),
        "transparent" | "white" | "black"
    ) || value.strip_prefix('#').is_some_and(|hex| {
        matches!(hex.len(), 3 | 4 | 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

#[cfg(test)]
mod tests {
    use super::safe_style;

    #[test]
    fn transforms_have_the_values_that_the_renderer_accepts() {
        // The client's test reads the same list.
        let vectors: serde_json::Value =
            serde_json::from_str(include_str!("../vectors/css.json")).unwrap();
        for (property, values) in vectors.as_object().unwrap() {
            for (key, valid) in [("accepted", true), ("refused", false)] {
                for value in values[key].as_array().unwrap() {
                    let style = format!("{property}: {}", value.as_str().unwrap());
                    assert_eq!(safe_style(&style), valid, "{style:?}");
                }
            }
        }
    }
}

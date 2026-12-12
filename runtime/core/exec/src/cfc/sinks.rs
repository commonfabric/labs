//! Checks transport-visible hole data before it enters rows or render commands.
use crate::{Datum, Refusal, Value, World};
use commonfabric_core_ir::plan::SinkClass;
use commonfabric_core_kernel::{Clearance, LabelDictionary};

/// Checks the display principal, the destination ceiling, and the sink grammar.
pub fn sink_allowed(
    sink: &SinkClass,
    datum: &Datum,
    world: &World,
    display: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<bool, Refusal> {
    if !super::readable(datum, display, labels).map_err(|_| Refusal::Refused)? {
        return Ok(false);
    }
    let string = match &*datum.value {
        Value::Text(s) => String::from_utf16(&s.to_utf16()).ok(),
        _ => None,
    };
    let ceiling = match sink {
        SinkClass::Text | SinkClass::Attribute => return Ok(true),
        SinkClass::Trusted { policy } => {
            let Some(ceiling) = world.policies.get(policy) else {
                return Ok(false);
            };
            if string.is_none()
                || !labels
                    .can_access_id(display, ceiling)
                    .map_err(|_| Refusal::Refused)?
            {
                return Ok(false);
            }
            if let Some(floor) = world.integrity.get(policy)
                && !labels
                    .satisfies_integrity_id(floor, &datum.label)
                    .map_err(|_| Refusal::Refused)?
            {
                return Ok(false);
            }
            ceiling.clone()
        }
        SinkClass::Url if string.as_deref().is_some_and(safe_url) => labels.public(),
        SinkClass::Style if string.as_deref().is_some_and(safe_style) => labels.public(),
        SinkClass::ComponentProperty { property } if safe_property(property.index_key()) => {
            labels.public()
        }
        _ => return Ok(false),
    };
    fn fits(
        value: &Datum,
        ceiling: &commonfabric_core_kernel::TimedLabel,
        labels: &mut LabelDictionary,
    ) -> Result<bool, Refusal> {
        if !labels
            .can_write_ids(&value.label, ceiling)
            .map_err(|_| Refusal::Refused)?
        {
            return Ok(false);
        }
        for child in value.children() {
            if !fits(child, ceiling, labels)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
    fits(datum, &ceiling, labels)
}

fn safe_url(text: &str) -> bool {
    if text
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
    {
        return false;
    }
    let text = text.to_ascii_lowercase();
    if text.starts_with('/') && !text.starts_with("//")
        || ["./", "../", "#", "mailto:"]
            .iter()
            .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    let Some(rest) = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
    else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let host = if let Some((host, port)) = authority.split_once(':') {
        if port.parse::<u16>().is_err() {
            return false;
        }
        host
    } else {
        authority
    };
    host.split('.').all(|part| {
        !part.is_empty() && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    }) && (host.parse::<std::net::Ipv4Addr>().is_ok()
        || host.ends_with(|c: char| c.is_ascii_alphabetic()))
}

fn safe_style(text: &str) -> bool {
    let atom = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b" #.,%+-".contains(&b))
    };
    if !text.contains(':') {
        return atom(text);
    }
    text.split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .all(|part| {
            let Some((name, value)) = part.split_once(':') else {
                return false;
            };
            matches!(
                name.trim().to_ascii_lowercase().as_str(),
                "align-items"
                    | "background-color"
                    | "border-color"
                    | "border-radius"
                    | "border-style"
                    | "border-width"
                    | "color"
                    | "display"
                    | "flex-direction"
                    | "flex-grow"
                    | "flex-shrink"
                    | "font-size"
                    | "font-style"
                    | "font-weight"
                    | "gap"
                    | "height"
                    | "justify-content"
                    | "letter-spacing"
                    | "line-height"
                    | "margin"
                    | "margin-bottom"
                    | "margin-left"
                    | "margin-right"
                    | "margin-top"
                    | "max-height"
                    | "max-width"
                    | "min-height"
                    | "min-width"
                    | "opacity"
                    | "overflow"
                    | "padding"
                    | "padding-bottom"
                    | "padding-left"
                    | "padding-right"
                    | "padding-top"
                    | "text-align"
                    | "text-decoration"
                    | "visibility"
                    | "white-space"
                    | "width"
            ) && atom(value.trim())
        })
}

fn safe_property(name: &[u8]) -> bool {
    let Ok(name) = std::str::from_utf8(name) else {
        return false;
    };
    let name = name.to_ascii_lowercase();
    !name.is_empty()
        && !name.starts_with("on")
        && name
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:-".contains(&c))
        && !matches!(
            name.as_str(),
            "__proto__"
                | "action"
                | "archive"
                | "attributionsrc"
                | "background"
                | "cite"
                | "codebase"
                | "constructor"
                | "data"
                | "formaction"
                | "href"
                | "http-equiv"
                | "imagesrcset"
                | "innerhtml"
                | "innertext"
                | "is"
                | "longdesc"
                | "manifest"
                | "outerhtml"
                | "outertext"
                | "ping"
                | "poster"
                | "profile"
                | "prototype"
                | "src"
                | "srcdoc"
                | "srcset"
                | "style"
                | "textcontent"
                | "usemap"
                | "xlink:href"
                | "form"
        )
}

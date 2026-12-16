//! Unsequenced room images exchanged with the rendering host.

use super::*;
use commonfabric_core_exec::client::presence::Publication;

pub(super) fn append(core: &mut Core, output: &mut Writer, deadline: Option<bool>) {
    let publications = core.browser.publications();
    // Keep the whole extension optional, including when the render batch
    // already occupies the full message budget.
    let encoded = (|| -> Result<_> {
        let mut w = Writer::payload();
        if deadline == Some(false) {
            w.u64(u64::MAX)?;
        }
        count(&mut w, publications.len())?;
        for Publication {
            sub,
            space,
            instance,
            field,
            label,
            value,
            caret,
        } in publications
        {
            w.u32(sub)?;
            w.bytes(&space)?;
            w.bytes(&instance)?;
            w.u32(field)?;
            w.byte(u8::from(caret))?;
            // The empty label blob is reserved for membership without a write.
            if let Some(label) = label {
                evidence::encode(&mut w, &label)?;
            } else {
                blob_out(&mut w, &[])?;
            }
            w.byte(u8::from(value.is_some()))?;
            if let Some(value) = value {
                let mut raw = Writer::payload();
                server::values(&mut raw, &value, 0)?;
                blob_out(&mut w, &raw.finish())?;
            }
        }
        Ok(w.finish())
    })();
    if let Ok(bytes) = encoded {
        let _ = output.bytes(&bytes);
    }
}

pub(super) fn receive(core: &mut Core, mut read: Reader) -> Result<Writer> {
    let sub = read.u32()?;
    let field = read.u32()?;
    let rows = list(&mut read, |r| {
        let number = r.u64()?;
        let principal = r.fixed()?;
        let mut data = Reader::payload(blob(r)?);
        let value = stored(&mut data, 0)?;
        data.finish()?;
        Ok((number, principal, value))
    })?;
    read.finish_message()?;
    let _ = core.browser.replace_presence(sub, field, rows);
    Ok(Writer::success())
}

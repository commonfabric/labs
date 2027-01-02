//! What a page receives: finished values of its views, and stored rows for the
//! views and handlers that the browser runs itself (CLIENT-49).
#![allow(dead_code)]

use commonfabric_core_protocol::{
    payload::{self, Changes, Edit, Field},
    wire::Reader,
};
use commonfabric_core_store::schema::Value;

/// One message for a page.
pub struct Received {
    pub edits: Changes<Field>,

    /// The identifier and the values of each stored row.
    pub rows: Vec<([u8; 32], Vec<Value>)>,
}

impl Received {
    /// Reads the first message of a page, or a later change.
    pub fn read(bytes: &[u8], delta: bool) -> Self {
        let mut input = Reader::payload(bytes);
        let mut edits = Changes::default();
        let mut rows = vec![];
        for _ in 0..input.u32().unwrap() {
            match if delta { input.byte().unwrap() } else { 0 } {
                0 => rows.push(stored_row(&mut input)),
                3 => edits = payload::read_edits(&mut input).unwrap(),
                other => panic!("Unexpected edit {other}"),
            }
        }
        if !delta {
            edits = payload::read_edits(&mut input).unwrap();
        }
        input.finish().unwrap();
        Self { edits, rows }
    }

    /// Every value in the message, finished or stored.
    pub fn values(&self) -> Vec<Value> {
        let finished = self.edits.values().flatten().filter_map(|edit| match edit {
            Edit::Update { fields, .. } => Some(fields.values().flatten()),
            _ => None,
        });
        let finished = finished.flatten().filter_map(|field| field.value.clone());
        let stored = self.rows.iter().flat_map(|(_, values)| values.clone());
        finished.chain(stored).collect()
    }
}

/// Reads a stored row, and returns its identifier and its values.
pub fn stored_row(input: &mut Reader<'_>) -> ([u8; 32], Vec<Value>) {
    let (_relation, id) = (input.u32().unwrap(), input.fixed().unwrap());
    let (_version, _label) = (input.u64().unwrap(), input.u32().unwrap());
    let _occurrence = payload::optional(input, |r| r.u64()).unwrap();
    let _expiry = payload::optional(input, |r| r.u64()).unwrap();
    let values = (0..input.u32().unwrap()).filter_map(|_| {
        let (_field, _label) = (input.u32().unwrap(), input.u32().unwrap());
        payload::optional(input, |r| payload::stored(r, 0)).unwrap()
    });
    let values = values.collect();
    (id, values)
}

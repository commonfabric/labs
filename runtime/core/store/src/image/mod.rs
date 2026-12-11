//! Immutable roots of loaded relations. Unchanged field chunks survive a batch by reference.

mod chunk;
use chunk::Chunk;
use rpds::RedBlackTreeMapSync;
use serde_json::{Map, Value};
use std::sync::Arc;

/// Number of row slots covered by a column chunk.
pub const CHUNK_ROWS: usize = 256;
type Column = RedBlackTreeMapSync<usize, Arc<Chunk>>;

/// Slots stay stable for the lifetime of one loaded relation.
#[derive(Clone, Default)]
pub struct Relation {
    next: usize,
    slots: RedBlackTreeMapSync<String, usize>,
    fields: RedBlackTreeMapSync<String, Column>,
}

impl Relation {
    /// Returns the live slot of this identifier in this root.
    pub fn slot(&self, key: &str) -> Option<usize> {
        self.slots.get(key).copied()
    }

    /// Returns a field by slot, including an explicit JSON null.
    pub fn field(&self, slot: usize, field: &str) -> Option<Value> {
        self.chunk(slot, field)?.read(slot % CHUNK_ROWS)
    }

    fn chunk(&self, slot: usize, field: &str) -> Option<&Chunk> {
        self.fields
            .get(field)?
            .get(&(slot / CHUNK_ROWS))
            .map(Arc::as_ref)
    }

    /// Materializes a row at the boundary of an evaluator that accepts JSON.
    pub fn row(&self, slot: usize) -> Map<String, Value> {
        self.fields
            .iter()
            .filter_map(|(field, _)| self.field(slot, field).map(|value| (field.clone(), value)))
            .collect()
    }

    /// Iterates live identifiers in their canonical order.
    pub fn keys(&self) -> impl Iterator<Item = (&String, &usize)> {
        self.slots.iter()
    }

    /// Replaces or removes one row. Later inserts always use a new slot.
    pub fn write(&mut self, key: &str, row: Option<&Map<String, Value>>) {
        let slot = match (self.slot(key), row) {
            (None, None) => return,
            (None, Some(_)) => {
                let slot = self.next;
                self.next += 1;
                self.slots.insert_mut(key.to_owned(), slot);
                slot
            }
            (Some(slot), _) => slot,
        };
        if row.is_none() {
            self.slots.remove_mut(key);
        }
        let removed: Vec<_> = self
            .fields
            .iter()
            .filter(|(name, _)| {
                row.is_none_or(|row| !row.contains_key(*name))
                    && self
                        .chunk(slot, name)
                        .is_some_and(|chunk| chunk.present(slot % CHUNK_ROWS))
            })
            .map(|(name, _)| name.clone())
            .collect();
        for name in removed {
            self.set(slot, &name, None);
        }
        if let Some(row) = row {
            for (name, value) in row {
                if !self
                    .chunk(slot, name)
                    .is_some_and(|chunk| chunk.matches(slot % CHUNK_ROWS, value))
                {
                    self.set(slot, name, Some(value));
                }
            }
        }
    }

    fn set(&mut self, slot: usize, field: &str, value: Option<&Value>) {
        if !self.fields.contains_key(field) {
            self.fields.insert_mut(field.to_owned(), Column::new_sync());
        }
        let column = self.fields.get_mut(field).expect("installed field");
        let index = slot / CHUNK_ROWS;
        if !column.contains_key(&index) {
            column.insert_mut(index, Arc::new(Chunk::new(value)));
        }
        let chunk = column.get_mut(&index).expect("installed chunk");
        Arc::make_mut(chunk).write(slot % CHUNK_ROWS, value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn old_roots_share_untouched_columns_and_chunks_and_keep_their_slots() {
        let mut image = Relation::default();
        for n in 0..600 {
            image.write(&n.to_string(), json!({"name":n,"fixed":"same"}).as_object());
        }
        let snapshot = image.clone();
        let before = image.slot("3").unwrap();
        image.write("3", json!({"name":"changed","fixed":"same"}).as_object());
        for (field, index) in [("fixed", 0), ("fixed", 1), ("name", 1)] {
            assert!(Arc::ptr_eq(
                image.fields.get(field).unwrap().get(&index).unwrap(),
                snapshot.fields.get(field).unwrap().get(&index).unwrap()
            ));
        }
        assert_eq!(snapshot.field(before, "name"), Some(json!(3)));
        assert_eq!(image.field(before, "name"), Some(json!("changed")));
        image.write("3", None);
        image.write("3", json!({"nullable":null}).as_object());
        assert_eq!(image.slot("3"), Some(600));
        assert!(image.row(before).is_empty());
        assert_eq!(
            image.row(600),
            json!({"nullable":null}).as_object().unwrap().clone()
        );
        assert_eq!(snapshot.slot("3"), Some(before));
    }
    #[test]
    fn updating_one_field_copies_one_chunk_at_both_relation_sizes() {
        for size in [100, 100_000] {
            let mut current = Relation::default();
            let initial = json!({"large":"stable","score":1});
            for key in 0..size {
                current.write(&key.to_string(), initial.as_object());
            }
            let before = current.clone();
            current.write("0", json!({"large":"stable","score":2}).as_object());
            for (field, column) in before.fields.iter() {
                let after = current.fields.get(field).unwrap();
                let copies = column
                    .iter()
                    .filter(|(index, chunk)| !Arc::ptr_eq(chunk, after.get(*index).unwrap()))
                    .count();
                assert_eq!(copies, usize::from(field == "score"));
            }
            let original = Arc::downgrade(before.fields.get("score").unwrap().get(&0).unwrap());
            drop(before);
            assert!(original.upgrade().is_none());
        }
    }

    #[test]
    fn mixed_columns_preserve_signed_zero_across_nested_edits() {
        let mut writer = Relation::default();
        for (old, new) in [
            (json!(-0.0), json!(0.0)),
            (
                json!({"nested":[{"zero": -0.0}]}),
                json!({"nested":[{"zero": 0.0}]}),
            ),
            (json!([[-0.0]]), json!([[0.0]])),
        ] {
            // Promote the chunk before writing the scalar case.
            writer.write("promote", json!({"test":{}}).as_object());
            writer.write("test", json!({"test":old,"unchanged":1}).as_object());
            let prior = writer.clone();
            let slot = writer.slot("test").unwrap();
            writer.write("test", json!({"test":new,"unchanged":1}).as_object());
            assert_eq!(
                prior.field(slot, "test").unwrap().to_string(),
                old.to_string()
            );
            assert_eq!(
                writer.field(slot, "test").unwrap().to_string(),
                new.to_string()
            );
            assert!(std::ptr::eq(
                writer.chunk(slot, "unchanged").unwrap(),
                prior.chunk(slot, "unchanged").unwrap()
            ));
            let unchanged = writer.clone();
            writer.write("test", json!({"test":new,"unchanged":1}).as_object());
            assert!(std::ptr::eq(
                writer.chunk(slot, "test").unwrap(),
                unchanged.chunk(slot, "test").unwrap()
            ));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_reader_holding_a_root_observes_one_state_across_a_commit() {
        let mut writer = Relation::default();
        writer.write("one", json!({"a":1,"b":1}).as_object());
        let reader = writer.clone();
        let (started, wait) = std::sync::mpsc::channel();
        let (committed, resume) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let slot = reader.slot("one").unwrap();
            assert_eq!(reader.field(slot, "a"), Some(json!(1)));
            started.send(()).unwrap();
            resume.recv().unwrap();
            assert_eq!(reader.field(slot, "b"), Some(json!(1)));
        });
        wait.recv().unwrap();
        writer.write("one", json!({"a":2,"b":2}).as_object());
        committed.send(()).unwrap();
        thread.join().unwrap();
        assert_eq!(
            writer.row(0),
            json!({"a":2,"b":2}).as_object().unwrap().clone()
        );
    }
}

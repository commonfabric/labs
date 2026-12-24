//! Feeds the existing text and vector indexes from interface projections.

use commonfabric_core_ir::{
    identity::Id,
    plan::{FieldId, Text},
};
use commonfabric_core_oplib::{Fuel, vector::Vector};
use commonfabric_core_store::{
    binding::{Error, Result, Writer},
    instances::{InterfaceCell, InterfaceRow},
    schema::Value,
    search, vectors,
};

pub enum Search {
    Text(search::Index),
    Vector(vectors::Index, String),
}

/// One search site over a projected column. The host resolves the joint
/// label class from the row's existence and the column's durable class.
pub struct SearchSite {
    pub relation: u32,
    pub field: FieldId,
    pub index: Search,
    pub contribution: fn(u32, u32) -> Result<u32>,
}

impl SearchSite {
    fn cell<'a>(&self, row: &'a InterfaceRow) -> Result<&'a InterfaceCell> {
        row.fields
            .get(&self.field.0)
            .ok_or(Error::Format("Missing search field"))
    }

    pub fn text(&self, row: &InterfaceRow) -> Result<Text> {
        match self.cell(row)? {
            InterfaceCell::Mark { .. } => Ok(Text::from("")),
            InterfaceCell::Value(v) => match &v.value {
                Value::Text(bytes) => {
                    Text::from_index_key(bytes).map_err(|_| Error::Format("Invalid text key"))
                }
                _ => Err(Error::Format("Expected text field")),
            },
        }
    }

    pub(super) fn change(
        &self,
        writer: &Writer<'_>,
        occurrence: Id,
        prior: Option<&InterfaceRow>,
        next: Option<&InterfaceRow>,
    ) -> Result<()> {
        let key = search::RowKey {
            relation: self.relation,
            id: occurrence.as_bytes().to_vec(),
        };
        let contribution =
            |r: &InterfaceRow| (self.contribution)(r.existence, self.cell(r)?.label());
        match &self.index {
            Search::Text(index) => {
                let rows = [prior, next];
                let fields = rows.map(|row| row.map(|r| self.text(r)).transpose());
                let [old, new] = fields;
                let values = [
                    old?.into_iter().collect::<Vec<_>>(),
                    new?.into_iter().collect(),
                ];
                let document = |i: usize| {
                    rows[i]
                        .map(|r| {
                            Ok::<_, Error>(search::Document {
                                key: &key,
                                position: 0,
                                existence: r.existence,
                                contribution: contribution(r)?,
                                equality: &[],
                                fields: &values[i],
                                tested: &[],
                            })
                        })
                        .transpose()
                };
                writer.change_text_index(*index, document(0)?.as_ref(), document(1)?.as_ref())
            }
            Search::Vector(index, source) => {
                let entry = |row: &InterfaceRow| {
                    let cell = self.cell(row)?;
                    let vector = match cell {
                        InterfaceCell::Mark { .. } => None,
                        InterfaceCell::Value(value) => {
                            let Value::Vector(bits) = &value.value else {
                                return Err(Error::Format("Expected vector field"));
                            };
                            let components = bits
                                .iter()
                                .map(|&b| f64::from(f32::from_bits(b)))
                                .collect::<Vec<_>>();
                            Some(
                                Vector::new(source, &components, &mut Fuel::new(u64::MAX))
                                    .map_err(|_| Error::Format("Invalid vector"))?,
                            )
                        }
                    };
                    Ok(vectors::Entry {
                        row: key.clone(),
                        position: 0,
                        existence: row.existence,
                        contribution: contribution(row)?,
                        key_label: cell.label(),
                        equality: vec![],
                        key: vector,
                    })
                };
                writer.change_vector_index(
                    *index,
                    prior.map(entry).transpose()?.as_ref(),
                    next.map(entry).transpose()?.as_ref(),
                )
            }
        }
    }
}

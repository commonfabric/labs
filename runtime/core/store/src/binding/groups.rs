//! Index-only projections for stable first-row windows. The grouping
//! column stays in its stored representation, including external keys.

use super::{Error, Result, RowScope, Snapshot, Window};
use crate::schema::{Column, Index, RelationKey, Value, index_id, index_name, physical_index};
use rusqlite::{params_from_iter, types::Value as Sql};

/// Source order breaks ties both within a group and between groups.
pub type Occurrence = (bool, Vec<u8>, [u8; 32]);

#[derive(Clone, Debug)]
pub struct Entry {
    pub group_class: u32,
    pub group: Vec<u8>,
    pub rank: Vec<u8>,
    pub position: Occurrence,
}

/// A pair of declared indexes at a single viewer's snapshot.
pub struct Groups {
    pub relation: RelationKey,
    pub grouped: Index,
    pub ordered: Index,
    pub scope: RowScope,
    pub time: i64,
}

pub enum Range<'a> {
    Order,
    Group(&'a [u8]),
    Next(Option<&'a [u8]>),
    Row(&'a [u8; 32]),
}

impl Groups {
    /// Checks the rank independently of the requested output order. A
    /// group-first index cannot seek a rank across all groups.
    pub fn ordered_ranks(
        &self,
        snapshot: &Snapshot<'_>,
        allows: impl Fn(u32) -> bool,
    ) -> Result<bool> {
        let schema = snapshot.catalog.schema(self.relation)?;
        let access = schema
            .indexes
            .get(&index_name(self.grouped))
            .ok_or(Error::Format("Missing group index"))?;
        let [_, suffix @ ..] = access.keys.as_slice() else {
            return Err(Error::Format("Invalid group index"));
        };
        if !matches!(suffix.first(), Some((Column::Field(_), _))) {
            return Ok(true);
        }
        let Some((name, _)) = schema
            .indexes
            .iter()
            .find(|(_, index)| index.keys == suffix)
        else {
            return Ok(false);
        };
        let index = index_id(name);
        let classes = snapshot.projection_classes(self.relation, index, self.time, self.scope)?;
        if classes.iter().any(|&class| !allows(class)) {
            return Ok(false);
        }
        for class in classes {
            super::unwanted::check()?;
            let probe = Window {
                index,
                class,
                prefix: &[Some(Value::number(f64::NAN))],
                reverse: false,
                limit: 1,
            };
            if !snapshot
                .scoped_window(self.relation, probe, Some((self.scope, self.time)))?
                .is_empty()
            {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Reads only identities and order components. Returning false ends the
    /// SQLite cursor before the next entry, including on a spent walk budget.
    pub fn entries(
        &self,
        snapshot: &Snapshot<'_>,
        class: u32,
        range: Range<'_>,
        mut visit: impl FnMut(Entry) -> Result<bool>,
    ) -> Result<()> {
        super::unwanted::check()?;
        let schema = snapshot.catalog.schema(self.relation)?;
        let table = schema.table(self.relation);
        let grouped = &index_name(self.grouped);
        let access = schema
            .indexes
            .get(grouped)
            .ok_or(Error::Format("Missing group index"))?;
        let [
            (Column::Field(group), false),
            order @ ..,
            (Column::Occurrence, false),
            (Column::Id, false),
        ] = access.keys.as_slice()
        else {
            return Err(Error::Format("Invalid group index"));
        };
        let (_, g, _) = schema.column(Column::Field(*group));
        let (r, descending) = match order {
            [(Column::Field(rank), descending)] => {
                (schema.column(Column::Field(*rank)).1, *descending)
            }
            [] => ("X''".to_owned(), false),
            _ => return Err(Error::Format("Invalid grouping order")),
        };
        let ordered = matches!(range, Range::Order);
        let index = if ordered {
            index_name(self.ordered)
        } else {
            grouped.clone()
        };
        let order = schema
            .indexes
            .get(&index)
            .ok_or(Error::Format("Missing order index"))?;
        let mut parameters = vec![
            Sql::Integer(class.into()),
            Sql::Blob(self.scope.owner.to_vec()),
            Sql::Integer(self.scope.partition.into()),
            Sql::Integer(self.time),
        ];
        let mut filter =
            format!("v_{index}=? AND owner=? AND part=? AND (expiry IS NULL OR expiry>=?)");
        let mut source = snapshot.db.projection_source(
            &table,
            format_args!("{}_scoped", physical_index(&table, &index, false)),
        );
        let mut suffix = format!(" ORDER BY {}", schema.order(order, false, 0));
        match range {
            // The caller charges every rank candidate, including those
            // whose group class is withheld.
            Range::Order => {}
            Range::Row(id) => {
                source = table;
                suffix.clear();
                filter.push_str(" AND id=?");
                parameters.push(Sql::Blob(id.to_vec()));
            }
            Range::Group(key) => {
                filter.push_str(&format!(" AND (f_{group} IS NULL)=0 AND {g}=?"));
                parameters.push(Sql::Blob(key.to_vec()));
                suffix = format!(" ORDER BY {}", schema.order(order, false, 1));
            }
            Range::Next(key) => {
                filter.push_str(&format!(" AND (f_{group} IS NULL)=0"));
                if let Some(key) = key {
                    filter.push_str(&format!(" AND {g}>?"));
                    parameters.push(Sql::Blob(key.to_vec()));
                }
                suffix = format!(
                    " ORDER BY {} LIMIT 1",
                    schema.order_present(order, false, 0)
                );
            }
        }
        let sql = format!(
            "SELECT {g},{r},occurrence,id,v_{grouped} FROM {source} WHERE {filter}{suffix}"
        );
        snapshot.db.scan(&sql, params_from_iter(parameters), |row| {
            let mut rank: Vec<u8> = row.get(1)?;
            if descending {
                for byte in &mut rank {
                    *byte = !*byte;
                }
            }
            let occurrence: Option<Vec<u8>> = row.get(2)?;
            visit(Entry {
                group_class: row.get(4)?,
                group: row.get(0)?,
                rank,
                position: (
                    occurrence.is_none(),
                    occurrence.unwrap_or_default(),
                    row.get(3)?,
                ),
            })
        })
    }
}

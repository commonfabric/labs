//! How a record names its schema and the schema's revision (RUN-17).

use std::{borrow::Cow, fmt, marker::PhantomData};

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

/// A top-level type of this crate: one whose JSON Schema is committed under
/// its name, with a revision.
pub trait Record {
    /// The schema's name, which is the type's name and the schema's key under
    /// `$defs` in the committed bundle.
    const NAME: &'static str;

    /// The schema's revision. It rises by one with each change to the schema.
    const REVISION: u32;
}

/// The name and the revision of a record's schema, as a field of the record.
///
/// A record that is stored or written to a file holds one as its `schema`
/// field. Decoding refuses a stamp that names another schema, and keeps the
/// revision its writer stated.
pub struct Stamp<T> {
    /// The revision of the schema the record's writer used.
    pub revision: u32,
    record: PhantomData<fn() -> T>,
}

impl<T: Record> Stamp<T> {
    /// The stamp a writer built from this crate gives a record.
    pub const fn current() -> Self {
        Self {
            revision: T::REVISION,
            record: PhantomData,
        }
    }

    /// The name of the schema, which is `T::NAME` for every stamp.
    pub const fn name(&self) -> &'static str {
        T::NAME
    }
}

impl<T: Record> Default for Stamp<T> {
    fn default() -> Self {
        Self::current()
    }
}

impl<T> Clone for Stamp<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Stamp<T> {}

impl<T> PartialEq for Stamp<T> {
    fn eq(&self, other: &Self) -> bool {
        self.revision == other.revision
    }
}

impl<T> Eq for Stamp<T> {}

impl<T: Record> fmt::Debug for Stamp<T> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}@{}", T::NAME, self.revision)
    }
}

#[derive(Serialize, Deserialize)]
struct StampForm<'a> {
    #[serde(borrow)]
    name: Cow<'a, str>,
    revision: u32,
}

impl<T: Record> Serialize for Stamp<T> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        StampForm {
            name: Cow::Borrowed(T::NAME),
            revision: self.revision,
        }
        .serialize(serializer)
    }
}

impl<'de, T: Record> Deserialize<'de> for Stamp<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let form = StampForm::deserialize(deserializer)?;
        if form.name != T::NAME {
            return Err(D::Error::custom(format_args!(
                "a record of the schema `{}` names the schema `{}`",
                T::NAME,
                form.name
            )));
        }
        if form.revision == 0 {
            return Err(D::Error::custom(format_args!(
                "a record of the schema `{}` states the revision `0`, and revisions start at `1`",
                T::NAME
            )));
        }
        Ok(Self {
            revision: form.revision,
            record: PhantomData,
        })
    }
}

impl<T: Record> JsonSchema for Stamp<T> {
    fn inline_schema() -> bool {
        true
    }

    fn schema_name() -> Cow<'static, str> {
        format!("{}Stamp", T::NAME).into()
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "The name and the revision of this record's schema (RUN-17).",
            "type": "object",
            "properties": {
                "name": { "type": "string", "const": T::NAME },
                "revision": { "type": "integer", "format": "uint32", "minimum": 1 },
            },
            "required": ["name", "revision"],
        })
    }
}

/// A schema's name and revision, as the capability description lists them
/// (RUN-2) and as the committed index lists them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SchemaRevision {
    /// The schema's name.
    pub name: String,
    /// The schema's revision.
    pub revision: u32,
}

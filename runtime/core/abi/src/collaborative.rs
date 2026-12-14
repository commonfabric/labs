//! CLIENT-81–85. The editor names a verified template hole. Only the host
//! resolves the storage address and supplies the identity of a publisher.

use crate::wire::{Reader, Writer, text};
use crate::{Error, Result};
use commonfabric_core_ir::collaborative::Change;

/// Reserved invocation site for a versioned replacement event.
pub const EDIT: u32 = u32::MAX - 1;
const SUBMIT: u8 = 33;
pub const TEXT: u8 = 34;
pub const ROOM: u8 = 35;
pub const PRESENCE: u8 = 36;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialOrd, PartialEq)]
pub struct Editor {
    pub sub_id: u32,
    pub view: u32,
    pub hole: u32,
}

impl Editor {
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Self {
            sub_id: r.u32()?,
            view: r.u32()?,
            hole: r.u32()?,
        })
    }
    fn write(self, w: &mut Writer) -> Result<()> {
        w.u32(self.sub_id)?;
        w.u32(self.view)?;
        w.u32(self.hole)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Submission {
    pub editor: Editor,
    pub base: u64,
    pub changes: Vec<Change>,
}

fn changes(r: &mut Reader) -> Result<Vec<Change>> {
    (0..r.count(65536, 12)?)
        .map(|_| {
            Ok(Change {
                from: r.u32()?,
                to: r.u32()?,
                insert: text(r.text_bytes()?),
            })
        })
        .collect()
}

fn write_changes(w: &mut Writer, changes: &[Change]) -> Result<()> {
    if changes.len() > 65536 {
        return Err(Error::Limit);
    }
    w.len(changes.len())?;
    for c in changes {
        w.u32(c.from)?;
        w.u32(c.to)?;
        w.text(&c.insert)?;
    }
    Ok(())
}

impl Submission {
    /// Reads the arguments of an ordinary retryable event.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut r = Reader::payload(bytes);
        if r.byte().ok()? != SUBMIT {
            return None;
        }
        let editor = Editor::read(&mut r).ok()?;
        let base = r.u64().ok()?;
        let changes = changes(&mut r).ok()?;
        r.finish().ok()?;
        (!changes.is_empty()).then_some(Self {
            editor,
            base,
            changes,
        })
    }
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = Writer::payload();
        w.byte(SUBMIT).ok()?;
        self.editor.write(&mut w).ok()?;
        w.u64(self.base).ok()?;
        write_changes(&mut w, &self.changes).ok()?;
        (!self.changes.is_empty()).then(|| w.finish())
    }
}

/// Offsets in the version confirmed by the publisher.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Selection {
    pub version: u64,
    pub from: u32,
    pub to: u32,
    pub name: Vec<u16>,
}

impl Selection {
    fn read(r: &mut Reader) -> Result<Self> {
        let value = Self {
            version: r.u64()?,
            from: r.u32()?,
            to: r.u32()?,
            name: text(r.text_bytes()?),
        };
        if value.name.len() > 128 {
            return Err(Error::Limit);
        }
        Ok(value)
    }
    fn write(&self, w: &mut Writer) -> Result<()> {
        if self.name.len() > 128 {
            return Err(Error::Limit);
        }
        w.u64(self.version)?;
        w.u32(self.from)?;
        w.u32(self.to)?;
        w.text(&self.name)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Action {
    Join,
    Publish(Selection),
    Leave,
    Snapshot,
    Resume { base: u64, event: Option<Vec<u8>> },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub editor: Editor,
    pub action: Action,
}

impl Request {
    /// Refusing a room action leaves the text stream alone.
    pub fn refusal(&self) -> Delivery {
        Delivery {
            seq: 1,
            editor: self.editor,
            update: match self.action {
                Action::Snapshot | Action::Resume { .. } => Update::Closed,
                _ => Update::Presence {
                    admitted: false,
                    records: vec![],
                },
            },
        }
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (ROOM, mut r) = Reader::message(bytes).ok()? else {
            return None;
        };
        let editor = Editor::read(&mut r).ok()?;
        let action = match r.byte().ok()? {
            0 => Action::Join,
            1 => Action::Publish(Selection::read(&mut r).ok()?),
            2 => Action::Leave,
            3 => Action::Snapshot,
            4 => Action::Resume {
                base: r.u64().ok()?,
                event: match r.byte().ok()? {
                    0 => None,
                    1 => {
                        let len = r.count(65536, 1).ok()?;
                        if len == 0 {
                            return None;
                        }
                        Some(r.take(len).ok()?.to_vec())
                    }
                    _ => return None,
                },
            },
            _ => return None,
        };
        r.finish_message().ok()?;
        Some(Self { editor, action })
    }
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = Writer::message(ROOM);
        self.editor.write(&mut w).ok()?;
        match &self.action {
            Action::Join => w.byte(0),
            Action::Publish(value) => {
                w.byte(1).ok()?;
                value.write(&mut w)
            }
            Action::Leave => w.byte(2),
            Action::Snapshot => w.byte(3),
            Action::Resume { base, event } => {
                w.byte(4).ok()?;
                w.u64(*base).ok()?;
                w.byte(event.is_some() as u8).ok()?;
                if let Some(event) = event {
                    if event.is_empty() || event.len() > 65536 {
                        return None;
                    }
                    w.len(event.len()).ok()?;
                    w.bytes(event).ok()?;
                }
                Ok(())
            }
        }
        .ok()?;
        w.finish_message().ok()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub session: u64,
    pub principal: [u8; 32],
    pub selection: Selection,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Update {
    Snapshot {
        version: u64,
        value: Vec<u16>,
    },
    Edit {
        version: u64,
        event: Option<Vec<u8>>,
        changes: Vec<Change>,
    },
    Closed,
    Presence {
        admitted: bool,
        records: Vec<Record>,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Delivery {
    pub seq: u64,
    pub editor: Editor,
    pub update: Update,
}

impl Delivery {
    pub fn encode(&self) -> Option<Vec<u8>> {
        let mut w = Writer::message(if matches!(self.update, Update::Presence { .. }) {
            PRESENCE
        } else {
            TEXT
        });
        if self.seq == 0 {
            return None;
        }
        w.u64(self.seq).ok()?;
        self.editor.write(&mut w).ok()?;
        match &self.update {
            Update::Snapshot { version, value } => {
                w.byte(0).ok()?;
                w.u64(*version).ok()?;
                w.text(value).ok()?;
            }
            Update::Edit {
                version,
                event,
                changes,
            } => {
                w.byte(1).ok()?;
                w.u64(*version).ok()?;
                w.byte(event.is_some() as u8).ok()?;
                if let Some(event) = event {
                    if event.is_empty() || event.len() > 65536 {
                        return None;
                    }
                    w.len(event.len()).ok()?;
                    w.bytes(event).ok()?;
                }
                write_changes(&mut w, changes).ok()?;
            }
            Update::Closed => w.byte(2).ok()?,
            Update::Presence { admitted, records } => {
                if !admitted && !records.is_empty() || records.len() > 65536 {
                    return None;
                }
                w.byte(*admitted as u8).ok()?;
                w.len(records.len()).ok()?;
                for record in records {
                    w.u64(record.session).ok()?;
                    w.bytes(&record.principal).ok()?;
                    record.selection.write(&mut w).ok()?;
                }
            }
        }
        w.finish_message().ok()
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let (tag, mut r) = Reader::message(bytes).ok()?;
        let seq = r.u64().ok()?;
        if seq == 0 {
            return None;
        }
        let editor = Editor::read(&mut r).ok()?;
        let update = match (tag, r.byte().ok()?) {
            (TEXT, 0) => Update::Snapshot {
                version: r.u64().ok()?,
                value: text(r.text_bytes().ok()?),
            },
            (TEXT, 1) => {
                let version = r.u64().ok()?;
                let event = match r.byte().ok()? {
                    0 => None,
                    1 => {
                        let len = r.count(65536, 1).ok()?;
                        if len == 0 {
                            return None;
                        }
                        Some(r.take(len).ok()?.to_vec())
                    }
                    _ => return None,
                };
                Update::Edit {
                    version,
                    event,
                    changes: changes(&mut r).ok()?,
                }
            }
            (TEXT, 2) => Update::Closed,
            (PRESENCE, flag @ 0..=1) => {
                let mut records = Vec::new();
                for _ in 0..r.count(65536, 60).ok()? {
                    records.push(Record {
                        session: r.u64().ok()?,
                        principal: r.fixed().ok()?,
                        selection: Selection::read(&mut r).ok()?,
                    });
                }
                if flag == 0 && !records.is_empty() {
                    return None;
                }
                Update::Presence {
                    admitted: flag == 1,
                    records,
                }
            }
            _ => return None,
        };
        r.finish_message().ok()?;
        Some(Self {
            seq,
            editor,
            update,
        })
    }
}

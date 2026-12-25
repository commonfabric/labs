//! CLIENT-81–85. The editor names a verified template hole. Only the host
//! resolves the storage address and supplies the identity of a publisher.
//!
//! Each template of a view counts its holes from zero, so the number of a hole
//! means something only together with its template.

use crate::wire::{Reader, Writer, text};
use crate::{Error, Result};
use commonfabric_core_ir::collaborative::Change;

/// Reserved invocation site for a versioned replacement event.
pub const EDIT: u32 = u32::MAX - 1;
/// The feature that adds an [`Occurrence`] to an address.
pub const FEATURE: &str = "editor-occurrence";
const SUBMIT: u8 = 33;
const SUBMIT_AT: u8 = 39;
const OCCURRENCE: u8 = 1;
pub const TEXT: u8 = 34;
pub const ROOM: u8 = 35;
pub const PRESENCE: u8 = 36;
/// The most editors with a stream in one session. A page can have an editor in
/// each row of a list and in each instance that it shows.
pub const MAX_STREAMS: usize = 1024;
/// The most nested patterns around an editor.
const MAX_PATH: usize = 32;

#[derive(Clone, Debug, Eq, Ord, PartialOrd, PartialEq)]
pub struct Editor {
    pub sub_id: u32,
    pub view: u32,
    pub hole: u32,
    /// Absent in a session without [`FEATURE`]. The address then names an
    /// editor of the instance that the subscription shows.
    pub at: Option<Occurrence>,
}

/// Which of the editors with one number in a page an address means. The view
/// and the hole are those of `plan`.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Occurrence {
    pub space: [u8; 32],
    /// The instance that holds the text: the one of the page, or one that the
    /// page shows.
    pub instance: [u8; 32],
    /// The nested patterns of the instance that contain the editor, from the
    /// outside. Empty for an editor in the templates of the instance itself.
    pub path: Vec<Step>,
    /// The plan that has the view: the one of the instance, or the one of the
    /// last pattern in `path`.
    pub plan: [u8; 32],
    /// The template that has the hole.
    pub template: u32,
    /// The row that the template shows. No server reads it yet, because every
    /// editor of a template has the same text.
    pub row: Option<[u8; 32]>,
    /// The client's number for one mounted element. Each row of a list mounts
    /// the same template, and a conditional part mounts it again each time it
    /// opens. It only tells the streams of one session apart. The server did
    /// not choose it, so no check may depend on it.
    pub mount: u32,
}

/// The place of a nested pattern, as in a delivered mount.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Step {
    /// The template that applies the pattern.
    pub template: u32,
    /// The row that this template shows.
    pub row: [u8; 32],
    /// The position among the patterns and instances in this template.
    pub slot: u32,
}

impl Editor {
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Self {
            sub_id: r.u32()?,
            view: r.u32()?,
            hole: r.u32()?,
            at: None,
        })
    }
    fn write(&self, w: &mut Writer) -> Result<()> {
        w.u32(self.sub_id)?;
        w.u32(self.view)?;
        w.u32(self.hole)
    }

    /// Reads the occurrence from the fields at the end of a message.
    fn finish_read(mut self, r: Reader) -> Result<Self> {
        if let Some(field) = r.finish_message_with(OCCURRENCE)? {
            let mut field = Reader::payload(field);
            self.at = Some(Occurrence::read(&mut field)?);
            field.finish()?;
        }
        Ok(self)
    }
    fn finish_write(&self, w: Writer) -> Result<Vec<u8>> {
        let Some(at) = &self.at else {
            return w.finish_message();
        };
        let mut field = Writer::payload();
        at.write(&mut field)?;
        w.finish_message_with(OCCURRENCE, &field.finish())
    }
}

impl Occurrence {
    fn read(r: &mut Reader) -> Result<Self> {
        Ok(Self {
            space: r.fixed()?,
            instance: r.fixed()?,
            path: (0..r.count(MAX_PATH, 40)?)
                .map(|_| {
                    Ok(Step {
                        template: r.u32()?,
                        row: r.fixed()?,
                        slot: r.u32()?,
                    })
                })
                .collect::<Result<_>>()?,
            plan: r.fixed()?,
            template: r.u32()?,
            row: match r.byte()? {
                0 => None,
                1 => Some(r.fixed()?),
                _ => return Err(Error::Encoding),
            },
            mount: r.u32()?,
        })
    }
    fn write(&self, w: &mut Writer) -> Result<()> {
        if self.path.len() > MAX_PATH {
            return Err(Error::Limit);
        }
        w.bytes(&self.space)?;
        w.bytes(&self.instance)?;
        w.len(self.path.len())?;
        for step in &self.path {
            w.u32(step.template)?;
            w.bytes(&step.row)?;
            w.u32(step.slot)?;
        }
        w.bytes(&self.plan)?;
        w.u32(self.template)?;
        w.byte(self.row.is_some() as u8)?;
        if let Some(row) = &self.row {
            w.bytes(row)?;
        }
        w.u32(self.mount)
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
        let kind = r.byte().ok()?;
        let mut editor = Editor::read(&mut r).ok()?;
        editor.at = match kind {
            SUBMIT => None,
            SUBMIT_AT => Some(Occurrence::read(&mut r).ok()?),
            _ => return None,
        };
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
        w.byte(match self.editor.at {
            None => SUBMIT,
            Some(_) => SUBMIT_AT,
        })
        .ok()?;
        self.editor.write(&mut w).ok()?;
        if let Some(at) = &self.editor.at {
            at.write(&mut w).ok()?;
        }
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
    pub fn refusal(&self, end: End) -> Delivery {
        Delivery {
            seq: 1,
            editor: self.editor.clone(),
            update: match self.action {
                Action::Snapshot | Action::Resume { .. } => Update::Closed(end),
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
        let editor = editor.finish_read(r).ok()?;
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
        self.editor.finish_write(w).ok()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Record {
    pub session: u64,
    pub principal: [u8; 32],
    pub selection: Selection,
}

/// Why an editor gets no text and no changes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum End {
    /// The text is not there, or the person may not read it. A client cannot
    /// tell which. A session without [`FEATURE`] gets this for every reason.
    Withheld,
    /// The session has [`MAX_STREAMS`] open editors. The current text comes
    /// just before.
    Limit,
    /// The page does not have this editor any more.
    Changed,
    /// The editor is in a nested pattern.
    Unsupported,
    /// The server cannot open the text now.
    Unavailable,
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
    Closed(End),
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
            Update::Closed(end) if self.editor.at.is_some() && *end != End::Withheld => {
                w.byte(3).ok()?;
                w.byte(*end as u8).ok()?;
            }
            Update::Closed(_) => w.byte(2).ok()?,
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
        self.editor.finish_write(w).ok()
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
            (TEXT, 2) => Update::Closed(End::Withheld),
            (TEXT, 3) => Update::Closed(match r.byte().ok()? {
                1 => End::Limit,
                2 => End::Changed,
                3 => End::Unsupported,
                4 => End::Unavailable,
                _ => return None,
            }),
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
        let editor = editor.finish_read(r).ok()?;
        Some(Self {
            seq,
            editor,
            update,
        })
    }
}

//! Where a painted template is, as presses and text editors name it.

use crate::wire::{Reader, Writer};
use crate::{Error, Result};

/// The most nested patterns around a template that an address can have.
pub const MAX_PATH: usize = 32;

/// One painted template. The number of a hole or of an event binding means
/// something only together with it, because each template counts its own from
/// zero.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Occurrence {
    pub space: [u8; 32],
    /// The instance of the page, or one that the page shows.
    pub instance: [u8; 32],
    /// The nested patterns of the instance that contain the template, from the
    /// outside. Empty for the templates of the instance itself.
    pub path: Vec<Step>,
    /// The plan that has the template: the one of the instance, or the one of
    /// the last pattern in `path`.
    pub plan: [u8; 32],
    pub template: u32,
    /// The row that the template shows. An editor's address needs no check of
    /// it, because every editor of a template has the same text.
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

impl Occurrence {
    pub(crate) fn read(r: &mut Reader) -> Result<Self> {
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

    pub(crate) fn write(&self, w: &mut Writer) -> Result<()> {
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

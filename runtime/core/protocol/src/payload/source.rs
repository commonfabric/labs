//! CRAB session messages for saving and fetching source (CLIENT-86, CLIENT-87).
//! Only the session host consumes these messages. The browser core receives view data.

use std::collections::BTreeMap;

use super::outcome::{ReceivedOutcome as Outcome, Response};
use super::{blob, blob_out, count, identifier, list, optional, optional_blob, server};
use crate::administration::Options;
use crate::{
    Error, Result,
    wire::{self, Reader, Writer},
};

type Hash = [u8; 32];
const MAX_MODULES: usize = 4096;

/// Module names sort by their UTF-8 bytes. UTF-8 sources retain all bytes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceBundle {
    pub entry: String,
    pub modules: BTreeMap<String, String>,
    pub lock: Option<Vec<u8>>,
}

/// The compiler's declaration ID policy.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum LockMode {
    Check,
    Init,
    Update,
}

/// One-based line and UTF-16 column within the named module.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub file: String,
    pub line: u32,
    pub column: u32,
    pub rule: String,
    pub severity: Severity,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Severity {
    Error,
    Notice,
}

/// A committed install returns the root hash, sub-plan hashes and resulting lock.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SaveResult {
    Accepted {
        plan_hash: Hash,
        sub_plan_hashes: Vec<Hash>,
        lock: Vec<u8>,
        diagnostics: Vec<Diagnostic>,
    },
    Rejected {
        diagnostics: Vec<Diagnostic>,
    },
    Busy {
        retry_after_ms: u32,
    },
    Mismatch {
        expected_plan_hash: Hash,
        plan_hash: Hash,
        compiler_version: String,
    },
    Refused,
    Fault,
    /// The number of an answer, or of the outcome in an accepted one, that this
    /// build does not know. The save may have taken effect.
    Unknown(u8),
}

/// The declaration can be in a different module from the bundle's root.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Declaration {
    pub module: String,
    pub export: String,
}

/// One installation in writer order. The first has no predecessor.
/// This reports shared source identity independently of signer trust.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Installation {
    pub plan_hash: Hash,
    pub bundle_hash: Hash,
    pub same_bundle: bool,
}

fn check_history(history: &[Installation]) -> Result<()> {
    if history.len() < 2
        || history[0].same_bundle
        || history.windows(2).any(|pair| {
            pair[0].plan_hash == pair[1].plan_hash
                || pair[1].same_bundle != (pair[0].bundle_hash == pair[1].bundle_hash)
        })
    {
        return Err(Error::Encoding);
    }
    Ok(())
}

/// The refusal tag alone denotes the uniform reason "refused" (LABEL-96).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceResult {
    Found {
        bundle_hash: Hash,
        bundle: SourceBundle,
        compiler_version: String,
        declaration: Option<Declaration>,
        debug: Option<Vec<u8>>,
    },
    /// CRAB tag 3 extends the tag 0 payload after debug with a count
    /// and (plan, bundle, same-bundle bit) per installation, oldest first.
    /// With no upgrade the original tag 0 encoding stays byte-identical.
    FoundWithHistory {
        bundle_hash: Hash,
        bundle: SourceBundle,
        compiler_version: String,
        declaration: Option<Declaration>,
        debug: Option<Vec<u8>>,
        history: Vec<Installation>,
    },
    NoSource,
    Refused,
    /// The number of an answer that this build does not know. It is only read.
    Unknown(u8),
}

/// Transport sequence numbers include these replies. Core ordinals exclude them.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum SourceMessage {
    SavePattern {
        request_id: u32,
        space: Vec<u8>,
        bundle: SourceBundle,
        lock_mode: LockMode,
        expected_plan_hash: Option<Hash>,
    },
    FetchSource {
        request_id: u32,
        space: Vec<u8>,
        plan_hash: Hash,
    },
    SavePatternResult {
        seq: u64,
        request_id: u32,
        result: SaveResult,
        outcome: Option<Box<Outcome>>,
    },
    SourceReply {
        seq: u64,
        request_id: u32,
        plan_hash: Hash,
        result: SourceResult,
    },
}

impl SourceMessage {
    /// Returns a complete CRAB message, or None for invalid or oversized input.
    pub fn encode(&self) -> Option<Vec<u8>> {
        self.encode_with(&Options::default())
    }

    pub fn encode_with(&self, options: &Options) -> Option<Vec<u8>> {
        let kind = match self {
            Self::SavePattern { .. } => 8,
            Self::FetchSource { .. } => 9,
            Self::SavePatternResult { .. } => 10,
            Self::SourceReply { .. } => 11,
        };
        if !self.accepts_options(options) {
            return None;
        }
        let mut w = Writer::message(kind);
        self.write(&mut w).ok()?;
        options.write(kind, w)
    }

    /// Accepts exactly one complete, canonical source protocol message.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        Self::decode_with(bytes).map(|(message, _)| message)
    }

    pub fn decode_with(bytes: &[u8]) -> Option<(Self, Options)> {
        let (kind, mut r) = Reader::message(bytes).ok()?;
        let message = Self::read(kind, &mut r).ok()?;
        let options = Options::read(kind, r)?;
        if !message.accepts_options(&options) {
            return None;
        }
        Some((message, options))
    }

    fn accepts_options(&self, options: &Options) -> bool {
        if !options.check_notices.is_empty()
            && (!options.checked()
                || !matches!(
                    self,
                    Self::SavePatternResult {
                        result: SaveResult::Refused,
                        ..
                    }
                )
                || has_error(&options.check_notices))
        {
            return false;
        }
        options.edits.is_empty()
            || matches!(
                self,
                Self::SavePattern {
                    lock_mode: LockMode::Update,
                    ..
                }
            )
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        match self {
            Self::SavePattern {
                request_id,
                space,
                bundle,
                lock_mode,
                expected_plan_hash,
            } => {
                w.u32(positive(*request_id)?)?;
                server::identifier(w, space)?;
                bundle.write(w)?;
                w.byte(match lock_mode {
                    LockMode::Check => 0,
                    LockMode::Init => 1,
                    LockMode::Update => 2,
                })?;
                w.byte(u8::from(expected_plan_hash.is_some()))?;
                if let Some(hash) = expected_plan_hash {
                    w.bytes(hash)?;
                }
            }
            Self::FetchSource {
                request_id,
                space,
                plan_hash,
            } => {
                w.u32(positive(*request_id)?)?;
                server::identifier(w, space)?;
                w.bytes(plan_hash)?;
            }
            Self::SavePatternResult {
                outcome,
                seq,
                request_id,
                result,
            } => {
                w.u64(positive(*seq)?)?;
                w.u32(positive(*request_id)?)?;
                result.write(w)?;
                match (result, outcome) {
                    (SaveResult::Accepted { .. }, Some(receipt))
                        if receipt.event.is_none() && receipt.request == Some(*request_id) =>
                    {
                        blob_out(
                            w,
                            &Response::Settled(*receipt.clone())
                                .encode()
                                .ok_or(Error::Encoding)?,
                        )?;
                    }
                    (SaveResult::Accepted { .. }, _) | (_, Some(_)) => return Err(Error::Encoding),
                    (_, None) => {}
                }
            }
            Self::SourceReply {
                seq,
                request_id,
                plan_hash,
                result,
            } => {
                w.u64(positive(*seq)?)?;
                w.u32(positive(*request_id)?)?;
                w.bytes(plan_hash)?;
                match result {
                    SourceResult::Found {
                        bundle_hash,
                        bundle,
                        compiler_version,
                        declaration,
                        debug,
                    }
                    | SourceResult::FoundWithHistory {
                        bundle_hash,
                        bundle,
                        compiler_version,
                        declaration,
                        debug,
                        ..
                    } => {
                        let history = match result {
                            SourceResult::FoundWithHistory { history, .. } => Some(history),
                            _ => None,
                        };
                        w.byte(if history.is_some() { 3 } else { 0 })?;
                        w.bytes(bundle_hash)?;
                        bundle.write(w)?;
                        write_string(w, compiler_version)?;
                        w.byte(u8::from(declaration.is_some()))?;
                        if let Some(d) = declaration {
                            bundle.require_module(&d.module)?;
                            write_string(w, &d.module)?;
                            write_string(w, &d.export)?;
                        }
                        write_blob(w, debug.as_deref())?;
                        if let Some(history) = history {
                            check_history(history)?;
                            count(w, history.len())?;
                            for item in history {
                                w.bytes(&item.plan_hash)?;
                                w.bytes(&item.bundle_hash)?;
                                w.byte(u8::from(item.same_bundle))?;
                            }
                        }
                    }
                    SourceResult::NoSource => w.byte(1)?,
                    SourceResult::Refused => w.byte(2)?,
                    SourceResult::Unknown(_) => return Err(Error::Encoding),
                }
            }
        }
        Ok(())
    }

    pub(crate) fn read(kind: u8, r: &mut Reader) -> Result<Self> {
        Ok(match kind {
            8 => Self::SavePattern {
                request_id: positive(r.u32()?)?,
                space: identifier(r)?.to_vec(),
                bundle: SourceBundle::read(r)?,
                lock_mode: match r.byte()? {
                    0 => LockMode::Check,
                    1 => LockMode::Init,
                    2 => LockMode::Update,
                    _ => return Err(Error::Encoding),
                },
                expected_plan_hash: optional(r, |r| r.fixed())?,
            },
            9 => Self::FetchSource {
                request_id: positive(r.u32()?)?,
                space: identifier(r)?.to_vec(),
                plan_hash: r.fixed()?,
            },
            10 => {
                let seq = positive(r.u64()?)?;
                let request_id = positive(r.u32()?)?;
                let mut result = SaveResult::read(r)?;
                let outcome = if matches!(result, SaveResult::Accepted { .. }) {
                    match Response::decode(None, blob(r)?) {
                        Some(Response::Settled(receipt)) if receipt.request == Some(request_id) => {
                            Some(Box::new(receipt))
                        }
                        Some(Response::Unknown(kind)) => {
                            result = SaveResult::Unknown(kind);
                            None
                        }
                        _ => return Err(Error::Encoding),
                    }
                } else {
                    None
                };
                Self::SavePatternResult {
                    seq,
                    request_id,
                    result,
                    outcome,
                }
            }
            11 => Self::SourceReply {
                seq: positive(r.u64()?)?,
                request_id: positive(r.u32()?)?,
                plan_hash: r.fixed()?,
                result: match r.byte()? {
                    tag @ (0 | 3) => {
                        let bundle_hash = r.fixed()?;
                        let bundle = SourceBundle::read(r)?;
                        let compiler_version = string(r)?;
                        let declaration = optional(r, |r| {
                            let module = string(r)?;
                            bundle.require_module(&module)?;
                            Ok(Declaration {
                                module,
                                export: string(r)?,
                            })
                        })?;
                        let debug = optional_blob(r)?.map(<[u8]>::to_vec);
                        if tag == 3 {
                            let history = super::entries(r, 65, |r| {
                                Ok(Installation {
                                    plan_hash: r.fixed()?,
                                    bundle_hash: r.fixed()?,
                                    same_bundle: super::boolean(r)?,
                                })
                            })?;
                            check_history(&history)?;
                            SourceResult::FoundWithHistory {
                                bundle_hash,
                                bundle,
                                compiler_version,
                                declaration,
                                debug,
                                history,
                            }
                        } else {
                            SourceResult::Found {
                                bundle_hash,
                                bundle,
                                compiler_version,
                                declaration,
                                debug,
                            }
                        }
                    }
                    1 => SourceResult::NoSource,
                    2 => SourceResult::Refused,
                    number => SourceResult::Unknown(number),
                },
            },
            _ => return Err(Error::Encoding),
        })
    }
}

fn positive<T: From<u8> + Ord>(value: T) -> Result<T> {
    (value > T::from(0))
        .then_some(value)
        .ok_or(Error::Arguments)
}

pub(crate) fn string(r: &mut Reader) -> Result<String> {
    let value = String::from_utf16(&wire::text(r.text_bytes()?)).map_err(|_| Error::Encoding)?;
    if value.is_empty() {
        return Err(Error::Encoding);
    }
    Ok(value)
}

pub(crate) fn write_string(w: &mut Writer, value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 3 * crate::MAX_STRING_UNITS {
        return Err(Error::Arguments);
    }
    w.text(&value.encode_utf16().collect::<Vec<_>>())
}

fn write_blob(w: &mut Writer, value: Option<&[u8]>) -> Result<()> {
    w.byte(u8::from(value.is_some()))?;
    if let Some(bytes) = value {
        blob_out(w, bytes)?;
    }
    Ok(())
}

fn check_path(path: &str) -> Result<()> {
    if path.len() > 1024
        || path.contains(['\0', '\\', ':', '?', '#'])
        || path
            .split('/')
            .any(|segment| matches!(segment, "" | "." | ".."))
    {
        return Err(Error::Arguments);
    }
    Ok(())
}

impl SourceBundle {
    fn require_module(&self, path: &str) -> Result<()> {
        self.modules
            .contains_key(path)
            .then_some(())
            .ok_or(Error::Arguments)
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        self.require_module(&self.entry)?;
        write_string(w, &self.entry)?;
        if self.modules.len() > MAX_MODULES {
            return Err(Error::Limit);
        }
        count(w, self.modules.len())?;
        for (path, source) in &self.modules {
            check_path(path)?;
            write_string(w, path)?;
            blob_out(
                w,
                &commonfabric_core_ir::source_encoding::source_bytes(path, source)
                    .map_err(|_| Error::Encoding)?,
            )?;
        }
        write_blob(w, self.lock.as_deref())
    }

    fn read(r: &mut Reader) -> Result<Self> {
        let entry = string(r)?;
        let mut modules = BTreeMap::new();
        for _ in 0..r.count(MAX_MODULES, 10)? {
            let path = string(r)?;
            check_path(&path)?;
            if modules
                .last_key_value()
                .is_some_and(|(last, _)| last >= &path)
            {
                return Err(Error::Encoding);
            }
            let source = commonfabric_core_ir::source_encoding::source_text(&path, blob(r)?)
                .map_err(|_| Error::Encoding)?;
            modules.insert(path, source);
        }
        let bundle = Self {
            entry,
            modules,
            lock: optional_blob(r)?.map(<[u8]>::to_vec),
        };
        bundle.require_module(&bundle.entry)?;
        Ok(bundle)
    }
}

impl SaveResult {
    fn check(&self) -> Result<()> {
        match self {
            Self::Accepted { diagnostics, .. } if has_error(diagnostics) => Err(Error::Arguments),
            Self::Rejected { diagnostics } if !has_error(diagnostics) => Err(Error::Arguments),
            Self::Mismatch {
                expected_plan_hash,
                plan_hash,
                ..
            } if expected_plan_hash == plan_hash => Err(Error::Arguments),
            _ => Ok(()),
        }
    }

    fn write(&self, w: &mut Writer) -> Result<()> {
        self.check()?;
        match self {
            Self::Accepted {
                plan_hash,
                sub_plan_hashes,
                lock,
                diagnostics,
            } => {
                w.byte(0)?;
                w.bytes(plan_hash)?;
                count(w, sub_plan_hashes.len())?;
                for hash in sub_plan_hashes {
                    w.bytes(hash)?;
                }
                blob_out(w, lock)?;
                write_diagnostics(w, diagnostics)
            }
            Self::Rejected { diagnostics } => {
                w.byte(1)?;
                write_diagnostics(w, diagnostics)
            }
            Self::Busy { retry_after_ms } => {
                w.byte(2)?;
                w.u32(*retry_after_ms)
            }
            Self::Mismatch {
                expected_plan_hash,
                plan_hash,
                compiler_version,
            } => {
                w.byte(3)?;
                w.bytes(expected_plan_hash)?;
                w.bytes(plan_hash)?;
                write_string(w, compiler_version)
            }
            Self::Refused => w.byte(4),
            Self::Fault => w.byte(5),
            Self::Unknown(_) => Err(Error::Encoding),
        }
    }

    fn read(r: &mut Reader) -> Result<Self> {
        let result = match r.byte()? {
            0 => Self::Accepted {
                plan_hash: r.fixed()?,
                sub_plan_hashes: list(r, |r| r.fixed())?,
                lock: blob(r)?.to_vec(),
                diagnostics: list(r, diagnostic)?,
            },
            1 => Self::Rejected {
                diagnostics: list(r, diagnostic)?,
            },
            2 => Self::Busy {
                retry_after_ms: r.u32()?,
            },
            3 => Self::Mismatch {
                expected_plan_hash: r.fixed()?,
                plan_hash: r.fixed()?,
                compiler_version: string(r)?,
            },
            4 => Self::Refused,
            5 => Self::Fault,
            number => Self::Unknown(number),
        };
        result.check()?;
        Ok(result)
    }
}

fn has_error(diagnostics: &[Diagnostic]) -> bool {
    diagnostics.iter().any(|d| d.severity == Severity::Error)
}

pub(crate) fn write_diagnostics(w: &mut Writer, diagnostics: &[Diagnostic]) -> Result<()> {
    count(w, diagnostics.len())?;
    for d in diagnostics {
        write_string(w, &d.file)?;
        w.u32(positive(d.line)?)?;
        w.u32(positive(d.column)?)?;
        write_string(w, &d.rule)?;
        w.byte(u8::from(d.severity == Severity::Notice))?;
        write_string(w, &d.message)?;
    }
    Ok(())
}

pub(crate) fn diagnostic(r: &mut Reader) -> Result<Diagnostic> {
    Ok(Diagnostic {
        file: string(r)?,
        line: positive(r.u32()?)?,
        column: positive(r.u32()?)?,
        rule: string(r)?,
        severity: if super::boolean(r)? {
            Severity::Notice
        } else {
            Severity::Error
        },
        message: string(r)?,
    })
}

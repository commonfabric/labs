//! Durable handoffs between single-writer sequencers (XSPACE-10..14).
//! The source owns the queue until the destination has recorded an outcome.
//! Recovery goes through the destination's ordinary admission retry index.

use commonfabric_core_kernel::{Confidentiality, ExchangeUnit, FactoredLabel, Label};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::{
    binding::{Error, Result, Store, Writer},
    events::{Admission, AdmissionConfig, EventAdmission, EventTarget, PrincipalId},
    labels::LabelStore,
    log::EventOutcome,
    sequencer::{
        BatchHandler, BatchLimits, BatchOptions, BatchReport, QueuedEvent, Sequencer,
        SequencerState, SpacePositions,
    },
};

/// Stable identity supplied by the server directory.
pub type SpaceId = [u8; 32];

/// Source identity, restore generation, batch position, and ordinal.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Ticket {
    pub source: SpaceId,
    pub generation: u64,
    pub batch: u64,
    pub ordinal: u32,
}

/// A destination retry key and its admission scope.
pub struct Receipt {
    pub ticket: Ticket,
    pub principal: [u8; 32],
    pub target: Vec<u8>,
}

impl Ticket {
    pub(crate) const PREFIX: &[u8] = b"rule\0";
    pub(crate) const KEY_LENGTH: usize = Self::PREFIX.len() + 32 + 8 + 8 + 4;

    /// Separates the internal retry namespace from ordinary invocation keys.
    pub fn retry_key(&self) -> Vec<u8> {
        let mut key = Self::PREFIX.to_vec();
        key.extend(self.source);
        key.extend(self.generation.to_be_bytes());
        key.extend(self.batch.to_be_bytes());
        key.extend(self.ordinal.to_be_bytes());
        key
    }
}

/// A label in the log contains canonical expressions, including bound deadlines.
#[derive(Serialize, Deserialize)]
struct Expression(Label, Vec<[Confidentiality; 3]>);

fn encode<T: Serialize>(value: &T) -> Result<Vec<u8>> {
    rmp_serde::to_vec_named(value).map_err(|_| Error::Format("Cannot encode rule record"))
}

/// Encodes a canonical label independently of a space dictionary.
pub fn encode_label(label: &FactoredLabel) -> Result<Vec<u8>> {
    encode(&Expression(
        Label {
            confidentiality: label.confidentiality().to_vec(),
            integrity: label.integrity().to_vec(),
        },
        label
            .exchange_units()
            .iter()
            .map(|unit| unit.components().map(|part| part.to_vec()))
            .collect(),
    ))
}

/// Decodes a label that `encode_label` encoded.
pub fn decode_label(bytes: &[u8]) -> Result<FactoredLabel> {
    let Expression(plain, units) =
        rmp_serde::from_slice(bytes).map_err(|_| Error::Format("Invalid trigger label"))?;
    let units = units
        .into_iter()
        .map(|[a, b, c]| ExchangeUnit::new(a, b, c))
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| Error::Format("Invalid trigger exchange"))?;
    FactoredLabel::new(plain, units).map_err(|_| Error::Format("Invalid trigger expression"))
}

/// An invocation whose inputs were fixed by an accepted source event.
#[derive(Clone, Debug)]
pub struct Handoff {
    pub ticket: Ticket,
    pub destination: SpaceId,
    pub rule: u32,
    pub key: [u8; 32],
    pub depth: u32,
    pub label: FactoredLabel,
    pub principal: [u8; 32],
    pub target: EventTarget,
    pub plan: [u8; 32],
    pub held_until: Option<u64>,
}

impl Handoff {
    /// Persists a new firing or folds another contribution into a waiting firing.
    pub fn stage(&self, writer: &Writer<'_>) -> Result<()> {
        let label = encode_label(&self.label)?;
        const STAGE: &str = "INSERT INTO rule_queue
            (ticket, destination, rule, row_key, depth, label, principal, instance, verb, owner, plan)
            VALUES (?,?,?,?,?,?,?,?,?,?,?)
            ON CONFLICT(ticket) DO UPDATE SET label=excluded.label, depth=excluded.depth, held=NULL
            WHERE outcome IS NULL AND rule_queue.destination=excluded.destination
            AND rule_queue.rule=excluded.rule AND rule_queue.row_key=excluded.row_key";
        writer.write_op(|db| {
            let changed = db.execute(
                STAGE,
                params![
                    encode(&self.ticket)?,
                    self.destination,
                    self.rule,
                    self.key,
                    self.depth,
                    label,
                    self.principal,
                    self.target.instance,
                    self.target.handler,
                    self.target.owning_row,
                    self.plan,
                ],
            )?;
            if changed != 1 {
                return Err(Error::Format("Handoff is already complete"));
            }
            Ok(())
        })
    }
}

/// Fuel and effect reservations committed with the outcome even on refusal.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    pub fuel: u64,
    pub effects: u32,
}

impl Usage {
    /// Saves the total reservation for this class with the event outcome.
    pub fn stage(
        &self,
        writer: &Writer<'_>,
        rule: u32,
        label: &FactoredLabel,
        interval: u64,
    ) -> Result<()> {
        writer.write_op(|db| {
            db.execute(
                "INSERT OR REPLACE INTO rule_budget VALUES (?,?,?,?)",
                params![
                    rule,
                    encode_label(&label.class_shape())?,
                    interval,
                    encode(self)?
                ],
            )?;
            Ok(())
        })
    }
}

/// Holds the writer epoch and ingress reservations for this space's open lifetime.
pub struct Space<'a> {
    id: SpaceId,
    admission: EventAdmission<'a>,
    state: SequencerState,
}

impl<'a> Space<'a> {
    /// Opens the queue in the same database as the rows and event outcomes.
    pub fn open(
        id: SpaceId,
        mut store: Store,
        bound: u64,
        journal: impl FnMut(u64) -> Result<()> + Send + 'a,
    ) -> Result<Self> {
        let state = SequencerState::open(&mut store, BatchLimits::default())?;
        const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS rule_queue (
                seq INTEGER PRIMARY KEY, ticket BLOB UNIQUE NOT NULL, destination BLOB NOT NULL,
                rule INTEGER NOT NULL, row_key BLOB NOT NULL, depth INTEGER NOT NULL, label BLOB NOT NULL,
                principal BLOB NOT NULL, instance BLOB NOT NULL, verb INTEGER NOT NULL, owner BLOB,
                plan BLOB NOT NULL, held INTEGER, outcome BLOB);
                CREATE INDEX IF NOT EXISTS rule_pending ON rule_queue(seq) WHERE outcome IS NULL;
                CREATE TABLE IF NOT EXISTS rule_budget (
                rule INTEGER, class BLOB, interval INTEGER, usage BLOB, PRIMARY KEY(rule,class)) WITHOUT ROWID;";
        store.write(|writer| {
            writer.write_op(|db| {
                db.batch(SCHEMA)?;
                db.execute("INSERT OR IGNORE INTO meta VALUES ('rule_space', ?)", [id])?;
                let stored = db.query("SELECT v FROM meta WHERE k='rule_space'", [], |r| {
                    r.get::<_, SpaceId>(0)
                })?;
                if stored != [id] {
                    return Err(Error::Format("Unexpected space identity"));
                }
                Ok(())
            })
        })?;
        let admission = EventAdmission::open(store, AdmissionConfig::default(), bound, journal)?;
        Ok(Self {
            id,
            admission,
            state,
        })
    }

    pub fn id(&self) -> SpaceId {
        self.id
    }
    pub fn store(&self) -> &Store {
        self.admission.store()
    }
    pub fn durable(&self) -> &SpacePositions {
        self.state.durable()
    }

    /// Uses the active writer for independent policy and grant changes.
    pub fn write_labels<T>(
        &mut self,
        write: impl FnOnce(&mut crate::labels::LabelWriteTx<'_, '_>) -> crate::labels::Result<T>,
    ) -> crate::labels::Result<T> {
        let mut labels = LabelStore::open(self.store())?;
        labels.write(self.admission.store_mut(), write)
    }

    /// Reserves an ingress after any recovered work, or returns the synced retry.
    pub fn admit(
        &mut self,
        principal: PrincipalId,
        target: EventTarget,
        retry: Option<Vec<u8>>,
        now: i64,
    ) -> Result<Admission> {
        self.admission.admit(principal, target, retry, now, now)
    }

    /// Publishes only the sequencer's post-sync report.
    pub fn submit(
        &mut self,
        events: Vec<QueuedEvent>,
        handler: &mut impl BatchHandler,
        options: BatchOptions<'_>,
    ) -> Result<BatchReport> {
        self.admission.commit_queued(events, |store, events| {
            Sequencer::resume(store, &mut self.state).submit(events, handler, options)
        })
    }

    /// Restores pending events in insertion order, including coalesced keys.
    pub fn pending(&self) -> Result<Vec<Handoff>> {
        let mut pending = Vec::new();
        const PENDING: &str = "SELECT ticket, destination, rule, row_key, depth,
            label, principal, instance, verb, owner, plan, held
            FROM rule_queue WHERE outcome IS NULL ORDER BY seq";
        self.store().db().scan(PENDING, [], |r| {
            let ticket: Ticket = rmp_serde::from_slice(&r.get::<_, Vec<u8>>(0)?)
                .map_err(|_| Error::Format("Invalid handoff ticket"))?;
            if ticket.source != self.id || ticket.batch > self.durable().batch {
                return Err(Error::Format("Invalid source position"));
            }
            pending.push(Handoff {
                ticket,
                destination: r.get(1)?,
                rule: r.get(2)?,
                key: r.get(3)?,
                depth: r.get(4)?,
                label: decode_label(&r.get::<_, Vec<u8>>(5)?)?,
                principal: r.get(6)?,
                target: EventTarget {
                    instance: r.get(7)?,
                    handler: r.get(8)?,
                    owning_row: r.get(9)?,
                },
                plan: r.get(10)?,
                held_until: r.get(11)?,
            });
            Ok(true)
        })?;
        Ok(pending)
    }

    /// Records the destination's durable outcome on the source.
    pub fn acknowledge(&mut self, ticket: Ticket, outcome: &EventOutcome) -> Result<()> {
        self.admission.store_mut().write(|w| {
            w.write_op(|db| {
                let count = db.execute(
                    "UPDATE rule_queue SET outcome=?, held=NULL WHERE ticket=? AND outcome IS NULL",
                    params![outcome.encode()?, encode(&ticket)?],
                )?;
                if count != 1 {
                    return Err(Error::Format("Missing pending handoff"));
                }
                Ok(())
            })
        })
    }

    /// Releases the destination replay key after the source has synced its receipt.
    pub fn release_receipt(
        &mut self,
        ticket: Ticket,
        principal: [u8; 32],
        target: &[u8],
    ) -> Result<()> {
        self.admission.store_mut().write(|writer| {
            writer.write_op(|db| {
                let key = ticket.retry_key();
                let floor = crate::log::meta(db, "history_floor")?;
                // Retention may already have run while the source was offline.
                db.execute(
                    "DELETE FROM events WHERE principal=? AND target=? AND retry_key=?
                     AND outcome IS NOT NULL AND batch<? AND NOT EXISTS
                     (SELECT 1 FROM retry_limits WHERE retry_limits.batch=events.batch)",
                    params![principal, target, &key, floor],
                )?;
                db.execute(
                    "UPDATE events SET retry_key=NULL WHERE principal=? AND target=?
                     AND retry_key=? AND outcome IS NOT NULL",
                    params![principal, target, &key],
                )?;
                Ok(())
            })
        })
    }

    /// Matches the full admission scope before retiring a recovered ticket.
    pub fn acknowledged(&self, destination: SpaceId, receipt: &Receipt) -> Result<bool> {
        let targets = self.store().db().query(
            "SELECT instance,verb,owner FROM rule_queue
             WHERE ticket=? AND destination=? AND principal=? AND outcome IS NOT NULL",
            params![encode(&receipt.ticket)?, destination, receipt.principal],
            |row| {
                Ok(EventTarget {
                    instance: row.get(0)?,
                    handler: row.get(1)?,
                    owning_row: row.get(2)?,
                })
            },
        )?;
        Ok(targets
            .first()
            .is_some_and(|t| t.encode() == receipt.target))
    }

    /// Finds destination receipts that can outlive a crash during acknowledgment.
    pub fn receipts(&self) -> Result<Vec<Receipt>> {
        self.store().db().query(
            "SELECT principal,target,retry_key FROM events WHERE outcome IS NOT NULL
             AND length(retry_key)=? AND substr(retry_key,1,?)=?",
            params![Ticket::KEY_LENGTH, Ticket::PREFIX.len(), Ticket::PREFIX],
            |row| {
                let bytes: [u8; Ticket::KEY_LENGTH] = row.get(2)?;
                let data = &bytes[Ticket::PREFIX.len()..];
                Ok(Receipt {
                    principal: row.get(0)?,
                    target: row.get(1)?,
                    ticket: Ticket {
                        source: data[..32].try_into().expect("source"),
                        generation: u64::from_be_bytes(
                            data[32..40].try_into().expect("generation"),
                        ),
                        batch: u64::from_be_bytes(data[40..48].try_into().expect("batch")),
                        ordinal: u32::from_be_bytes(data[48..52].try_into().expect("ordinal")),
                    },
                })
            },
        )
    }

    /// Registers a clock or demand edge once, independently of row batches.
    /// The upper half of the ordinal space is reserved for these internal inputs.
    pub fn activate(&mut self, h: &mut Handoff, edge: &str) -> Result<bool> {
        let marker = format!("rule_edge/{}/{edge}", h.rule);
        if !self
            .store()
            .db()
            .query("SELECT 1 FROM meta WHERE k=?", [&marker], |_| Ok(()))?
            .is_empty()
        {
            return Ok(false);
        }
        self.admission.store_mut().write(|writer| {
            h.ticket.ordinal = writer.write_op(|db| {
                let seq = db.query("SELECT coalesce(max(seq),0) FROM rule_queue", [], |r| {
                    r.get::<_, u32>(0)
                })?[0];
                if seq >= 1 << 31 {
                    return Err(Error::Format("Internal ordinal exhausted"));
                }
                db.execute("INSERT INTO meta VALUES (?,?)", params![marker, seq])?;
                Ok(u32::MAX - seq)
            })?;
            h.stage(writer)?;
            Ok(true)
        })
    }

    /// Returns the receipt recorded on the source after the target sync.
    pub fn outcome(&self, ticket: Ticket) -> Result<Option<EventOutcome>> {
        self.store()
            .db()
            .query(
                "SELECT outcome FROM rule_queue WHERE ticket=? AND outcome IS NOT NULL",
                [encode(&ticket)?],
                |r| r.get::<_, Vec<u8>>(0),
            )?
            .pop()
            .map(|bytes| Ok(EventOutcome::decode(&bytes)?))
            .transpose()
    }

    /// Keeps an over-budget entry pending across restarts.
    pub fn hold(&mut self, ticket: Ticket, until: u64) -> Result<()> {
        self.admission.store_mut().write(|w| {
            w.write_op(|db| {
                db.execute(
                    "UPDATE rule_queue SET held=? WHERE ticket=? AND outcome IS NULL",
                    params![until, encode(&ticket)?],
                )?;
                Ok(())
            })
        })
    }

    /// Loads the charge for a class in a single budget interval.
    pub fn usage(&self, rule: u32, label: &FactoredLabel, interval: u64) -> Result<Usage> {
        let bytes = self.store().db().query(
            "SELECT usage FROM rule_budget WHERE rule=? AND class=? AND interval=?",
            params![rule, encode_label(&label.class_shape())?, interval],
            |r| r.get::<_, Vec<u8>>(0),
        )?;
        match bytes.first() {
            None => Ok(Usage::default()),
            Some(b) => rmp_serde::from_slice(b).map_err(|_| Error::Format("Invalid rule budget")),
        }
    }

    /// Consumes the writer and releases its file lock.
    pub fn park(self) -> Result<()> {
        self.admission.into_store().park()
    }
}

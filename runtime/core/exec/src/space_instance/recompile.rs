//! Installs what the server compiled from the stored bundle of a plan that a
//! space runs (LIFE-90), and keeps what came of each try.

use commonfabric_core_ir::plan::{ExecutablePlan, LineageId, PlanHash};
use commonfabric_core_store::{
    binding::{self, Error},
    history::HOST,
    schema::Value,
};
use commonfabric_core_verify::upgrade::UpgradeRejection;

use super::{ReasonClass, admin::*, projection};
use crate::outbox::native::is_response_input;

/// The last try to compile the plan of each lineage again.
pub(super) const RECOMPILES: u32 = 11;
const INVALID: Error = Error::Format("Invalid recompile");

/// Whether `plan` has a form that the compiler no longer gives and that a space
/// serves only in part. Such a plan still runs. Name a form here if installed
/// patterns are to get the compiler's correction (LIFE-90) and most plans do not
/// have the form. `INSTALLED_FIXES` in the compiler covers every older plan.
pub fn outdated(plan: &ExecutablePlan) -> bool {
    // A page shows the default of this input and never the response. No event can
    // empty a field that is optional by its type only.
    plan.inputs
        .keys()
        .any(|&input| is_response_input(plan, input))
        || plan.wraps_stored_field()
}

/// What a server knows of compiling one installed plan again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Recompile {
    pub plan: PlanHash,
    /// Different source bundles can give the same executable.
    pub bundle: [u8; 32],
    /// Names the compiler and the rules of this try. A try under another name
    /// can end differently.
    pub build: String,
    /// How often a try was started under this name. It is counted before the
    /// compile, which can end the server.
    pub starts: u64,
    /// When the last try was started.
    pub time_ms: i64,
    /// Why the bundle gives no plan that the space takes, where another try
    /// under this name ends the same way.
    pub refused: Option<String>,
}

/// Why a space does not take the plan that its server compiled again.
#[derive(Debug)]
pub struct Declined {
    pub reason: String,
    /// The rest of the space decides this too, for example the plan at the
    /// other end of a binding. A later try can end differently.
    pub for_now: bool,
}

impl From<String> for Declined {
    fn from(reason: String) -> Self {
        Self {
            reason,
            for_now: false,
        }
    }
}

impl super::SpaceInstance {
    /// Returns the last try for the plan that `lineage` runs.
    pub fn recompile(&self, lineage: LineageId) -> binding::Result<Option<Recompile>> {
        let Some(row) = projection::get(self.store(), RECOMPILES, lineage.0)? else {
            return Ok(None);
        };
        let text = |field| match row.fields.get(&field) {
            Some(Value::Text(text)) => String::from_utf8(text.clone())
                .map(Some)
                .map_err(|_| INVALID),
            None => Ok(None),
            _ => Err(INVALID),
        };
        let Some(Value::Bytes(plan)) = row.fields.get(&1) else {
            return Err(INVALID);
        };
        let plan = PlanHash(plan.as_slice().try_into().map_err(|_| INVALID)?);
        let bundle = match row.fields.get(&6) {
            Some(Value::Bytes(bytes)) => bytes.as_slice().try_into().map_err(|_| INVALID)?,
            // A try without a bundle cannot establish a refusal of this source.
            None => return Ok(None),
            _ => return Err(INVALID),
        };
        let current = self.running(lineage);
        if current.map(|s| (s.plan_hash, s.bundle_id)) != Some((plan, Some(bundle))) {
            return Ok(None);
        }
        let (Some(&Value::Number(starts)), Some(&Value::Int(time_ms))) =
            (row.fields.get(&3), row.fields.get(&4))
        else {
            return Err(INVALID);
        };
        Ok(Some(Recompile {
            plan,
            bundle,
            build: text(2)?.ok_or(INVALID)?,
            starts,
            time_ms,
            refused: text(5)?,
        }))
    }

    /// The plan whose source this space's host compiled to get the running plan
    /// of `lineage`, or the running plan itself. A publisher's statement names
    /// that plan.
    pub fn compiled_from(&self, lineage: LineageId) -> Option<PlanHash> {
        let mut versions = self.admin.newest_first(lineage);
        let installed = versions.find(|saved| saved.actor != HOST)?;
        Some(installed.plan_hash)
    }

    /// Whether this space's host has replaced the plan of `running` before. The
    /// space has gone back to it since then.
    pub fn replaced_by_host(&self, running: &Saved) -> bool {
        self.replacements().any(|(old, new)| {
            new.actor == HOST && new.lineage == running.lineage && old == running.plan_hash
        })
    }

    /// Replaces the entry of `lineage`.
    pub fn record_recompile(
        &mut self,
        lineage: LineageId,
        entry: &Recompile,
    ) -> binding::Result<()> {
        let text = |text: &str| Value::Text(text.as_bytes().to_vec());
        let plan = Value::Bytes(entry.plan.0.to_vec());
        let mut row = projection::row(lineage.0, 0, plan);
        row.fields.insert(2, text(&entry.build));
        row.fields.insert(3, Value::Number(entry.starts));
        row.fields.insert(4, Value::Int(entry.time_ms));
        if let Some(reason) = &entry.refused {
            row.fields.insert(5, text(reason));
        }
        row.fields.insert(6, Value::Bytes(entry.bundle.to_vec()));
        let mut rows = projection::load(self.store(), RECOMPILES)?;
        rows.insert(lineage.0, row);
        self.store
            .write(|writer| projection::publish(writer, RECOMPILES, rows))
    }

    /// Installs the plan that this server compiled from the bundle that
    /// `running` was installed with. The host acts for no principal here, and
    /// the installation is evidence of no gesture (LIFE-90). The caller has
    /// checked that the compiler is a later one.
    ///
    /// An owner or the installed source can hold back a change under LIFE-91.
    /// LIFE-90 permits a looser label and a looser integrity floor
    /// here. The comparison refuses both, because `recompiled` in `compiled`
    /// stays empty. Before that can change, a value that a handler computed
    /// from a field has to follow the field's new label (LIFE-96).
    pub fn install_recompiled(
        &mut self,
        running: Saved,
        event: &[u8; 32],
        now_ms: i64,
        compiled: CompiledSave<'_>,
    ) -> Result<Result<Saved, Declined>, AdminError> {
        let saved = self.save_as(
            HOST,
            SaveRequest {
                client_event_id: event,
                expected_plan_hash: None,
                condition: SaveCondition::Revision(running.revision),
                check: false,
                branch: None,
                now_ms,
            },
            None,
            None,
            SaveAuthority {
                host: running.bundle_id,
                merger_provenance: None,
                merger: None,
                current: || true,
            },
            || Ok(compiled),
        );
        let saved = saved.map_err(|error| match error {
            AdminError::Store(Error::WalBudgetExceeded) => AdminError::Save(SaveRefusal::TooLarge),
            error => error,
        });
        match saved {
            Ok(SaveResult::Saved { saved, .. }) => Ok(Ok(saved)),
            Ok(_) => Err(INVALID.into()),
            Err(AdminError::Save(reason)) => Ok(Err(Declined {
                for_now: matches!(
                    reason,
                    SaveRefusal::TooLarge
                        | SaveRefusal::HeldBack {
                            by_owner: true,
                            by_source: false,
                            ..
                        }
                        | SaveRefusal::Upgrade(UpgradeRejection::ConsumerContractBroken(_))
                        | SaveRefusal::Created {
                            reason: CreatedRefusal::Upgrade(
                                UpgradeRejection::ConsumerContractBroken(_)
                            ) | CreatedRefusal::KeptList(_),
                            ..
                        }
                ),
                reason: format!("The upgrade is refused: {reason:?}"),
            })),
            Err(AdminError::Refused(reason)) => Ok(Err(Declined::from(match reason {
                ReasonClass::Unavailable => {
                    "The old plan cannot be compared with the new one".into()
                }
                _ => format!("The installation is refused: {reason:?}"),
            }))),
            Err(error) => Err(error),
        }
    }
}

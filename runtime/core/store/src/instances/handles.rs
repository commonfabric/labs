//! Stable input addresses and one-shot statement captures in the instance transaction.

use super::*;

/// The required contract belongs to the consumer's exact plan and input.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct InstanceSource {
    pub instance: [u8; 32],
    pub provider: [u8; 32],
    pub consumer: [u8; 32],
    pub input: u32,
    pub interface: u32,
    pub label: LabelClassId,
}

/// A bound handler and the row, issuer and authenticated session that authorized it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct VerbSource {
    pub target: InstanceSource,
    pub handle: [u8; 32],
    pub handler: u32,
    pub captured_input: u32,
    pub relation: u32,
    pub statement: [u8; 32],
    pub principal: String,
    pub session: Vec<u8>,
}

fn validate(
    db: &Database,
    child: Instance,
    input: InputId,
    target: &InstanceSource,
    base: Option<u64>,
) -> Result<()> {
    let invalid = Error::Format("Invalid instance binding");
    if target.consumer != child.plan.0
        || target.input != input.0
        || target.instance == *child.id.as_bytes()
    {
        return Err(invalid);
    }
    // Only historical checks may follow a provider past its deletion.
    if let Some(base) = base
        && let Some((provider, _)) =
            upgrade::retired_endpoint(db, Id::from_bytes(target.instance), base)?
    {
        return (provider.plan.0 == target.provider)
            .then_some(())
            .ok_or(invalid);
    }
    if db
        .query(
            "SELECT 1 FROM instances WHERE id=? AND plan=?",
            params![target.instance, target.provider],
            |_| Ok(()),
        )?
        .is_empty()
    {
        return Err(invalid);
    }
    Ok(())
}

pub(super) fn admit(db: &Database, child: Instance, input: InputId, source: &Source) -> Result<()> {
    match source {
        Source::Instance(target) => validate(db, child, input, target, None),
        Source::Verb(v) => {
            validate(db, child, input, &v.target, None)?;
            if child.owner.map(|id| *id.as_bytes()) != Some(v.statement)
                || v.session.is_empty()
                || v.principal.is_empty()
            {
                return Err(Error::Format("Invalid verb owner"));
            }
            db.execute(
                "INSERT INTO captured_verbs(handle,child,payload,published) VALUES(?,?,?,0)",
                params![v.handle, child.id.as_bytes(), encode(v)?],
            )?;
            Ok(())
        }
        _ => Ok(()),
    }
}

pub(super) fn authenticate(
    db: &Database,
    child: Instance,
    input: InputId,
    b: &Binding,
    base: Option<u64>,
) -> Result<()> {
    match &b.source {
        Source::Instance(t) => validate(db, child, input, t, base)?,
        Source::Verb(v) => {
            validate(db, child, input, &v.target, base)?;
            if child.owner.map(|id| *id.as_bytes()) != Some(v.statement)
                || v.session.is_empty()
                || v.principal.is_empty()
                || db
                    .query(
                        "SELECT 1 FROM captured_verbs WHERE handle=? AND child=? AND payload=?",
                        params![v.handle, child.id.as_bytes(), encode(v)?],
                        |_| Ok(()),
                    )?
                    .is_empty()
            {
                return Err(Error::Format("Unknown verb capture"));
            }
        }
        _ => {}
    }
    Ok(())
}

impl Snapshot<'_> {
    /// Resolves the stored edge and both installed endpoints in one snapshot.
    pub fn authenticated_bindings(&self, child: Instance) -> Result<BTreeMap<InputId, Binding>> {
        if self.instance(child.id)? != Some(child) {
            return Err(Error::Format("Stale consumer"));
        }
        let bindings = self.bindings(child.id)?;
        for (&input, b) in &bindings {
            authenticate(self.db(), child, input, b, None)?;
        }
        Ok(bindings)
    }
}

impl Writer<'_> {
    /// Claims a live capture in the transaction that publishes the statement.
    pub fn claim_verb(
        &self,
        child: Id,
        verb: &VerbSource,
        principal: &str,
        session: &[u8],
    ) -> Result<()> {
        self.write_op(|db|{
            if principal!=verb.principal || session!=verb.session{return Err(Error::Format("Wrong publishing session"))}
            let changed=db.execute("UPDATE captured_verbs SET published=1 WHERE handle=? AND child=? AND payload=? AND published=0
                AND EXISTS (SELECT 1 FROM instances WHERE id=child AND plan=? AND owner=?)
                AND EXISTS (SELECT 1 FROM instances WHERE id=? AND plan=?)",
                params![verb.handle,child.as_bytes(),encode(verb)?,verb.target.consumer,verb.statement,verb.target.instance,verb.target.provider])?;
            if changed!=1{return Err(Error::Format("Stale or consumed capture"))}
            Ok(())
        })
    }
}

/// A space-qualified address. The local reference column stores its digest.
/// This mapping carries no authority to open the target.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ExternalInstance {
    pub space: [u8; 32],
    pub instance: Id,
}

impl ExternalInstance {
    pub fn handle(&self) -> Id {
        let mut key = b"cf-row/external-instance/".to_vec();
        key.extend(self.space);
        key.extend(self.instance.as_bytes());
        Id::from_bytes(commonfabric_core_ir::bundle::content_hash(&key))
    }
}

impl Snapshot<'_> {
    pub fn external_instance(&self, handle: Id) -> Result<Option<ExternalInstance>> {
        let target = self
            .db()
            .query(
                "SELECT space,instance FROM external_instances WHERE handle=?",
                [handle.as_bytes()],
                |row| {
                    Ok(ExternalInstance {
                        space: row.get(0)?,
                        instance: Id::from_bytes(row.get(1)?),
                    })
                },
            )?
            .pop();
        if target.is_some_and(|t| t.handle() != handle) {
            return Err(Error::Format("Mismatched instance address"));
        }
        Ok(target)
    }

    pub fn external_instances(&self) -> Result<std::collections::BTreeMap<Id, ExternalInstance>> {
        let rows = self.db().query(
            "SELECT handle,space,instance FROM external_instances",
            [],
            |row| {
                let handle = Id::from_bytes(row.get(0)?);
                let target = ExternalInstance {
                    space: row.get(1)?,
                    instance: Id::from_bytes(row.get(2)?),
                };
                Ok((handle, target))
            },
        )?;
        let mut out = std::collections::BTreeMap::new();
        for (handle, target) in rows {
            if target.handle() != handle {
                return Err(Error::Format("Mismatched instance address"));
            }
            out.insert(handle, target);
        }
        Ok(out)
    }
}

impl Writer<'_> {
    pub fn bind_external_instance(&self, target: ExternalInstance) -> Result<()> {
        self.write_op(|db| {
            db.execute(
                "INSERT INTO external_instances VALUES(?,?,?) ON CONFLICT(handle) DO NOTHING",
                params![
                    target.handle().as_bytes(),
                    target.space,
                    target.instance.as_bytes()
                ],
            )?;
            Ok(())
        })
    }
}

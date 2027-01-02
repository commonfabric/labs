//! What a space governs because it has no label of its own (D38): its rows,
//! interfaces and outcomes. The server states that label for the space
//! itself. The provider joins it to everything it reads there.
//!
//! A caveat keeps its own clause, even on a write back to this space.
//! Each reader clause holds the kernel's `SpaceReader` fact for the person. It
//! names a reader who is among the clause's alternatives already, so it admits
//! nobody else. It tells what the space governs from a value whose own label
//! names the same people. Only the first may be written back into the space
//! with no label.

use commonfabric_core_kernel::Clause;

use super::*;

/// Marks `label`, which the server states for `space`, as the label of what
/// the space governs. `person` reads the space.
pub(super) fn governed(mut label: Label, space: Id, person: &MlDsa65Did) -> Label {
    for clause in &mut label.0.confidentiality {
        if matches!(clause.as_slice(), [Atom::Caveat { .. }]) {
            continue;
        }
        clause.push(Atom::SpaceReader {
            space,
            principal: person.to_string(),
        });
    }
    label
}

/// Whether `clause` is the clause of what `space` governs.
fn of_space(clause: &Clause, space: Id) -> bool {
    clause
        .iter()
        .any(|atom| matches!(atom, Atom::SpaceReader { space: s, .. } if *s == space))
}

/// The limits of `label` as an event states them. The mark of what a space
/// governs stays here: no message can hold it, and it admits nobody else.
pub fn stated(label: &Label) -> Vec<Clause> {
    let mut limits = label.0.confidentiality.clone();
    for clause in &mut limits {
        clause.retain(|atom| !matches!(atom, Atom::SpaceReader { .. }));
    }
    limits
}

/// The confidentiality that content with the label `label` still needs when it
/// is written into the space of `target`, which governs the rest.
pub fn floor(label: &Label, target: &Address) -> Result<Label> {
    let space = space_id(target)?;
    let mut floor = Label::default();
    // SPEC-PENDING https://github.com/commonfabric/specs/pull/166
    for clause in &label.0.confidentiality {
        if !of_space(clause, space) && !floor.0.confidentiality.contains(clause) {
            floor.0.confidentiality.push(clause.clone());
        }
    }
    Ok(floor)
}

/// IDENT-17 accepts a conjunction of user atoms. A clause that a space
/// governs is stated as the person, who is one of its readers. The server may
/// name the other readers, or withhold their names (CLIENT-89). Refuse other
/// ceilings the session cannot express, including a disjunction or an opaque
/// atom.
pub(super) fn reads(label: &Label) -> Result<Vec<MlDsa65Did>> {
    let mut bound = vec![];
    for clause in &label.0.confidentiality {
        let person = clause.iter().find_map(|atom| match atom {
            Atom::SpaceReader { principal, .. } => Some(principal),
            _ => None,
        });
        let readers = clause.iter().all(|atom| {
            matches!(
                atom,
                Atom::User(_) | Atom::SpaceReader { .. } | Atom::Redacted { .. }
            )
        });
        let user = match (person, clause.as_slice()) {
            (Some(person), _) if readers => person,
            (None, [Atom::User(person)]) => person,
            // The delegation bounds people. The model's ceiling and the
            // limits on the signed event still hold the source constraint.
            (None, [Atom::Caveat { .. }]) => continue,
            _ => return Err("The ceiling is not an engine read bound".into()),
        };
        bound.push(user.parse()?);
    }
    bound.sort();
    bound.dedup();
    Ok(bound)
}

/// Joins what the space governs to an outcome and to each handle it mints.
pub(super) fn govern(out: &mut ToolOutcome, governed: &Label) {
    if governed.is_public() {
        return;
    }
    let labels = out.referents.iter_mut().map(|r| &mut r.label);
    for label in labels.chain([&mut out.label]).flatten() {
        *label = views::join(label, governed);
    }
}

/// The space an address is in.
pub(super) fn space_id(address: &Address) -> Result<Id> {
    let space: MlDsa65Did = address.space().ok_or("Missing space")?.parse()?;
    Ok(space.digest())
}

impl Delegated {
    /// The label of what the target's space governs, as of now.
    pub async fn governed(&mut self) -> Result<Label> {
        let label = self.client.space_label(&self.target).await?;
        Ok(governed(
            label.into(),
            space_id(&self.target)?,
            &self.issuer,
        ))
    }
}

impl Settings {
    /// Opens a session that reads as the person, for a space that not everyone
    /// can read. It writes on a session of its own, whose bound is what
    /// content with the label `written` still needs in that space.
    /// RULING-PENDING(IDENT-26) That bound is the floor of what it writes.
    pub async fn connect_private(
        &self,
        written: &Label,
        journal_name: &str,
        target: &Address,
    ) -> Result<(Delegated, Label)> {
        let person = self.credentials(vec![])?.1.chain[0].issuer.clone();
        let mut session = self.open(vec![person.clone()], journal_name, 0).await?;
        session.target = target.clone();
        let governed = session.governed().await?;
        let bound = reads(&floor(written, target)?)?;
        if bound != [person] {
            let writer = self.writer(&session.client, bound).await?;
            session.client.submit_through(Some(writer))?;
        }
        Ok((session, governed))
    }

    /// Opens a session on the queue `target` within `ceiling`, or as the
    /// person where the space shows such a session nothing. Returns the label
    /// of what the space governs too.
    pub async fn connect_queue(
        &self,
        ceiling: &Label,
        journal_name: &str,
        target: &Address,
    ) -> Result<(Delegated, Label)> {
        let bound = reads(ceiling)?;
        let public = bound.is_empty();
        let person = [self.credentials(vec![])?.1.chain[0].issuer.clone()];
        let personal = bound == person;
        let mut session = self.open(bound, journal_name, 0).await?;
        session.target = target.clone();
        match session.client.describe_labeled(target).await {
            // Only what everyone can read is within a public bound.
            Ok(_) if public => return Ok((session, Label::default())),
            Ok(_) => {}
            Err(error) if not_found(&*error) => {}
            Err(error) => return Err(error),
        }
        if !public {
            let governed = session.governed().await?;
            if personal || governed.is_public() {
                return Ok((session, governed));
            }
        }
        drop(session);
        self.connect_private(ceiling, journal_name, target).await
    }

    /// A session on the socket of `client` that states `bound`.
    pub(super) async fn writer(&self, client: &Client, bound: Vec<MlDsa65Did>) -> Result<Client> {
        let (_, credentials, _) = self.credentials(bound)?;
        client.open_further_session(Arc::new(credentials)).await
    }
}

pub(super) fn not_found(error: &(dyn std::error::Error + 'static)) -> bool {
    error
        .downcast_ref::<client::Failure>()
        .is_some_and(|failure| failure.0["status"] == "not-found")
}

/// The label of what the space of `address` governs, as of now. A session
/// with a public bound is sent only what everyone can read.
pub(super) async fn label_of(
    client: &mut Client,
    bound: &[MlDsa65Did],
    address: &Address,
    person: &MlDsa65Did,
) -> Result<Label> {
    if bound.is_empty() {
        return Ok(Label::default());
    }
    let label = client.space_label(address).await?;
    Ok(governed(label.into(), space_id(address)?, person))
}

impl Engine {
    /// The label of what `reference` stands for.
    fn label(&self, reference: &Reference) -> Label {
        let label = reference.referent.label.as_ref().unwrap_or(&self.ceiling);
        match &reference.held {
            Some(held) => views::join(label, &held.label),
            None => label.clone(),
        }
    }

    /// The label of what is known of `call` before it asks the server: of the
    /// target the session opened on, and of what the call refers to.
    pub(super) fn known(&self, call: Call<'_>) -> Label {
        self.with_references(self.catalog.label.clone(), call.references)
    }

    /// A handle can carry limits of its own as well as those of its referent.
    pub(super) fn with_references(&self, label: Label, references: &[Reference]) -> Label {
        references.iter().fold(label, |all, reference| {
            views::join(&all, &self.label(reference))
        })
    }

    pub(super) async fn space_label(&mut self, address: &Address) -> Result<Label> {
        label_of(&mut self.client, &self.bound, address, &self.issuer).await
    }

    /// Notes what governs the outcome of a call about `instance`, and has the
    /// session bounded by the ceiling send it. Returns the label of the
    /// instance's existence.
    async fn govern_call(&mut self, instance: Option<&Address>, base: &Address) -> Result<Label> {
        self.client.submit_through(None)?;
        let governed = self.space_label(base).await?;
        let own = match instance {
            Some(instance) => catalog::description(&self.client.describe_labeled(instance).await?)?,
            None => Label::default(),
        };
        self.governed = views::join(&governed, &own);
        Ok(own)
    }

    /// Prepares a call of a verb of the target's space, about `instance` if
    /// there is one. Such a verb needs a bound that names the person, so the
    /// session bounded by the ceiling sends it (IDENT-17).
    pub(super) async fn aim_at_space(&mut self, instance: Option<Address>) -> Result<()> {
        let base = self.target.clone();
        self.govern_call(instance.as_ref(), &base).await?;
        Ok(())
    }

    /// Selects the session that sends a call to a verb of `instance`.
    ///
    /// A session's bound is the floor of what it writes (IDENT-26). Everything
    /// this conversation holds may come from this space alone and have no label
    /// there. Then so may what it writes, and a session with a public bound
    /// sends it. That session was sent no row and no instance, so it can pass
    /// none (CLIENT-18), and a call that passes one keeps the floor.
    pub(super) async fn aim(&mut self, call: Call<'_>, instance: &Address) -> Result<()> {
        let own = self.govern_call(Some(instance), instance).await?;
        if self.governed.is_public() {
            return Ok(());
        }
        let mut read = views::join(&call.context.conversation, &own);
        for reference in call.references {
            read = views::join(&read, &self.label(reference));
            // A held value is no reference to a row. Of the others, only the
            // one that names the called instance is no argument.
            let target = call.tool.as_str() == "fabric_call" && reference.pointer == "/instance";
            if reference.held.is_none() && !target {
                return Ok(());
            }
        }
        if !floor(&read, instance)?.0.confidentiality.is_empty() {
            return Ok(());
        }
        let writer = match self.writer.take() {
            Some(writer) if writer.is_connected() => writer,
            _ => self.settings.writer(&self.client, vec![]).await?,
        };
        self.client.submit_through(Some(writer.clone()))?;
        self.writer = Some(writer);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{key, people, row};

    #[test]
    fn t_ident_17_a_bound_states_only_clauses_of_people() {
        let person = commonfabric_core_identity::SigningKey::from_seed(&[1; 32])
            .did()
            .clone();
        let reader = Atom::SpaceReader {
            space: [7; 32],
            principal: person.to_string(),
        };
        let bound = |clause: Vec<Atom>| {
            let mut label = Label::default();
            label.0.confidentiality.push(clause);
            reads(&label)
        };
        let user = |name: &str| Atom::User(name.into());
        let withheld = Atom::Redacted { digest: [5; 32] };
        for other in [user("did:ben"), withheld.clone()] {
            let stated = bound(vec![other, reader.clone()]).unwrap();
            assert_eq!(stated, std::slice::from_ref(&person));
        }
        assert!(bound(vec![user("did:ben"), withheld]).is_err());
        let opaque = Atom::Service("bakery".into());
        assert!(bound(vec![opaque, reader]).is_err());
        assert!(bound(vec![user("did:ada"), user("did:ben")]).is_err());
    }

    #[test]
    fn a_caveat_is_never_a_choice_of_readers_or_removed_at_its_own_space() {
        let person = key(1).did().clone();
        let here = row(10, 3);
        let mut source = Label::default();
        source.0.confidentiality.push(vec![Atom::Caveat {
            kind: commonfabric_core_kernel::PROMPT_RISK.into(),
            source: [42; 32],
        }]);
        let label = governed(source.clone(), space_id(&here).unwrap(), &person);
        assert_eq!(stated(&label), source.0.confidentiality);
        assert_eq!(floor(&label, &here).unwrap(), source);
        let ceiling = label.join(&people(&[person.as_ref()]));
        assert_eq!(reads(&ceiling).unwrap(), [person]);
    }

    #[test]
    fn t_ident_26_only_what_the_space_governs_needs_no_floor_there() {
        let person = key(1).did().clone();
        let (here, elsewhere) = (row(10, 3), row(11, 3));
        // The server need not name the person among the readers.
        let own = governed(people(&["did:ben"]), space_id(&here).unwrap(), &person);
        assert_eq!(reads(&own).unwrap(), std::slice::from_ref(&person));
        assert!(floor(&own, &here).unwrap().is_public());
        assert_eq!(floor(&own, &elsewhere).unwrap(), own);
        // An event names the readers, without the mark that no message can hold.
        assert_eq!(stated(&own), people(&["did:ben"]).0.confidentiality);

        // The same readers stated by a value keep their clause, once.
        let mut read = own.clone();
        let stated = people(&["did:ben"]);
        for _ in 0..2 {
            let clauses = stated.0.confidentiality.clone();
            read.0.confidentiality.extend(clauses);
        }
        assert_eq!(floor(&read, &here).unwrap(), stated);
    }

    #[test]
    fn what_governs_an_outcome_governs_the_handles_it_mints() {
        let own = governed(people(&["did:ben"]), [7; 32], key(1).did());
        let mut out = events::plain(Disposition::Ok, &Label::default());
        for label in [Some(Label::default()), None] {
            out.referents.push(Referent {
                space: None,
                identity: row(10, 3).to_string(),
                kind: "instance".into(),
                shape: "instance".into(),
                label,
            });
        }
        let before = out.clone();
        govern(&mut out, &Label::default());
        assert_eq!(out, before);
        govern(&mut out, &own);
        let joined = views::join(&Label::default(), &own);
        assert_eq!(out.label.as_ref(), Some(&joined));
        assert_eq!(out.referents[0].label.as_ref(), Some(&joined));
        // A handle without a label of its own stays under the ceiling.
        assert_eq!(out.referents[1].label, None);
    }

    #[test]
    fn only_the_answer_not_found_hides_an_instance() {
        let status = |status: &str| client::Failure(json!({"status":status}));
        assert!(not_found(&status("not-found")));
        assert!(!not_found(&status("refused")));
        assert!(!not_found(&ClientError::Timeout));
    }
}

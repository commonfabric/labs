//! What a program needs to repeat a pattern test on a server: the installed
//! space, the people in it, and the values that the steps of the test name.

use super::*;
use commonfabric_core_abi::space::{CreateResult, Genesis};
use commonfabric_core_exec::Reference;
use commonfabric_core_identity::{SigningKey, derive_child_seed};
use commonfabric_core_ir::identity::{Id, SiteId};
use commonfabric_core_server::directory::{CreationPolicy, Directory, sharded_path};
use commonfabric_core_store::events::PrincipalId;
use std::collections::BTreeSet;

/// The role of an element that states none. `interactive` says whether a chip
/// can be pressed.
pub fn role_of(tag: &str, interactive: bool) -> &'static str {
    controls::default_role(tag, interactive)
}

/// The key of a test's space.
fn space_key(seed: &[u8; 32]) -> SigningKey {
    SigningKey::from_seed(&derive_child_seed(seed, "space"))
}

fn owner(test: &Test, seed: &[u8; 32]) -> Result<SigningKey> {
    let mut principals = test.principals.iter();
    let owner = principals.find(|(_, role)| *role == Role::Owner);
    let (name, _) = owner.ok_or("missing owner")?;
    Ok(SigningKey::from_seed(&derive_child_seed(seed, name)))
}

/// Creates an empty space for each test in a folder that no server uses yet.
pub fn create_spaces(spaces: &Path, tests: &[(&Test, [u8; 32])]) -> Result<()> {
    let mut requests = vec![];
    let mut policy = CreationPolicy::default();
    for (test, seed) in tests {
        let (key, owner) = (space_key(seed), owner(test, seed)?);
        let owner = owner.did();
        let mut genesis = Genesis {
            space_id: key.did().digest(),
            first_owner: owner.digest(),
            root: None,
            created_at_ms: START as u64,
            space_key: vec![],
            signature: vec![],
        };
        genesis.sign(&key).map_err(debug)?;
        policy.creators.insert(owner.to_string(), 1);
        requests.push((PrincipalId(owner.digest()), genesis));
    }
    let directory = Directory::open(spaces, policy).map_err(debug)?;
    let create = |(owner, genesis): &(PrincipalId, Genesis)| match directory
        .create(*owner, genesis)
        .map_err(debug)?
    {
        CreateResult::Created { .. } => Ok(()),
        other => Err(format!("no new space: {other:?}")),
    };
    // Creation waits for the disk most of the time.
    std::thread::scope(|scope| {
        let parts = requests.chunks(requests.len().div_ceil(16).max(1));
        let started: Vec<_> = parts
            .map(|part| scope.spawn(move || part.iter().try_for_each(create)))
            .collect();
        let mut finished = started.into_iter().map(|part| part.join());
        finished.try_for_each(|part| part.map_err(|_| "creation stopped")?)
    })
}

/// A test in its own space. The steps that it has run decide what the
/// expressions of later steps mean.
pub struct Fixture<'a> {
    twin: Runner<'a>,
    /// The identifier on the server of each row and instance that a step
    /// created here.
    created: Map<Id, Id>,
}

impl<'a> Fixture<'a> {
    /// Installs a test in its space, which no server uses yet. The result
    /// identifies the store of the space.
    pub fn install(
        plan: &TestPlan,
        test: &Test,
        seed: [u8; 32],
        spaces: &Path,
    ) -> Result<[u8; 32]> {
        let space_id = space_key(&seed).did().digest();
        let path = sharded_path(&spaces.join("data"), space_id).join("space.sqlite");
        let origin = setup::Origin::Created {
            space_id,
            path: &path,
        };
        setup::store_id(&setup::open(plan, test, seed, origin)?.store)
    }

    /// Opens a copy in memory of an installed test, with the same people and
    /// instances.
    pub fn open(
        plan: &'a TestPlan,
        test: &Test,
        seed: [u8; 32],
        store_id: [u8; 32],
    ) -> Result<Self> {
        let origin = setup::Origin::New {
            space_id: space_key(&seed).did().digest(),
            store_id,
            path: None,
        };
        let twin = setup::open(plan, test, seed, origin)?;
        let created = Map::new();
        Ok(Self { twin, created })
    }

    pub fn space(&self) -> [u8; 32] {
        self.twin.space_id
    }

    /// The key of the person in a session.
    pub fn signer(&self, session: usize) -> &SigningKey {
        &self.twin.actors[self.twin.session_principals[session]].key
    }

    /// An instance and the view that shows it in a browser.
    pub fn page(&self, instance: usize) -> Option<([u8; 32], ViewId)> {
        let view = self.twin.presentation(instance)?;
        Some((self.twin.instances[instance].id, view))
    }

    /// Runs a step here too. `allocations` lists what the step created on the
    /// server, as its answer does.
    pub fn step(&mut self, action: &Action, allocations: &[u8]) -> Result<()> {
        self.twin.created.clear();
        let result = self.twin.step(action);
        let (entries, _) = allocations.get(4..).unwrap_or_default().as_chunks::<72>();
        for entry in entries {
            let part = |at: usize| entry[at..at + 32].try_into().expect("32 bytes");
            let ordinal = entry[32..40].try_into().expect("8 bytes");
            let place = (SiteId(part(0)), u64::from_le_bytes(ordinal));
            if let Some(&here) = self.twin.created.get(&place) {
                self.created.insert(here, Id::from_bytes(part(40)));
            }
        }
        result
    }

    pub fn value(&mut self, session: usize, value: &Expr) -> Result<Json> {
        self.twin.eval(session, value, &mut vec![])
    }

    /// Encodes the message with which a session calls a verb.
    fn verb(&self, target: &Export) -> Result<(VerbId, &ExportVerb)> {
        let plan = self.twin.instances[target.instance].plan.verified();
        let mut verbs = plan.executable().interface.verbs.iter();
        let (number, verb) = verbs
            .find(|(_, verb)| text(&verb.name.current) == target.name)
            .ok_or("missing verb")?;
        Ok((*number, verb))
    }

    /// Whether the number of a verb is also that of a handler.
    pub fn is_handler(&self, target: &Export) -> Result<bool> {
        let (number, _) = self.verb(target)?;
        let plan = self.twin.instances[target.instance].plan.verified();
        Ok(plan.handlers.contains_key(&HandlerId(number.0)))
    }

    /// The DID of the space.
    pub fn address(&self) -> String {
        space_key(&self.twin.seed).did().to_string()
    }

    /// Encodes the call of a verb as the message of a session. Also returns
    /// the rows and instances that the message names.
    pub fn call(
        &mut self,
        session: usize,
        target: &Export,
        event: &Expr,
        id: Vec<u8>,
        now_ms: f64,
    ) -> Result<(Vec<u8>, BTreeSet<[u8; 32]>)> {
        let instance = &self.twin.instances[target.instance];
        let plan = instance.plan.clone();
        let (instance, plan) = (instance.id, plan.verified());
        let (number, verb) = self.verb(target)?;
        let row = verb.argument_row_type;
        let mut arguments = self.twin.event(session, target, row, event)?;
        rename(&mut arguments, &self.created);
        let Value::Record(arguments) = &*arguments.value else {
            return Err("expected an event record".into());
        };
        let mut names = BTreeSet::from([instance]);
        for argument in arguments.values() {
            add_names(argument, &mut names);
        }
        let event = client::Event {
            subscription: 0,
            id,
            space: self.twin.space_id.to_vec(),
            instance: instance.to_vec(),
            plan: plan.hash(),
            // A call names the verb in the place of a handler.
            handler: HandlerId(number.0),
            target: None,
            causes: Default::default(),
            session_values: Default::default(),
            created_at: now_ms,
            owning_row: None,
            provenance: Default::default(),
            arguments: arguments.clone(),
            dependencies: vec![],
        };
        let event = commonfabric_core_abi::Core::encode_event(&event);
        Ok((event.ok_or("event encoding failed")?, names))
    }
}

/// Puts the server's identifiers in the place of those that steps created here.
fn rename(value: &mut Datum, created: &Map<Id, Id>) {
    match std::rc::Rc::make_mut(&mut value.value) {
        Value::Reference(Reference::Handle(id)) => {
            *id = *created.get(id).unwrap_or(id);
        }
        Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) => {
            row.id = *created.get(&row.id).unwrap_or(&row.id);
        }
        Value::Record(fields) => fields.values_mut().for_each(|value| rename(value, created)),
        Value::Array(items) => items.iter_mut().for_each(|value| rename(value, created)),
        Value::Some(value) | Value::Union { payload: value, .. } => rename(value, created),
        _ => {}
    }
}

fn add_names(value: &Datum, names: &mut BTreeSet<[u8; 32]>) {
    match &*value.value {
        Value::Reference(Reference::Handle(id)) => {
            names.insert(*id.as_bytes());
        }
        Value::Reference(Reference::Row(row) | Reference::Field { row, .. }) => {
            names.insert(*row.id.as_bytes());
        }
        _ => value.children().for_each(|value| add_names(value, names)),
    }
}

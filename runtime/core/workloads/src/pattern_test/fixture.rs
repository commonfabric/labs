//! What a program needs to repeat a pattern test on a server: the installed
//! space, the people in it, and the values that the steps of the test name.

use super::*;
use commonfabric_core_abi::space::{CreateResult, Genesis};
use commonfabric_core_identity::{SigningKey, derive_child_seed};
use commonfabric_core_server::directory::{CreationPolicy, Directory, sharded_path};
use commonfabric_core_store::events::PrincipalId;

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
pub struct Fixture<'a>(Runner<'a>);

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
        setup::open(plan, test, seed, origin).map(Self)
    }

    pub fn space(&self) -> [u8; 32] {
        self.0.space_id
    }

    /// The key of the person in a session.
    pub fn signer(&self, session: usize) -> &SigningKey {
        &self.0.actors[self.0.session_principals[session]].key
    }

    /// An instance and the view that shows it in a browser.
    pub fn page(&self, instance: usize) -> Option<([u8; 32], ViewId)> {
        let view = self.0.presentation(instance)?;
        Some((self.0.instances[instance].id, view))
    }

    /// The name of an input in the pattern of an instance.
    pub fn input(&self, instance: usize, id: InputId) -> Option<&str> {
        let source = self.0.instances[instance].source;
        let names = source.names[&ScopeName::Export].iter();
        let mut inputs = names.filter(|(name, _)| name.starts_with("input:"));
        let (name, _) = inputs.find(|(_, found)| **found == id.0)?;
        name.rsplit('.').next()
    }

    pub fn step(&mut self, action: &Action) -> Result<()> {
        self.0.step(action)
    }

    pub fn value(&mut self, session: usize, value: &Expr) -> Result<Json> {
        self.0.eval(session, value, &mut vec![])
    }

    /// Encodes the message with which a session calls a verb.
    fn verb(&self, target: &Export) -> Result<(VerbId, &ExportVerb)> {
        let plan = self.0.instances[target.instance].plan.verified();
        let mut verbs = plan.executable().interface.verbs.iter();
        let (number, verb) = verbs
            .find(|(_, verb)| text(&verb.name.current) == target.name)
            .ok_or("missing verb")?;
        Ok((*number, verb))
    }

    /// Whether the number of a verb is also that of a handler.
    pub fn is_handler(&self, target: &Export) -> Result<bool> {
        let (number, _) = self.verb(target)?;
        let plan = self.0.instances[target.instance].plan.verified();
        Ok(plan.handlers.contains_key(&HandlerId(number.0)))
    }

    /// Encodes the call of a verb as the message of a session.
    pub fn call(
        &mut self,
        session: usize,
        target: &Export,
        event: &Expr,
        id: Vec<u8>,
        now_ms: f64,
    ) -> Result<Vec<u8>> {
        let instance = &self.0.instances[target.instance];
        let plan = instance.plan.clone();
        let (instance, plan) = (instance.id, plan.verified());
        let mut verbs = plan.interface.verbs.iter();
        let (number, verb) = verbs
            .find(|(_, verb)| text(&verb.name.current) == target.name)
            .ok_or("missing verb")?;
        let arguments = self
            .0
            .event(session, target, verb.argument_row_type, event)?;
        let Value::Record(arguments) = &*arguments.value else {
            return Err("expected an event record".into());
        };
        commonfabric_core_abi::Core::encode_event(&client::Event {
            subscription: 0,
            id,
            space: self.0.space_id.to_vec(),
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
        })
        .ok_or_else(|| "event encoding failed".into())
    }
}

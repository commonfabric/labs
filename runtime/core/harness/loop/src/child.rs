//! Child runs: the one turn of a session of its own, started by a
//! `delegate` call (AGENT-39 to AGENT-43, AGENT-55).

use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
};

use harness_records::{
    Boundary, CallId, Class, Decision, DelegateInput, Disposition, EffectClass, EnforcementMode,
    EventBody, Failure, HandleSource, Limits, Listed, LoopClass, ModelView, Mount, ParentRef,
    Profile, ProfileChoice, ProfileName, ProfileOwed, PromptPart, PromptRole, RunOutcome,
    SessionId, SnapshotProfile, Span, Subject, ToolDescriptor, ToolOutcome, Verdict,
    event::{ChildCompleted, ChildStarted, Exceeding},
    run::ChildRecord,
};
use harness_store::digest_bytes;

use crate::{
    calls::{Head, Performed, Prepared, Shown, unknown_effect},
    failure::{self, Step, Stop},
    handles::Handles,
    labels,
    provider::Reference,
    run::{Grant, Run, last_report, terminal},
    schema_check,
    session::{Draft, OpenRequest, TurnStart, digests, enforcing},
    signal::Canceled,
};

const NO_SUCH_PROFILE: &str = "This session's profile names no child profile of that name.";
const NOT_WITHIN: &str = "The child's profile is not within the bounds of this session.";
const NOT_STARTED: &str = "The child run could not be started.";
const TOO_LARGE: &str = "What the child run returned is larger than its bound.";
const NO_MATCH: &str = "What the child run returned does not match the schema of its return.";

/// A child run that a `delegate` call has passed its checks to start or resume.
pub(crate) struct ChildPlan {
    pub(crate) session: SessionId,
    pub(crate) profile: ProfileName,
    /// The widest effect class the child's profile grants, which is the
    /// class of the `delegate` call (AGENT-55).
    pub(crate) class: EffectClass,
    /// The child's session, assembled and not yet stored. `None` where the
    /// store holds the session already, from before a resume.
    pub(crate) draft: Option<Draft>,
    /// The profile a child the store holds is restored with, where the
    /// child was opened from one of the profiles its parent's session was
    /// opened with (RUN-13).
    inline: Option<Profile>,
    inherited: harness_records::WriteLabel,
    goal: String,
    /// The handles the child is to hold, each with the parent's token and
    /// whether a mediator stated it rather than the parent holding it.
    handles: Vec<(String, Reference, bool)>,
    /// For a child a provider asked for, its prompt with the labels the
    /// provider stated, in place of the goal (AGENT-57).
    parts: Option<Vec<(String, harness_records::Label)>>,
    /// Atoms the child's ceiling lists from its start (AGENT-60).
    ceiling: Vec<commonfabric_core_kernel::Atom>,
    /// Why the child may read beyond its parent's ceiling, as its asker
    /// states.
    exceeding: Option<Exceeding>,
}

/// What a child is started with, from a `delegate` call or from a provider's
/// request.
pub(crate) struct Spec {
    pub(crate) profile: ProfileName,
    pub(crate) session: SessionId,
    pub(crate) goal: String,
    pub(crate) parts: Option<Vec<(String, harness_records::Label)>>,
    pub(crate) schema: Option<serde_json::Value>,
    pub(crate) ceiling: Vec<commonfabric_core_kernel::Atom>,
    pub(crate) exceeding: Option<Exceeding>,
    /// The references the child holds, each with the parent's handle and
    /// whether a mediator stated it rather than the parent holding it.
    pub(crate) handles: Vec<(String, Reference, bool)>,
}

/// The widest effect class among `tools`, by the order of the classes. A
/// tool whose class depends on its input counts as the widest (AGENT-55).
fn widest<'a>(tools: impl Iterator<Item = &'a ToolDescriptor>) -> EffectClass {
    tools
        .map(|tool| tool.effect.widest())
        .max()
        .unwrap_or(EffectClass::Read)
}

/// The place of an enforcement mode in the order from the one that enforces
/// nothing to the strictest (AGENT-33). A child's mode is not before its
/// parent's (AGENT-39).
fn rank(mode: EnforcementMode) -> u8 {
    match mode {
        EnforcementMode::Disabled => 0,
        EnforcementMode::Observe => 1,
        EnforcementMode::EnforceExplicit => 2,
        EnforcementMode::EnforceStrict => 3,
    }
}

/// Whether the child keeps the parent's write and confidentiality bounds.
fn preserves(child: &Mount, held: &Mount) -> bool {
    (held.writable || !child.writable)
        && held.label.as_ref().is_none_or(|label| {
            labels::within(label, child.label.as_ref().unwrap_or(&Default::default()))
        })
}

/// Checks both the authority at each child root and every more restrictive
/// subtree it would expose through that root (AGENT-39).
fn mounts_within(child: &[Mount], parent: &[Mount]) -> bool {
    child.iter().all(|mount| {
        let Some(closest) = parent
            .iter()
            .filter(|held| inside(&mount.source, &held.source))
            .max_by_key(|held| Path::new(&held.source).components().count())
        else {
            return false;
        };
        parent.iter().all(|held| {
            let source = Path::new(&held.source);
            if source == Path::new(&closest.source) {
                return preserves(mount, held);
            }
            let Ok(rest) = source.strip_prefix(&mount.source) else {
                return true;
            };
            if preserves(mount, held) {
                return true;
            }
            // A second target elsewhere leaves the outer view unguarded.
            let target = Path::new(&mount.target).join(rest);
            child.iter().any(|nested| {
                Path::new(&nested.source) == source
                    && Path::new(&nested.target) == target
                    && preserves(nested, held)
            })
        })
    })
}

/// The first field at which the child exceeds the parent's bounds (AGENT-39).
fn wider(
    child: &SnapshotProfile,
    parent: &SnapshotProfile,
    providers: &dyn crate::Providers,
) -> Option<&'static str> {
    // Every member of the limits is named here, so that a member added to
    // them is compared too, or the build fails.
    let Limits {
        model_requests,
        tool_calls,
        elapsed_ms,
        output_bytes,
        model_attempts,
        context_tokens,
        cost,
    } = &child.limits;
    let bound = &parent.limits;
    let counted = [
        (
            "limits.model_requests",
            *model_requests,
            bound.model_requests,
        ),
        ("limits.tool_calls", *tool_calls, bound.tool_calls),
        ("limits.elapsed_ms", *elapsed_ms, bound.elapsed_ms),
        ("limits.output_bytes", *output_bytes, bound.output_bytes),
        (
            "limits.model_attempts",
            u64::from(model_attempts.get()),
            u64::from(bound.model_attempts.get()),
        ),
    ];
    if let Some((field, ..)) = counted.iter().find(|(_, limit, bound)| limit > bound) {
        return Some(field);
    }
    // A limit the parent states and the child does not is wider: the child
    // would run without it.
    if bound
        .context_tokens
        .is_some_and(|bound| context_tokens.is_none_or(|limit| limit > bound))
    {
        return Some("limits.context_tokens");
    }
    if bound.cost.as_ref().is_some_and(|bound| {
        cost.as_ref()
            .is_none_or(|limit| limit.currency != bound.currency || limit.amount > bound.amount)
    }) {
        return Some("limits.cost");
    }
    if !mounts_within(&child.mounts, &parent.mounts) {
        return Some("mounts");
    }
    if rank(child.enforcement) < rank(parent.enforcement) {
        return Some("enforcement");
    }
    providers
        .validate_child(parent, child)
        .err()
        .map(|_| "providers")
}

/// The directory on the host that `directory`, a path of the sandbox,
/// resolves to: the source of the mount it is in, with the rest of the path.
/// A profile with no mount has no sandbox to resolve in, and its working
/// directory is the host's.
pub fn workspace(mounts: &[Mount], directory: &str) -> String {
    mounts
        .iter()
        .filter_map(|mount| {
            let rest = Path::new(directory).strip_prefix(&mount.target).ok()?;
            Some((mount.target.len(), Path::new(&mount.source).join(rest)))
        })
        .max_by_key(|(length, _)| *length)
        .map_or_else(
            || directory.to_owned(),
            // Joining an empty rest adds a separator to the end.
            |(_, path)| {
                path.components()
                    .collect::<PathBuf>()
                    .to_string_lossy()
                    .into_owned()
            },
        )
}

/// Whether `path` is `root` or below it, read as it is written. A path
/// with a `..` component is outside every root (RUN-14): `/data/../etc`
/// begins with `/data` and names what is outside it.
fn inside(path: &str, root: &str) -> bool {
    let path = Path::new(path);
    !path
        .components()
        .any(|component| component == Component::ParentDir)
        && path.starts_with(root)
}

/// Whether a profile's working directory is inside its own mounts. A
/// profile with no mount has no root to be outside of (RUN-14, AH-CONT-6).
fn inside_mounts<S>(profile: &Profile<S>) -> bool {
    profile.mounts.is_empty()
        || profile
            .mounts
            .iter()
            .any(|mount| inside(&profile.working_directory, &mount.target))
}

/// Checks a profile that a session is opened from, and every child profile
/// it names and those name in turn: each working directory is inside its
/// profile's mounts, and no child profile is wider than the profile that
/// names it (AGENT-39, RUN-14). `resolve` gives the child profile of a
/// name: one the session is opened with, or else the configuration's. A
/// name it gives none for refuses the session (RUN-13). The refusal names
/// the field at fault.
pub(crate) fn check_profiles(
    resolve: &dyn Fn(&ProfileName) -> Option<Profile>,
    profile: &Profile,
    providers: &dyn crate::Providers,
) -> Result<(), Failure> {
    let validate = |profile: &Profile, prefix: &str| {
        for (index, entry) in profile.providers.iter().enumerate() {
            if let Err(fault) = providers.validate(entry) {
                return Err(Failure {
                    field: Some(format!("{prefix}providers.{index}").into()),
                    ..fault.into()
                });
            }
        }
        Ok(())
    };
    validate(profile, "")?;
    if !inside_mounts(profile) {
        return Err(failure::configuration_at(
            "working_directory",
            "The profile's working directory is outside its mounts.",
        ));
    }
    let mut seen = BTreeSet::new();
    let mut next = Vec::new();
    check_children(resolve, providers, profile, &mut seen, &mut next)?;
    while let Some((name, parent)) = next.pop() {
        validate(&parent, &format!("child_profiles.{name}."))?;
        check_children(resolve, providers, &parent, &mut seen, &mut next)?;
    }
    Ok(())
}

/// Checks the child profiles `parent` names against it, and adds to `next`
/// each that `seen` does not hold.
fn check_children(
    resolve: &dyn Fn(&ProfileName) -> Option<Profile>,
    providers: &dyn crate::Providers,
    parent: &Profile,
    seen: &mut BTreeSet<ProfileName>,
    next: &mut Vec<(ProfileName, Profile)>,
) -> Result<(), Failure> {
    if parent.child_profiles.is_empty() {
        return Ok(());
    }
    let snapshot = digests(parent);
    for name in &parent.child_profiles {
        let Some(child) = resolve(name) else {
            return Err(failure::configuration_at(
                format!("child_profiles.{name}"),
                format!(
                    "The profile names the child profile `{name}`, which neither the session nor \
                     the configuration holds."
                ),
            ));
        };
        if let Some(field) = wider(&digests(&child), &snapshot, providers) {
            return Err(failure::configuration_at(
                format!("child_profiles.{name}.{field}"),
                format!("The child profile `{name}` is wider than the profile that names it."),
            ));
        }
        if !inside_mounts(&child) {
            return Err(failure::configuration_at(
                format!("child_profiles.{name}.working_directory"),
                format!("The child profile `{name}` has its working directory outside its mounts."),
            ));
        }
        if seen.insert(name.clone()) {
            next.push((name.clone(), child));
        }
    }
    Ok(())
}

impl Run {
    /// Checks a `delegate` call against the parent's bounds and assembles
    /// the child's session, without storing or starting it. The error is the
    /// outcome of a call that starts no child (AGENT-39, AGENT-40,
    /// AGENT-55).
    pub(crate) async fn plan_child(
        &mut self,
        head: &Head,
        prepared: &mut Prepared,
        tokens: &[String],
    ) -> Step<Result<ChildPlan, Shown>> {
        let Ok(input) = serde_json::from_value::<DelegateInput>(prepared.call.input.clone()) else {
            return Err(Stop::Fail(failure::corrupt(
                "an input that matches the schema of `delegate` does not parse",
            )));
        };
        let spec = Spec {
            profile: input.profile,
            session: child_session(&prepared.call.call),
            goal: input.goal,
            parts: None,
            schema: None,
            ceiling: Vec::new(),
            exceeding: None,
            handles: tokens
                .iter()
                .cloned()
                .zip(prepared.references.iter().cloned())
                .map(|(token, reference)| (token, reference, false))
                .collect(),
        };
        self.plan_spec(head, prepared, spec).await
    }

    /// Checks a child against the parent's bounds and assembles its session,
    /// as [`Run::plan_child`] does, for a `delegate` call or for a provider's
    /// request (AGENT-57).
    pub(crate) async fn plan_spec(
        &mut self,
        head: &Head,
        prepared: &mut Prepared,
        spec: Spec,
    ) -> Step<Result<ChildPlan, Shown>> {
        let input = &spec;
        let parent = self.live.profile().clone();
        if !parent.child_profiles.contains(&input.profile) {
            return Ok(Err(Shown::failed(
                Class::not_found(),
                true,
                NO_SUCH_PROFILE,
            )));
        }
        let call = &prepared.call.call;
        let session = spec.session.clone();
        let store = self.h.setup().store.clone();
        let stored = store.session(&session)?;
        // The child's profile is one the session was opened with, which the
        // snapshot holds, or else the configuration's (RUN-13).
        let mut resolved = self.h.child_profile(&self.live, &input.profile);
        // A child that owes a schema of its asker's choosing is opened from
        // its profile with that schema as what it owes.
        if let (Some(schema), Some((profile, inline))) = (&spec.schema, &mut resolved) {
            profile.owes = vec![ProfileOwed::Result {
                schema: schema.clone(),
            }];
            *inline = true;
        }
        let child: SnapshotProfile = match (&stored, &resolved) {
            (Some(stored), _) => stored.snapshot.profile.clone(),
            (None, Some((profile, _))) => digests(profile),
            (None, None) => {
                return Ok(Err(Shown::failed(
                    Class::not_found(),
                    true,
                    NO_SUCH_PROFILE,
                )));
            }
        };

        // The child's ceiling lists what its asker listed for it, and the
        // parent's what the parent's mediators listed (AGENT-60). What it
        // lists of a page's caveats answers to its observation policy, which
        // may admit more than its parent's (CFC §13.13.19.4). A child that
        // can only return what it read, to a rule that releases it, may read
        // the person's clauses beside, where its asker says so: what it
        // returns reaches the parent only through that rule. The person a
        // reason names is the subject of a direct command the provider was
        // given, for no one else's clauses are the run's (CFC BD22).
        let mut child = child;
        child.ceiling = labels::listed(&child.ceiling, &spec.ceiling);
        let release = spec
            .exceeding
            .as_ref()
            .filter(|e| matches!(e, Exceeding::Release { .. }));
        let mut parent = parent;
        let beside = spec.ceiling.iter().filter(|atom| {
            labels::page_caveat(atom) || release.is_some_and(|release| release.admits(atom))
        });
        parent.ceiling = labels::listed(&self.live.ceiling(), beside);
        // A named profile can change between session open and delegation.
        if wider(&child, &parent, self.h.setup().providers.as_ref()).is_some()
            || !inside_mounts(&child)
            || release.is_some() && !child.returns_only()
            || spec.exceeding.as_ref().is_some_and(|e| {
                !self
                    .commands()
                    .iter()
                    .any(|command| command.subject == e.person())
            })
        {
            return Ok(Err(Shown::refused(LoopClass::Child.into(), NOT_WITHIN)));
        }

        // The child's goal comes from the parent's context and the
        // child's instructions come from its own profile. Bind both at
        // preflight so the turn and its eventual return carry both.
        let stated = spec.parts.as_ref().map(|parts| {
            let mut label = harness_records::Label::default();
            for (_, part) in parts {
                labels::include_inputs(&mut label, part);
            }
            label
        });
        // A part a provider states carries its own label (AGENT-57), which
        // holds what the parent's declared prompt label put on the words it
        // comes from, AGENT-58's alternative included; joining the declared
        // label again would take that alternative away. So only a goal
        // taken from the parent's context takes the declared label, and the
        // label is complete wherever the parent's is.
        let declared = parent.prompt_confidentiality.as_ref();
        let mut inherited = labels::write_label(
            stated.as_ref().unwrap_or(&head.conversation),
            declared.filter(|_| stated.is_none()),
            head.label_assumed,
            &[],
        );
        if declared.is_some() && !head.label_assumed {
            inherited.complete = None;
        }
        let inherited = labels::write_label(
            &inherited.label,
            child.prompt_confidentiality.as_ref(),
            inherited.complete == Some(false),
            &[],
        );

        // The kernel tests the child's ceiling against the parent's, and
        // the label of the child's prompt against the child's ceiling.
        let mode = self.mode();
        let mut handles = Vec::new();
        if mode == EnforcementMode::Disabled {
            handles.extend(spec.handles.iter().cloned());
        } else {
            let verdict = |allowed: bool| match (allowed, enforcing(mode)) {
                (true, _) => Verdict::Allowed,
                (false, true) => Verdict::Refused,
                (false, false) => Verdict::Gap,
            };
            let subject = || Subject::Child(input.profile.clone());
            let checks = [
                (&child.ceiling, &parent.ceiling),
                (&inherited.label, &child.ceiling),
            ];
            for (value, bound) in checks {
                let allowed = labels::within(value, bound);
                prepared.decisions.push(decision(
                    subject(),
                    verdict(allowed),
                    Some(value),
                    bound,
                    LoopClass::Ceiling.into(),
                ));
                if !allowed && enforcing(mode) {
                    return Ok(Err(Shown::refused(LoopClass::Ceiling.into(), NOT_WITHIN)));
                }
            }
            // A handle whose referent is above the child's ceiling is
            // refused, and the child holds the others.
            for (token, reference, stated) in &spec.handles {
                let label = reference
                    .held
                    .as_ref()
                    .map(|held| &held.label)
                    .or(reference.referent.label.as_ref());
                let allowed = label.is_none_or(|label| labels::within(label, &child.ceiling));
                if !allowed {
                    prepared.decisions.push(decision(
                        Subject::Handle(harness_records::Handle(token.clone())),
                        verdict(false),
                        label,
                        &child.ceiling,
                        LoopClass::Ceiling.into(),
                    ));
                }
                if allowed || !enforcing(mode) {
                    handles.push((token.clone(), reference.clone(), *stated));
                }
            }
        }

        let (draft, class, inline) = match &stored {
            Some(stored) => {
                let snapshot = &stored.snapshot;
                let offered = snapshot
                    .providers
                    .iter()
                    .flat_map(|provider| &provider.tools)
                    .filter(|tool| snapshot.tools.contains(&tool.name));
                let inline = snapshot
                    .profile_name
                    .is_none()
                    .then(|| resolved.map(|(profile, _)| profile))
                    .flatten();
                (None, widest(offered), inline)
            }
            None => {
                // The child's handles are derived from the parent's salt and
                // the call, so that two runs of one scenario with one salt
                // show their models the same handles.
                let mut salt = self.live.salt.to_vec();
                salt.extend_from_slice(call.as_str().as_bytes());
                // A child opened from a profile its parent's session was
                // opened with is opened from that profile, and with the
                // parent's child profiles, so that its own children are
                // found as its parent's are.
                let profile = match resolved {
                    Some((profile, true)) => ProfileChoice::Inline(Box::new(profile)),
                    _ => ProfileChoice::Name(input.profile.clone()),
                };
                let request = OpenRequest {
                    session: session.clone(),
                    profile,
                    child_profiles: self.live.child_profiles.clone(),
                    prompt_confidentiality: None,
                    idempotency_key: None,
                    credential_owner: Some(self.live.snapshot.credential.owner.clone()),
                    attribution: self.live.snapshot.attribution.clone(),
                    caller: None,
                    workspace: workspace(&child.mounts, &child.working_directory),
                    salt: Some(digest_bytes(&salt)),
                };
                let parent = self.parent_ref(prepared);
                match self.h.draft(request, Some(&parent)).await {
                    Ok(draft) => {
                        let class = widest(draft.offered());
                        (Some(draft), class, None)
                    }
                    Err(_) => {
                        return Ok(Err(Shown::failed(
                            LoopClass::Child.into(),
                            false,
                            NOT_STARTED,
                        )));
                    }
                }
            }
        };
        Ok(Ok(ChildPlan {
            inherited,
            session,
            profile: spec.profile,
            class,
            draft,
            inline,
            goal: spec.goal,
            handles,
            parts: spec.parts,
            ceiling: spec.ceiling,
            exceeding: spec.exceeding,
        }))
    }

    fn parent_ref(&self, prepared: &Prepared) -> ParentRef {
        ParentRef {
            session: self.live.id.clone(),
            run: self.flight.run.clone(),
            call: prepared.call.call.clone(),
        }
    }

    /// Whether a child was made for a `delegate` call.
    pub(crate) fn child_started(&self, call: &CallId) -> Step<bool> {
        let stored = self.h.setup().store.session(&child_session(call))?;
        Ok(stored.is_some_and(|child| child.turns > 0))
    }

    /// Closes the providers of a child that is not started.
    pub(crate) async fn abandon_child(&self, plan: ChildPlan) {
        if let Some(draft) = plan.draft {
            self.h.abandon(draft).await;
        }
    }

    /// Completes once a message the run has not read arrives, or the run is
    /// canceled, and then sets `child`, the signal of a child that yields to
    /// messages, as the run's own cancel would.
    async fn interrupted(&self, child: &Canceled) {
        let run = &self.flight.canceled;
        loop {
            let arrived = self.flight.arrived.notified();
            tokio::pin!(arrived);
            // The wait is registered before the inbox is read, so a message
            // that arrives between the two is not missed.
            arrived.as_mut().enable();
            if self.unsent_message() {
                break;
            }
            tokio::select! {
                () = &mut arrived => {}
                () = run.canceled() => break,
            }
        }
        if run.superseded() {
            child.supersede();
        } else {
            child.cancel();
        }
    }

    /// Starts the child a `delegate` call planned, or takes up the one a
    /// resumed call started before, carries its run to its terminal state
    /// in this task, and returns what the child returned as the call's
    /// outcome (AGENT-42, AGENT-43).
    pub(crate) async fn run_child(
        &mut self,
        prepared: &mut Prepared,
        plan: ChildPlan,
        closing: bool,
        yields: bool,
    ) -> Step<Performed> {
        // A child that yields to a message holds a signal of its own, which
        // a message the run has not read sets, as the run's cancel does.
        let signal = if yields && !closing {
            Canceled::new()
        } else {
            self.flight.canceled.clone()
        };
        let may_have_started = closing || plan.draft.is_none();
        let open_failed = || {
            if may_have_started {
                return Ok(unknown_effect());
            }
            Ok(Performed::Shown(Shown::failed(
                LoopClass::Child.into(),
                false,
                NOT_STARTED,
            )))
        };
        let store = self.h.setup().store.clone();
        let call = prepared.call.call.clone();
        let session = plan.session.clone();
        let class = plan.class;
        let open_error = match plan.draft {
            Some(draft) => self
                .h
                .commit(draft, Some(self.parent_ref(prepared)))
                .await
                .err(),
            None => self
                .h
                .restore_with(&session, plan.inline, &self.live.child_profiles)
                .await
                .err(),
        };
        let opened = match open_error {
            Some(failure) if of_store(&failure) => return Err(Stop::Store(failure)),
            Some(_) if !may_have_started => return open_failed(),
            Some(_) => false,
            None => true,
        };
        let Some(stored) = store.session(&session)? else {
            return open_failed();
        };
        // A refused restore can end the child with an interrupted report.
        // Only a terminal child can supply an outcome without reopening.
        if !opened && (stored.in_flight || stored.turns == 0) {
            return Ok(unknown_effect());
        }

        if stored.turns == 0 {
            if plan.inherited.complete == Some(false) {
                self.h.live(&session)?.assume_label();
            }
            // The child holds the handles its parent named and no other. Each
            // is a handle of the child's own table, and the goal names it by
            // the child's token.
            let mut table = Handles::new(store.clone(), session.clone(), stored.salt);
            let mut goal = plan.goal;
            let mut held = String::new();
            for (token, reference, stated) in plan.handles {
                let named = !token.is_empty();
                let source = if stated {
                    HandleSource::Mediator(call.clone())
                } else {
                    HandleSource::Parent(call.clone())
                };
                let handle = table.mint(reference.referent.clone(), source, reference.held)?;
                if named {
                    goal = goal.replace(&token, handle.as_str());
                }
                held.push_str(&format!(
                    "\n- {handle}: {} ({})",
                    reference.referent.shape, reference.referent.kind
                ));
            }
            let inherited = plan.inherited.label;
            self.h.live(&session)?.list(plan.ceiling.iter().cloned());
            let mut parts: Vec<PromptPart> = match &plan.parts {
                Some(stated) => stated
                    .iter()
                    .map(|(text, label)| PromptPart {
                        role: PromptRole::Context,
                        content: text.clone().into(),
                        label: Some(label.clone()),
                        evidence: None,
                    })
                    .collect(),
                None => vec![PromptPart {
                    role: PromptRole::Context,
                    content: goal.into(),
                    label: Some(inherited.clone()),
                    evidence: None,
                }],
            };
            if !held.is_empty() {
                // What a handle names was described by a provider, so the
                // list is quoted material.
                parts.push(PromptPart {
                    role: PromptRole::Quote,
                    content: format!("The handles this run holds:{held}").into(),
                    label: Some(inherited.clone()),
                    evidence: None,
                });
            }
            let turn = TurnStart {
                parts,
                idempotency_key: None,
                default_label: inherited,
            };
            let started = self.h.start_with(&session, turn, signal.clone()).await;
            if let Err(failure) = started {
                self.h.forget(&session).await;
                if of_store(&failure) {
                    return Err(Stop::Store(failure));
                }
                return open_failed();
            }
        } else if stored.in_flight {
            // A parent ending at a limit or on an error must also stop an
            // existing child. Keep that signal local to the child so the
            // parent's own failure is preserved.
            let signal = if closing {
                let signal = Canceled::new();
                signal.cancel();
                signal
            } else {
                signal.clone()
            };
            self.h.adopt(&session, signal);
        }
        prepared.sent = true;
        let Some(stored) = store.session(&session)? else {
            return Ok(unknown_effect());
        };
        let Some(run) = stored.run.clone() else {
            return Ok(unknown_effect());
        };
        let mut record = ChildRecord {
            call: call.clone(),
            session: session.clone(),
            run,
            profile: plan.profile,
            state: None,
            records: session.to_string(),
        };
        if !self
            .state
            .children
            .iter()
            .any(|child| child.session == session)
        {
            self.push(
                EventBody::ChildStarted(ChildStarted {
                    child: record.clone(),
                    listed: plan.ceiling.iter().cloned().map(Listed).collect(),
                    exceeding: plan.exceeding.clone(),
                }),
                None,
            );
            self.flush()?;
        }

        if stored.in_flight {
            let grant = Grant {
                active_deadline: self.active_deadline,
                bindings: self.bindings().to_vec(),
                commands: self.commands(),
                delegate: call.clone(),
                class,
            };
            let mut driven = Box::pin(self.h.drive_with(&session, Some(grant)));
            let driven = if yields && !closing {
                let interrupted = self.interrupted(&signal);
                tokio::pin!(interrupted);
                tokio::select! {
                    biased;
                    driven = &mut driven => driven,
                    () = &mut interrupted => driven.await,
                }
            } else {
                driven.await
            };
            if let Err(failure) = driven {
                self.h.forget(&session).await;
                return Err(if of_store(&failure) {
                    Stop::Store(failure)
                } else {
                    Stop::Fail(failure)
                });
            }
        }
        self.h.forget(&session).await;
        let Some((report, labels)) = last_report(&store, &session)? else {
            return Ok(unknown_effect());
        };
        if labels.label_assumed {
            self.live.assume_label();
        }
        let conversation = labels.conversation;
        record.state = Some(terminal(&report.outcome));
        self.child_usage
            .insert(session.clone(), report.usage.with_children.clone());
        // The child's end is recorded once, also by a run resumed after it
        // was durable and before the call's outcome was (AGENT-47).
        let recorded = self
            .state
            .children
            .iter()
            .any(|child| child.session == session && child.state.is_some());
        if !recorded {
            self.push(
                EventBody::ChildCompleted(ChildCompleted { child: record }),
                None,
            );
            self.flush()?;
        }
        // The return is checked against the schema of the result the
        // child's profile says its run owes (AGENT-15), whatever the child's
        // own run checked (AGENT-42).
        let schema = stored
            .snapshot
            .profile
            .owes
            .iter()
            .find_map(|owed| match owed {
                ProfileOwed::Result { schema } => Some(schema),
                ProfileOwed::Receipt { .. } => None,
            });
        // A failure of a child is an outcome with the child's conversation
        // label, as its return is: whether a child failed, and how, depends
        // on what the child read. So after a child ends, the parent's
        // conversation label is at least the child's (AGENT-31, AGENT-42).
        let failed_as = |shown: Shown| Performed::Labeled {
            outcome: Box::new(ToolOutcome {
                view: Some(ModelView {
                    text: vec![Span::Text(shown.text)],
                    fields: None,
                    field_referents: Vec::new(),
                    attachments: Vec::new(),
                }),
                ..ToolOutcome::of(shown.disposition)
            }),
            label: conversation.clone(),
        };
        Ok(match report.outcome {
            RunOutcome::Completed {
                result, message, ..
            } => {
                let size = message.as_ref().map_or(0, String::len)
                    + result.as_ref().map_or(0, |result| result.to_string().len());
                let matches = schema.is_none_or(|schema| {
                    result
                        .as_ref()
                        .is_some_and(|result| schema_check::check(schema, result).is_ok())
                });
                if !matches {
                    failed_as(Shown::failed(Class::invalid(), false, NO_MATCH))
                } else if size as u64 > self.h.setup().options.child_return_bytes {
                    failed_as(Shown::failed(Class::invalid(), false, TOO_LARGE))
                } else {
                    // The return carries the child's conversation label, and
                    // passes the parent's check as any outcome does.
                    Performed::Labeled {
                        outcome: Box::new(ToolOutcome {
                            view: Some(ModelView {
                                text: vec![Span::Text(message.unwrap_or_default())],
                                fields: result,
                                field_referents: Vec::new(),
                                attachments: Vec::new(),
                            }),
                            ..ToolOutcome::of(Disposition::Ok)
                        }),
                        label: conversation.clone(),
                    }
                }
            }
            RunOutcome::Failed { failure } => failed_as(Shown::failed(
                LoopClass::Child.into(),
                false,
                format!("The child run failed with the class `{}`.", failure.class),
            )),
            RunOutcome::Cancelled => failed_as(Shown::failed(
                LoopClass::Cancelled.into(),
                false,
                "The child run was canceled.",
            )),
        })
    }
}

/// The session of the `index`th child a provider asked for in `call`.
pub(crate) fn consulted_session(call: &CallId, index: usize) -> SessionId {
    SessionId(format!(
        "child-{}-{index}",
        call.as_str().trim_start_matches("call-")
    ))
}

/// The session of the child a `delegate` call starts.
fn child_session(call: &CallId) -> SessionId {
    SessionId(format!(
        "child-{}",
        call.as_str().trim_start_matches("call-")
    ))
}

/// Whether a failure of a child is a failure of the store, which stops
/// the parent as a failure of the store in the parent does: the parent
/// records nothing more, and a later process resumes it (AGENT-43).
fn of_store(failure: &Failure) -> bool {
    failure.boundary == Boundary::Store
}

/// A decision of a test of a child's bounds.
fn decision(
    subject: Subject,
    verdict: Verdict,
    value: Option<&harness_records::Label>,
    bound: &harness_records::Label,
    class: Class,
) -> Decision {
    use harness_records::{DecisionBasis, LabelRole, run::ComparedLabel};
    let mut labels = Vec::new();
    if let Some(value) = value {
        labels.push(ComparedLabel {
            role: LabelRole::Value,
            label: value.clone(),
        });
    }
    labels.push(ComparedLabel {
        role: LabelRole::Ceiling,
        label: bound.clone(),
    });
    Decision {
        reason: None,
        warning: None,
        check: harness_records::Check::Ceiling,
        subject,
        class: (verdict != Verdict::Allowed).then_some(class),
        verdict,
        raw: Some(DecisionBasis {
            labels,
            evidence: Vec::new(),
            assessed: Vec::new(),
        }),
    }
}

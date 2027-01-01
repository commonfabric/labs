use super::*;
use commonfabric_core_exec::wish::{Root, Unavailable, home_space};
use commonfabric_core_kernel::{IntegrityAtom, IntegrityPattern};
use std::sync::Arc;

const ID: InputId = InputId(12);
const FLOOR: PolicyId = PolicyId(0);
/// The space that a closed wish waits for.
const HOLDER: [u8; 32] = [9; 32];
enum Payload {
    Number,
    #[cfg(not(target_arch = "wasm32"))]
    Text(&'static str),
    /// A field that can be empty. Its policy holds for both cases.
    #[cfg(not(target_arch = "wasm32"))]
    Note(Option<&'static str>),
    Profile(&'static str),
    Link,
}
struct Source {
    plan: ExecutablePlan,
    identity: SpaceIdentity,
    value: Option<(i64, Label)>,
    payload: Payload,
}
impl Root for Source {
    fn plan(&self) -> commonfabric_core_exec::VerifiedPlan<'_> {
        verify_plan(&self.plan).unwrap()
    }
    fn identity(&self) -> &SpaceIdentity {
        &self.identity
    }
    fn materialize(&self, _time: u64, labels: &mut LabelDictionary) -> Result<World, Refusal> {
        let mut data = world(labels);
        if let Some((n, label)) = &self.value {
            let mut row = key(&self.identity, 1);
            let value = match self.payload {
                Payload::Number => Value::Int(*n),
                #[cfg(not(target_arch = "wasm32"))]
                Payload::Text(text) => Value::Text(text.into()),
                #[cfg(not(target_arch = "wasm32"))]
                Payload::Note(text) => Value::Text(text.unwrap_or_default().into()),
                Payload::Profile(name) => Value::Record(
                    [(0, Datum::new(Value::Text(name.into()), labels.public()))].into(),
                ),
                Payload::Link => Value::Reference(commonfabric_core_exec::Reference::Row(key(
                    &self.identity,
                    2,
                ))),
            };
            if !matches!(self.payload, Payload::Number) {
                row.relation = OFFER;
                data.existence.insert(OFFER, labels.public());
                data.field_labels.insert((OFFER, KEY), labels.public());
            }
            let label = labels.intern(label.clone()).unwrap();
            let fields = [(KEY, Datum::new(value, label.clone()))].into();
            #[cfg(not(target_arch = "wasm32"))]
            let fields = if let Payload::Note(note) = self.payload {
                data.field_labels.insert((OFFER, KEY), label);
                note.map_or_else(Default::default, |_| fields)
            } else {
                fields
            };
            let existence = labels.public();
            data.rows.insert(row, Row { existence, fields });
        }
        Ok(data)
    }
}
fn source(name: &str, value: Option<(i64, Label)>) -> Arc<Source> {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let export = |s: &str| ExportName {
        current: s.into(),
        former: Default::default(),
    };
    plan.interface.outputs.insert(
        VIEW,
        ExportOutput {
            name: export(name),
            row_type: ROW,
            label: LabelExpr::Dynamic,
            fields: [(
                ExportFieldId(0),
                ExportField {
                    name: export("value"),
                    field: KEY,
                    ty: field(INT),
                },
            )]
            .into(),
        },
    );
    Arc::new(Source {
        plan,
        identity: SpaceIdentity::new(&[4; 32]),
        value,
        payload: Payload::Number,
    })
}
const OFFER: RelationId = RelationId(5);
fn profile_type(plan: &mut ExecutablePlan) -> TypeId {
    let name = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::String);
    let profile = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Record {
        fields: [(0, field(name))].into(),
    });
    profile
}
fn offered_profile(payload: Payload, label: Label) -> Arc<Source> {
    let mut root = Arc::try_unwrap(source("profile", Some((0, label))))
        .ok()
        .unwrap();
    let plan = &mut root.plan;
    let ty = match payload {
        Payload::Link => REF,
        #[cfg(not(target_arch = "wasm32"))]
        Payload::Text(_) | Payload::Note(_) => {
            plan.types.push(TypeDef::String);
            TypeId(plan.types.len() as u32 - 1)
        }
        _ => profile_type(plan),
    };
    let ty = field(ty);
    #[cfg(not(target_arch = "wasm32"))]
    let ty = FieldType {
        optional: matches!(payload, Payload::Note(_)),
        ..ty
    };
    root.payload = payload;
    let row_type = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Row {
        fields: [(KEY, ty.clone())].into(),
    });
    let mut relation = plan.relations[&REL].clone();
    relation.row_type = row_type;
    relation.fields.get_mut(&KEY).unwrap().ty = ty.clone();
    plan.relations.insert(OFFER, relation);
    let query = QueryId(2);
    let view = ViewId(2);
    let inputs: BTreeSet<_> = [ViewInput::Relation { relation: OFFER }].into();
    plan.queries.insert(
        query,
        QueryDef {
            parameters: vec![],
            inputs: inputs.clone(),
            nodes: vec![QueryNode {
                row_type,
                operator: Operator::Scan { relation: OFFER },
            }],
            output: QueryEdge {
                node: NodeId(0),
                row_type,
            },
            ..point_query()
        },
    );
    plan.views.insert(
        view,
        ViewDef {
            inputs,
            query,
            row_type,
            template: None,
            ..plan.views[&VIEW].clone()
        },
    );
    let mut output = plan.interface.outputs.remove(&VIEW).unwrap();
    output.row_type = row_type;
    output.fields.get_mut(&ExportFieldId(0)).unwrap().ty = ty.clone();
    plan.interface.outputs.insert(view, output);
    Arc::new(root)
}
fn reader(source: WishSource, ty: TypeId) -> ExecutablePlan {
    let mut plan = fixture();
    plan.inputs.insert(
        ID,
        InputDef {
            ty,
            kind: InputKind::Value,
            default: None,
            requires_integrity: None,
            scope: None,
            wish: Some(WishSpec {
                source,
                name: "count".into(),
            }),
        },
    );
    plan
}

#[test]
fn t_data_24_space_wish_tracks_root_and_binding_and_distinguishes_empty() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Bob", 2);
    let identity = SpaceIdentity::new(&[7; 32]);
    let mut data = world(&labels);
    let local = [7; 32];
    data.wishes.reset(local);
    data.wishes.no_root(local);
    let mut plan = reader(WishSource::Space, INT);
    let read = |p: &ExecutablePlan, d: &World, l: &mut LabelDictionary| {
        Evaluator::new(
            &verify_plan(p).unwrap(),
            d,
            &viewer,
            &identity,
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .wish(ID, l)
    };
    assert_eq!(
        read(&fixture(), &data, &mut labels).unwrap_err(),
        Unavailable::Shape
    );
    assert_eq!(
        read(&plan, &data, &mut labels).unwrap_err(),
        Unavailable::Root
    );
    data.wishes.designate(local, source("other", None));
    assert_eq!(
        read(&plan, &data, &mut labels).unwrap_err(),
        Unavailable::Export
    );
    data.wishes.designate(local, source("count", None));
    assert_eq!(
        read(&reader(WishSource::Space, GROUP), &data, &mut labels).unwrap_err(),
        Unavailable::Shape
    );
    plan.inputs.get_mut(&ID).unwrap().ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value: INT });
    assert_eq!(
        *read(&plan, &data, &mut labels).unwrap().value,
        Value::Undefined
    );
    data.wishes.designate(local, source("other", None));
    assert_eq!(
        *read(&plan, &data, &mut labels).unwrap().value,
        Value::Undefined
    );
    // Nobody knows what a space offers that cannot be opened now.
    data.wishes.close(local, HOLDER);
    assert_eq!(
        read(&plan, &data, &mut labels).unwrap_err(),
        Unavailable::Closed(HOLDER)
    );
    // Only a wish from that space waits for it.
    let waits = |wish: &ExecutablePlan| {
        let wish = wish.inputs[&ID].wish.as_ref().unwrap();
        data.wishes.waits(wish, &viewer).is_some()
    };
    assert!(waits(&plan));
    assert!(!waits(&reader(WishSource::Home, INT)));
    let private = Label {
        confidentiality: vec![vec![Atom::User("Alice".into())]],
        ..Default::default()
    };
    data.wishes
        .designate(local, source("count", Some((7, private))));
    assert_eq!(
        *read(&plan, &data, &mut labels).unwrap().value,
        Value::Undefined
    );
    let plan = reader(WishSource::Space, INT);
    assert_eq!(
        read(&plan, &data, &mut labels).unwrap_err(),
        Unavailable::Withheld
    );
    for n in [2, 5] {
        data.wishes
            .designate(local, source("count", Some((n, Label::default()))));
        assert_eq!(
            *read(&plan, &data, &mut labels).unwrap().value,
            Value::Int(n)
        );
        assert!(data.inputs.is_empty());
    }
    let row = key(&identity, 2);
    data.rows.insert(
        row.clone(),
        Row {
            existence: labels.public(),
            fields: [(KEY, Datum::new(Value::Int(9), labels.public()))].into(),
        },
    );
    data.inputs.insert(ID, (row, KEY));
    let result = Evaluator::new(
        &verify_plan(&plan).unwrap(),
        &data,
        &viewer,
        &identity,
        &BTreeMap::new(),
        &BTreeMap::new(),
    )
    .input(ID, &mut labels)
    .unwrap();
    assert_eq!(*result.value, Value::Int(9));
}

#[test]
fn t_label_33_a_home_cannot_speak_for_a_different_principal() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Bob", 2);
    let mut data = world(&labels);
    let mut plan = reader(WishSource::Home, INT);
    let ty = profile_type(&mut plan);
    let input = plan.inputs.get_mut(&ID).unwrap();
    input.ty = ty;
    input.wish.as_mut().unwrap().name = "profile".into();
    input.requires_integrity = Some(FLOOR);
    require_bob(&mut plan, &mut data);
    let identity = SpaceIdentity::new(&[7; 32]);
    let verified = verify_plan(&plan).unwrap();
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    for subject in ["Alice", "Bob"] {
        let label = Label {
            integrity: vec![IntegrityAtom::RepresentsPrincipal {
                subject: subject.into(),
            }],
            ..Default::default()
        };
        data.wishes.designate(
            home_space("Bob"),
            offered_profile(Payload::Profile(subject), label.clone()),
        );
        let evaluator = Evaluator::new(&verified, &data, &viewer, &identity, &bindings, &authority);
        if subject == "Bob" {
            let value = evaluator.input(ID, &mut labels).unwrap();
            assert_eq!(value.label, labels.intern(label).unwrap());
        } else {
            assert_eq!(
                evaluator.wish(ID, &mut labels).unwrap_err(),
                Unavailable::Integrity
            );
            assert_eq!(
                evaluator.input(ID, &mut labels).unwrap_err(),
                Refusal::Refused
            );
        }
    }
}

#[test]
fn t_data_24_a_collection_offer_keeps_zero_and_one_rows_distinct_from_refusal() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Alice", 1);
    let identity = SpaceIdentity::new(&[7; 32]);
    let mut data = world(&labels);
    let mut plan = reader(WishSource::Home, INT);
    let ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array { element: ROW });
    plan.inputs.get_mut(&ID).unwrap().ty = ty;
    let verified = verify_plan(&plan).unwrap();
    let read = |data: &World, labels: &mut LabelDictionary| {
        Evaluator::new(
            &verified,
            data,
            &viewer,
            &identity,
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .wish(ID, labels)
    };
    assert_eq!(read(&data, &mut labels).unwrap_err(), Unavailable::Space);
    for (count, value) in [(0, None), (1, Some((3, Label::default())))] {
        data.wishes
            .designate(home_space("Alice"), source("count", value));
        let result = read(&data, &mut labels).unwrap();
        let Value::Array(values) = &*result.value else {
            panic!("Expected offered rows")
        };
        assert_eq!(values.len(), count);
    }
}

#[test]
fn t_label_33_a_wished_reference_retains_its_shared_write_restriction() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Bob", 2);
    let mut data = world(&labels);
    let mut plan = reader(WishSource::Home, REF);
    let input = plan.inputs.get_mut(&ID).unwrap();
    input.wish.as_mut().unwrap().name = "profile".into();
    input.kind = InputKind::Reference {
        reads: [KEY].into(),
        writes: Default::default(),
    };
    let identity = SpaceIdentity::new(&[7; 32]);
    let verified = verify_plan(&plan).unwrap();
    for private in [true, false] {
        let mut label = Label::default();
        if private {
            label.confidentiality.push(vec![Atom::User("Bob".into())]);
        }
        data.wishes
            .designate(home_space("Bob"), offered_profile(Payload::Link, label));
        let value = Evaluator::new(
            &verified,
            &data,
            &viewer,
            &identity,
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .input(ID, &mut labels)
        .unwrap();
        assert!(matches!(*value.value, Value::Reference(_)));
        let ceiling = labels.public();
        assert_eq!(
            labels.can_write_ids(&value.label, &ceiling).unwrap(),
            !private
        );
    }
}

fn require_bob(plan: &mut ExecutablePlan, data: &mut World) {
    plan.policies.insert(
        FLOOR,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: Default::default(),
            },
            integrity: IntegrityExpr::Atom {
                atom: PolicyAtom {
                    kind: atom_kind::REPRESENTS_PRINCIPAL,
                    parameters: vec![AtomParameter::Context {
                        value: ContextValue::Principal,
                    }],
                    guards: Default::default(),
                    evidence: Default::default(),
                },
            },
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        },
    );
    data.integrity.insert(FLOOR, from_bob());
}

fn from_bob() -> Clearance {
    let pattern = IntegrityPattern::RepresentsPrincipal {
        subject: "Bob".into(),
    };
    Clearance::new(
        &make_principal(0, &[]),
        &[pattern],
        MemoPosition::default(),
        None,
    )
}

#[test]
fn empty_wish_requires_evidence_for_existence() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Bob", 1);
    let identity = SpaceIdentity::new(&[7; 32]);
    let mut data = world(&labels);
    data.wishes
        .designate(home_space("Bob"), source("count", None));
    let mut plan = reader(WishSource::Home, INT);
    let ty = plan_type(&mut plan, TypeDef::Array { element: ROW });
    plan.inputs.get_mut(&ID).unwrap().ty = ty;
    require_bob(&mut plan, &mut data);
    for floor in [None, Some(FLOOR)] {
        plan.inputs.get_mut(&ID).unwrap().requires_integrity = floor;
        let verified = verify_plan(&plan).unwrap();
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(&verified, &data, &viewer, &identity, &bindings, &authority);
        let value = evaluator.wish(ID, &mut labels);
        if floor.is_some() {
            assert_eq!(value.unwrap_err(), Unavailable::Integrity);
        } else {
            assert!(value.is_ok());
        }
    }
}

/// The compiler refuses a wish for a record or a list with such a field. In a
/// plan that another compiler wrote, the wish has no value, also where the offer
/// has the evidence.
#[test]
fn a_wish_whose_field_requires_integrity_has_no_value() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Bob", 2);
    let identity = SpaceIdentity::new(&[7; 32]);
    let evidence = Label {
        integrity: vec![IntegrityAtom::RepresentsPrincipal {
            subject: "Bob".into(),
        }],
        ..Default::default()
    };
    for (list, required) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut data = world(&labels);
        let mut plan = reader(WishSource::Home, INT);
        require_bob(&mut plan, &mut data);
        let floor = required.then_some(FLOOR);
        let offer = if list {
            let TypeDef::Row { fields } = &plan.types[ROW.0 as usize] else {
                unreachable!()
            };
            let mut fields = fields.clone();
            fields.get_mut(&KEY).unwrap().requires_integrity = floor;
            let element = plan_type(&mut plan, TypeDef::Row { fields });
            let ty = plan_type(&mut plan, TypeDef::Array { element });
            plan.inputs.get_mut(&ID).unwrap().ty = ty;
            source("count", Some((3, evidence.clone())))
        } else {
            let ty = profile_type(&mut plan);
            let TypeDef::Record { fields } = &mut plan.types[ty.0 as usize] else {
                unreachable!()
            };
            fields.get_mut(&0).unwrap().requires_integrity = floor;
            let input = plan.inputs.get_mut(&ID).unwrap();
            input.ty = ty;
            input.wish.as_mut().unwrap().name = "profile".into();
            offered_profile(Payload::Profile("Bob"), evidence.clone())
        };
        data.wishes.designate(home_space("Bob"), offer);
        let reported = std::rc::Rc::new(std::cell::Cell::new(None));
        let report = reported.clone();
        data.wishes.misfit = Some(std::rc::Rc::new(move |found| report.set(found.unchecked)));
        let verified = verify_plan(&plan).unwrap();
        let bindings = Default::default();
        let authority = Default::default();
        let evaluator = Evaluator::new(&verified, &data, &viewer, &identity, &bindings, &authority);
        let value = evaluator.wish(ID, &mut labels);
        if required {
            assert_eq!(value.unwrap_err(), Unavailable::Shape, "list: {list}");
            let field = if list { KEY.0 } else { 0 };
            assert_eq!(reported.get(), Some(field));
        } else {
            assert!(value.is_ok(), "list: {list}: {value:?}");
        }
    }
}

/// Compiles a pattern whose `sent` output makes one `once` call, and
/// evaluates its rule in a space with each of `roots`.
#[cfg(not(target_arch = "wasm32"))]
fn rule_outcomes(
    wishes: &str,
    sent: &str,
    roots: Vec<Option<Arc<Source>>>,
) -> Vec<Result<usize, commonfabric_core_exec::issues::Failure>> {
    use commonfabric_core_exec::wish::Sources;

    let offer = |root: Option<Arc<Source>>| {
        move |sources: &mut Sources, space| match root {
            Some(root) => sources.designate(space, root),
            None => sources.no_root(space),
        }
    };
    let outcomes = outcomes(wishes, sent, roots.into_iter().map(offer));
    outcomes.into_iter().map(|(sent, _)| sent).collect()
}

/// How many events a rule sent, and the closed space that it read from.
#[cfg(not(target_arch = "wasm32"))]
type RuleOutcome = (
    Result<usize, commonfabric_core_exec::issues::Failure>,
    Option<[u8; 32]>,
);

/// As [`rule_outcomes`], with a space that each of `offers` prepares, and with
/// the closed space that the rule read from.
#[cfg(not(target_arch = "wasm32"))]
fn outcomes<F: FnOnce(&mut commonfabric_core_exec::wish::Sources, [u8; 32])>(
    wishes: &str,
    sent: &str,
    offers: impl IntoIterator<Item = F>,
) -> Vec<RuleOutcome> {
    rule_events(wishes, sent, offers)
        .into_iter()
        .map(|(events, closed)| (events.map(|events| events.len()), closed))
        .collect()
}

/// The note and confidentiality of each event that the rule sent.
#[cfg(not(target_arch = "wasm32"))]
type Notes = Result<Vec<(String, Vec<Vec<Atom>>)>, commonfabric_core_exec::issues::Failure>;

#[cfg(not(target_arch = "wasm32"))]
fn rule_events<F: FnOnce(&mut commonfabric_core_exec::wish::Sources, [u8; 32])>(
    wishes: &str,
    sent: &str,
    offers: impl IntoIterator<Item = F>,
) -> Vec<(Notes, Option<[u8; 32]>)> {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };

    let source = format!(
        r#"
        import {{
            handler, isReady, isUnavailable, once, pattern, type CurrentPrincipal, type Default, type PatternState,
            type RequiresIntegrity, type Wish,
        }} from "@commonfabric/pattern-language";
        type Attested = RequiresIntegrity<string, readonly [{{ kind: "represents-principal"; subject: CurrentPrincipal }}]>;
        interface State {{ saved: Default<{{ note: string }}[], []>; {wishes} }}
        const save = handler<{{ note: string }}, State>(({{ note }}, s) => {{ s.saved.push({{ note }}); }});
        export const Notes = pattern((s: PatternState<State>) => {{
            const send = save(s);
            return {{ send, sent: {sent} }};
        }});
    "#
    );
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source)].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let rule = *plan.rules.keys().next().unwrap();
    let verified = verify_plan(&plan).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Bob", 2);
    let identity = SpaceIdentity::new(&[7; 32]);
    let local = [7; 32];
    let evaluate = |offer: F| {
        let mut data = world(&labels);
        // The one policy that such a pattern can declare is that of `Attested`.
        for &policy in plan.policies.keys() {
            data.integrity.insert(policy, from_bob());
        }
        data.wishes.reset(local);
        offer(&mut data.wishes, local);
        let sent = commonfabric_core_exec::issues::trigger(
            &verified,
            &mut data,
            &viewer,
            &identity,
            rule,
            Default::default(),
            &mut labels,
        )
        .map(|sent| {
            let label = |event: commonfabric_core_exec::issues::Event| {
                let note = event.value.children().next().unwrap();
                let Value::Text(note) = &*note.value else {
                    panic!("{note:?}")
                };
                let label = labels.resolve(&event.value.label).unwrap();
                (
                    String::from_utf16(&note.to_utf16()).unwrap(),
                    label.confidentiality().to_vec(),
                )
            };
            sent.events.into_iter().map(label).collect()
        });
        (sent, data.withheld.take_read())
    };
    offers.into_iter().map(evaluate).collect()
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_rule_waits_for_a_wish_from_a_space_that_cannot_be_opened() {
    use commonfabric_core_exec::{issues::Failure, wish::Sources};

    let outcomes = outcomes(
        r#"offer?: Wish<string, "space", "profile">"#,
        r#"once(send, { note: s.offer ?? "nobody" }).pending"#,
        [|sources: &mut Sources, space| sources.close(space, HOLDER)],
    );
    assert_eq!(outcomes, [(Err(Failure::Waiting), Some(HOLDER))]);
}

/// A rule has to ask whether a list is ready, and then gets an answer. The host
/// learns of the closed space all the same, and evaluates the rule again.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_rule_that_reads_a_list_names_the_space_that_cannot_be_opened() {
    use commonfabric_core_exec::wish::Sources;

    for some in ["\"some\"", "`${s.offers.length}`"] {
        let outcomes = outcomes(
            r#"offers: Wish<{ name: string }[], "space", "offers">"#,
            &format!(r#"once(send, {{ note: isReady(s.offers) ? {some} : "none" }}).pending"#),
            [|sources: &mut Sources, space| sources.close(space, HOLDER)],
        );
        assert_eq!(outcomes, [(Ok(1), Some(HOLDER))], "{some}");
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn offered_text(audience: Option<&str>) -> Option<Arc<Source>> {
    let clause = audience.map(|name| vec![Atom::User(name.into())]);
    let label = Label {
        confidentiality: clause.into_iter().collect(),
        ..Default::default()
    };
    Some(offered_profile(Payload::Text("Hello"), label))
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_rule_waits_for_an_unmatched_wish_and_fails_on_a_refused_one() {
    use commonfabric_core_exec::issues::Failure;

    let outcomes = rule_outcomes(
        r#"offer: Wish<string, "space", "profile">"#,
        "once(send, { note: s.offer }).pending",
        vec![
            None,
            Some(source("other", None)),
            Some(source("profile", None)),
            offered_text(Some("Alice")),
            offered_text(None),
        ],
    );
    let refused = Failure::Input(UnavailableReason::Refused);
    let expected = [
        Err(Failure::Waiting),
        Err(Failure::Waiting),
        Err(Failure::Offer),
        Err(refused),
        Ok(1),
    ];
    assert_eq!(outcomes, expected);
}

/// A rule goes on without an optional wish that Bob may not read. An offer of
/// another type still fails it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_rule_reads_an_optional_wish_that_is_withheld_as_absent() {
    use commonfabric_core_exec::issues::Failure;

    let outcomes = rule_outcomes(
        r#"offer?: Wish<string, "space", "profile">"#,
        r#"once(send, { note: s.offer ?? "none" }).pending"#,
        vec![
            None,
            Some(source("profile", None)),
            offered_text(Some("Alice")),
            offered_text(None),
        ],
    );
    let expected = [Ok(1), Err(Failure::Offer), Ok(1), Ok(1)];
    assert_eq!(outcomes, expected);
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_refused_wish_fails_a_rule_that_also_reads_an_unmatched_one() {
    use commonfabric_core_exec::issues::Failure;

    let offer = r#"offer: Wish<string, "space", "profile">"#;
    let other = r#"other: Wish<string, "space", "missing">"#;
    let refused = Failure::Input(UnavailableReason::Refused);
    for (first, last) in [(offer, other), (other, offer)] {
        for note in ["s.offer + s.other", "s.other + s.offer"] {
            let outcomes = rule_outcomes(
                &format!("{first}; {last}"),
                &format!("once(send, {{ note: {note} }}).pending"),
                vec![None, offered_text(Some("Alice")), offered_text(None)],
            );
            let expected = [Err(Failure::Waiting), Err(refused), Err(Failure::Waiting)];
            assert_eq!(outcomes, expected, "{first}; {last}: {note}");
        }
    }
}

/// Renders `body` for Bob in a space with one saved row and each of `roots`. Returns the values
/// that each page shows, or nothing for a page that is refused as a whole.
#[cfg(not(target_arch = "wasm32"))]
fn pages(wish: &str, body: &str, roots: &[Option<Arc<Source>>]) -> Vec<Option<Vec<String>>> {
    let attach = |root: &Option<Arc<Source>>, data: &mut World, _: InputId, _: &mut _| match root {
        Some(root) => data.wishes.designate([7; 32], root.clone()),
        None => data.wishes.no_root([7; 32]),
    };
    pages_from(wish, body, roots, attach)
}

#[cfg(not(target_arch = "wasm32"))]
fn pages_from<T>(
    wish: &str,
    body: &str,
    sources: &[T],
    attach: impl Fn(&T, &mut World, InputId, &mut LabelDictionary),
) -> Vec<Option<Vec<String>>> {
    let compiled = compile_pattern(&format!(
        r#"
import {{ isRefused, isUnavailable, pattern, type Default, type PatternState, UI, type Wish }} from "@commonfabric/pattern-language";
interface State {{ saved: Default<{{ note: string }}[], []>; {wish} }}
export const Page = pattern((s: PatternState<State>) => ({{ [UI]: {body} }}));
"#
    ));
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let verified = verify_plan(&plan).unwrap();
    // The query of the list, if the page has one.
    let lists = |query: &&QueryId| {
        let nodes = &plan.queries[query].nodes;
        nodes
            .iter()
            .any(|node| matches!(node.operator, Operator::Project { .. }))
    };
    let mut views = plan.views.values().map(|view| &view.query);
    let first = views.clone().next();
    let query = *views.find(lists).or(first).unwrap();
    let mut inputs = plan.inputs.iter();
    let (&offer, _) = inputs.find(|(_, def)| def.wish.is_some()).unwrap();
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Bob", 2);
    let identity = SpaceIdentity::new(&[7; 32]);
    let (bindings, authority) = Default::default();
    let render = |source: &T| {
        let mut data = world(&labels);
        for (&relation, definition) in &plan.relations {
            data.existence.insert(relation, labels.public());
            for &field in definition.fields.keys() {
                data.field_labels.insert((relation, field), labels.public());
            }
            // The one saved row, which holds the text of the offer.
            if let [(&field, note)] = definition.fields.iter().collect::<Vec<_>>()[..]
                && matches!(plan.types[note.ty.ty.0 as usize], TypeDef::String)
            {
                let note = Datum::new(Value::Text("Hello".into()), labels.public());
                let row = RowKey {
                    relation,
                    id: commonfabric_core_ir::identity::Id::from_bytes([3; 32]),
                };
                let fields = [(field, note)].into();
                let existence = labels.public();
                data.row_order.insert(row.clone(), (0, existence.clone()));
                data.rows.insert(row, Row { existence, fields });
            }
        }
        data.wishes.reset([7; 32]);
        attach(source, &mut data, offer, &mut labels);
        let evaluator = Evaluator::new(&verified, &data, &viewer, &identity, &bindings, &authority);
        let mut counts = EvalCounters::default();
        let output = evaluator
            .available_query(query, &[], &mut labels, 1_000_000, &mut counts)
            .ok()?;
        let row = match output.rows.as_slice() {
            [] => return Some(vec![]),
            [row] => row,
            rows => panic!("one row, not {}", rows.len()),
        };
        let Value::Record(fields) = &*row.record.value else {
            return None;
        };
        let shown = |value: &Datum| {
            let value = match &*value.value {
                Value::Some(value) => value,
                _ => value,
            };
            match &*value.value {
                Value::Text(text) => String::from_utf8(text.index_key().to_vec()).unwrap(),
                Value::Number(number) => f64::from_bits(number.bits()).to_string(),
                Value::Reason(reason) => format!("{reason:?}"),
                value => panic!("{value:?}"),
            }
        };
        Some(fields.values().map(shown).collect())
    };
    sources.iter().map(render).collect()
}

/// A home that offers nothing, an offer of another type, one that Bob may not
/// read, and one that he may.
#[cfg(not(target_arch = "wasm32"))]
fn offers() -> [Option<Arc<Source>>; 5] {
    [
        None,
        Some(source("other", None)),
        Some(source("profile", None)),
        offered_text(Some("Alice")),
        offered_text(None),
    ]
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn an_offer_that_cannot_be_read_leaves_the_rest_of_a_page() {
    let page = |text: [&str; 2]| Some(text.map(String::from).to_vec());
    let body =
        r#"<main><i>{s.saved.length}</i><b>{s.offer === undefined ? "none" : s.offer}</b></main>"#;
    assert_eq!(
        pages(
            r#"offer?: Wish<string, "space", "profile">"#,
            body,
            &offers()
        ),
        [
            page(["1", "none"]),
            page(["1", "none"]),
            page(["1", "Error"]),
            page(["1", "Error"]),
            page(["1", "Hello"]),
        ]
    );
    let body = "<main><i>{s.saved.length}</i><b>{s.offer}</b></main>";
    assert_eq!(
        pages(
            r#"offer: Wish<string, "space", "profile">"#,
            body,
            &offers()
        ),
        [
            None,
            None,
            page(["1", "Error"]),
            page(["1", "Error"]),
            page(["1", "Hello"]),
        ]
    );
}

/// The callback of a list gets the reason why the offer has no value.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_list_callback_tests_an_offer_that_cannot_be_read() {
    let wish = r#"offer: Wish<string, "space", "profile">"#;
    let row = |text: &str| Some(vec![text.to_owned()]);
    let none = || Some(vec![]);
    // Only the last offer has a value.
    for (body, without, with) in [
        (
            r#"<ul>{s.saved.map((row) => <li>{isUnavailable(s.offer) ? "none" : s.offer}</li>)}</ul>"#,
            row("none"),
            row("Hello"),
        ),
        (
            r#"<ul>{s.saved.filter((row) => isUnavailable(s.offer)).map((row) => <li>{row.note}</li>)}</ul>"#,
            row("Hello"),
            none(),
        ),
        (
            r#"<ul>{s.saved.filter((row) => !isUnavailable(s.offer)).map((row) => <li>{s.offer}</li>)}</ul>"#,
            none(),
            row("Hello"),
        ),
        // The first stage reads the offer that only the second one tests.
        (
            r#"<ul>{s.saved.map((row) => ({ text: s.offer })).filter((row) => !isUnavailable(s.offer)).map((row) => <li>{row.text}</li>)}</ul>"#,
            none(),
            row("Hello"),
        ),
    ] {
        let mut expected = vec![without; 4];
        expected.push(with);
        assert_eq!(pages(wish, body, &offers()), expected, "{body}");
    }
}

/// The host leaves a source open if this session may not read it.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_source_that_cannot_be_read_leaves_the_rest_of_a_page() {
    let unguarded = "<main><i>{s.saved.length}</i><b>{s.offer}</b></main>";
    let guarded =
        r#"<main><i>{s.saved.length}</i><b>{isRefused(s.offer) ? "refused" : "read"}</b></main>"#;
    for wish in [
        r#"offer: Wish<string, "space", "profile">"#,
        r#"offer?: Wish<string, "space", "profile">"#,
    ] {
        for (body, offer) in [(unguarded, "Error"), (guarded, "refused")] {
            let unread =
                |(): &(), data: &mut World, _: InputId, _: &mut _| data.wishes.unread([7; 32]);
            let shown = pages_from(wish, body, &[()], unread);
            assert_eq!(
                shown,
                [Some(vec!["1".into(), offer.into()])],
                "{wish}: {body}"
            );
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_count_of_filtered_rows_without_its_wish_leaves_the_rest_of_a_page() {
    let body = "<main><i>{s.saved.length}</i><b>{s.saved.filter((row) => row.note === s.offer).length}</b></main>";
    let shown = pages(
        r#"offer?: Wish<string, "space", "profile">"#,
        body,
        &offers(),
    );
    let expected = ["0", "0", "Error", "Error", "1"];
    assert_eq!(shown, expected.map(|n| Some(vec!["1".into(), n.into()])));
}

#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_guard_tells_an_absent_offer_from_one_that_cannot_be_read() {
    let body = r#"<main><i>{isRefused(s.offer) ? "refused" : isUnavailable(s.offer) ? "error" : s.offer === undefined ? "none" : s.offer}</i></main>"#;
    let shown = pages(
        r#"offer?: Wish<string, "space", "profile">"#,
        body,
        &offers(),
    );
    let expected = ["none", "none", "error", "refused", "Hello"];
    assert_eq!(shown, expected.map(|text| Some(vec![text.into()])));
}

/// VIEW-83: Somebody bound a note to the wish that Bob may not read. A page that
/// asks learns this, and another says that the note is not shown to Bob.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_withheld_value_in_place_of_a_wish_leaves_the_rest_of_a_page() {
    let bound = |reader: &Label, data: &mut World, offer, labels: &mut LabelDictionary| {
        let (row, held) = data.rows.iter_mut().next().unwrap();
        let (&field, note) = held.fields.iter_mut().next().unwrap();
        note.label = labels.intern(reader.clone()).unwrap();
        data.inputs.insert(offer, (row.clone(), field));
    };
    let private = Label {
        confidentiality: vec![vec![Atom::User("Alice".into())]],
        ..Default::default()
    };
    let unguarded = "<main><i>{s.saved.length}</i><b>{s.offer}</b></main>";
    let guarded =
        r#"<main><i>{s.saved.length}</i><b>{isRefused(s.offer) ? "refused" : "read"}</b></main>"#;
    for wish in [
        r#"offer: Wish<string, "space", "profile">"#,
        r#"offer?: Wish<string, "space", "profile">"#,
    ] {
        for (body, [withheld, public]) in [
            (unguarded, ["Refused", "Hello"]),
            (guarded, ["refused", "read"]),
        ] {
            let page = |offer: &str| Some(vec!["1".into(), offer.into()]);
            let shown = pages_from(wish, body, &[private.clone(), Label::default()], bound);
            assert_eq!(shown, [page(withheld), page(public)], "{wish}: {body}");
        }
    }
}

/// VIEW-83: Bob may not learn whether Alice wrote a note.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_withheld_offer_looks_the_same_whether_it_is_empty() {
    let note = |audience: &str, note| {
        let clause = vec![Atom::User(audience.into())];
        let confidentiality = [clause].into_iter().collect();
        let label = Label {
            confidentiality,
            ..Default::default()
        };
        Some(offered_profile(Payload::Note(note), label))
    };
    let body = r#"<main><i>{isUnavailable(s.offer) ? "unavailable" : s.offer === undefined ? "none" : s.offer}</i></main>"#;
    let shown = pages(
        r#"offer?: Wish<string, "space", "profile">"#,
        body,
        &[
            note("Alice", Some("Hello")),
            note("Alice", None),
            note("Bob", Some("Hello")),
            note("Bob", None),
        ],
    );
    let expected = ["unavailable", "unavailable", "Hello", "none"];
    assert_eq!(shown, expected.map(|text| Some(vec![text.into()])));
}

/// A root whose one row exists only for Alice and Bob. The root also prepares a label for
/// Bob alone, as a field for each person has it, and offers nothing that depends on it.
#[cfg(not(target_arch = "wasm32"))]
struct Flagged(Arc<Source>);

#[cfg(not(target_arch = "wasm32"))]
impl Root for Flagged {
    fn plan(&self) -> commonfabric_core_exec::VerifiedPlan<'_> {
        self.0.plan()
    }
    fn identity(&self) -> &SpaceIdentity {
        self.0.identity()
    }
    fn materialize(&self, time: u64, labels: &mut LabelDictionary) -> Result<World, Refusal> {
        let mut data = self.0.materialize(time, labels)?;
        let own = labels.intern(readers(&["Bob"])).unwrap();
        let public = labels.public();
        labels.join_ids(&public, &own).unwrap();
        let row = data.rows.values_mut().next().unwrap();
        row.existence = labels.intern(readers(&["Alice", "Bob"])).unwrap();
        Ok(data)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn readers(names: &[&str]) -> Label {
    Label {
        confidentiality: vec![names.iter().map(|&name| Atom::User(name.into())).collect()],
        ..Default::default()
    }
}

/// DATA-93: only Alice may read the number, and only Alice and Bob may know that it is
/// there. Bob's wish goes without it, and its absence has the label of what Bob knows. The
/// joined label of the number names only Alice, so it cannot tell this. The second
/// read finds the labels that the first one joined.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn the_absence_of_a_withheld_wish_has_the_label_of_what_its_reader_read() {
    let mut labels = LabelDictionary::new();
    let viewer = session(&labels, "Bob", 2);
    let identity = SpaceIdentity::new(&[7; 32]);
    let mut plan = reader(WishSource::Space, INT);
    plan.inputs.get_mut(&ID).unwrap().ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Optional { value: INT });
    let verified = verify_plan(&plan).unwrap();
    let offer = source("count", Some((7, readers(&["Alice"]))));
    let mut data = world(&labels);
    data.wishes.reset([7; 32]);
    data.wishes.designate([7; 32], Arc::new(Flagged(offer)));
    let (bindings, authority) = Default::default();
    let eval = Evaluator::new(&verified, &data, &viewer, &identity, &bindings, &authority);
    let both = labels.intern(readers(&["Alice", "Bob"])).unwrap();
    for _ in 0..2 {
        let absent = eval.wish(ID, &mut labels).unwrap();
        assert_eq!(*absent.value, Value::Undefined);
        assert_eq!(absent.label, both);
    }
}

/// DATA-93: a rule of Bob sends that it found no offer. If something for Alice and Bob
/// decided this, the event tells it, and nobody else may read the event. If nothing
/// private decided it, everybody may.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_rule_that_finds_no_offer_keeps_the_label_of_what_decided_this() {
    let offer = |audience: &[&str], evidence: bool| {
        let label = Label {
            confidentiality: match audience {
                [] => vec![],
                names => readers(names).confidentiality,
            },
            integrity: match evidence {
                true => vec![IntegrityAtom::RepresentsPrincipal {
                    subject: "Bob".into(),
                }],
                false => vec![],
            },
        };
        offered_profile(Payload::Text("Hello"), label)
    };
    let plain =
        |audience: &[&str], evidence| -> Option<Arc<dyn Root>> { Some(offer(audience, evidence)) };
    let flagged = |audience: &[&str]| -> Option<Arc<dyn Root>> {
        Some(Arc::new(Flagged(offer(audience, false))))
    };
    let both = readers(&["Alice", "Bob"]).confidentiality;
    for (wish, note, cases) in [
        (
            r#"offer?: Wish<Attested, "space", "profile">"#,
            r#"s.offer === undefined ? "none" : "some""#,
            vec![
                (None, ("none", vec![])),
                (plain(&[], false), ("none", vec![])),
                (plain(&[], true), ("some", vec![])),
                (plain(&["Alice", "Bob"], false), ("none", both.clone())),
                (flagged(&[]), ("none", both.clone())),
            ],
        ),
        (
            r#"offer: Wish<string, "space", "profile">"#,
            r#"isUnavailable(s.offer) ? "none" : "some""#,
            vec![
                (None, ("none", vec![])),
                (plain(&["Alice"], false), ("none", vec![])),
                (flagged(&["Alice"]), ("none", both)),
            ],
        ),
    ] {
        let (roots, expected): (Vec<_>, Vec<_>) = cases.into_iter().unzip();
        let sent = format!("once(send, {{ note: {note} }}).pending");
        let offers = roots.into_iter().map(|root| {
            move |sources: &mut commonfabric_core_exec::wish::Sources, space| match root {
                Some(root) => sources.designate(space, root),
                None => sources.no_root(space),
            }
        });
        let outcomes = rule_events(wish, &sent, offers)
            .into_iter()
            .map(|(events, _)| events)
            .collect::<Vec<_>>();
        let expected = expected.into_iter();
        let expected: Vec<_> = expected
            .map(|(note, l)| Ok(vec![(note.into(), l)]))
            .collect();
        assert_eq!(outcomes, expected, "{wish}");
    }
}

/// DATA-93: a computation reads a value for Alice and Bob and a text for Alice. It is
/// refused to Bob, and its trace has the label of the first value. The second time, the
/// dictionary remembers the joins, and the trace is the same.
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn a_trace_has_the_label_of_a_value_beside_a_refused_text() {
    for loud in [
        r#"s.flag ? s.secret + "!" : """#,
        "`${s.secret} ${s.count}`",
        "`${s.count} ${s.secret}`",
    ] {
        let compiled = compile_pattern(
            &r#"
import {pattern, type Default, type PatternState} from "@commonfabric/pattern-language";
interface State {
    flag: Default<boolean, false>; count: Default<number, 0>; secret: Default<string, "">;
}
export const Page = pattern((s: PatternState<State>) => ({ loud: LOUD }));
"#
            .replace("LOUD", loud),
        );
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let verified = verify_plan(&plan).unwrap();
        let mut labels = LabelDictionary::new();
        let both = labels.intern(readers(&["Alice", "Bob"])).unwrap();
        let alice = labels.intern(readers(&["Alice"])).unwrap();
        let mut data = world(&labels);
        let view = plan.interface.outputs.keys().next().unwrap();
        let query = plan.views[view].query;
        for parameter in &plan.queries[&query].parameters {
            let value = match plan.types[parameter.ty.0 as usize] {
                TypeDef::String => Datum::new(Value::Text("secret".into()), alice.clone()),
                TypeDef::Bool => Datum::new(Value::Bool(true), both.clone()),
                TypeDef::Number => Datum::new(Value::Number(Number::new(1.)), both.clone()),
                ref ty => panic!("{ty:?}"),
            };
            data.query_parameters.insert((query, parameter.id), value);
        }
        let viewer = session(&labels, "Bob", 2);
        let identity = SpaceIdentity::new(&[7; 32]);
        let (bindings, authority) = Default::default();
        let eval = Evaluator::new(&verified, &data, &viewer, &identity, &bindings, &authority);
        for _ in 0..3 {
            let (read, trace) = labels
                .traced(|labels| eval.query(query, &[], labels, 65_536, &mut Default::default()));
            assert!(matches!(read, Err(Refusal::Refused)), "{loud}");
            assert_eq!(
                labels.met(&trace, viewer.clearance()).unwrap(),
                both,
                "{loud}"
            );
        }
    }
}

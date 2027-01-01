//! Parses and writes JSON in compiled handlers, and checks who may read the
//! message of a refusal.

use super::*;
use commonfabric_core_compiler::CompiledPlan;
use commonfabric_core_exec::runtime::{Change as Edit, Run};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_oplib::Fuel;
use commonfabric_core_store::schema::outcome::{Disposition, Reason, ReasonClass};
use commonfabric_core_verify::InstalledPlan;

const JSON_PAGE: &str = r#"
    import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
    type Note = { type: "text"; body: string } | { type: "image"; width: number };
    type Page = {
        items: { id: string; "unit price": number; paid?: boolean }[];
        kind: "page" | "end";
        size: 10 | 20;
        edge: [number, boolean];
        note: Note;
        limit: "all" | number;
    };
    type State = { written: Default<string, "">; body: Default<string, ""> };
    const load = handler<{text: string}, State>(({text}, s) => {
        const page: Page = JSON.parse(text);
        s.written = JSON.stringify(page);
        s.body = page.note.type === "text" ? page.note.body : String(page.note.width);
    });
    export default pattern((s: PatternState<State>) => ({written: s.written, body: s.body, load: load(s)}));
"#;

/// One instance of a compiled pattern whose state fields all hold text.
pub(super) struct App {
    compiled: Box<CompiledPlan>,
    installed: InstalledPlan,
    pub(super) labels: LabelDictionary,
    pub(super) world: World,
    pub(super) row: RowKey,
}

impl App {
    pub(super) fn new(source: &str) -> Self {
        let compiled = compile_pattern(source);
        let installed =
            InstalledPlan::install(&compiled.plan_bytes, PlanHash(compiled.plan_hash)).unwrap();
        let plan = installed.verified().executable();
        let lock = &compiled.updated_lock;
        // The columns of a list are no state of the pattern.
        let state = |relation: &&RelationId| {
            let mut names = lock.fields[&relation.0].active.keys();
            let path = |name| format!("state:{}.{name}", compiled.root);
            names.all(|name| lock.exports.active.contains_key(&path(name)))
        };
        let row = RowKey {
            relation: *plan.relations.keys().find(state).unwrap(),
            id: Id::from_bytes([11; 32]),
        };
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let mut world = World::default();
        commonfabric_core_exec::cfc::resolve(
            plan,
            &Default::default(),
            &Default::default(),
            &mut labels,
            &mut world,
        )
        .unwrap();
        let mut fields = BTreeMap::new();
        for (name, &id) in &lock.fields[&row.relation.0].active {
            fields.insert(FieldId(id), Datum::new(text(""), public.clone()));
            for prefix in ["state", "input"] {
                let input = lock.exports.active[&format!("{prefix}:{}.{name}", compiled.root)];
                world
                    .inputs
                    .insert(InputId(input), (row.clone(), FieldId(id)));
            }
        }
        world.rows.insert(
            row.clone(),
            Row {
                existence: public,
                fields,
            },
        );
        Self {
            compiled,
            installed,
            labels,
            world,
            row,
        }
    }

    /// Installs a changed copy of the plan, such as one that the compiler does
    /// not give.
    pub(super) fn change_plan(&mut self, change: impl FnOnce(&mut ExecutablePlan)) {
        let mut plan = self.plan().clone();
        change(&mut plan);
        let hash = executable_hash(&plan).unwrap();
        self.installed = InstalledPlan::from_executable(plan, hash).unwrap();
    }

    pub(super) fn field(&self, name: &str) -> FieldId {
        FieldId(self.compiled.updated_lock.fields[&self.row.relation.0].active[name])
    }

    pub(super) fn plan(&self) -> &ExecutablePlan {
        self.installed.verified().executable()
    }

    fn handler(&self, name: &str) -> HandlerId {
        HandlerId(self.compiled.updated_lock.handlers.active[&format!("entry#{name}")])
    }

    /// Runs a handler as Alice. Returns the run, and the refusal that `viewer`
    /// receives.
    pub(super) fn send(
        &mut self,
        handler: &str,
        event: Value,
        viewer: &str,
    ) -> (Run, Option<Disposition>) {
        let (run, outcome) = self.outcome(handler, event, viewer);
        (run, outcome.err())
    }

    /// Runs a handler as Alice. Returns the run, and the outcome that `viewer`
    /// receives.
    pub(super) fn outcome(
        &mut self,
        handler: &str,
        event: Value,
        viewer: &str,
    ) -> (Run, Result<Disposition, Disposition>) {
        let handler = self.handler(handler);
        let verified = self.installed.verified();
        let sender = session(&self.labels, "alice", 0);
        let identity = SpaceIdentity::new(&[2; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            &verified,
            &self.world,
            &sender,
            &identity,
            &bindings,
            &authority,
        );
        let mut args = vec![Datum::new(event, self.labels.public())];
        for input in verified.executable().handlers[&handler].state.values() {
            args.push(eval.input(*input, &mut self.labels).unwrap());
        }
        let run = eval
            .trace_handler(handler, args.clone(), 1, &mut self.labels, 1_000_000)
            .unwrap();
        let clearance = clearance(viewer);
        let outcome = eval
            .invoke(handler, args, 1, &mut self.labels, 1_000_000, &clearance)
            .map(|(_, outcome)| outcome);
        (run, outcome)
    }

    /// Runs a handler without an event for a session that sends `supplied`
    /// with it. Returns whether the run read data that the space stores.
    pub(super) fn reads_stored(&mut self, handler: &str, supplied: &[(&str, Value)]) -> bool {
        let handler = self.handler(handler);
        let public = self.labels.public();
        let supplied = supplied.iter().map(|(name, value)| {
            let place = (self.row.clone(), self.field(name));
            (place, Datum::new(value.clone(), public.clone()))
        });
        let supplied = supplied.collect();
        let verified = self.installed.verified();
        let sender = session(&self.labels, "alice", 0);
        self.world.partitions.insert(self.row.clone(), vec![0]);
        let identity = SpaceIdentity::new(&[2; 32]);
        let (bindings, authority) = Default::default();
        let mut eval = Evaluator::new(
            &verified,
            &self.world,
            &sender,
            &identity,
            &bindings,
            &authority,
        );
        eval.session_inputs = Some(&supplied);
        let mut args = vec![Datum::new(Value::Record(BTreeMap::new()), public)];
        for input in verified.executable().handlers[&handler].state.values() {
            args.push(eval.input(*input, &mut self.labels).unwrap());
        }
        let run = eval.trace_handler(handler, args, 1, &mut self.labels, 1_000_000);
        let run = run.unwrap();
        assert!(run.result.is_ok(), "{:?}", run.result);
        run.observations.stored
    }

    /// Runs the handler `load` in the engine and in the reference interpreter,
    /// which must agree. Returns the run of the engine.
    #[track_caller]
    pub(super) fn load_as_reference(&mut self, source: &str, fuel: u64) -> Run {
        let handler = self.handler("load");
        let verified = self.installed.verified();
        let sender = session(&self.labels, "alice", 0);
        let identity = SpaceIdentity::new(&[2; 32]);
        let bindings = Default::default();
        let authority = Default::default();
        let eval = Evaluator::new(
            &verified,
            &self.world,
            &sender,
            &identity,
            &bindings,
            &authority,
        );
        let public = self.labels.public();
        let event = Datum::new(text(source), public.clone());
        let mut args = vec![Datum::new(Value::Record([(0, event)].into()), public)];
        for input in verified.executable().handlers[&handler].state.values() {
            args.push(eval.input(*input, &mut self.labels).unwrap());
        }
        let mut world = oracle_world(&self.world);
        for (destination, policy) in &self.world.destinations {
            if let Destination::Field(relation, field) = *destination {
                world.destinations.insert(
                    oracle::Destination::Field(relation, field),
                    oracle::WritePolicy {
                        ceiling: policy.ceiling.clone(),
                        integrity: None,
                    },
                );
            }
        }
        let expected = oracle::interpret_handler(
            verified.executable(),
            handler,
            args.iter().map(oracle_value).collect(),
            &Environment {
                origin: Default::default(),
                delegate: None,
                world: &world,
                clearance: sender.clearance(),
                reader: None,
                library: &oracle_library(),
                identity: &identity,
                ingress: 1,
            },
            &mut self.labels,
            fuel,
        )
        .unwrap();
        let run = eval
            .trace_handler(handler, args, 1, &mut self.labels, fuel)
            .unwrap();
        assert_eq!(
            format!("{:?}", run.result),
            format!("{:?}", expected.result)
        );
        assert_eq!(
            format!("{:?}", run.changes),
            format!("{:?}", expected.changes)
        );
        assert_eq!(run.fuel_used, expected.fuel_used);
        assert_eq!(run.fuel_label, expected.fuel_label);
        run
    }

    /// Returns the refusal that `viewer` receives if `run` stores a file of a
    /// space other than `space`.
    pub(super) fn refuse_foreign_files(
        &mut self,
        run: &Run,
        space: &[u8; 32],
        viewer: &str,
    ) -> Option<Disposition> {
        let plan = self.installed.verified().executable();
        run.refuse_foreign_files(space, plan, &clearance(viewer), &mut self.labels)
    }

    pub(super) fn load(&mut self, source: &str) -> Run {
        let event = Datum::new(text(source), self.labels.public());
        self.send("load", Value::Record([(0, event)].into()), "alice")
            .0
    }

    /// Runs each function of one text on a private text in both executors,
    /// which give one result, label and use of fuel. Returns the results.
    pub(super) fn compare_executors(&mut self, source: &str) -> Vec<Result<Datum, String>> {
        let verified = self.installed.verified();
        let plan = verified.executable();
        let is_text = |ty: TypeId| plan.types[ty.0 as usize] == TypeDef::String;
        let functions: Vec<_> = (0..plan.functions.len() as u32)
            .map(FunctionId)
            .filter(|id| {
                let signature = plan.functions[id.0 as usize].signature;
                matches!(
                    &plan.types[signature.0 as usize],
                    TypeDef::Signature { parameters, .. }
                        if matches!(parameters.as_slice(), [ty] if is_text(*ty))
                )
            })
            .collect();
        let private = Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        };
        let private = self.labels.intern(private).unwrap();
        let viewer = session(&self.labels, "alice", 0);
        let identity = SpaceIdentity::new(&[2; 32]);
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified,
            &self.world,
            &viewer,
            &identity,
            &bindings,
            &authority,
        );
        let mut results = vec![];
        for id in functions {
            let args = vec![Datum::new(text(source), private.clone())];
            let expected = oracle_run(&evaluator, id, &args, &mut self.labels);
            let actual = evaluator
                .function(id, args, &mut self.labels, 1_000_000)
                .unwrap();
            assert_eq!(
                format!("{:?}", actual.result),
                format!("{:?}", expected.result),
                "{source}"
            );
            assert_eq!(actual.fuel_used, expected.fuel_used);
            assert_eq!(actual.fuel_label, expected.fuel_label);
            results.push(actual.result.map_err(|error| format!("{error:?}")));
        }
        results
    }

    /// The last text that a run wrote to a field.
    pub(super) fn written(&self, run: &Run, name: &str) -> Value {
        (*self.stored(run, name).value).clone()
    }

    /// The last value that a run wrote to a field, with its label.
    pub(super) fn stored(&self, run: &Run, name: &str) -> Datum {
        let field = self.field(name);
        run.changes
            .iter()
            .rev()
            .find_map(|staged| match &staged.change {
                Edit::Set(_, id, value) if *id == field => Some(value.clone()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("nothing was written: {:?}", run.result))
    }
}

fn clearance(viewer: &str) -> Clearance {
    let person = [Atom::User(viewer.into())];
    let viewer = make_principal(0, &person);
    Clearance::new(&viewer, &[], MemoPosition::default(), None)
}

pub(super) fn text(value: &str) -> Value {
    Value::Text(value.into())
}

#[test]
fn json_text_converts_to_and_from_a_declared_type() {
    let mut app = App::new(JSON_PAGE);
    let run = app.load(
        r#"{"size":20,"note":{"width":1e2,"type":"image"},"limit":-0.5,"kind":"end",
            "extra":[null],"edge":[1,true],
            "items":[{"unit price":2,"id":"\ud800\"","paid":false},{"id":"b","unit price":0}]}"#,
    );
    assert_eq!(app.written(&run, "body"), text("100"));
    assert_eq!(
        app.written(&run, "written"),
        text(
            r#"{"edge":[1,true],"items":[{"id":"\ud800\"","paid":false,"unit price":2},{"id":"b","unit price":0}],"kind":"end","limit":-0.5,"note":{"type":"image","width":100},"size":20}"#
        )
    );
}

#[test]
fn json_that_does_not_match_its_declared_type_names_the_place() {
    let mut app = App::new(JSON_PAGE);
    let valid = r#"{"items":[{"id":"a","unit price":1}],"kind":"page","size":10,"edge":[1,true],"note":{"type":"text","body":"b"},"limit":"all"}"#;
    assert!(app.load(valid).result.is_ok());
    for (from, to, message) in [
        (
            "1}]",
            "\"1\"}]",
            r#" at items[0]["unit price"]: expected a number, found a string"#,
        ),
        (
            "\"id\":\"a\",",
            "",
            " at items[0].id: expected a string, found nothing",
        ),
        (
            "\"a\"",
            "null",
            " at items[0].id: expected a string, found null",
        ),
        (
            "\"unit price\":1",
            "\"unit price\":1,\"paid\":null",
            " at items[0].paid: expected a boolean, found null",
        ),
        (
            "\"page\"",
            "\"other\"",
            r#" at kind: expected "end" or "page", found another string"#,
        ),
        (
            "10",
            "30",
            " at size: expected 10 or 20, found another number",
        ),
        (
            ",true]",
            "]",
            " at edge: expected an array of length 2, found another array",
        ),
        (
            "\"text\"",
            "\"link\"",
            r#" at note: expected an object with "type" set to "text" or "image", found another object"#,
        ),
        (
            "\"b\"",
            "2",
            " at note.body: expected a string, found a number",
        ),
        (
            "\"all\"",
            "\"some\"",
            r#" at limit: expected "all" or a number, found a string"#,
        ),
        (valid, "[]", ": expected an object, found an array"),
        (
            "\"all\"}",
            "\"all\",}",
            ": the text is not valid JSON near character 126",
        ),
    ] {
        assert!(valid.contains(from), "{from}");
        let run = app.load(&valid.replacen(from, to, 1));
        assert_eq!(
            run.result.unwrap_err().fault,
            RunFault::FailedAssertion(format!("JSON.parse{message}").as_str().into())
        );
        assert!(run.changes.is_empty(), "{message}");
    }
}

/// Writes text with a handler whose body is `body`, for one event text.
#[track_caller]
fn stringified(body: &str, source: &str) -> Value {
    let (app, run) = handled(body, source);
    assert!(run.result.is_ok(), "{body}: {:?}", run.result);
    app.written(&run, "out")
}

/// Runs a handler whose body is `body`, for one event text.
fn handled(body: &str, source: &str) -> (App, Run) {
    let pattern = r#"
        import {decode, handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        interface Line { id: string; note?: string }
        type Order = { id: string; note?: string | null };
        type Shape = { kind: "round"; size: number } | { kind: "named"; name: string };
        type Mark = Shape | { kind: "bent"; name: string };
        type State = { out: Default<string, ""> };
        const load = handler<{text: string}, State>(({text}, s) => { BODY });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#;
    let mut app = App::new(&pattern.replace("BODY", body));
    let run = app.load(source);
    (app, run)
}

#[test]
fn json_text_leaves_out_an_absent_field_and_keeps_the_place_of_an_element() {
    for (body, written) in [
        (
            "const x: string | undefined = text || undefined; s.out = JSON.stringify({a: x, b: undefined, c: 1});",
            r#"{"c":1}"#,
        ),
        (
            "const pair: [string | undefined, number] = [text || undefined, 1]; s.out = JSON.stringify(pair);",
            "[null,1]",
        ),
        (
            "const list: (string | undefined)[] = [text || undefined, 'x']; s.out = JSON.stringify(list);",
            r#"[null,"x"]"#,
        ),
    ] {
        assert_eq!(stringified(body, ""), text(written), "{body}");
    }
}

#[test]
fn json_keeps_null_apart_from_a_missing_field() {
    let body = r#"
        const order: { closed: string | null; note?: string | null; tag?: string } = JSON.parse(text);
        const show = (x: string | null | undefined): string =>
            x === undefined ? "absent " : x === null ? "null " : "<" + x + "> ";
        s.out = show(order.closed) + show(order.note) + show(order.tag) + JSON.stringify(order);
    "#;
    for (source, written) in [
        (
            r#"{"closed":null,"note":null}"#,
            r#"null null absent {"closed":null,"note":null}"#,
        ),
        (
            r#"{"closed":null}"#,
            r#"null absent absent {"closed":null}"#,
        ),
        (
            r#"{"closed":"","note":"n","tag":"t"}"#,
            r#"<> <n> <t> {"closed":"","note":"n","tag":"t"}"#,
        ),
    ] {
        assert_eq!(stringified(body, source), text(written), "{source}");
    }
    let copy = |ty| format!("const x: {ty} = JSON.parse(text); s.out = JSON.stringify(x);");
    for (ty, source, message) in [
        (
            "{ closed: string | null }",
            "{}",
            " at closed: expected a string or null, found nothing",
        ),
        (
            "{ closed: string | null }",
            r#"{"closed":1}"#,
            " at closed: expected a string or null, found a number",
        ),
        (
            "{ note?: string }",
            r#"{"note":null}"#,
            " at note: expected a string, found null",
        ),
        (
            "null[]",
            "[null,0]",
            " at [1]: expected null, found a number",
        ),
        (
            "('a' | 'b' | null)[]",
            r#"["c"]"#,
            r#" at [0]: expected "a" or "b" or null, found a string"#,
        ),
        (
            "{ kind: 'a' } | { kind: 'b' } | null",
            r#"{"kind":"c"}"#,
            r#": expected an object with "kind" set to "a" or "b" or null, found an object"#,
        ),
    ] {
        let (_, run) = handled(&copy(ty), source);
        assert_eq!(
            run.result.unwrap_err().fault,
            RunFault::FailedAssertion(format!("JSON.parse{message}").as_str().into()),
            "{ty}"
        );
    }
    for (ty, source) in [
        ("null", "null"),
        ("(number | null)[]", "[1,null]"),
        ("[string | null, number]", "[null,2]"),
        ("('a' | 'b' | null)[]", r#"["b",null]"#),
        (
            "({ kind: 'a' } | { kind: 'b' } | null)[]",
            r#"[null,{"kind":"b"}]"#,
        ),
        ("(string | number | null)[]", r#"["x",null,3]"#),
    ] {
        assert_eq!(stringified(&copy(ty), source), text(source), "{ty}");
    }
}

#[test]
fn decode_gives_a_value_or_a_reason_for_each_item() {
    let body = r#"
        const page: { items: unknown[]; next?: string } = JSON.parse(text);
        const read = (item: unknown): string => {
            const order = decode<Order>(item);
            if (order.status === "rejected") return order.reason;
            return order.value.id + (order.value.note === null ? " null" : order.value.note ?? " absent");
        };
        s.out = page.items.map((item) => read(item)).join("; ") + (page.next ?? "");
    "#;
    assert_eq!(
        stringified(
            body,
            r#"{"next":".","items":[{"note":null,"id":"a","x":[1]},{"id":1},{"id":"b"},null,[],{"id":"c","note":"!"}]}"#,
        ),
        text(
            "a null; decode at id: expected a string, found a number; b absent; \
             decode: expected an object, found null; decode: expected an object, found an array; c!."
        ),
    );
    // An item of a row type is a plain record.
    let body = r#"
        const item: unknown = JSON.parse(text);
        const line = decode<Line>(item);
        s.out = line.status === "fulfilled" ? JSON.stringify(line.value) : line.reason;
    "#;
    assert_eq!(stringified(body, r#"{"id":"a"}"#), text(r#"{"id":"a"}"#));
    assert_eq!(
        stringified(body, r#"{"id":"a","note":null}"#),
        text("decode at note: expected a string, found null")
    );
    // An unknown value keeps its contents.
    let item = r#"{"a":[null,true,-1.5,"\ud800\n\u00e9"],"b":{}}"#;
    let body = "const x: unknown = JSON.parse(text); s.out = JSON.stringify(x);";
    assert_eq!(
        stringified(body, item),
        text(&item.replace(r"\u00e9", "\u{e9}"))
    );
    // Equal values have the same text at every place in a type.
    let item = r#"{"b":[1.0,{"d":1,"c":-0}],"a":0,"a":"x"}"#;
    let kept = r#"{"a":"x","b":[1,{"c":0,"d":1}]}"#;
    for (ty, source, written) in [
        ("unknown", "ITEM", "ITEM"),
        ("unknown[]", "[ITEM, null]", "[ITEM,null]"),
        (
            "{ items: unknown[] | null }",
            r#"{"items":[1],"\u0069tems":[ITEM]}"#,
            r#"{"items":[ITEM]}"#,
        ),
        (
            "{ items: unknown[] | null }",
            r#"{"items":null}"#,
            r#"{"items":null}"#,
        ),
        (
            "{ pair?: [number, unknown] }",
            r#"{"pair":[1, ITEM]}"#,
            r#"{"pair":[1,ITEM]}"#,
        ),
        (
            "{ kind: 'a'; item: unknown } | { kind: 'b' }",
            r#"{"item":ITEM,"kind":"a"}"#,
            r#"{"item":ITEM,"kind":"a"}"#,
        ),
    ] {
        let body = format!("const x: {ty} = JSON.parse(text); s.out = JSON.stringify(x);");
        assert_eq!(
            stringified(&body, &source.replace("ITEM", item)),
            text(&written.replace("ITEM", kept)),
            "{ty}"
        );
    }
    // The outer value still has to match.
    let body = "const x: { item: unknown } = JSON.parse(text); s.out = JSON.stringify(x);";
    let (_, run) = handled(body, "{}");
    assert_eq!(
        run.result.unwrap_err().fault,
        RunFault::FailedAssertion("JSON.parse at item: expected a value, found nothing".into())
    );
}

#[test]
fn both_executors_decode_an_item_and_label_every_part_of_the_result() {
    let mut app = App::new(
        r#"
        import {decode, handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        const order = (text: string) => {
            const item: unknown = JSON.parse(text);
            return decode<{ id: string; lines: (number | null)[] }>(item);
        };
        const copy = (text: string): string => {
            const page: { items: unknown[]; next?: unknown } = JSON.parse(text);
            return `${JSON.stringify(page)}${page.items.length > 1}${page.next === undefined}`;
        };
        const load = handler<{text: string}, State>(({text}, s) => {
            const read = order(text);
            s.out = read.status === "fulfilled" ? read.value.id : copy(text) + read.reason;
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#,
    );
    fn labels(datum: &Datum, found: &mut Vec<TimedLabel>) {
        found.push(datum.label.clone());
        match &*datum.value {
            Value::Union { payload, .. } => labels(payload, found),
            Value::Record(fields) => fields.values().for_each(|field| labels(field, found)),
            Value::Array(items) => items.iter().for_each(|item| labels(item, found)),
            _ => {}
        }
    }
    // The union, its record, the status, and the value with its parts or the
    // reason. An element that can be `null` is a union with a part of its own.
    for (source, parts, copied) in [
        (r#"{"id":"a","lines":[1,null]}"#, 10, false),
        (r#"{"id":1,"items":[{"b":1,"a":-0},null]}"#, 4, true),
        (r#"{"items":[],"next":null}"#, 4, true),
        ("[", 0, false),
    ] {
        let results = app.compare_executors(source);
        let mut found = vec![];
        for result in results.iter().flatten() {
            if matches!(&*result.value, Value::Union { .. }) {
                labels(result, &mut found);
            }
        }
        assert_eq!(found.len(), parts, "{source}");
        for label in found {
            let label = app.labels.resolve(&label).unwrap();
            assert_eq!(
                label.confidentiality(),
                &[vec![Atom::User("alice".into())]],
                "{source}"
            );
        }
        let texts = results.iter().flatten();
        let texts = texts.filter(|result| matches!(&*result.value, Value::Text(_)));
        assert_eq!(texts.count(), usize::from(copied), "{source}");
    }
}

/// `JSON.parse` writes the text of such a value, so its bytes are UTF-8.
#[test]
fn a_value_of_other_bytes_than_utf_8_is_no_json() {
    let app = App::new(
        r#"
        import {decode, handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        const load = handler<{text: string}, State>(({text}, s) => {
            const read = decode<string>(JSON.parse(text) as unknown);
            s.out = read.status;
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
        "#,
    );
    let plan = app.installed.verified().executable();
    let text = |ty: &TypeId| plan.types[ty.0 as usize] == TypeDef::String;
    let shape = |c: &Constant| matches!(c, Constant::Json { ty, .. } if text(ty));
    let shape = ConstantId(plan.constants.iter().position(shape).unwrap() as u32);
    let decode = |bytes: &[u8]| {
        let item = commonfabric_core_ir::plan::Bytes(bytes.to_vec());
        plan.decode_json(shape, &item, &mut Fuel::new(10_000))
    };
    assert_eq!(
        decode(br#""a""#).unwrap(),
        Literal::String { value: "a".into() }
    );
    let refused = decode(b"\"\xff\"").unwrap_err();
    assert!(matches!(refused, JsonError::Operation(_)), "{refused:?}");
}

/// `count` items with `fields` fields each, and their type.
fn items(count: usize, fields: usize, text: &str) -> (String, String) {
    let texts = (1..fields).map(|n| format!(r#""field{n}":"{text}""#));
    let item: Vec<_> = texts.chain([r#""loaves":2"#.into()]).collect();
    let item = format!("{{{}}}", item.join(","));
    let types = (1..fields).map(|n| format!("field{n}: string"));
    let types: Vec<_> = types.chain(["loaves: number".into()]).collect();
    (
        format!("[{}]", vec![item; count].join(",")),
        types.join("; "),
    )
}

/// An event has the fuel to store the page of an importer item by item. It pays
/// for reading the text of each item, also when the page is only a list.
#[test]
fn an_event_decodes_and_stores_a_page_item_by_item() {
    for (count, fields, value, stored) in [
        (100, 3, "abcdefghijkl", true),
        (1_500, 3, "abcdefghijkl", false),
        (100, 20, "abcdefghijkl", true),
        (500, 20, "abcdefghijkl", true),
        (500, 20, "abcdefghijkl", false),
        (500, 20, "日本語日本語日本語日本語", false),
    ] {
        let (items, types) = items(count, fields, value);
        let page = format!(r#"{{"items":{items}}}"#);
        let decoded = "const read = decode<Order>(item);
            if (read.status === 'rejected') throw new Error('refused');
            const order = read.value;";
        let used = [
            ("{ items: Order[] }", "page.items", "const order = item;", &page),
            ("{ items: unknown[] }", "page.items", decoded, &page),
            ("unknown[]", "page", decoded, &items),
        ]
        .map(|(ty, list, read, source)| {
            let store = if stored { "s.orders.push(order);" } else { "" };
            let mut app = App::new(&format!(
                r#"
                import {{decode, handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
                type Order = {{ {types} }};
                type State = {{ out: Default<string, "">; orders: Default<Order[], []> }};
                const load = handler<{{text: string}}, State>(({{text}}, s) => {{
                    const page: {ty} = JSON.parse(text);
                    let loaves = 0;
                    for (const item of {list}) {{ {read} loaves += order.loaves; {store} }}
                    s.out = String(loaves);
                }});
                export default pattern((s: PatternState<State>) => ({{out: s.out, count: s.orders.length, load: load(s)}}));
                "#
            ));
            let run = app.load(source);
            assert!(run.result.is_ok(), "{count} {fields} {ty}: {:?}", run.result);
            assert_eq!(app.written(&run, "out"), text(&(2 * count).to_string()));
            run.fuel_used
        });
        if !stored {
            assert!(2 * used[1] < 5 * used[0], "{count} {fields}: {used:?}");
        }
    }
}

#[test]
fn a_decoded_value_a_reason_and_a_branch_on_them_carry_the_label_of_the_item() {
    let mut app = App::new(
        r#"
        import {decode, handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { raw: Default<string, "">; value: Default<string, "">; reason: Default<string, "">; status: Default<string, ""> };
        const load = handler<void, State>((_, s) => {
            const item: unknown = JSON.parse(s.raw);
            const order = decode<{ id: string }>(item);
            if (order.status === "fulfilled") s.value = order.value.id;
            else s.reason = order.reason;
        });
        const look = handler<void, State>((_, s) => {
            const item: unknown = JSON.parse(s.raw);
            s.status = decode<{ id: string }>(item).status === "fulfilled" ? "yes" : "no";
        });
        export default pattern((s: PatternState<State>) => ({value: s.value, reason: s.reason, status: s.status, load: load(s), look: look(s)}));
    "#,
    );
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap();
    let raw = app.field("raw");
    // The fields that receive the results are public. The status alone tells
    // whether the item matched, so a write that depends on it is refused too.
    for (source, handler) in [
        (r#"{"id":"a"}"#, "load"),
        (r#"{"id":"a"}"#, "look"),
        (r#"{"id":1}"#, "load"),
        (r#"{"id":1}"#, "look"),
    ] {
        let row = app.world.rows.get_mut(&app.row).unwrap();
        let secret = Datum::new(text(source), private.clone());
        row.fields.insert(raw, secret);
        let (run, _) = app.send(handler, Value::Record(BTreeMap::new()), "alice");
        let refused = run.result.unwrap_err();
        assert!(
            matches!(refused.fault, RunFault::WriteRefused(_)),
            "{source} {handler}: {refused:?}"
        );
        assert_eq!(refused.label, private, "{source} {handler}");
    }
}

#[test]
fn json_writes_a_union_after_a_guard_leaves_one_case() {
    let body = r#"
        const shape: Shape = JSON.parse(text);
        if (shape.kind === "round") s.out = JSON.stringify(shape);
        else s.out = JSON.stringify({ was: shape });
    "#;
    for (source, written) in [
        (
            r#"{"size":2,"kind":"round"}"#,
            r#"{"kind":"round","size":2}"#,
        ),
        (
            r#"{"kind":"named","name":"a"}"#,
            r#"{"was":{"kind":"named","name":"a"}}"#,
        ),
    ] {
        assert_eq!(stringified(body, source), text(written), "{source}");
    }
}

#[test]
fn json_writes_a_union_after_a_guard_leaves_some_cases() {
    // Two cases hold the same fields, so only the guard tells them apart.
    let body = r#"
        const mark: Mark = JSON.parse(text);
        if (mark.kind === "round") { s.out = "round"; return; }
        const left: { kind: "named"; name: string } | { kind: "bent"; name: string } = mark;
        let out = JSON.stringify(mark) + JSON.stringify([left]);
        if (left.kind === "bent") {
            const bent: { kind: string; name: string } = left;
            out += bent.kind + JSON.stringify(bent);
        }
        s.out = out;
    "#;
    for (source, written) in [
        (r#"{"kind":"round","size":2}"#, "round"),
        (
            r#"{"kind":"named","name":"a"}"#,
            r#"{"kind":"named","name":"a"}[{"kind":"named","name":"a"}]"#,
        ),
        (
            r#"{"kind":"bent","name":"a"}"#,
            r#"{"kind":"bent","name":"a"}[{"kind":"bent","name":"a"}]bent{"kind":"bent","name":"a"}"#,
        ),
    ] {
        assert_eq!(stringified(body, source), text(written), "{source}");
    }
}

#[test]
fn json_writes_a_guarded_union_that_a_name_declares_as_optional() {
    let body = r#"
        const mark: Mark = JSON.parse(text);
        if (mark.kind === "round") { s.out = "round"; return; }
        const left: { kind: "named"; name: string } | { kind: "bent"; name: string } | undefined = mark;
        if (mark.kind === "bent") { s.out = JSON.stringify([left]); return; }
        const one: { kind: "named"; name: string } | undefined = mark;
        s.out = one === undefined ? "none" : one.name;
    "#;
    for (source, written) in [
        (r#"{"kind":"named","name":"a"}"#, "a"),
        (
            r#"{"kind":"bent","name":"a"}"#,
            r#"[{"kind":"bent","name":"a"}]"#,
        ),
    ] {
        assert_eq!(stringified(body, source), text(written), "{source}");
    }
}

#[test]
fn a_handler_changes_the_array_that_json_parse_or_split_returns() {
    for (body, source, written) in [
        (
            "const xs: number[] = JSON.parse(text); const same = xs; xs.push(3); same.push(4); s.out = JSON.stringify(xs);",
            "[1,2]",
            "[1,2,3,4]",
        ),
        (
            "const xs: string[][] = JSON.parse(text); xs.push(['c']); s.out = JSON.stringify(xs.map((x) => x.length));",
            r#"[["a","b"]]"#,
            "[2,1]",
        ),
        (
            "const read = decode<number[]>(JSON.parse(text) as unknown); if (read.status === 'rejected') return; const xs = read.value.slice(); xs.push(3); s.out = JSON.stringify([xs, read.value]);",
            "[1,2]",
            "[[1,2,3],[1,2]]",
        ),
        (
            "const xs = text.split(','); xs.push('c'); s.out = xs.join('');",
            "a,b",
            "abc",
        ),
    ] {
        assert_eq!(stringified(body, source), text(written), "{body}");
    }
}

#[test]
fn a_handler_reads_a_page_of_a_thousand_records() {
    let page = |count: usize, record: &dyn Fn(usize) -> String| {
        format!("[{}]", (0..count).map(record).collect::<Vec<_>>().join(","))
    };
    let short = |id| format!(r#"{{"id":"order-{id}","loaves":2,"note":"by noon"}}"#);
    let names = [
        "assignee",
        "channel",
        "created_at",
        "description",
        "due_date",
        "estimate",
        "id",
        "labels_text",
        "milestone",
        "notes",
        "owner_id",
        "priority",
        "project",
        "region",
        "reporter",
        "source",
        "status",
        "title",
        "updated_at",
        "url",
    ];
    let long = |_| {
        let fields = names.map(|name| format!(r#""{name}":"abcdefghijkl""#));
        format!("{{{}}}", fields.join(","))
    };
    let row = names.map(|name| format!("{name}: string")).join("; ");
    // A handler has 1,000,000 units, and an event pays for two passes over its text.
    for (ty, last, source, limit) in [
        (
            "id: string; loaves: number; note: string",
            "id",
            page(1000, &short),
            80_000,
        ),
        (
            "id: string; loaves: number; note: string",
            "id",
            page(4096, &short),
            300_000,
        ),
        (row.as_str(), "title", page(1000, &long), 750_000),
    ] {
        let carried = source.len() as u64;
        let mut app = App::new(&format!(
            r#"
            import {{handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
            type State = {{ out: Default<string, ""> }};
            const load = handler<{{text: string}}, State>(({{text}}, s) => {{
                const rows: {{ {ty} }}[] = JSON.parse(text);
                s.out = rows.at(999)?.{last} ?? "";
            }});
            export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));
            "#
        ));
        let run = app.load(&source);
        assert!(run.result.is_ok(), "{:?}", run.result);
        let expected = if last == "id" {
            "order-999"
        } else {
            "abcdefghijkl"
        };
        assert_eq!(app.written(&run, "out"), text(expected));
        assert!(
            run.fuel_used - 2 * carried < limit,
            "{} {carried}",
            run.fuel_used
        );
    }
}

#[test]
fn a_handler_reads_a_text_up_to_the_limit_of_a_string() {
    let body = "const values: string[] = JSON.parse(text); s.out = String(values.length);";
    let source = format!("[\"{}\"]", "a".repeat(1_048_576 - 4));
    assert_eq!(stringified(body, &source), text("1"));
}

#[test]
fn a_json_refusal_is_disclosed_only_to_a_reader_of_the_text() {
    let mut app = App::new(
        r#"
        import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { raw: Default<string, "[]">; count: Default<string, ""> };
        const load = handler<{text: string}, State>(({text}, s) => {
            const page: { count: number } = JSON.parse(text);
            s.count = String(page.count);
        });
        const reload = handler<void, State>((_, s) => {
            const page: { count: number } = JSON.parse(s.raw);
            s.count = String(page.count);
        });
        export default pattern((s: PatternState<State>) => ({count: s.count, load: load(s), reload: reload(s)}));
    "#,
    );
    let message = "JSON.parse: expected an object, found an array";
    let raw = app.field("raw");
    // The text is readable by its owner only.
    for (owner, viewer) in [
        ("alice", "alice"),
        ("alice", "bob"),
        ("bob", "alice"),
        ("bob", "bob"),
    ] {
        let private = app
            .labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User(owner.into())]],
                ..Default::default()
            })
            .unwrap();
        let secret = Datum::new(text("[]"), private.clone());
        let row = app.world.rows.get_mut(&app.row).unwrap();
        row.fields.insert(raw, secret.clone());
        for (name, event) in [
            ("load", Value::Record([(0, secret)].into())),
            ("reload", Value::Record(BTreeMap::new())),
        ] {
            let (run, outcome) = app.send(name, event, viewer);
            assert_eq!(run.branch_label, private, "{name}");
            assert_eq!(run.result.unwrap_err().label, private, "{name}");
            let expected = if owner != viewer {
                Disposition::Undisclosed
            } else if (owner, name) == ("bob", "reload") {
                // Alice cannot read the field that her event names.
                assert!(
                    matches!(outcome, Some(Disposition::Refused { reason }) if reason.class() == ReasonClass::Label)
                );
                continue;
            } else {
                Disposition::Refused {
                    reason: Reason::message(message.encode_utf16().collect()),
                }
            };
            assert_eq!(outcome, Some(expected), "{owner} {viewer} {name}");
        }
    }
}

/// The checker leaves `undefined` out of the type of a value that a guard found
/// present, so every use of the value reads it as present.
#[test]
fn an_optional_field_that_a_check_found_present_is_used_as_its_value() {
    let uses = [
        ("item.list.slice(1).join()", "1,2"),
        ("item.list.slice(item.size).join()", "2"),
        ("item.list.map((n) => n * 2).join(item.code)", "67274"),
        ("item.list.filter((n) => n > 1).length", "2"),
        ("item.list.at(0) ?? 0", "3"),
        ("item.list.includes(item.size)", "true"),
        ("item.list.indexOf(item.size)", "2"),
        ("item.list.with(0, item.size).join()", "2,1,2"),
        ("item.list.concat(item.list).length", "6"),
        ("item.list.reduce((all, n) => all + n, 0)", "6"),
        ("[...item.list, item.size].join()", "3,1,2,2"),
        ("Array.from(item.list).length", "3"),
        ("new Set(item.list).size", "3"),
        ("total(item.list)", "6"),
        ("tail(item.size)", "9"),
        ("item.names.toSorted().join()", "a,b"),
        ("Math.floor(item.half)", "2"),
        ("Math.max(1, item.half)", "2.5"),
        ("Number(item.half)", "2.5"),
        ("Number.isInteger(item.half)", "false"),
        ("Number(item.code)", "7"),
        ("item.half.toString()", "2.5"),
        ("-item.half", "-2.5"),
    ];
    let shown: String = uses.map(|(used, _)| format!("String({used}),\n")).concat();
    let mut app = App::new(&format!(
        r#"
        import {{handler, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
        type Item = {{ list?: number[]; names?: string[]; size?: number; half?: number; code?: string }};
        type State = {{ out: Default<string, ""> }};
        const total = (list: number[]): number => {{
            let sum = 0;
            for (const n of list) sum += n;
            return sum;
        }};
        const tail = (start: number): string => [7, 8, 9].slice(start).join();
        const load = handler<{{text: string}}, State>(({{text}}, s) => {{
            const item: Item = JSON.parse(text);
            if (!item.list || !item.names || !item.code || item.size === undefined || item.half === undefined) {{
                s.out = "absent";
                return;
            }}
            s.out = [{shown}].join("|");
        }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));
    "#
    ));
    let item = r#"{"list":[3,1,2],"names":["b","a"],"size":2,"half":2.5,"code":"7"}"#;
    let expected = uses.map(|(_, expected)| expected).join("|");
    for (item, expected) in [(item, expected.as_str()), ("{}", "absent")] {
        let run = app.load(item);
        assert!(run.result.is_ok(), "{:?}", run.result);
        assert_eq!(app.written(&run, "out"), text(expected));
    }
}

#[test]
fn a_loop_visits_an_optional_list_that_a_check_found_present() {
    let mut app = App::new(
        r#"
        import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, "">; list?: number[] };
        const load = handler<{text: string}, State>(({text}, s) => {
            const item: { list?: number[]; more?: number[] } = JSON.parse(text);
            const list = item.list;
            if (!list) return;
            let out = "";
            for (const n of list) out += `${n}`;
            if (item.more) for (const n of item.more) out += `+${n}`;
            let own: number[] | undefined = out === "" ? undefined : [0];
            if (own) {
                own.push(3);
                out += ":" + own.join();
            }
            s.list = list;
            if (s.list) s.out = out + "=" + s.list.map((n) => n + 1).join();
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#,
    );
    for (item, expected) in [
        (r#"{"list":[1,2]}"#, "12:0,3=2,3"),
        (r#"{"list":[1,2],"more":[5]}"#, "12+5:0,3=2,3"),
    ] {
        let run = app.load(item);
        assert!(run.result.is_ok(), "{:?}", run.result);
        assert_eq!(app.written(&run, "out"), text(expected));
    }
    assert!(app.load("{}").changes.is_empty());
}

#[test]
fn a_handler_converts_a_page_up_to_the_limit_of_a_string() {
    let mut app = App::new(
        r#"
        import {handler, htmlToMarkdown, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        const load = handler<{text: string}, State>(({text}, s) => { s.out = htmlToMarkdown(text); });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#,
    );
    // An event pays for reading its own text. The 1,000,000 units of the
    // handler pay for the result, once to write it and once to store it.
    let item = r#"<li class="entry item"><a href="/a">word</a></li>"#;
    let page = format!("<ul>{}", item.repeat((1_048_576 - 4) / item.len()));
    let run = app.load(&page);
    assert!(run.result.is_ok(), "{:?}", run.result);
    let Value::Text(markdown) = app.written(&run, "out") else {
        panic!("the field holds text");
    };
    assert!(String::from_utf16_lossy(&markdown.to_utf16()).ends_with("- [word](/a)"));
    let hostile = "<b><!--".repeat(1_048_576 / 7);
    assert!(app.load(&hostile).result.is_ok());
    assert!(app.load(&"word ".repeat(90_000)).result.is_ok());
    let refused = app.load(&"word ".repeat(110_000)).result.unwrap_err();
    assert_eq!(refused.fault, RunFault::FuelExhausted);
}

#[test]
fn a_handler_reads_a_large_mail_message() {
    use base64::Engine;
    let app = |argument: &str, raw: &str| {
        App::new(&format!(
            r#"
        import {{handler, parseMail, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
        type State = {{ out: Default<string, ""> }};
        const load = handler<{{raw: {argument}}}, State>(({{raw}}, s) => {{
            const mail = parseMail({raw});
            const size = JSON.stringify(mail.attachments[0]?.content.length ?? 0);
            s.out = `${{mail.subject ?? ""}} ${{mail.text ?? ""}} ${{size}}`;
        }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));
    "#
        ))
    };
    let mail = |size: usize| {
        let file = "QUJD".repeat(size / 4);
        format!(
            "Subject: Report\nContent-Type: multipart/mixed; boundary=b\n\n--b\nContent-Type: \
             multipart/alternative; boundary=c\n\n--c\n\nHello\n--c\nContent-Type: \
             text/html\n\n<p>Hello\n--c--\n--b\nContent-Type: a/b\n\
             Content-Transfer-Encoding: base64\n\n{file}\n--b--\n"
        )
    };
    let shown = |size: usize| text(&format!("Report Hello {}", size / 4 * 3));
    // An event pays for reading the bytes that it carries.
    let mut bytes = app("Uint8Array", "raw");
    let mut load = |size: usize| {
        let raw = Value::Bytes(Bytes(mail(size).into_bytes()));
        let raw = Datum::new(raw, bytes.labels.public());
        let (run, _) = bytes.send("load", Value::Record([(0, raw)].into()), "alice");
        run.result.is_ok().then(|| bytes.written(&run, "out"))
    };
    assert_eq!(load(1_200_000), Some(shown(1_200_000)));
    // It pays for decoding base64. The handler pays for the rest.
    let mut encoded = app("string", "Uint8Array.fromBase64(raw)");
    let mut load = |size: usize| {
        let raw = base64::engine::general_purpose::STANDARD.encode(mail(size));
        let run = encoded.load(&raw);
        match &run.result {
            Ok(_) => Ok(encoded.written(&run, "out")),
            Err(reason) => Err(reason.fault.clone()),
        }
    };
    assert_eq!(load(500_000), Ok(shown(500_000)));
    assert_eq!(load(700_000), Err(RunFault::FuelExhausted));
    // Storing the text costs more than reading a file.
    let mut load = |size: usize| {
        let raw = format!("Subject: Report\n\n{}", "Hello ".repeat(size / 6));
        let raw = base64::engine::general_purpose::STANDARD.encode(raw);
        encoded.load(&raw).result.err().map(|reason| reason.fault)
    };
    assert_eq!(load(300_000), None);
    assert_eq!(load(500_000), Some(RunFault::FuelExhausted));
}

/// Each parse scans the mbox separator without copying it into the result.
/// Only the first can use the allowance for the bytes of the event.
#[test]
fn reading_mail_pays_only_for_the_first_parse() {
    let mut app = App::new(
        r#"
        import {handler, parseMail, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        const load = handler<{raw: Uint8Array}, State>(({raw}, s) => {
            let count = 0;
            for (let i = 0; i < 3; i++) count += parseMail(raw).to.length;
            s.out = JSON.stringify(count);
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#,
    );
    let mut run = |length| {
        let raw = format!(
            "From {}@example.org Tue Dec  1 10:00:00 2026\n\n",
            "x".repeat(length)
        );
        let bytes = Datum::new(Value::Bytes(Bytes(raw.into_bytes())), app.labels.public());
        let (run, _) = app.send("load", Value::Record([(0, bytes)].into()), "alice");
        run.result.err().map(|reason| reason.fault)
    };
    assert_eq!(run(350_000), None);
    assert_eq!(run(400_000), Some(RunFault::FuelExhausted));
    assert_eq!(run(650_000), Some(RunFault::FuelExhausted));
}

#[test]
fn a_mail_address_count_keeps_the_label_of_the_message() {
    let mut app = App::new(
        r#"
        import {handler, parseMail, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        const load = handler<{raw: Uint8Array}, State>(({raw}, s) => {
            s.out = JSON.stringify(parseMail(raw).to.length);
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#,
    );
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap();
    for raw in ["To: ann@example.org\n\n", "\n"] {
        let bytes = Datum::new(
            Value::Bytes(Bytes(raw.as_bytes().to_vec())),
            private.clone(),
        );
        let (run, _) = app.send("load", Value::Record([(0, bytes)].into()), "alice");
        let refused = run.result.unwrap_err();
        assert!(
            matches!(refused.fault, RunFault::WriteRefused(_)),
            "{refused:?}"
        );
        assert_eq!(refused.label, private);
    }
}

/// An address of four bytes is a record with a text.
#[test]
fn every_value_of_a_mail_counts_toward_the_memory_of_a_run() {
    use base64::Engine;
    let run = |times: usize| {
        let mut app = App::new(&format!(
            r#"
        import {{handler, parseMail, pattern, type Default, type PatternState}} from '@commonfabric/pattern-language';
        type State = {{ out: Default<string, ""> }};
        const load = handler<{{raw: string}}, State>(({{raw}}, s) => {{
            const bytes = Uint8Array.fromBase64(raw);
            let count = 0;
            for (let i = 0; i < {times}; i++) count += parseMail(bytes).to.length;
            s.out = JSON.stringify(count);
        }});
        export default pattern((s: PatternState<State>) => ({{out: s.out, load: load(s)}}));
    "#
        ));
        let raw = format!("To: {}\n\n", "a@b,".repeat(4000));
        let run = app.load(&base64::engine::general_purpose::STANDARD.encode(raw));
        match &run.result {
            Ok(_) => Ok(app.written(&run, "out")),
            Err(refused) => Err(refused.fault.clone()),
        }
    };
    assert_eq!(run(2), Ok(text("8000")));
    assert_eq!(run(20), Err(RunFault::ResourceLimit));
}

#[test]
fn markdown_keeps_the_label_of_the_html() {
    let mut app = App::new(
        r#"
        import {handler, htmlToMarkdown, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        const load = handler<{text: string}, State>(({text}, s) => { s.out = htmlToMarkdown(text); });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#,
    );
    let run = app.load("<p>a <b>b</b><!-- c -->");
    assert_eq!(app.written(&run, "out"), text("a **b**"));
    let private = app
        .labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("alice".into())]],
            ..Default::default()
        })
        .unwrap();
    // The field that receives the text is public. A text without visible
    // content is refused too.
    for html in ["<p>a", "<!-- a -->"] {
        let html = Datum::new(text(html), private.clone());
        let (run, _) = app.send("load", Value::Record([(0, html)].into()), "alice");
        let refused = run.result.unwrap_err();
        assert!(
            matches!(refused.fault, RunFault::WriteRefused(_)),
            "{refused:?}"
        );
        assert_eq!(refused.label, private);
    }
}

#[test]
fn a_computed_record_has_the_form_of_the_same_record_in_json() {
    fn wrapped(value: &Datum) -> bool {
        matches!(&*value.value, Value::Some(_)) || value.children().any(wrapped)
    }
    let mut app = App::new(
        r#"
        import {handler, pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
        type State = { out: Default<string, ""> };
        type Item = { mark?: string };
        type Card = { note?: string; item?: Item; items: Item[] };
        const card = (text: string): Card => ({
            note: text === "a" ? text : undefined,
            item: text === "" ? undefined : { mark: text },
            items: [{ mark: text }, {}],
        });
        const read = (text: string): Card => JSON.parse(text);
        const load = handler<{text: string}, State>(({text}, s) => {
            s.out = (card(text).note ?? "none") + JSON.stringify(read(text));
        });
        export default pattern((s: PatternState<State>) => ({out: s.out, load: load(s)}));
    "#,
    );
    let json = r#"{"note":"a","item":{"mark":"b"},"items":[{"mark":"c"},{}]}"#;
    // The other texts are not JSON, so only `card` returns a record. The
    // function that makes the first row of the state returns a list.
    for (text, count) in [("a", 1), ("b", 1), ("", 1), (json, 2)] {
        let results = app.compare_executors(text);
        let records = results.iter().flatten();
        let records: Vec<_> = records
            .filter(|result| matches!(*result.value, Value::Record(_)))
            .collect();
        assert_eq!(records.len(), count, "{text}: {results:?}");
        assert!(!records.iter().any(|record| wrapped(record)), "{records:?}");
    }
}

//! Checks the mail workload's generator and its hand-written floor.

#![cfg(not(target_arch = "wasm32"))]

#[path = "floor.rs"]
mod floor;
#[path = "generate.rs"]
mod generate;

use commonfabric_core_store::binding::RowScope;
use generate::{Generator, Message, Shape};

#[test]
fn generator_repeats_for_a_seed() {
    let first = Generator::new(Shape::default())
        .take(50)
        .collect::<Vec<_>>();
    let again = Generator::new(Shape::default())
        .take(50)
        .collect::<Vec<_>>();
    for (a, b) in first.iter().zip(&again) {
        assert_eq!((&a.key, &a.body, &a.subject), (&b.key, &b.body, &b.subject));
        assert_eq!((a.conversation, a.sent_at), (b.conversation, b.sent_at));
    }
    assert!(
        first
            .windows(2)
            .all(|pair| pair[0].sent_at < pair[1].sent_at)
    );
    assert!(
        first
            .iter()
            .all(|m| m.body.ends_with(&Message::rare_token(m.ordinal)))
    );
}

#[test]
fn header_only_message_keeps_its_rare_token() {
    let shape = Shape {
        body_bytes: 0,
        ..Shape::default()
    };
    let message = Generator::new(shape).nth(4).unwrap();
    assert_eq!(message.body, Message::rare_token(5));
    assert!(message.snippet.len() <= 200);
    assert_eq!(
        message.text_bytes(),
        message.body.len() + message.snippet.len() + message.subject.len() + message.sender.len()
    );
    assert_eq!(
        message.conversation_name(),
        format!("c{}", message.conversation)
    );
}

#[test]
fn capped_body_ends_in_its_rare_token_as_a_word() {
    let shape = Shape {
        body_bytes: 7_300,
        body_cap: 600,
        ..Shape::default()
    };
    for message in Generator::new(shape).take(50) {
        assert!(message.body.len() <= 600);
        let token = Message::rare_token(message.ordinal);
        // A cut paragraph ends before the token, so a search for the token
        // as a word finds the message.
        assert_eq!(message.body.split_whitespace().last(), Some(token.as_str()));
    }
}

#[test]
fn floor_returns_what_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = floor::Floor::create(&dir.path().join("floor.db")).unwrap();
    let mut generator = Generator::new(Shape::default());
    let messages = generator.by_ref().take(120).collect::<Vec<_>>();
    store.write(&messages).unwrap();
    assert_eq!(store.recent().unwrap().1, 50);
    let conversation = messages[7].conversation;
    let expected = messages
        .iter()
        .filter(|m| m.conversation == conversation)
        .count();
    assert_eq!(store.thread(conversation).unwrap().1, expected);
    assert_eq!(store.by_key("msg-0000008").unwrap().1, 1);
    assert_eq!(store.search(&Message::rare_token(8)).unwrap().1, 1);
    assert!(store.search(&generator.common_words(3)).unwrap().1 > 0);
    assert!(store.threads().unwrap().1 <= 50);
    store.update("msg-0000008", "changed").unwrap();
    store.checkpoint().unwrap();
}

#[test]
fn t_lang_27_keyed_changes_and_t_lang_8_atomic_clear() {
    keyed_changes(&[1_000, 10_000]);
}

#[test]
#[ignore = "million-row scale run"]
fn t_core_18_one_thousand_seeks_at_five_sizes() {
    keyed_changes(&[1_000, 10_000, 100_000, 215_000, 1_000_000]);
}

fn compile_pattern(source: &str) -> commonfabric_core_ir::plan::ExecutablePlan {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_ir::plan::decode_executable;
    let response = compile_in_process(&CompileRequest {
        entry: "main.ts".into(),
        modules: [("main.ts".into(), source.into())].into(),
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
    decode_executable(&compiled.plan_bytes).unwrap()
}

fn keyed_changes(sizes: &[u64]) {
    use commonfabric_core_exec::{
        Datum, Row, RowKey, Value, World,
        cfc::Session,
        eval::Evaluator,
        runtime::{Change, Destination, WritePolicy},
    };
    use commonfabric_core_ir::{
        identity::{Id, SpaceIdentity},
        plan::*,
    };
    use commonfabric_core_kernel::{Clearance, LabelDictionary, make_principal};
    use commonfabric_core_verify::verify_plan;
    let source = r#"
import {handler,pattern,type PatternState,type PerSpace,type Default} from '@commonfabric/pattern-language';
interface Item { key:number }
interface State { rows:PerSpace<Default<Item[],[]>> }
const update=handler<{batch:number[]},State>(({batch},s)=>{
    for(const key of batch){
        const row=s.rows.find(r=>r.key===key);
        if(row===undefined) s.rows.push({key});
        else row.key=key;
    }
});
const clear=handler<void,State>((_,s)=>{ for(const row of s.rows.slice()) s.rows.remove(row); });
export default pattern((s:PatternState<State>)=>({update:update(s),clear:clear(s)}));
"#;
    let plan = compile_pattern(source);
    let verified = verify_plan(&plan).unwrap();
    let (&update, update_def) = plan
        .handlers
        .iter()
        .find(|(_, d)| !d.effects.creates.is_empty())
        .unwrap();
    let (&clear, _) = plan
        .handlers
        .iter()
        .find(|(_, d)| !d.effects.removes.is_empty())
        .unwrap();
    let relation = *update_def.effects.creates.iter().next().unwrap();
    let field = *plan.relations[&relation].fields.keys().next().unwrap();
    let TypeDef::Row { fields } = &plan.types[update_def.argument_row_type.0 as usize] else {
        panic!()
    };
    let batch = fields.keys().next().unwrap().0;
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let session = Session::authenticated(
        "Ada".into(),
        public.clone(),
        Clearance::new(&make_principal(0, &[]), &[], Default::default(), None),
        vec![],
        vec![],
        0,
    );
    let identity = SpaceIdentity::new(&[1; 32]);
    let write = WritePolicy {
        ceiling: public.clone(),
        integrity: None,
    };
    let mut world = World {
        existence: [(relation, public.clone())].into(),
        field_labels: [((relation, field), public.clone())].into(),
        destinations: [
            (Destination::Field(relation, field), write.clone()),
            (Destination::Membership(relation), write),
        ]
        .into(),
        ..Default::default()
    };
    let value = |n: f64| Datum::new(Value::Number(Number::new(n)), public.clone());
    let event = Datum::new(
        Value::Record(
            [(
                batch,
                Datum::new(
                    Value::Array((0..1000).map(|n| value(n as f64 - 500.)).collect()),
                    public.clone(),
                ),
            )]
            .into(),
        ),
        public.clone(),
    );
    let mut fuel = None;
    for &size in sizes {
        for n in world.rows.len() as u64..size {
            let mut id = [0; 32];
            id[..8].copy_from_slice(&n.to_be_bytes());
            world.rows.insert(
                RowKey {
                    relation,
                    id: Id::from_bytes(id),
                },
                Row {
                    existence: public.clone(),
                    fields: [(field, value(n as f64))].into(),
                },
            );
        }
        let inputs = Default::default();
        let policies = Default::default();
        let evaluator = Evaluator::new(&verified, &world, &session, &identity, &inputs, &policies);
        let run = evaluator
            .trace_handler(update, vec![event.clone()], 0, &mut labels, 1_000_000)
            .unwrap();
        assert!(run.result.is_ok(), "{:?}", run.result);
        assert_eq!(run.observations.ranges.len(), 1000);
        assert!(run.observations.scans.is_empty());
        assert_eq!(
            run.changes
                .iter()
                .filter(|e| matches!(e.change, Change::Create(..)))
                .count(),
            500
        );
        assert_eq!(
            run.changes
                .iter()
                .filter(|e| matches!(e.change, Change::Set(..)))
                .count(),
            500
        );
        assert_eq!(*fuel.get_or_insert(run.fuel_used), run.fuel_used);
        let clear = evaluator
            .trace_handler(
                clear,
                vec![Datum::new(
                    Value::Record(Default::default()),
                    public.clone(),
                )],
                1,
                &mut labels,
                1_000_000,
            )
            .unwrap();
        assert_eq!(
            clear.changes.len() as u64,
            if clear.result.is_ok() { size } else { 0 }
        );
    }
}

#[test]
fn t_view_26_first_row_windows_match_recomputation() {
    use commonfabric_core_exec::{
        Datum, Row, RowKey, Value, World,
        cfc::Session,
        eval::{Evaluator, indexed::sorted_window},
    };
    use commonfabric_core_ir::{
        identity::{Id, SpaceIdentity},
        plan::*,
    };
    use commonfabric_core_kernel::{Clearance, LabelDictionary, make_principal};
    use commonfabric_core_store::{
        binding::{Row as Stored, Store},
        schema::{Index, RelationKey, Value as Column},
    };
    let plan = compile_pattern(
        r#"
import {pattern,type PatternState,type PerSpace,type Default} from '@commonfabric/pattern-language';
interface Message { conversation:number; sentAt:number }
interface State { messages:PerSpace<Default<Message[],[]>> }
const newest = (a:Message,b:Message)=>b.sentAt-a.sentAt;
export default pattern((state:PatternState<State>)=>{
    const {messages}=state;
    const conversations=[...new Set(messages.map(m=>m.conversation))];
    return {threads:conversations.map(c=>messages.filter(m=>m.conversation===c).toSorted(newest)[0])
        .toSorted(newest).slice(0,50).map(m=>({conversation:m.conversation,sentAt:m.sentAt}))};
});
"#,
    );
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let (query, window) = plan
        .queries
        .keys()
        .find_map(|&q| Some((q, sorted_window(&plan, q)?)))
        .unwrap();
    let relation = window.relation;
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let Index::Declared(index) = window.first.as_ref().unwrap().grouped else {
        panic!()
    };
    let IndexDef::Ordered { keys } = &plan.relations[&relation].indexes[&SearchIndexId(index)]
    else {
        panic!()
    };
    let column = |n: usize| match keys[n].column {
        OrderColumn::Field { field } => field,
        _ => panic!(),
    };
    let (group, rank) = (column(0), column(1));
    let mut store = Store::open_in_memory().unwrap();
    store.install_plan(&plan).unwrap();
    let indexes = store.indexes(key).unwrap();
    let mut reader = store.reader().unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let viewer = Session::authenticated(
        "Ada".into(),
        public.clone(),
        Clearance::new(&make_principal(0, &[]), &[], Default::default(), None),
        vec![],
        vec![],
        0,
    );
    let identity = SpaceIdentity::new(&[1; 32]);
    let empty = || World {
        existence: [(relation, public.clone())].into(),
        field_labels: [
            ((relation, group), public.clone()),
            ((relation, rank), public.clone()),
        ]
        .into(),
        ..Default::default()
    };
    let mut all = empty();
    let evaluate = |w: &World, labels: &mut LabelDictionary| {
        Evaluator::new(
            &verified,
            w,
            &viewer,
            &identity,
            &Default::default(),
            &Default::default(),
        )
        .query(query, &[], labels, 100_000_000, &mut Default::default())
        .unwrap()
    };
    // Compare the full readable input with the selected rows after each
    // commit. The final commit adds one readable and two withheld rows,
    // including the entire group 52, to the otherwise public relation. Rows
    // from 10,060 on belong to the group of `NaN`.
    for batch in [
        Vec::new(),
        (1..=51).map(|n| (n, n, n)).collect(),
        vec![(52, 1, 51)],
        (53..=10_052).map(|n| (n, 1, n)).collect(),
        vec![(10_053, 2, 20_000)],
        vec![(10_060, 0, 20_100), (10_061, 0, 20_200)],
        vec![
            (10_054, 3, 21_000),
            (10_055, 3, 22_000),
            (10_056, 52, 23_000),
        ],
    ] {
        let mut mixed = false;
        store
            .write(|writer| {
                for (n, g, r) in batch {
                    let n = n as u64;
                    let g = if n < 10_060 { g as f64 } else { f64::NAN };
                    let mut id = [0; 32];
                    id[..8].copy_from_slice(&n.to_be_bytes());
                    let row = RowKey {
                        relation,
                        id: Id::from_bytes(id),
                    };
                    let class = match n {
                        10_054 => 1,
                        10_055 | 10_056 => 2,
                        _ => 0,
                    };
                    mixed |= class != 0;
                    if class != 2 {
                        all.row_order.insert(row.clone(), (n, public.clone()));
                        let value = |v| Datum::new(Value::Number(Number::new(v)), public.clone());
                        all.rows.insert(
                            row,
                            Row {
                                existence: public.clone(),
                                fields: [(group, value(g)), (rank, value(r as f64))].into(),
                            },
                        );
                    }
                    writer.upsert(
                        key,
                        &Stored {
                            id,
                            owner: [1; 32],
                            issuer: None,
                            partition: 0,
                            expiry: None,
                            version: 1,
                            labels: Default::default(),
                            occurrence: Some(n.to_be_bytes().to_vec()),
                            fields: [
                                (group.0, Column::number(g)),
                                (rank.0, Column::number(r as f64)),
                            ]
                            .into(),
                            field_labels: [(group.0, class)].into(),
                            reference_labels: Default::default(),
                            visibility: indexes
                                .iter()
                                .map(|&i| {
                                    (
                                        i,
                                        if i == Index::Declared(index) {
                                            class
                                        } else {
                                            0
                                        },
                                    )
                                })
                                .collect(),
                        },
                    )?;
                }
                Ok(())
            })
            .unwrap();
        let mut selected = empty();
        let page = reader
            .read(|s| {
                if !mixed {
                    return window.seek(s, key, RowScope::space([1; 32]), 0, &[], |_| true);
                }
                let first = window.first.as_ref().unwrap();
                first.readable(
                    s,
                    commonfabric_core_store::binding::groups::Groups {
                        relation: key,
                        scope: RowScope::space([1; 32]),
                        time: 0,
                        ordered: window.index,
                        grouped: first.grouped,
                    },
                    &[0],
                    &[0, 1],
                    50,
                )
            })
            .unwrap()
            .unwrap();
        for (i, stored) in page.into_iter().enumerate() {
            let k = RowKey {
                relation,
                id: Id::from_bytes(stored.id),
            };
            selected
                .row_order
                .insert(k.clone(), (i as u64, public.clone()));
            selected.rows.insert(k.clone(), all.rows[&k].clone());
        }
        let expected = evaluate(&all, &mut labels);
        let actual = evaluate(&selected, &mut labels);
        assert_eq!(actual.existence, expected.existence);
        let records = |output: commonfabric_core_exec::eval::QueryOutput| {
            output
                .rows
                .into_iter()
                .map(|row| (row.id, row.record))
                .collect::<Vec<_>>()
        };
        assert_eq!(records(actual), records(expected));
    }
}

#[test]
fn undefined_search_observes_the_slice_bound_even_without_hits() {
    use commonfabric_core_exec::{
        Datum, Refusal, Value, World,
        cfc::Session,
        eval::{
            Evaluator,
            postings::{Postings, Site},
        },
    };
    use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
    use commonfabric_core_kernel::{Atom, Clearance, Label, LabelDictionary, make_principal};
    use commonfabric_core_store::binding::Store;

    let plan = compile_pattern(
        r#"
import {pattern,searchText,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {messages:Default<{subject:string}[],[]>; end:Default<number,5>};
export default pattern((s:PatternState<State>)=>({
    hits:searchText(s.messages,"",{fields:m=>[m.subject]}).slice(0,s.end)
}));
"#,
    );
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let (&id, query) = plan
        .queries
        .iter()
        .find(|(_, q)| Site::windowed(&plan, q).is_some())
        .unwrap();
    // Source text requires a string. Supply the undefined value directly at
    // the postings boundary and compare with the empty string's full window.
    let mut empty = query.clone();
    let Operator::RecomputedSearch { target, .. } = &mut empty.nodes[1].operator else {
        unreachable!()
    };
    let unit = plan
        .constants
        .iter()
        .position(|c| {
            matches!(
                c,
                Constant::Value {
                    value: Literal::Unit,
                    ..
                }
            )
        })
        .unwrap();
    *target = QueryArgument::Constant {
        id: ConstantId(unit as u32),
    };
    let site = Site::windowed(&plan, &empty).unwrap();
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let ada = Atom::User("Ada".into());
    let viewer = Session::authenticated(
        "Ada".into(),
        public.clone(),
        Clearance::new(
            &make_principal(0, std::slice::from_ref(&ada)),
            &[],
            Default::default(),
            None,
        ),
        vec![],
        vec![],
        0,
    );
    let private = |user| Label {
        confidentiality: vec![vec![user]],
        ..Default::default()
    };
    let admitted = labels.intern(private(ada)).unwrap();
    let withheld = labels.intern(private(Atom::User("other".into()))).unwrap();
    let mut world = World {
        existence: [(site.relation, public.clone())].into(),
        ..Default::default()
    };
    let identity = SpaceIdentity::new(&[1; 32]);
    Store::open_in_memory()
        .unwrap()
        .read(|snapshot| {
            let source = Postings {
                snapshot,
                sites: &[(id, site)].into(),
                classes: &std::collections::BTreeMap::new(),
                expired: &Default::default(),
            };
            for (label, expected) in [
                (public.clone(), Some((0, public))),
                (admitted.clone(), Some((0, admitted))),
                (withheld, None),
            ] {
                world.query_parameters.insert(
                    (id, query.parameters[0].id),
                    Datum::new(Value::Number(Number::new(5.0)), label),
                );
                let mut read = |indexed: bool| {
                    let bindings = Default::default();
                    let authority = Default::default();
                    let mut eval = Evaluator::new(
                        &verified, &world, &viewer, &identity, &bindings, &authority,
                    );
                    eval.postings = indexed.then_some(&source);
                    eval.query(id, &[], &mut labels, 100_000, &mut Default::default())
                        .map(|out| (out.rows.len(), out.existence))
                };
                for indexed in [false, true] {
                    let result = read(indexed);
                    match &expected {
                        Some(value) => assert_eq!(&result.unwrap(), value),
                        None => assert!(matches!(result, Err(Refusal::Denied(_)))),
                    }
                }
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn t_tgt_14_mail_text_search_uses_declared_columns() {
    use commonfabric_core_ir::plan::*;
    let plan = compile_pattern(include_str!("main.ts"));
    let sites = plan
        .queries
        .values()
        .filter_map(|q| commonfabric_core_exec::eval::postings::Site::new(&plan, q, 0))
        .collect::<Vec<_>>();
    assert_eq!(sites.len(), 1);
    let site = &sites[0];
    let (id, fields) = plan.relations[&site.relation]
        .indexes
        .values()
        .find_map(|i| match i {
            IndexDef::Text { site, fields, .. } => Some((site, fields)),
            _ => None,
        })
        .unwrap();
    assert!(
        site.columns()
            .iter()
            .copied()
            .eq(fields.iter().map(|f| f.column))
    );
    assert_eq!(fields.len(), 3);
    assert_eq!(
        plan.interface.collection_read_sites[id],
        CollectionRead::TextSearch {
            relations: [site.relation].into(),
            indexed: true
        }
    );
    assert!(
        plan.interface.relation_work_sites[id]
            .relations_scanned
            .is_empty()
    );
}

#[test]
fn thread_list_subscribers_have_a_bounded_first_delivery() {
    // A scan of the complete conversation list would refuse the baseline
    // once the message count exceeds the language's array bound.
    let plan = compile_pattern(include_str!("main.ts"));
    let grouped = plan
        .views
        .values()
        .filter_map(|view| commonfabric_core_exec::eval::indexed::sorted_window(&plan, view.query))
        .filter(|window| window.first.is_some())
        .map(|window| window.rows)
        .collect::<Vec<_>>();
    assert_eq!(grouped, [Some(50)]);
}

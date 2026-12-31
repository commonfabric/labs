//! Independent message providers and indexed, ordered occurrence windows.

use super::*;
use commonfabric_core_exec::runtime::Staged;
use commonfabric_core_store::{
    instances::{Column, InterfaceCell, InterfaceRow, Labeled, Link, Mark},
    schema::RelationKey,
    schema::{Value as Stored, key::Kind},
};
use std::collections::BTreeMap;

fn whisper(
    space: &mut Space,
    sender: (&Declaration, &State),
    body: &Declaration,
    chat: (&Declaration, &State),
    summary: &str,
) -> (State, Frame, Run) {
    let (source, parent) = sender;
    let (d, lunch) = chat;
    space.ingress += 1;
    let mut f = space.read(source, parent, "Ada");
    let verb = source.handler("sendWhisper").unwrap();
    let ceiling = f.creation_channel(source, verb).unwrap();
    let event = space.datum(space.record(vec![text(summary)]));
    let sent = f
        .run(
            source,
            &space.identity,
            &mut space.labels,
            verb,
            event,
            space.ingress,
        )
        .unwrap();
    let creation = sent
        .changes
        .iter()
        .find(|s| matches!(s.change, Change::CreateInstance { .. }))
        .unwrap();
    let instance = parent
        .instantiate(source, body, creation, &space.identity, &space.labels)
        .unwrap();
    record_instance(body.name, instance.id);
    let delivery = sent
        .changes
        .iter()
        .find(|s| matches!(s.change, Change::SendMember(..)))
        .unwrap();
    let mut dest = space.read(d, lunch, "Ada");
    let (handler, event) = dest
        .receive(source, d, delivery, &mut space.labels, |site, _, _| {
            named(source, site)
        })
        .unwrap();
    dest.protect_occurrence(
        d,
        d.relation("messages").unwrap(),
        &ceiling,
        &mut space.labels,
    )
    .unwrap();
    let posted = dest
        .run(
            d,
            &space.identity,
            &mut space.labels,
            handler,
            event,
            space.ingress,
        )
        .unwrap();
    (instance, dest, posted)
}

pub(super) fn protected_post() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut space = Space::new(&store);
    let chat = Program::load(&mut store, "chat");
    let d = chat.decl();
    let mut lunch = space.create(
        &d,
        vec![
            ("participants", space.roster(&["Ada", "Bea", "Cy"])),
            ("installers", space.roster(&["Ada"])),
        ],
    );
    let sender = Program::load(&mut store, "whisper");
    let p = sender.decl();
    let linked = linked(&store, &sender);
    let body = Declaration {
        plan: linked.verified(),
        name: &sender.bundle.linked_names[0],
        lock: p.lock,
    };
    let source = space.create(
        &p,
        vec![("chat", handle(lunch.id)), ("recipient", principal("Bea"))],
    );
    let (instance, dest, posted) = whisper(&mut space, (&p, &source), &body, (&d, &lunch), "quiet");
    let key = created(&posted);
    lunch.commit(&d, dest, &posted).unwrap();
    for viewer in ["Ada", "Bea", "Cy"] {
        let f = space.read(&d, &lunch, viewer);
        let summary = space.output(&body, &instance, viewer, "summary");
        if viewer == "Cy" {
            assert!(summary.is_err());
            assert!(!f.world.rows.contains_key(&key));
            assert!(!f.world.row_order.contains_key(&key));
        } else {
            assert_eq!(summary.unwrap(), text("quiet"));
            assert_eq!(
                *f.world.rows[&key].fields[&d.field(key.relation, "poster").unwrap()].value,
                principal("Ada")
            );
        }
    }
}

const KINDS: [&str; 10] = [
    "text",
    "poll",
    "task",
    "link",
    "secret",
    "restricted-poll",
    "announcement",
    "image",
    "checklist",
    "whisper",
];

fn create_body(s: &mut Space, d: &Declaration, kind: &str, index: usize, document: Id) -> State {
    let participants = s.roster(&["Ada", "Bea", "Cy"]);
    let activity = number(1_700_000_000. + index as f64);
    let label = text("Lunch");
    let team = s.roster(&["Ada", "Bea"]);
    let mut inputs = match kind {
        "poll" | "restricted-poll" => vec![
            (
                "readers",
                if kind == "poll" {
                    participants.clone()
                } else {
                    team.clone()
                },
            ),
            ("voters", if kind == "poll" { participants } else { team }),
        ],
        "task" => {
            let mut values = vec![
                ("participants", participants),
                ("title", label),
                ("assignee", principal("Ada")),
                ("note", text("private")),
            ];
            if !(index / 10).is_multiple_of(10) {
                values.push(("due", number(index as f64)))
            }
            values
        }
        "link" => vec![("document", handle(document))],
        "secret" => vec![
            ("sender", principal("Ada")),
            ("recipient", principal("Bea")),
            ("content", text("Lunch\nPrivate")),
        ],
        "image" => vec![
            ("participants", participants),
            ("caption", label),
            ("source", text("lunch.png")),
        ],
        "checklist" => vec![("participants", participants)],
        "sticker" => vec![
            ("participants", participants),
            ("summary", label),
            ("glyph", text("★")),
        ],
        "text" | "announcement" => vec![("participants", participants), ("summary", label)],
        _ => unreachable!(),
    };
    if kind != "link" {
        inputs.push(("activity", activity))
    }
    if kind == "announcement" {
        use commonfabric_core_kernel::{IntegrityAtom, Label};
        s.ingress += 1;
        let id = mint_instance(&s.identity, s.ingress, SiteId(d.plan.hash().0), 0);
        // The workload's trusted moderator fixture attests Ada's own message only.
        let evidence = s
            .labels
            .intern(Label {
                integrity: vec![IntegrityAtom::PolicyCertified {
                    policy_id: "ModeratorAuthored".into(),
                    enforcer: None,
                }],
                ..Default::default()
            })
            .unwrap();
        let bindings = inputs
            .into_iter()
            .map(|(k, v)| {
                let mut value = s.datum(v);
                if k == "summary" {
                    value.label = evidence.clone();
                }
                (d.input(k).unwrap(), value)
            })
            .collect();
        record_instance(d.name, id);
        return State::new(d, id, bindings, &s.labels).unwrap();
    }
    let state = s.create(d, inputs);
    let (relation, field) = match kind {
        "poll" | "restricted-poll" => ("choices", "name"),
        "checklist" => ("items", "title"),
        _ => return state,
    };
    let r = d.relation(relation).unwrap();
    let f = d.field(r, field).unwrap();
    state
        .with_collection(
            d,
            r,
            ["Soup", "Salad"]
                .map(|v| [(f, s.datum(text(v)))].into())
                .into(),
            &s.identity,
            &s.labels,
        )
        .unwrap()
}

fn append(space: &mut Space, d: &Declaration, frame: &Frame, id: Id) -> Staged {
    space.ingress += 1;
    let event = space.datum(space.record(vec![handle(id)]));
    frame
        .append(
            d,
            &space.identity,
            &mut space.labels,
            d.handler("post").unwrap(),
            event,
            space.ingress,
        )
        .unwrap()
}

pub(super) fn ordered_windows() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.prepare_instances().unwrap();
    let chat = Program::load(&mut store, "chat");
    let d = chat.decl();
    let mut s = Space::new(&store);
    let lunch = s.create(
        &d,
        vec![
            ("participants", s.roster(&["Ada", "Bea", "Cy"])),
            ("installers", s.roster(&["Ada"])),
        ],
    );
    let frame = s.read(&d, &lunch, "Ada");
    let programs = KINDS.map(|entry| Program::load(&mut store, entry));
    let imported = linked(&store, &programs[9]);
    let mut declarations = programs.each_ref().map(Program::decl);
    let sender = programs[9].decl();
    declarations[9] = Declaration {
        plan: imported.verified(),
        name: &programs[9].bundle.linked_names[0],
        lock: sender.lock,
    };
    let source = s.create(
        &sender,
        vec![("chat", handle(lunch.id)), ("recipient", principal("Bea"))],
    );
    let document = Program::load(&mut store, "document");
    let doc = document.decl();
    let document = s.create(
        &doc,
        vec![
            ("editors", s.roster(&["Ada"])),
            ("title", text("Lunch")),
            ("activity", number(42.)),
        ],
    );
    let override_source = s.create(
        &doc,
        vec![
            ("editors", s.roster(&["Ada"])),
            ("title", text("Picnic")),
            ("activity", number(42.)),
        ],
    );
    let mut windows = vec![];
    for size in [1000, 10000] {
        let cy = s.read(&d, &lunch, "Cy");
        let mut occurrences = Vec::new();
        let mut activity_counters = commonfabric_core_exec::eval::EvalCounters::default();
        let mut activity = Vec::new();
        let mut latest = BTreeMap::new();
        for index in 10000 - size..10000 {
            s.ingress = index as u64 * 2 + 100;
            let slot = index % 10;
            let provider = &declarations[slot];
            let (body, posted) = if slot == 9 {
                let (body, _, mut posted) =
                    whisper(&mut s, (&sender, &source), provider, (&d, &lunch), "Lunch");
                (body, posted.changes.pop().unwrap())
            } else {
                let body = create_body(&mut s, provider, KINDS[slot], index, document.id);
                let posted = append(&mut s, &d, &frame, body.id);
                (body, posted)
            };
            let Change::Create(key, created) = posted.change else {
                panic!()
            };
            let via = d.field(key.relation, "body").unwrap();
            assert_eq!(*created.fields[&via].value, handle(body.id));

            assert_eq!(
                s.labels
                    .can_access_id(cy.session.clearance(), &created.existence)
                    .unwrap(),
                slot != 9
            );
            let mut snapshot = s.read(provider, &body, "Ada");
            if KINDS[slot] == "link" {
                let value = s
                    .read(&doc, &document, "Ada")
                    .export(
                        &doc,
                        &s.identity,
                        &mut s.labels,
                        "activity",
                        &mut activity_counters,
                    )
                    .unwrap();
                snapshot
                    .bind_export(provider, "document", &doc, &value)
                    .unwrap();
            }
            let value = snapshot
                .export(
                    provider,
                    &s.identity,
                    &mut s.labels,
                    "activity",
                    &mut activity_counters,
                )
                .unwrap()
                .datum;
            let Value::Number(n) = *value.value else {
                panic!("Expected activity in seconds")
            };
            let seconds = f64::from_bits(n.bits());
            assert_eq!(seconds.fract(), 0.);
            // The fixture uses integer seconds. The low digits break ties
            // in stored order, independently of random occurrence identifiers.
            let rank = (seconds as i64).checked_mul(10000).unwrap() - index as i64;
            activity.push((rank, value.label, key.id));
            occurrences.push((
                key.id,
                body.id,
                provider.plan.hash(),
                created.existence,
                index,
            ));
            if index >= 9950 {
                latest.insert(body.id, (slot, body));
            }
        }
        let mut labels = commonfabric_core_store::labels::LabelStore::open(&store).unwrap();
        let classes = labels
            .write(&mut store, |tx| {
                occurrences
                    .iter()
                    .map(|(_, _, _, label, _)| {
                        tx.intern_class_shape(s.labels.resolve(label).unwrap())
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap();
        let ranks = labels
            .write(&mut store, |tx| {
                activity
                    .iter()
                    .map(|(rank, label, _)| {
                        Ok(Labeled {
                            value: Stored::Int(*rank),
                            label: tx.intern_class_shape(s.labels.resolve(label).unwrap())?,
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()
            })
            .unwrap();
        let mut resolved = BTreeMap::new();
        for (id, label) in classes.iter().zip(occurrences.iter().map(|v| &v.3)).chain(
            ranks
                .iter()
                .map(|v| &v.label)
                .zip(activity.iter().map(|v| &v.1)),
        ) {
            resolved.insert(*id, label.clone());
        }
        let index = [(FieldId(0), Kind::Int), (FieldId(1), Kind::Int)].into();
        store.take_work();
        for (batch, labels) in occurrences.chunks(50).zip(classes.chunks(50)) {
            store
                .write(|writer| {
                    for ((key, id, plan, _, position), &class) in batch.iter().zip(labels) {
                        let value = Labeled {
                            label: class,
                            value: Stored::Int(*position as i64),
                        };
                        writer.put_interface(
                            lunch.id,
                            *key,
                            &InterfaceRow {
                                instance: *id.as_bytes(),
                                plan: plan.0,
                                existence: class,
                                allow_skip: false,
                                fields: [
                                    (0, InterfaceCell::Value(value)),
                                    (
                                        1,
                                        InterfaceCell::Value(
                                            ranks[*position - (10000 - size)].clone(),
                                        ),
                                    ),
                                ]
                                .into(),
                            },
                            &index,
                            &[],
                        )?;
                    }
                    Ok(())
                })
                .unwrap();
        }
        let writes = store.take_work();
        let mut reader = store.reader().unwrap();
        reader.take_work();
        let mut rows = vec![];
        reader
            .read(|snap| {
                snap.scan_interface(lunch.id, FieldId(0), true, |key, item| {
                    rows.push((key, Id::from_bytes(item.instance), PlanHash(item.plan)));
                    Ok(rows.len() < 50)
                })
            })
            .unwrap();
        let reads = reader.take_work();
        assert_eq!(
            rows,
            occurrences
                .iter()
                .rev()
                .take(50)
                .map(|v| (v.0, v.1, v.2))
                .collect::<Vec<_>>()
        );
        let mut shape = commonfabric_core_exec::instances::Shape::default();
        for id in [0, 1] {
            shape.fields.insert(
                FieldId(id),
                commonfabric_core_exec::instances::Field::required(Kind::Int),
            );
        }
        let view = ViewId(d.lock.views.active[&format!("{}.[UI]/list/1", d.name)]);
        let interface = commonfabric_core_exec::members::Interface::new(
            lunch.id,
            view,
            shape,
            Default::default(),
        )
        .unwrap();
        activity.sort_by_key(|(rank, _, _)| std::cmp::Reverse(*rank));
        let mut active_count = 0;
        for (viewer, session) in [("Ada", &frame.session), ("Cy", &cy.session)] {
            use commonfabric_core_exec::members::{Read, Window, Work};
            let mut work = Work::default();
            reader.take_work();
            let mut access = Read {
                classes: &resolved,
                clearance: session.clearance(),
                labels: &mut s.labels,
                mode: RowSetMode::Strict,
                audit: &mut |_| panic!("Strict listing cannot omit"),
            };
            let active = reader.read(|snapshot| {
                interface.window(
                    snapshot,
                    &mut access,
                    &Window {
                        order: FieldId(1),
                        descending: true,
                        predicates: Default::default(),
                        limit: 50,
                    },
                    &mut work,
                    |_| true,
                )
            });
            let io = reader.take_work();
            assert_eq!((work.plans_loaded, work.plan_evals), (0, 0));
            if viewer == "Ada" {
                let ids = active
                    .unwrap()
                    .into_iter()
                    .map(|v| v.occurrence)
                    .collect::<Vec<_>>();
                assert_eq!(
                    ids,
                    activity.iter().take(50).map(|v| v.2).collect::<Vec<_>>()
                );
                assert_eq!(work.rows_read, 50);
                active_count = io.rows_read;
            } else {
                assert_eq!(active.unwrap_err().to_string(), "Interface read refused");
            }
            println!(
                "{}",
                json!({"stage":"active","size":size,"viewer":viewer,"store_rows":io.rows_read,"store_read_bytes":io.bytes_read,"evaluations":work.plan_evals,"plans_loaded":work.plans_loaded,"rows_examined":work.rows_read,"maintenance_queries":activity_counters.query_evaluations})
            );
        }
        for (viewer, session) in [("Ada", &frame.session), ("Cy", &cy.session)] {
            let mut visible = Vec::new();
            reader.take_work();
            reader
                .read(|snap| {
                    snap.scan_interface(lunch.id, FieldId(0), false, |id, row| {
                        if s.labels
                            .can_access_id(session.clearance(), &resolved[&row.existence])
                            .unwrap()
                        {
                            visible.push(id);
                        }
                        Ok(true)
                    })
                })
                .unwrap();
            let scan = reader.take_work();
            let expected = occurrences
                .iter()
                .filter(|v| viewer != "Cy" || v.4 % 10 != 9)
                .map(|v| v.0)
                .collect::<Vec<_>>();
            assert_eq!(expected, visible);
            println!(
                "{}",
                json!({"stage":"order","viewer":viewer,"size":size,"visible":visible.len(),"store_rows":scan.rows_read,"store_read_bytes":scan.bytes_read})
            );
        }
        let redirected = rows.iter().find(|(_, id, _)| latest[id].0 == 0).unwrap().1;
        let (column, target) = redirect_title(
            &mut store,
            &mut s,
            &doc,
            &override_source,
            &declarations[0],
            &latest[&redirected].1,
        );
        let text_rows = latest
            .values()
            .filter(|(slot, _)| *slot == 0)
            .map(|(_, state)| {
                s.read(&declarations[0], state, "Ada").world.inputs
                    [&declarations[0].input("summary").unwrap()]
                    .0
                    .id
            })
            .collect::<Vec<_>>();
        reader.take_work();
        let overrides = reader
            .read(|snap| snap.overrides(column, &text_rows))
            .unwrap();
        let lookup_work = reader.take_work();
        assert_eq!(overrides.len(), 1);
        let mut groups = BTreeMap::new();
        let mut counters = commonfabric_core_exec::eval::EvalCounters::default();
        let mut lookups = 0;
        let output = commonfabric_core_exec::pattern_refs::grouped(
            rows.iter().map(|(_, id, hash)| (*hash, id)),
            |hash, ids| {
                assert!(groups.insert(hash, ids.len()).is_none());
                ids.into_iter()
                    .map(|id| {
                        let (slot, body) = &latest[id];
                        let provider = &declarations[*slot];
                        assert_eq!(hash, provider.plan.hash());
                        let mut f = s.read(provider, body, "Ada");
                        if KINDS[*slot] == "link" {
                            let title = s.read(&doc, &document, "Ada").export(
                                &doc,
                                &s.identity,
                                &mut s.labels,
                                "title",
                                &mut counters,
                            )?;
                            f.bind_export(provider, "document", &doc, &title)?;
                            lookups += 1;
                        }
                        if id == &redirected {
                            let source = s.read(&doc, &override_source, "Ada");
                            let title = source.export(
                                &doc,
                                &s.identity,
                                &mut s.labels,
                                "title",
                                &mut counters,
                            )?;
                            f = f.redirected(
                                provider,
                                "summary",
                                &overrides[&target.id],
                                (&doc, &source, &title),
                                &[(0, s.labels.public())].into(),
                                &mut s.labels,
                            )?;
                        }
                        let projection = f
                            .export(
                                provider,
                                &s.identity,
                                &mut s.labels,
                                "summary",
                                &mut counters,
                            )
                            .unwrap_or_else(|e| panic!("{}: {e}", KINDS[*slot]));
                        if KINDS[*slot] == "text" {
                            assert_eq!(
                                *projection.datum.value,
                                text(if id == &redirected { "Picnic" } else { "Lunch" })
                            );
                        }
                        Ok(projection.datum.value)
                    })
                    .collect::<HostResult<Vec<_>>>()
            },
            || "Group mismatch".into(),
        )
        .unwrap();
        assert_eq!(
            store
                .write(|writer| writer.redirect(column, target.id, None))
                .unwrap(),
            Mark::Last
        );
        assert_eq!(lookups, 5);
        assert_eq!(groups.len(), 10);
        assert!(groups.values().all(|&count| count == 5));
        println!(
            "{}",
            json!({"stage":"window","override_rows":lookup_work.rows_read,"override_bytes":lookup_work.bytes_read,"override_hits":overrides.len(),"size":size,"groups":groups.len(),"queries":counters.query_evaluations,"vm_rows":counters.rows_scanned,"store_rows":reads.rows_read,"store_read_bytes":reads.bytes_read,"writer_rows_read":writes.rows_read,"writer_rows_written":writes.rows_written,"writer_bytes_written":writes.bytes_written,"lookups":lookups,"rows":rows.len(),"latest":hex(rows[0].0.as_bytes())})
        );
        windows.push((
            rows,
            output,
            reads.rows_read,
            counters.rows_scanned,
            active_count,
        ));
    }
    assert_eq!(windows[0], windows[1]);
    let sticker = Program::load(&mut store, "sticker");
    let body = create_body(&mut s, &sticker.decl(), "sticker", 10000, document.id);
    let posted = append(&mut s, &d, &frame, body.id);
    assert!(matches!(posted.change, Change::Create(..)));
    assert_eq!(
        s.output(&sticker.decl(), &body, "Cy", "summary").unwrap(),
        text("Lunch")
    );
    assert_eq!(
        restore(&store, &chat.bundle).verified().hash(),
        d.plan.hash()
    );
}

pub(super) fn mixed_labels() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut s = Space::new(&store);
    let chat = Program::load(&mut store, "chat");
    let d = chat.decl();
    let names = [
        "text",
        "secret",
        "restricted-poll",
        "announcement",
        "sticker",
    ];
    let programs = names.map(|name| Program::load(&mut store, name));
    let decls = programs.each_ref().map(Program::decl);
    let mut lunch = s.create(
        &d,
        vec![
            ("participants", s.roster(&["Ada", "Bea", "Cy"])),
            ("installers", s.roster(&["Ada"])),
        ],
    );
    let via = d.field(d.relation("messages").unwrap(), "body").unwrap();
    let mut projections = BTreeMap::new();

    let mut announcement = None;
    for index in 0..44 {
        let slot = match index {
            0 => 2,
            1 | 5 => 1,
            21 => 4,
            22 => 3,
            23 => 0,
            24.. => 3,
            _ => 0,
        };
        let provider = &decls[slot];
        let body = create_body(&mut s, provider, names[slot], index, lunch.id);
        let poster = if slot == 0 { "Bea" } else { "Ada" };
        let posted = s
            .send(&d, &mut lunch, poster, "post", vec![handle(body.id)])
            .unwrap();
        let key = created(&posted);
        let item = s
            .read(provider, &body, "Ada")
            .export(
                provider,
                &s.identity,
                &mut s.labels,
                "summary",
                &mut Default::default(),
            )
            .unwrap();
        projections.insert(body.id, (provider, item));

        if index == 22 {
            announcement = Some(key.clone());
        }
        if index == 22 || index == 23 {
            let mut f = s.read(&d, &lunch, "Bea");
            assert!(
                f.project(
                    &d,
                    &key,
                    via,
                    provider,
                    &projections[&body.id].1,
                    &mut s.labels
                )
                .unwrap()
            );
            let event = s.datum(s.record(vec![row(&key)]));
            s.ingress += 1;
            let run = f.run(
                &d,
                &s.identity,
                &mut s.labels,
                d.handler("feature").unwrap(),
                event,
                s.ingress,
            );
            if index == 22 {
                lunch.commit(&d, f, &run.unwrap()).unwrap();
            } else {
                assert!(run.is_err());
            }
            let after = s.read(&d, &lunch, "Bea");
            assert_eq!(
                *after.world.rows[&key].fields[&d.field(key.relation, "featured").unwrap()].value,
                Value::Bool(index == 22)
            );
        }
        if ![19, 23, 43].contains(&index) {
            continue;
        }
        for viewer in ["Ada", "Cy"] {
            // Active orders every message. It declares no permission to omit.
            let active = ViewId(d.lock.views.active[&format!("{}.[UI]/list/1", d.name)]);
            let strict = d.plan.views[&active].query;
            let error = s
                .read(&d, &lunch, viewer)
                .listing(
                    &d,
                    strict,
                    via,
                    &mut s.labels,
                    &mut |_, _, _| panic!("A strict list cannot omit a row"),
                    |_| panic!("A strict list cannot request an omission"),
                )
                .unwrap_err();
            assert_eq!(error.to_string(), "Unbound listing");
            for line in [false, true] {
                let mut f = s.read(&d, &lunch, viewer);
                let list = if line { 3 } else { 2 };
                let view = ViewId(d.lock.views.active[&format!("{}.[UI]/list/{list}", d.name)]);
                let query = d.plan.views[&view].query;
                let mut audit = vec![];
                let result = f.listing(
                    &d,
                    query,
                    via,
                    &mut s.labels,
                    &mut |_, key, source| {
                        audit.push((key.clone(), source));
                        Ok(())
                    },
                    |id| {
                        let (provider, value) = &projections[&id];
                        Ok(Some((*provider, value)))
                    },
                );
                // Ada can read the restricted poll. Its summary lacks
                // moderator evidence and its provider forbids omission.
                if index == 19 && (line || viewer == "Cy") {
                    assert_eq!(result.unwrap_err().to_string(), "Strict provider");
                    println!(
                        "{}",
                        json!({"stage":"listing","latest":index,"line":line,"viewer":viewer,"refused":true})
                    );
                    continue;
                }
                result.unwrap();
                let mut counters = Default::default();
                let rows = f
                    .read_view(&d, &s.identity, &mut s.labels, view, &mut counters)
                    .unwrap()
                    .rows;
                let omitted = if line {
                    if index == 43 { 0 } else { 19 }
                } else if viewer == "Cy" && index == 23 {
                    1
                } else {
                    0
                };
                if line && index == 23 {
                    let signed = announcement.as_ref().unwrap();
                    assert!(audit.iter().all(|(row, _)| row != signed));
                    assert!(audit.iter().any(|(row, _)| row == &key));
                }
                assert_eq!(audit.len(), omitted);
                assert_eq!(rows.len(), if line { 1 } else { 20 - omitted });
                println!(
                    "{}",
                    json!({"stage":"listing","latest":index,"line":line,"viewer":viewer,"queries":counters.query_evaluations,"vm_rows":counters.rows_scanned,"result_rows":rows.len(),"audited":audit.len()})
                );
            }
        }
        // A refusal at the provider and missing evidence at the reader
        // withhold the same occurrence. A reason that may be shown stays.
        if index == 23 {
            let view = ViewId(d.lock.views.active[&format!("{}.[UI]/list/3", d.name)]);
            let query = d.plan.views[&view].query;
            let original = projections[&body.id].1.datum.clone();
            for reason in [
                UnavailableReason::Refused,
                UnavailableReason::Error,
                UnavailableReason::Pending,
                UnavailableReason::Syncing,
            ] {
                projections.get_mut(&body.id).unwrap().1.datum =
                    Datum::new(Value::Reason(reason), original.label.clone());
                let mut omitted = false;
                let mut frame = s.read(&d, &lunch, "Ada");
                frame
                    .listing(
                        &d,
                        query,
                        via,
                        &mut s.labels,
                        &mut |_, row, _| {
                            omitted |= row == &key;
                            Ok(())
                        },
                        |id| {
                            let (provider, value) = &projections[&id];
                            Ok(Some((*provider, value)))
                        },
                    )
                    .unwrap();
                assert_eq!(omitted, reason == UnavailableReason::Refused);
                assert_eq!(
                    frame
                        .world
                        .listing_omissions
                        .contains_key(&(query, key.clone())),
                    omitted
                );
            }
            projections.get_mut(&body.id).unwrap().1.datum = original;
        }
    }
}

pub(super) fn writable_providers() {
    use commonfabric_core_kernel::{IntegrityAtom, Label};
    use commonfabric_core_server::exec_core::composition::WriterGrant;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut s = Space::new(&store);
    let chat = Program::load(&mut store, "chat");
    let d = chat.decl();
    let mut lunch = s.create(
        &d,
        vec![
            ("participants", s.roster(&["Ada", "Bea", "Cy"])),
            ("installers", s.roster(&["Ada"])),
        ],
    );
    for kind in ["task", "poll"] {
        let producer = Program::load(&mut store, kind);
        let provider = producer.decl();
        let mut body = create_body(&mut s, &provider, kind, 11, lunch.id);
        if kind == "poll" {
            let audience =
                s.read(&d, &lunch, "Ada").world.existence[&d.relation("messages").unwrap()].clone();
            body = body
                .with_flag_audience(&provider, provider.input("pinned").unwrap(), audience)
                .unwrap();
        }
        let key = created(
            &s.send(&d, &mut lunch, "Ada", "post", vec![handle(body.id)])
                .unwrap(),
        );
        let via = d.field(key.relation, "body").unwrap();
        let creator = "Ada";
        for actor in ["Bea", "Ada"] {
            let mut frame = s.read(&d, &lunch, actor);
            let source = s.read(&provider, &body, actor);
            let input =
                InputId(provider.lock.exports.active[&format!("state:{}.pinned", provider.name)]);
            let grant = WriterGrant {
                plan: provider.plan.hash(),
                instance: body.id,
                view: provider.output("pinned").unwrap(),
                input,
                verb: mint_instance(&s.identity, s.ingress, SiteId(provider.plan.hash().0), 17),
            };
            let setter = frame
                .setter(&d, &key, via, &provider, &source, grant)
                .unwrap();
            let event = s.datum(s.record(vec![row(&key)]));
            s.ingress += 1;
            let sent = frame
                .run(
                    &d,
                    &s.identity,
                    &mut s.labels,
                    d.handler("pin").unwrap(),
                    event,
                    s.ingress,
                )
                .unwrap();
            let [delivery] = sent.changes.as_slice() else {
                panic!("One setter delivery expected")
            };
            let evidence = if actor == creator && kind == "poll" {
                s.labels
                    .intern(Label {
                        integrity: vec![IntegrityAtom::PolicyCertified {
                            policy_id: "PollCreator".into(),
                            enforcer: None,
                        }],
                        ..Default::default()
                    })
                    .unwrap()
            } else {
                s.labels.public()
            };
            let dest = s.read(&provider, &body, actor);
            let target = body.id;
            let result = setter.commit(
                &provider,
                &mut body,
                dest,
                delivery,
                |session, capability, attempt| {
                    assert_eq!(session.principal, actor);
                    assert_eq!(capability.instance, target);
                    assert_eq!(capability.plan, provider.plan.hash());
                    assert_eq!(capability.input, input);
                    assert_eq!(attempt, delivery);
                    Ok(evidence)
                },
                (&s.identity, &mut s.labels),
            );
            let allowed = kind == "task" || actor == creator;
            assert_eq!(result.is_ok(), allowed, "{actor} {kind} {result:?}");
            let f = s.read(&provider, &body, "Ada");
            let (r, c) = &f.world.inputs[&input];
            assert_eq!(*f.world.rows[r].fields[c].value, Value::Bool(allowed));
        }
    }
}

fn redirect_title(
    store: &mut Store,
    s: &mut Space,
    doc: &Declaration,
    source: &State,
    d: &Declaration,
    redirected: &State,
) -> (Column, RowKey) {
    let provider = s.read(doc, source, "Ada");
    let (key, field) = &provider.world.inputs[&doc.input("title").unwrap()];
    let edge = Link {
        instance: *source.id.as_bytes(),
        relation: key.relation.0,
        row: *key.id.as_bytes(),
        field: field.0,
        label: 0,
        supplier: 0,
        writable: false,
    };
    let frame = s.read(d, redirected, "Ada");
    let (row, col) = &frame.world.inputs[&d.input("summary").unwrap()];
    let column = Column {
        relation: RelationKey {
            lineage: d.plan.header.lineage,
            relation: row.relation,
        },
        field: *col,
    };
    assert_eq!(
        store
            .write(|w| w.redirect(column, row.id, Some(&edge)))
            .unwrap(),
        Mark::First
    );
    (column, row.clone())
}

pub(super) fn bound_and_redirected_summaries() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    store.prepare_instances().unwrap();
    let mut s = Space::new(&store);
    let document = Program::load(&mut store, "document");
    let link = Program::load(&mut store, "link");
    let plain = Program::load(&mut store, "text");
    let (doc, bound, d) = (document.decl(), link.decl(), plain.decl());
    let mut source = s.create(
        &doc,
        vec![
            ("editors", s.roster(&["Ada"])),
            ("title", text("Lunch")),
            ("activity", number(1.)),
        ],
    );
    let linked = create_body(&mut s, &bound, "link", 0, source.id);
    let redirected = create_body(&mut s, &d, "text", 1, source.id);
    let original = create_body(&mut s, &d, "text", 2, source.id);
    let (column, row) = redirect_title(&mut store, &mut s, &doc, &source, &d, &redirected);
    let classes = [(0, s.labels.public())].into();
    for title in ["Lunch", "Picnic", "Dinner"] {
        s.send(&doc, &mut source, "Ada", "rename", vec![text(title)])
            .unwrap();
        let provider = s.read(&doc, &source, "Cy");
        let mut counters = Default::default();
        let output = provider
            .export(&doc, &s.identity, &mut s.labels, "title", &mut counters)
            .unwrap();
        let mut f = s.read(&bound, &linked, "Cy");
        f.bind_export(&bound, "document", &doc, &output).unwrap();
        let other = s.read(&d, &original, "Cy");
        let other_key = other.world.inputs[&d.input("summary").unwrap()].0.id;
        let map = store
            .reader()
            .unwrap()
            .read(|snap| snap.overrides(column, &[row.id, other_key]))
            .unwrap();
        assert_eq!(map.len(), 1);
        let projected = s
            .read(&d, &redirected, "Cy")
            .redirected(
                &d,
                "summary",
                &map[&row.id],
                (&doc, &provider, &output),
                &classes,
                &mut s.labels,
            )
            .unwrap();
        for (reader, view) in [(&bound, f), (&d, projected)] {
            assert_eq!(
                *view
                    .export(reader, &s.identity, &mut s.labels, "summary", &mut counters)
                    .unwrap()
                    .datum
                    .value,
                text(title)
            );
        }
        assert_eq!(
            s.output(&d, &original, "Cy", "summary").unwrap(),
            text("Lunch")
        );
    }
    assert_eq!(
        store.write(|w| w.redirect(column, row.id, None)).unwrap(),
        Mark::Last
    );
    assert_eq!(
        s.output(&d, &redirected, "Cy", "summary").unwrap(),
        text("Lunch")
    );
}

pub(super) fn task_orders() {
    use commonfabric_core_server::exec_core::composition::Collection;
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("space")).unwrap();
    let mut s = Space::new(&store);
    let task = Program::load(&mut store, "task");
    let list = Program::load(&mut store, "task-list");
    let t = task.decl();
    let d = list.decl();
    let tasks = [
        ("later", Some(20.), "a"),
        ("missing", None, "b"),
        ("sooner", Some(10.), "c"),
    ]
    .map(|(title, due, note)| {
        let mut fields = vec![
            ("participants", s.roster(&["Ada", "Bea", "Cy"])),
            ("assignee", principal("Ada")),
            ("title", text(title)),
            ("note", text(note)),
            ("activity", number(42.)),
        ];
        if let Some(day) = due {
            fields.push(("due", number(day)))
        }
        s.create(&t, fields)
    });
    let mut state = s.create(&d, vec![("tasks", handle(tasks[0].id))]);
    for actor in ["Cy", "Ada"] {
        for (order, path, expected) in [
            (0, "0/0", ["sooner", "later", "missing"]),
            (1, "0/1", ["later", "sooner", "missing"]),
            (2, "1", ["later", "missing", "sooner"]),
        ] {
            s.send(&d, &mut state, actor, "sort", vec![Value::Enum(order)])
                .unwrap();
            let mut collection =
                Collection::new(&d, d.input("tasks").unwrap(), s.labels.public()).unwrap();
            let mut counters = Default::default();
            let mut reads = vec![];
            let mut refused = false;
            for body in &tasks {
                let frame = s.read(&t, body, actor);
                let mut outputs = vec![];
                for name in ["summary", "done"] {
                    outputs.push(
                        frame
                            .export(&t, &s.identity, &mut s.labels, name, &mut counters)
                            .unwrap(),
                    )
                }
                let requested: &[u32] = if order == 2 { &[0, 1] } else { &[0] };
                match frame.select_fields(
                    &t,
                    &s.identity,
                    &mut s.labels,
                    "details",
                    requested,
                    &mut reads,
                ) {
                    Ok(value) => outputs.push(value),
                    Err(e) => {
                        assert_eq!(e.to_string(), "Withheld field");
                        refused = true;
                        break;
                    }
                }
                collection.add(&d, &t, body.id, outputs).unwrap();
            }
            assert_eq!(reads.contains(&t.input("note").unwrap()), order == 2);
            assert_eq!(refused, actor == "Cy" && order == 2);
            if refused {
                continue;
            }
            let reader = s.read(&d, &state, actor);
            let query = QueryId(d.lock.views.active[&format!("{}.[UI]/list/0/{path}", d.name)]);
            let result = reader
                .query_members(
                    &d,
                    &s.identity,
                    &mut s.labels,
                    query,
                    &collection,
                    &mut counters,
                )
                .unwrap();
            if order < 2 {
                let other = QueryId(d.lock.views.active[&format!("{}.[UI]/list/0/1", d.name)]);
                assert!(
                    reader
                        .query_members(
                            &d,
                            &s.identity,
                            &mut s.labels,
                            other,
                            &collection,
                            &mut Default::default()
                        )
                        .is_err()
                );
            }
            let names = result
                .rows
                .iter()
                .map(|r| (*r.field(FieldId(0)).unwrap().value).clone())
                .collect::<Vec<_>>();
            assert_eq!(names, expected.map(text));
            println!(
                "{}",
                json!({"stage":"task_order","viewer":actor,"order":order,"inputs":reads.len(),"queries":counters.query_evaluations,"rows":result.rows.len()})
            );
        }
    }
}

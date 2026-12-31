//! A private Home, its admitted creation event and local directory exports.

use super::*;
use Value::{Bool, Int};
use commonfabric_core_exec::{
    across::{Export, Viewer},
    instances::Creation,
    pattern_refs,
};
use commonfabric_core_kernel::Label;
use commonfabric_core_store::{
    events::{Admission, EventAdmission, EventOutcome, EventTarget, PrincipalId},
    instances::{Link, Source},
    labels::{Grant, LabelStore},
    two_commit::Space,
};
use commonfabric_core_workloads::home;

fn empty(arm: Arrangement) -> Db {
    let mut db = Db::new(arm, home::plan());
    for p in [home::overview(), home::shelf()] {
        db.writer().install_plan(&p).unwrap()
    }
    // Drain any 128-page passive checkpoint triggered while installing the
    // plans so `create()` does not race with a WAL restart sync.
    db.park();
    db.reopen();
    db
}

fn create(db: &mut Db, links: i64, m: &mut Sample) -> [Id; 2] {
    let mut host =
        EventAdmission::open(db.store.take().unwrap(), Default::default(), 0, |_| Ok(())).unwrap();
    host.reserve_ingress_block().unwrap();
    let space = host.store().space_identity().unwrap();
    let pieces = [home::overview(), home::shelf()];
    let verified = pieces
        .each_ref()
        .map(|p| commonfabric_core_verify::verify_plan(p).unwrap());
    let plan = commonfabric_core_verify::verify_plan(&db.layout.plan).unwrap();
    host.store().take_work();
    m.begin();
    let Admission::New(event) = host
        .admit(
            PrincipalId([1; 32]),
            EventTarget {
                instance: [1; 32],
                handler: 0,
                owning_row: None,
            },
            None,
            0,
            0,
        )
        .unwrap()
    else {
        panic!()
    };
    m.event("create", event.ingress() as i64);
    assert!(m.authorize("ada", 1, event.principal() == PrincipalId([1; 32])));
    let l = &db.layout;
    let instances = host
        .write_batch(
            event.ingress(),
            &[EventOutcome {
                event: &event,
                outcome: b"created",
            }],
            |w| {
                let profile = values(evaluate(
                    &plan,
                    id(1),
                    &vec![text("ada"), text("/overview"), Bool(false)],
                    Some(HandlerId(0)),
                ));
                l.put(w, 0, 1, profile)?;
                let mut ids = [id(0); 2];
                for (i, p) in verified.iter().enumerate() {
                    let mut pattern = pattern_refs::pattern(id(1), p)?;
                    if i == 1 {
                        let source = Source::Reference(Link {
                            instance: [1; 32],
                            relation: 0,
                            row: *id(1).as_bytes(),
                            field: 2,
                            label: 0,
                            supplier: 0,
                            writable: true,
                        });
                        pattern
                            .bind(
                                InputId(0),
                                source,
                                &Shape {
                                    fields: [(FieldId(2), Field::required(Kind::Bool))].into(),
                                    ..Default::default()
                                },
                            )
                            .unwrap();
                    }
                    ids[i] = pattern
                        .instantiate(
                            w,
                            Creation {
                                space: &space,
                                ingress: event.ingress(),
                                site: SiteId([i as u8 + 1; 32]),
                                ordinal: 0,
                                owner: Some(id(1)),
                            },
                            |_, _| Ok(p),
                        )?
                        .id;
                    l.put(
                        w,
                        1,
                        i as i64,
                        vec![
                            Int(i as i64),
                            text(if i == 0 { "Overview" } else { "Shelf" }),
                            text("default"),
                            text(""),
                        ],
                    )?;
                }
                for n in 1..=links {
                    let title = text(format!("Room {n}"));
                    if n % 2 == 0 {
                        l.put(w, 2, n, vec![Int(n), title])?
                    } else {
                        l.put(w, 3, n, vec![Int(n), title, text("joined")])?
                    }
                }
                l.put(
                    w,
                    3,
                    links + 1,
                    vec![Int(links + 1), text("Offered"), text("offered")],
                )?;
                Ok(ids)
            },
        )
        .unwrap();
    m.finish();
    m.add(host.store().take_work());
    assert_eq!((m.w.transactions, m.w.syncs), (1, 1));
    db.store = Some(host.into_store());
    instances
}

const GRANT: [u8; 32] = [1; 32];
const RESOURCE: [u8; 32] = [8; 32];
pub(super) struct Directory {
    space: Space<'static>,
    fixture: Db,
}
impl Directory {
    pub(super) fn new(arm: Arrangement, n: i64, extra: i64) -> Self {
        let mut fixture = Db::new(arm, home::directory());
        let mut labels = LabelStore::open(fixture.store()).unwrap();
        labels
            .write(fixture.writer(), |tx| {
                tx.intern_class(Label::default())?;
                tx.record_grant(Grant {
                    id: GRANT,
                    resource: RESOURCE,
                    grantee: Atom::User("ada".into()),
                    kind: "read".into(),
                    deadline: None,
                })?;
                Ok(())
            })
            .unwrap();
        for start in (0..=extra).step_by(250) {
            fixture.write(|l, w| {
                for k in start..=extra.min(start + 249) {
                    l.put(
                        w,
                        0,
                        k,
                        vec![
                            Int(n + k),
                            text(format!("Room {}", n + k)),
                            text(format!("Summary {k}")),
                        ],
                    )?;
                }
                Ok(())
            });
        }
        let space = Space::open(*id(n).as_bytes(), fixture.store.take().unwrap(), 0, |_| {
            Ok(())
        })
        .unwrap();
        space.store().take_work();
        Self { space, fixture }
    }
    pub(super) fn read(&self, n: i64, m: &mut Sample) -> Fields {
        let l = &self.fixture.layout;
        let plan = commonfabric_core_verify::verify_plan(&l.plan).unwrap();
        let mut minimum = shape(&l.plan);
        let key = ParameterId(0);
        minimum.parameters.insert(key, Kind::Int);
        let viewer = Viewer {
            user: "ada",
            grant: GRANT,
            facts: &[],
            limit: None,
            now: 0,
            required: &BTreeMap::new(),
        };
        let mut labels = LabelDictionary::new();
        assert!(m.authorize(viewer.user, n, self.space.id() == *id(n).as_bytes()));
        let binding = Export {
            space: *id(n).as_bytes(),
            resource: RESOURCE,
            plan: &plan,
            view: ViewId(0),
            index: SearchIndexId(0),
            parameters: vec![key],
        }
        .bind(&minimum)
        .unwrap();
        if l.arm == Rows {
            let result = binding
                .read(
                    Some(&self.space),
                    self.space.durable(),
                    &viewer,
                    &[(key, Datum::new(Scalar::Int(n), labels.public()))].into(),
                    &mut labels,
                )
                .unwrap();
            m.add(result.work);
            m.add(self.space.store().take_work());
            assert_eq!(result.output.rows.len(), 1);
            assert_eq!(result.work.rows_decoded, 1);
            let row = &result.output.rows[0];
            (0..3)
                .map(|i| {
                    let v = row.field(FieldId(i)).unwrap();
                    assert!(
                        labels
                            .can_access_id(&clearance(viewer.user), &v.label)
                            .unwrap()
                    );
                    commonfabric_core_exec::client::encode_field(
                        &l.plan,
                        l.plan.relations[&RelationId(0)].fields[&FieldId(i)].ty.ty,
                        v,
                    )
                    .unwrap()
                })
                .collect()
        } else {
            // across::Export only admits indexed sources. The control applies
            // the same grant and public-class checks before scanning documents.
            assert_eq!(self.space.id(), *id(n).as_bytes());
            let mut reader = self.space.store().reader().unwrap();
            let result = reader
                .read(|s| {
                    let source = LabelStore::load(s).unwrap();
                    let grant = source.grant(&viewer.grant).unwrap();
                    assert_eq!(grant.grantee, Atom::User(viewer.user.into()));
                    assert_eq!(grant.resource, RESOURCE);
                    assert_eq!(grant.kind, "read");
                    assert!(grant.deadline.is_none_or(|t| t.0 > viewer.now));
                    let rows = l.window(s, 0, 0, &[Int(n)], false, 2);
                    assert_eq!(rows.len(), 1);
                    for _ in &rows[0] {
                        assert!(
                            labels
                                .can_access_id(&clearance(viewer.user), &labels.public())
                                .unwrap()
                        )
                    }
                    Ok(rows.into_iter().next().unwrap())
                })
                .unwrap();
            m.add(reader.take_work());
            result
        }
    }
}

#[derive(PartialEq, Eq, Debug)]
struct Response {
    profile: Fields,
    recent: Vec<Fields>,
    managed: usize,
    joined: usize,
    linked: Vec<Fields>,
}

fn owner(profile: &Fields, user: &str, m: &mut Sample) -> bool {
    let mut labels = LabelDictionary::new();
    let reader = clearance(user);
    let private = labels
        .intern(Label {
            confidentiality: vec![vec![Atom::User("ada".into())]],
            ..Default::default()
        })
        .unwrap();
    m.authorize(
        user,
        1,
        profile[0] == text(user) && labels.can_access_id(&reader, &private).unwrap(),
    )
}

fn overview(
    l: &Layout,
    s: &Snapshot<'_>,
    user: &str,
    sources: &[Directory],
    m: &mut Sample,
) -> Option<Response> {
    let profile = l.get(s, 0, 1)?;
    if !owner(&profile, user, m) {
        return None;
    }
    let recent = l.window(s, 1, 0, &[], true, 5);
    let managed = l.scan(s, 2);
    let joined = l.window(s, 3, 0, &[text("joined")], false, u32::MAX as usize);
    let linked = managed
        .iter()
        .map(|(_, row)| row)
        .chain(joined.iter().take(5))
        .map(|row| {
            let n = int(&row[0]);
            sources[n as usize - 1].read(n, m)
        })
        .collect();
    let plan = home::overview();
    let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
    let counts = values(evaluate(
        &verified,
        id(1),
        &vec![
            recent.first().map_or_else(|| text(""), |r| r[1].clone()),
            Int(managed.len() as i64),
            Int(joined.len() as i64),
        ],
        None,
    ));
    Some(Response {
        profile,
        recent,
        managed: int(&counts[1]) as usize,
        joined: int(&counts[2]) as usize,
        linked,
    })
}

fn favorite(db: &mut Db, user: &str, n: i64, add: bool, m: &mut Sample) -> bool {
    let result = db.write(|l, w| {
        let profile = l.unpack(w.get(l.key(0), id(1).as_bytes())?.unwrap());
        if !owner(&profile, user, m) {
            return Ok(false);
        }
        m.event(if add { "addFavorite" } else { "removeFavorite" }, n);
        if add {
            if w.get(l.key(1), id(n).as_bytes())?.is_none() {
                l.put(
                    w,
                    1,
                    n,
                    vec![Int(n), text(format!("Favorite {n}")), text(""), text("")],
                )?;
            }
        } else {
            w.delete(l.key(1), id(n).as_bytes())?;
        }
        Ok(true)
    });
    m.add(db.store().take_work());
    result
}

fn favorites(db: &Db, user: &str, m: &mut Sample) -> Option<Vec<Fields>> {
    db.read(m, |l, s, m| {
        if !owner(&l.get(s, 0, 1)?, user, m) {
            return None;
        }
        Some(l.window(s, 1, 0, &[], false, u32::MAX as usize))
    })
}

fn toggle_summaries(db: &mut Db, shelf: Id, user: &str, m: &mut Sample) -> Option<bool> {
    let source = db.read(m, |_, s, _| {
        s.bindings(shelf)
            .unwrap()
            .remove(&InputId(0))
            .unwrap()
            .source
    });
    let Source::Reference(link) = source else {
        panic!()
    };
    assert!(link.writable && link.instance == [1; 32] && link.relation == 0 && link.field == 2);
    let result = db.write(|l, w| {
        let mut profile = l.unpack(w.get(l.key(link.relation), &link.row)?.unwrap());
        if !owner(&profile, user, m) {
            return Ok(None);
        }
        let Bool(current) = profile[2] else { panic!() };
        profile[2] = Bool(!current);
        m.event("toggleSummaries", 1);
        l.put(w, 0, n_of(&link.row), profile)?;
        Ok(Some(!current))
    });
    m.add(db.store().take_work());
    result
}

pub fn run(samples: usize) {
    let mut creation = Series::new("home", 5, 1);
    for _ in 0..samples {
        let mut pair = [Rows, Documents].map(empty);
        creation.pair(&mut pair, "create", |db, m| {
            let ids = create(db, 5, m);
            db.read(&mut Sample::default(), |l, s, _| {
                for i in ids {
                    assert!(s.instance(i).unwrap().is_some());
                }
                l.scan(s, 1)
            })
        });
    }
    creation.print();
    for size in [5, 20, 100] {
        let mut series = Series::new("home", size, 1);
        let mut pair = [Rows, Documents].map(|arm| {
            let mut db = empty(arm);
            let ids = create(&mut db, size as i64, &mut Sample::default());
            let sources = (1..=size)
                .map(|i| Directory::new(arm, i as i64, 10))
                .collect::<Vec<_>>();
            (db, sources, ids[1])
        });
        for (db, _, _) in &mut pair {
            db.park()
        }
        for _ in 0..samples {
            series.pair(&mut pair, "cold_open", |(db, sources, _), m| {
                db.cold(m, |l, s, m| overview(l, s, "ada", sources, m).unwrap())
            });
        }
        for (db, _, _) in &mut pair {
            db.reopen()
        }
        for i in 0..samples {
            align_wals(pair.each_mut().map(|(db, _, _)| db));
            series.pair(&mut pair, "add_favorite", |(db, _, _), m| {
                favorite(db, "ada", i as i64 + 10, true, m)
            });
            series.pair(&mut pair, "toggle_summaries", |(db, _, shelf), m| {
                toggle_summaries(db, *shelf, "ada", m)
            });
            series.pair(&mut pair, "tab_switch", |(db, _, _), m| {
                favorites(db, "ada", m).unwrap()
            });
            series.pair(&mut pair, "remove_favorite", |(db, _, _), m| {
                favorite(db, "ada", i as i64 + 10, false, m)
            });
        }
        series.print()
    }
}

#[test]
fn one_admitted_event_instantiates_the_shelf_and_overview_privately() {
    let mut db = empty(Rows);
    let ids = create(&mut db, 5, &mut Sample::default());
    assert_eq!(
        toggle_summaries(&mut db, ids[1], "bea", &mut Sample::default()),
        None
    );
    assert_eq!(
        toggle_summaries(&mut db, ids[1], "ada", &mut Sample::default()),
        Some(true)
    );
    assert!(!favorite(&mut db, "bea", 0, false, &mut Sample::default()));
    assert!(!favorite(&mut db, "bea", 9, true, &mut Sample::default()));
    db.read(&mut Sample::default(), |l, s, m| {
        assert!(overview(l, s, "bea", &[], m).is_none());
        assert_eq!(l.scan(s, 1).len(), 2);
        for id in ids {
            assert!(s.instance(id).unwrap().is_some())
        }
        let Source::Reference(link) = s.bindings(ids[1]).unwrap()[&InputId(0)].source.clone()
        else {
            panic!()
        };
        assert!(link.writable);
        assert_eq!(link.field, 2);
    });
    db.park();
    let db = rusqlite::Connection::open(db.dir.path().join("space")).unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*),count(DISTINCT batch) FROM events",
            [],
            |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?))
        )
        .unwrap(),
        (1, 1)
    );
}
#[test]
fn one_home_response_pulls_only_the_visible_directory_rows() {
    let mut db = empty(Rows);
    create(&mut db, 12, &mut Sample::default());
    db.park();
    let sources = (1..=12)
        .map(|n| Directory::new(Rows, n, 100))
        .collect::<Vec<_>>();
    let mut m = Sample::default();
    m.begin();
    let response = db.cold(&mut m, |l, s, m| {
        overview(l, s, "ada", &sources, m).unwrap()
    });
    assert_eq!(
        (response.managed, response.joined, response.linked.len()),
        (6, 6, 11)
    );
    assert_eq!(response.linked[0][1], text("Room 2"));
    assert!(!response.linked.iter().any(|row| row[0] == Int(11)));
}

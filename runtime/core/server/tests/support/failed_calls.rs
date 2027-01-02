//! Whoever may read what an event stores learns that no call of it failed. So
//! every value that decides whether a call fails has to be one that they may read.

use super::{
    cross_space_verbs::{holds, refused},
    event_calls::{OTHER, OWNER},
    instance_bindings::{self, instance, pattern},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::client::views::Edit;

const GUARD: &str = r#"
import {
    handler, pattern, type AddIntegrity, type Confidential, type CurrentPrincipal, type Default,
    type InstanceRef, type PatternState, type PerUser, type RequiresIntegrity, type Verb,
} from "@commonfabric/pattern-language";
interface Checking { check: Verb<void> }
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Mine = PerUser<Confidential<Default<number, 1>, Own>>;
type State = {
    limit: Mine;
    size: Default<number, 1>;
    last: Mine;
    approved: AddIntegrity<Default<number, 3>, "approved">;
    sealed: Confidential<RequiresIntegrity<Default<number, 3>, ["approved"]>, Own>;
    notes: Default<{text: string}[], []>;
};
const raise = handler<void, State>((_, s) => { s.limit = 100; });
const grow = handler<void, State>((_, s) => { s.size = 100; });
const check = handler<void, State>((_, s) => {
    if (s.limit > 10) throw new Error("The limit is too large.");
});
const shared = handler<void, State>((_, s) => {
    if (s.size > 10) throw new Error("The size is too large.");
});
const copy = handler<void, State>((_, s) => { s.last = s.limit; });
const approve = handler<void, State>((_, s) => { s.approved = 4; });
// A copy has the evidence only if the handler does nothing else.
const seal = handler<void, State>((_, s) => { s.sealed = s.approved; });
const note = handler<void, State>((_, s) => { s.notes.push({text: "noted"}); });
const pass = handler<{to: InstanceRef<Checking>}, State>(({to}) => { to.check(); });
export const Guard = pattern((s: PatternState<State>) => ({
    raise: raise(s), grow: grow(s), check: check(s), shared: shared(s), copy: copy(s),
    approve: approve(s), seal: seal(s), sealed: `sealed ${s.sealed}`, note: note(s), pass: pass(s),
    notes: `[${s.notes.map(row => row.text).join(", ")}]`,
}));
"#;

const PAGE: &str = r#"
import {
    handler, pattern, space, type BlobRef, type Confidential, type CurrentPrincipal,
    type Default, type InstanceRef, type PatternState, type PerSession, type PerUser, type Verb,
} from "@commonfabric/pattern-language";
interface Checking { check: Verb<void> }
interface Guard {
    check: Verb<void>; shared: Verb<void>; copy: Verb<void>; note: Verb<void>;
    seal: Verb<void>;
    pass: Verb<{to: InstanceRef<Checking>}>;
}
interface Named { name: string }
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type State = {
    guard: InstanceRef<Guard>;
    other: InstanceRef<Guard>;
    target: InstanceRef<Checking>;
    count: Default<number, 0>;
    mine: PerUser<Confidential<Default<number, 0>, Own>>;
    slips: Default<{slip: InstanceRef<Named>}[], []>;
    own: PerUser<Confidential<Default<{slip: InstanceRef<Named>}[], []>, Own>>;
    files: PerUser<Confidential<Default<{file: BlobRef}[], []>, Own>>;
    tab: PerSession<Default<number, 0>>;
    person: PerUser<Default<number, 0>>;
    ownTab: PerSession<Confidential<Default<number, 0>, Own>>;
};
const Slip = pattern((s: PatternState<{name: Default<string, "slip">}>) => ({name: s.name}));
const before = handler<void, State>((_, s) => { s.guard.check(); s.count = s.count + 1; });
const after = handler<void, State>((_, s) => { s.count = s.count + 1; s.guard.check(); });
const nested = handler<void, State>((_, s) => {
    s.count = s.count + 1;
    s.other.pass({to: s.target});
});
const sibling = handler<void, State>((_, s) => { s.other.note(); s.guard.check(); });
const created = handler<void, State>((_, s) => {
    const slip: InstanceRef<Named> = Slip({});
    s.slips.push({slip});
    s.guard.check();
});
const copied = handler<void, State>((_, s) => { s.count = s.count + 1; s.guard.copy(); });
const shared = handler<void, State>((_, s) => { s.count = s.count + 1; s.guard.shared(); });
const only = handler<void, State>((_, s) => { s.guard.check(); });
const personal = handler<void, State>((_, s) => { s.mine = s.mine + 1; s.guard.check(); });
const kept = handler<void, State>((_, s) => {
    const slip: InstanceRef<Named> = Slip({});
    s.own.push({slip});
    s.guard.check();
});
const attach = handler<{file: BlobRef}, State>(({file}, s) => {
    s.files.push({file});
    s.guard.check();
});
const seal = handler<void, State>((_, s) => { s.other.seal(); });
const sealFirst = handler<void, State>((_, s) => { s.other.seal(); s.guard.check(); });
const sealLast = handler<void, State>((_, s) => { s.guard.check(); s.other.seal(); });
const leave = handler<void, State>((_, s) => { space().leave(); s.guard.check(); });
const leaveOpen = handler<void, State>((_, s) => { space().leave(); s.guard.shared(); });
const tabFirst = handler<void, State>((_, s) => { s.tab = 1; s.guard.check(); });
const tabLast = handler<void, State>((_, s) => { s.guard.check(); s.tab = 1; });
const personFirst = handler<void, State>((_, s) => { s.person = 1; s.guard.check(); });
const personLast = handler<void, State>((_, s) => { s.guard.check(); s.person = 1; });
const tabAlone = handler<void, State>((_, s) => { if (s.mine < 10) s.tab = 1; });
const personAlone = handler<void, State>((_, s) => { if (s.mine < 10) s.person = 1; });
const ownTabFirst = handler<void, State>((_, s) => { s.ownTab = 1; s.guard.check(); });
const ownTabLast = handler<void, State>((_, s) => { s.guard.check(); s.ownTab = 1; });
export const Page = pattern((s: PatternState<State>) => ({
    attach: attach(s), seal: seal(s), sealFirst: sealFirst(s), sealLast: sealLast(s),
    leave: leave(s), leaveOpen: leaveOpen(s), tabFirst: tabFirst(s), tabLast: tabLast(s),
    personFirst: personFirst(s), personLast: personLast(s), tabAlone: tabAlone(s),
    personAlone: personAlone(s), ownTabFirst: ownTabFirst(s), ownTabLast: ownTabLast(s),
    files: `files ${s.files.length}`,
    before: before(s), after: after(s), nested: nested(s), sibling: sibling(s),
    created: created(s), copied: copied(s), shared: shared(s), only: only(s),
    personal: personal(s), kept: kept(s),
    shown: `count ${s.count}, slips ${s.slips.length}`,
    mine: `mine ${s.mine}, own ${s.own.length}`,
}));
"#;

/// A rule whose event only calls the guards.
const RULE: &str = r#"
import {
    handler, once, pattern, type Default, type InstanceRef, type PatternState, type Verb,
} from "@commonfabric/pattern-language";
interface Guard { check: Verb<void>; shared: Verb<void> }
type State = {
    guard: InstanceRef<Guard>; other: InstanceRef<Guard>; ready: Default<boolean, false>;
};
const start = handler<void, State>((_, s) => { s.ready = true; });
const tell = handler<{text: string}, State>((_, s) => { s.guard.check(); s.other.shared(); });
export const Page = pattern((s: PatternState<State>) => {
    const telling = tell(s);
    const sent = once(telling, s.ready ? {text: "ready"} : undefined);
    return {
        start: start(s), telling,
        state: sent.pending ? "waits" : sent.error !== undefined ? `failed: ${sent.error}` : "done",
    };
});
"#;

struct Guarded {
    dir: tempfile::TempDir,
    server: Server,
    space: Space,
    guards: PlanLock,
    guard: Space,
    other: Space,
    lock: PlanLock,
    page: Space,
    next: u8,
}

impl Guarded {
    async fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let policy = serde_json::json!({
            "creators": {(did(&id(OWNER))): 2},
            "max_file_bytes": 16,
            "max_pending_file_bytes": 16,
            "upload_lifetime_ms": 60_000,
        });
        fs::write(dir.path().join("creation.json"), policy.to_string()).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (mut owner, space) = setup(&server).await;
        let writer = SpaceVerb::Grant(person(OTHER), Role::Writer);
        commit(&mut owner, space, 10, writer).await;
        let guards = pattern(&mut owner, space, GUARD, 11).await;
        let guard = instance(&mut owner, space, &guards, 12, &[]).await;
        let other = instance(&mut owner, space, &guards, 13, &[]).await;
        let lock = pattern(&mut owner, space, PAGE, 14).await;
        let inputs = [
            ("guard", Value::Ref(guard.1)),
            ("other", Value::Ref(other.1)),
            ("target", Value::Ref(guard.1)),
        ];
        let page = instance(&mut owner, space, &lock, 15, &inputs).await;
        Self {
            dir,
            server,
            space,
            guards,
            guard,
            other,
            lock,
            page,
            next: 20,
        }
    }

    async fn press(&mut self, on: Space, verb: &str) -> Option<ReasonClass> {
        self.press_as(OWNER, on, verb).await
    }

    async fn press_as(&mut self, who: u8, on: Space, verb: &str) -> Option<ReasonClass> {
        let mut person = self.server.connect(who).await;
        self.next += 1;
        let event = unit_event(&mut person, on, verb, self.next).await;
        let reply = instance_bindings::invoke_when_free(&mut person, event).await;
        refused(&reply.outcomes[0].kind)
    }

    async fn shows(&self, viewer: u8, name: &str, expected: &str) {
        let view = self.lock.views.active[&format!("entry#Page.{name}")];
        let mut viewer = self.server.connect(viewer).await;
        let shown = rows(&mut viewer, self.page, view, None).await;
        assert!(
            holds(&shown, expected),
            "{name} has no {expected:?}: {}",
            String::from_utf8_lossy(&shown)
        );
    }

    /// The number of labels that the space has stored.
    fn classes(&self) -> u32 {
        let path = instance_bindings::database(self.dir.path(), self.space.0);
        let store = rusqlite::Connection::open(path).unwrap();
        let count = "SELECT count(*) FROM label_dict";
        store.query_row(count, [], |row| row.get(0)).unwrap()
    }

    async fn noted(&self, expected: &str) {
        let view = self.guards.views.active["entry#Guard.notes"];
        let mut viewer = self.server.connect(OTHER).await;
        let shown = rows(&mut viewer, self.other, view, None).await;
        assert!(holds(&shown, expected), "{shown:?}");
    }
}

/// A public count would tell everybody whether the private limit is large, so nothing is
/// stored for a small limit either. The list in `kept` is private, but everybody learns
/// that there is a new instance.
#[tokio::test]
async fn a_public_write_does_not_show_whether_a_private_value_fails_a_call() {
    let mut guarded = Guarded::new().await;
    let page = guarded.page;
    for verb in [
        "before", "after", "nested", "sibling", "created", "kept", "copied",
    ] {
        let refusal = guarded.press(page, verb).await;
        assert_eq!(refusal, Some(ReasonClass::Policy), "{verb}");
    }
    let guard = guarded.guard;
    assert_eq!(guarded.press(guard, "raise").await, None);
    for verb in ["before", "after", "nested", "sibling", "created", "kept"] {
        assert!(guarded.press(page, verb).await.is_some(), "{verb}");
    }
    guarded.shows(OTHER, "shown", "count 0, slips 0").await;
    guarded.noted("[]").await;
    guarded.server.stop().await;
}

/// Only the readers of the limit can read what these events store.
#[tokio::test]
async fn a_private_write_commits_with_a_call_that_reads_a_private_value() {
    let mut guarded = Guarded::new().await;
    let page = guarded.page;
    for verb in ["only", "personal"] {
        assert_eq!(guarded.press(page, verb).await, None, "{verb}");
    }
    guarded.shows(OWNER, "mine", "mine 1, own 0").await;
    guarded.shows(OTHER, "mine", "mine 0, own 0").await;
    let guard = guarded.guard;
    assert_eq!(guarded.press(guard, "raise").await, None);
    for verb in ["only", "personal"] {
        let refusal = guarded.press(page, verb).await;
        assert_eq!(refusal, Some(ReasonClass::Handler), "{verb}");
    }
    guarded.shows(OWNER, "mine", "mine 1, own 0").await;
    guarded.server.stop().await;
}

/// Everybody in the space may read the size, so they may know why the call fails.
#[tokio::test]
async fn a_call_that_reads_what_everybody_reads_changes_nothing() {
    let mut guarded = Guarded::new().await;
    let page = guarded.page;
    assert_eq!(guarded.press(page, "shared").await, None);
    let guard = guarded.guard;
    assert_eq!(guarded.press(guard, "grow").await, None);
    let refusal = guarded.press(page, "shared").await;
    assert_eq!(refusal, Some(ReasonClass::Handler));
    guarded.shows(OTHER, "shown", "count 1, slips 0").await;
    guarded.server.stop().await;
}

/// The answer of a rule's event shows that none of its handlers failed, and so does an
/// error about the last one.
#[tokio::test]
async fn the_answer_of_a_rule_is_for_those_who_may_know_why_a_call_failed() {
    for (raised, grown, expected) in [
        (false, false, "done"),
        (true, false, "failed: handler"),
        (false, true, "failed: handler"),
    ] {
        let mut guarded = Guarded::new().await;
        let (guard, other) = (guarded.guard, guarded.other);
        // The space learns who the readers of the creator's limit are.
        for guard in [guard, other] {
            assert_eq!(guarded.press(guard, "copy").await, None);
        }
        if raised {
            assert_eq!(guarded.press(guard, "raise").await, None);
        }
        if grown {
            assert_eq!(guarded.press(other, "grow").await, None);
        }
        let mut owner = guarded.server.connect(OWNER).await;
        let space = guarded.space;
        let lock = pattern(&mut owner, space, RULE, 60).await;
        let inputs = [
            ("guard", Value::Ref(guard.1)),
            ("other", Value::Ref(other.1)),
        ];
        let page = instance(&mut owner, space, &lock, 61, &inputs).await;
        assert_eq!(guarded.press_as(OTHER, page, "start").await, None);
        let state = lock.views.active["entry#Page.state"];
        let shown = async {
            while !holds(&rows(&mut owner, page, state, None).await, expected) {
                tokio::time::sleep(std::time::Duration::from_millis(20)).await;
            }
        };
        let limit = std::time::Duration::from_secs(20);
        timeout(limit, shown).await.expect(expected);
        let mut other = guarded.server.connect(OTHER).await;
        let shown = rows(&mut other, page, state, None).await;
        let shown = commonfabric_core_abi::decode_projection(&shown, false).unwrap();
        let mut fields = shown.values().flatten().filter_map(|edit| match edit {
            Edit::Update { fields, .. } => fields.values().next()?.as_ref(),
            _ => None,
        });
        let field = fields.next().unwrap();
        assert!(field.value.is_none() && field.reason.is_some(), "{field:?}");
        guarded.server.stop().await;
    }
}

/// The value carries the evidence that its field requires, also if the event runs again
/// because of what a called verb read.
#[tokio::test]
async fn a_value_keeps_its_evidence_beside_a_private_call() {
    for verb in ["seal", "sealFirst", "sealLast"] {
        let mut guarded = Guarded::new().await;
        let (other, page) = (guarded.other, guarded.page);
        assert_eq!(guarded.press(other, "approve").await, None);
        assert_eq!(guarded.press(page, verb).await, None, "{verb}");
        let view = guarded.guards.views.active["entry#Guard.sealed"];
        let mut owner = guarded.server.connect(OWNER).await;
        let shown = rows(&mut owner, other, view, None).await;
        assert!(holds(&shown, "sealed 4"), "{verb}: {shown:?}");
        guarded.server.stop().await;
    }
}

/// The type of a field says who may read it. A field of one tab or one person without
/// readers in its type holds a public value, which a later handler can store for
/// everybody. So it cannot show what the person's limit decided.
#[tokio::test]
async fn a_field_of_a_tab_or_a_person_needs_readers_beside_a_private_call() {
    let mut guarded = Guarded::new().await;
    let page = guarded.page;
    for verb in ["ownTabFirst", "ownTabLast"] {
        assert_eq!(guarded.press(page, verb).await, None, "{verb}");
    }
    for verb in [
        "tabFirst",
        "tabLast",
        "personFirst",
        "personLast",
        // One handler alone follows the same rule.
        "tabAlone",
        "personAlone",
    ] {
        let refusal = guarded.press(page, verb).await;
        assert_eq!(refusal, Some(ReasonClass::Policy), "{verb}");
    }
    guarded.server.stop().await;
}

/// Everybody in the space can see who is in it.
#[tokio::test]
async fn a_change_of_the_members_does_not_show_whether_a_private_value_fails_a_call() {
    let mut guarded = Guarded::new().await;
    let (guard, page) = (guarded.guard, guarded.page);
    let refusal = guarded.press_as(OTHER, page, "leave").await;
    assert_eq!(refusal, Some(ReasonClass::Policy));
    assert_eq!(guarded.press_as(OTHER, guard, "raise").await, None);
    assert!(guarded.press_as(OTHER, page, "leave").await.is_some());
    guarded.shows(OTHER, "shown", "count 0, slips 0").await;
    assert_eq!(guarded.press_as(OTHER, page, "leaveOpen").await, None);
    guarded.server.stop().await;
}

/// The second run of the event reads the file that the first one read. It is also the
/// first to store the label of the file.
#[tokio::test]
async fn an_uploaded_file_is_stored_beside_a_private_call() {
    use commonfabric_core_protocol::argument::{Argument, BlobRef, encode_arguments};
    let guarded = Guarded::new().await;
    let classes = guarded.classes();
    let (mut owner, welcome) = guarded.server.open(OWNER, vec![]).await;
    let Control::Welcome { token, .. } = welcome else {
        panic!("{welcome:?}")
    };
    let addr = guarded.server.addr;
    let (status, reply) = observations::post(addr, token.as_ref(), "upload", b"picture").await;
    assert_eq!(status, 200);
    let reply: serde_json::Value = serde_json::from_slice(&reply).unwrap();
    let file = BlobRef {
        space: guarded.page.0,
        hash: content_hash(b"picture"),
        size: 7,
        media_type: "image/png".into(),
        upload: None,
    };
    let code = hex::decode(reply["receipt"].as_str().unwrap()).unwrap();
    let mut attach = unit_event(&mut owner, guarded.page, "attach", 90).await;
    attach.arguments =
        encode_arguments(&[(0, Argument::Blob(Box::new(file), code))].into()).unwrap();
    let reply = instance_bindings::invoke_when_free(&mut owner, attach).await;
    assert_eq!(refused(&reply.outcomes[0].kind), None, "{reply:?}");
    assert!(guarded.classes() > classes);
    guarded.shows(OWNER, "files", "files 1").await;
    guarded.shows(OTHER, "files", "files 0").await;
    guarded.server.stop().await;
}

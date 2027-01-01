//! Whoever may read what an event stores learns that no call of it failed. So
//! every value that decides whether a call fails has to be one that they may read.

use super::{
    cross_space_verbs::{holds, refused},
    event_calls::{OTHER, OWNER},
    instance_bindings::{self, instance, pattern},
    *,
};
use commonfabric_core_compiler::PlanLock;

const GUARD: &str = r#"
import {
    handler, pattern, type Confidential, type CurrentPrincipal, type Default, type InstanceRef,
    type PatternState, type PerUser, type Verb,
} from "@commonfabric/pattern-language";
interface Checking { check: Verb<void> }
type Own = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }];
type Mine = PerUser<Confidential<Default<number, 1>, Own>>;
type State = {
    limit: Mine;
    size: Default<number, 1>;
    last: Mine;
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
const note = handler<void, State>((_, s) => { s.notes.push({text: "noted"}); });
const pass = handler<{to: InstanceRef<Checking>}, State>(({to}) => { to.check(); });
export const Guard = pattern((s: PatternState<State>) => ({
    raise: raise(s), grow: grow(s), check: check(s), shared: shared(s), copy: copy(s),
    note: note(s), pass: pass(s),
    notes: `[${s.notes.map(row => row.text).join(", ")}]`,
}));
"#;

const PAGE: &str = r#"
import {
    handler, pattern, type Confidential, type CurrentPrincipal, type Default, type InstanceRef,
    type PatternState, type PerUser, type Verb,
} from "@commonfabric/pattern-language";
interface Checking { check: Verb<void> }
interface Guard {
    check: Verb<void>; shared: Verb<void>; copy: Verb<void>; note: Verb<void>;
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
export const Page = pattern((s: PatternState<State>) => ({
    before: before(s), after: after(s), nested: nested(s), sibling: sibling(s),
    created: created(s), copied: copied(s), shared: shared(s), only: only(s),
    personal: personal(s), kept: kept(s),
    shown: `count ${s.count}, slips ${s.slips.length}`,
    mine: `mine ${s.mine}, own ${s.own.length}`,
}));
"#;

struct Guarded {
    _dir: tempfile::TempDir,
    server: Server,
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
            _dir: dir,
            server,
            guards,
            guard,
            other,
            lock,
            page,
            next: 20,
        }
    }

    async fn press(&mut self, on: Space, verb: &str) -> Option<ReasonClass> {
        let mut owner = self.server.connect(OWNER).await;
        self.next += 1;
        let event = unit_event(&mut owner, on, verb, self.next).await;
        let reply = instance_bindings::invoke_when_free(&mut owner, event).await;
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

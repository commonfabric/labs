//! What an event on a branch stores when its label is new to the space.

use super::{
    cross_space_verbs::holds,
    instance_bindings::{fork_now, instance, open, open_view, pattern},
    *,
};
use commonfabric_core_protocol::{
    argument::{Argument, encode_arguments},
    describe::Type,
};

const NOTES: &str = r#"
import {handler, listWithSkip, pattern, UI, type AllowListingSkip, type AnyOf, type Confidential,
    type Default, type PatternState} from "@commonfabric/pattern-language";
type Person<Name extends string> = {type: "https://commonfabric.org/cfc/atom/User"; subject: Name};
type Two = readonly [AnyOf<readonly [Person<"FIRST">, Person<"SECOND">]>];
type Three = readonly [AnyOf<readonly [Person<"FIRST">, Person<"SECOND">, Person<"THIRD">]>];
type State = {notes: AllowListingSkip<Confidential<Default<{text: string}[], []>, Two>>};
type Added = {text: Confidential<string, Three>};
const add = handler<Added, State>(({text}, s) => { s.notes.push({text}); });
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), [UI]: <ul>{listWithSkip(s.notes).map(note => <li>{note.text}</li>)}</ul>
}));
"#;

/// Persons 1 to 3 may read the text of the event, and 1 and 2 the list. No row
/// of the space has the label of the text before.
#[tokio::test]
async fn an_event_on_a_branch_stores_a_value_whose_label_is_new() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    for member in [2, 3] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut owner, space, 10 + member, grant).await;
    }
    let mut source = NOTES.to_owned();
    for (name, n) in [("FIRST", 1), ("SECOND", 2), ("THIRD", 3)] {
        source = source.replace(name, &did(&id(n)));
    }
    let page = pattern(&mut owner, space, &source, 1).await;
    let app = instance(&mut owner, space, &page, 2, &[]).await;
    let shown = page.views.active["entry#Page.[UI]/list/0"];
    let branch = fork_now(&mut owner, space, 3).await;
    // A page in a browser keeps the labels of the space in memory.
    let url = format!("ws://{}/ws", server.addr);
    let mut tab = socket::authenticate_url(url, 1).await;
    let view = subscription(app.0, app.1, page.views.active["entry#Page.[UI]"]);
    let first = open_view(&mut tab, view.clone()).await;
    assert!(matches!(first, ServerMessage::First(_)), "{first:?}");

    let mut request = unit_event(&mut owner, app, "add", 4).await;
    let describe = Describe {
        space: app.0,
        instance: app.1,
        request_id: 1,
    };
    let described = exchange(&mut owner, describe.encode().unwrap()).await;
    let exports = Described::decode(&described).unwrap().exports;
    let add = exports.iter().find(|export| export.name == "add").unwrap();
    let Some(Type::Record(fields)) = &add.event else {
        panic!("{add:?}")
    };
    let note = Argument::Text("a new note".into());
    request.arguments = encode_arguments(&[(fields[0].id, note)].into()).unwrap();
    let request = ClientMessage::Event(request).encode_scoped(Some(branch));
    let reply = exchange(&mut owner, request.unwrap()).await;
    // A receipt can hide the outcome, so the rows below tell whether it was
    // stored. A refusal is not hidden.
    let reply = FrameMessage::decode_batch(&reply).unwrap().0;
    let Outcome::Receipt(receipt) = &reply.replies[0].kind else {
        panic!("{reply:?}")
    };
    let refused = matches!(receipt.disposition, Disposition::Refused { .. });
    assert!(!refused, "{receipt:?}");

    // On the main line, the page goes on, and another person can open it.
    let first = open(&server, 2, app, &page).await;
    assert!(matches!(first, ServerMessage::First(_)), "{first:?}");
    let again = open_view(&mut tab, view).await;
    assert!(matches!(again, ServerMessage::First(_)), "{again:?}");
    drop(tab);

    for restart in [false, true] {
        if restart {
            drop(owner);
            server.stop().await;
            server = Server::start(dir.path(), 99).await;
            owner = server.connect(1).await;
        }
        for (scope, shows) in [(Some(branch), true), (None, false)] {
            let rows = read_bytes(&mut owner, app, shown, vec![], scope).await;
            assert_eq!(holds(&rows, "a new note"), shows, "{restart} {scope:?}");
        }
    }

    let branch = one(branch.to_le_bytes());
    let merge = event(space, 5, SpaceVerbId::Merge, branch, None);
    let merged = invoke(&mut owner, merge).await;
    let Value::Array(outcomes) = result(&merged) else {
        panic!("{merged:?}")
    };
    let [Some(Value::Record(event))] = outcomes.as_slice() else {
        panic!("{outcomes:?}")
    };
    assert_eq!(event[&2], text("committed"));
    for (reader, reads) in [(1, true), (2, true), (3, false)] {
        let mut socket = server.connect(reader).await;
        let rows = read_bytes(&mut socket, app, shown, vec![], None).await;
        assert_eq!(holds(&rows, "a new note"), reads, "person {reader}");
    }
    drop(owner);
    server.stop().await;
}

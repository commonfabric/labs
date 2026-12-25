//! TEMPORARY. Prints who reads each kind of row after the people of a role change.

use super::{
    cross_space_verbs::holds,
    instance_bindings::{bind_input, instance, open, pattern, text},
    *,
};

const SOURCE: &str = r#"
import {handler, pattern, UI, type AnyOf, type Confidential, type CurrentPrincipal, type Default,
    type PatternState, type Principal, type UserRole} from "@commonfabric/pattern-language";
type Me = {type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal};
type Either = readonly [AnyOf<readonly [Me, UserRole<"team">]>];
type Role = readonly [UserRole<"team">];
type State = {
    team: Principal[];
    given: {name: Confidential<string, Either>}[];
    pushed: Default<{name: Confidential<string, Either>}[], []>;
    sent: Confidential<Default<{name: string}[], []>, Either>;
    rolePushed: Default<{name: Confidential<string, Role>}[], []>;
    roleSent: Confidential<Default<{name: string}[], []>, Role>;
    copied: Confidential<Default<{name: string}[], []>, Either>;
    plain: Confidential<Default<{name: string}[], []>, Role>;
    roleCopied: Confidential<Default<{name: string}[], []>, Role>;
};
const push = handler<void, State>((_, s) => {
    s.pushed.push({name: "the value"});
    s.rolePushed.push({name: "the value"});
});
const send = handler<{text: Confidential<string, Either>}, State>(({text}, s) => {
    s.sent.push({name: text});
});
const sendRole = handler<{text: Confidential<string, Role>}, State>(({text}, s) => {
    s.roleSent.push({name: text});
});
const sendPlain = handler<{text: string}, State>(({text}, s) => {
    s.plain.push({name: text});
});
const copy = handler<void, State>((_, s) => {
    for (const row of s.rolePushed) {
        s.copied.push({name: "copy of " + row.name});
        s.roleCopied.push({name: "copy of " + row.name});
    }
});
export const Page = pattern((s: PatternState<State>) => ({
    push: push(s), send: send(s), sendRole: sendRole(s), sendPlain: sendPlain(s), copy: copy(s),
    shown: s.CASE.map(row => row.name).join(" "),
    [UI]: <div>{s.CASE.map(row => <p>{row.name}</p>)}</div>
}));
"#;

const PEOPLE: [(&str, u8); 3] = [("Ana", 1), ("Ben", 2), ("Carl", 3)];

fn people(who: &[u8]) -> Value {
    Value::Array(who.iter().map(|&n| Some(text(&did(&id(n))))).collect())
}

async fn call(socket: &mut Socket, app: Space, verb: &str, value: Option<&str>, n: u8) {
    use commonfabric_core_protocol::{
        argument::{Argument, encode_arguments},
        describe::Type,
    };
    let mut request = unit_event(socket, app, verb, n).await;
    if let Some(value) = value {
        let describe = Describe {
            space: app.0,
            instance: app.1,
            request_id: 1,
        };
        let bytes = exchange(socket, describe.encode().unwrap()).await;
        let exports = Described::decode(&bytes).unwrap().exports;
        let export = exports.iter().find(|e| e.name == verb).unwrap();
        let Some(Type::Record(fields)) = &export.event else {
            panic!("{export:?}")
        };
        let value = Argument::Text(value.into());
        request.arguments = encode_arguments(&[(fields[0].id, value)].into()).unwrap();
    }
    let reply = invoke(socket, request).await;
    if !matches!(&reply.outcomes[0].kind, Outcome::Committed { .. }) {
        println!("LEFT   {verb}: {:?}", reply.outcomes[0].kind);
    }
}

#[tokio::test]
async fn who_reads_after_the_people_of_a_role_change() {
    let dir = tempfile::tempdir().unwrap();
    let mut server = Server::start(dir.path(), 99).await;
    let (mut ana, space) = setup(&server).await;
    for member in [2, 3] {
        let grant = SpaceVerb::Grant(person(member), Role::Writer);
        commit(&mut ana, space, 10 + member, grant).await;
    }
    let cases = [
        ("given", "row from the creation, me or team"),
        ("pushed", "constant from a handler, me or team"),
        ("sent", "event states its readers, me or team"),
        ("rolePushed", "constant from a handler, team"),
        ("roleSent", "event states its readers, team"),
        ("copied", "computed copy of a value for the team, in a list for me or team"),
        ("plain", "event states no readers, in a list for the team"),
        ("roleCopied", "computed copy of a value for the team, in a list for the team"),
    ];
    let mut apps = vec![];
    for (n, (list, name)) in cases.into_iter().enumerate() {
        let n = 30 + 10 * n as u8;
        let page = pattern(&mut ana, space, &SOURCE.replace("CASE", list), n).await;
        let relation = page.relations.active["entry#Page.given"];
        let field = page.fields[&relation].active["name"];
        let row = Value::Record([(field, text("the value"))].into());
        let given = [
            ("team", people(&[1, 2])),
            ("given", Value::Array(vec![Some(row)])),
        ];
        let app = instance(&mut ana, space, &page, n + 1, &given).await;
        println!("LEFT {name}");
        let shown = page.views.active["entry#Page.shown"];
        read_bytes(&mut ana, app, shown, vec![], None).await;
        call(&mut ana, app, "push", None, n + 2).await;
        call(&mut ana, app, "send", Some("the value"), n + 3).await;
        call(&mut ana, app, "sendRole", Some("the value"), n + 4).await;
        call(&mut ana, app, "copy", None, n + 5).await;
        call(&mut ana, app, "sendPlain", Some("the value"), n + 6).await;
        apps.push((name, app, page, n));
    }
    let steps: [(&str, Option<&[u8]>, bool); 4] = [
        ("Ana and Ben", None, false),
        ("Ben left", Some(&[1]), false),
        ("Ben left, restart", None, true),
        ("Carl joined", Some(&[1, 3]), false),
    ];
    for (n, (step, now, restart)) in steps.into_iter().enumerate() {
        if let Some(now) = now {
            for (_, app, page, nonce) in &apps {
                let input = page.exports.active["input:entry#Page.team"];
                let nonce = nonce + 6 + n as u8;
                bind_input(&mut ana, space, app.1, input, nonce, people(now)).await;
            }
        }
        if restart {
            drop(ana);
            server.stop().await;
            server = Server::start(dir.path(), 99).await;
            ana = server.connect(1).await;
        }
        for (name, app, page, _) in &apps {
            let mut line = String::new();
            for (person, who) in PEOPLE {
                let shown = page.views.active["entry#Page.shown"];
                let mut reader = server.connect(who).await;
                let once = read_bytes(&mut reader, *app, shown, vec![], None).await;
                let mut reader = server.connect(who).await;
                let stream = exchange(&mut reader, subscription(app.0, app.1, shown)).await;
                let reply = open(&server, who, *app, page).await;
                let mut painted = vec![];
                if matches!(reply, ServerMessage::First(_)) {
                    let mut browser = commonfabric_core_abi::Core::default();
                    let answer = browser.deliver(&reply.encode().unwrap());
                    assert!(answer.starts_with(b"CRAB\x01\0"), "{answer:?}");
                    let time = [b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat();
                    painted = browser.tick(&time);
                }
                let [page, export, once] =
                    [&painted, &stream, &once].map(|bytes| match holds(bytes, "the value") {
                        true => "READS",
                        false => "-",
                    });
                line += &format!(" | {person}: page {page}, export {export}, once {once}");
            }
            println!("LEFT [{step}] {name}{line}");
        }
    }
    drop(ana);
    server.stop().await;
}

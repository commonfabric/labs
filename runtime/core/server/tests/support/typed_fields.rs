//! Checks the session values a browser sends while a person types.
//! Reading a card's export puts this page on the directory projection path.

use super::{
    received::Received,
    refused_plans::{App, Desk, PAGE},
    *,
};
use commonfabric_core_exec::{Datum, RowKey, Value as Input, client};
use commonfabric_core_ir::{
    identity::Id,
    plan::{FieldId, RelationId},
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_store::schema::Value as Stored;

pub(super) const EDITORS: &str = r#"
import {
    handler, pattern, UI, type Default, type InstanceRef, type PatternState,
    type PerSession, type TrustedActionWrite
} from "@commonfabric/pattern-language";
type State = {
    cards: Default<{card:InstanceRef<{name:string}>}[],[]>;
    rows: Default<{title:string}[],[]>;
    shown: Default<boolean,true>;
    draft: PerSession<Default<string,"initial">>;
    note: PerSession<Default<string,"empty">>;
    saved: TrustedActionWrite<Default<string,"">,typeof save,"Save","Room">;
};
type Change = {detail:{value:string}};
const edit = handler<Change,Pick<State,"draft">>(({detail},s)=>{s.draft=detail.value;});
const note = handler<Change,Pick<State,"note">>(({detail},s)=>{s.note=detail.value;});
const save = handler<Change,Pick<State,"saved">>(({detail},s)=>{s.saved=detail.value;});
const add = handler<void,Pick<State,"rows">>((_,s)=>{s.rows.push({title:"Item"});});
const toggle = handler<void,Pick<State,"shown">>((_,s)=>{s.shown=!s.shown;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), count:s.rows.length, toggle:toggle(s), saved:s.saved,
    [UI]: <div>
        <button onClick={toggle(s)}>Toggle</button>
        {s.shown ? <cf-input value={s.draft} oncf-input={edit(s)}/> : <span>Hidden</span>}
        {s.rows.map(row=><p>{row.title}<cf-input value={s.note} oncf-input={note(s)}/></p>)}
        {s.cards.map(entry=><p>{entry.card.name}</p>)}
        <span>{s.saved}</span>
        <cf-input data-ui-pattern="Room" data-ui-event-integrity="Room"
            data-ui-action="Save" discloses={[s.saved]} oncf-submit={save(s)}/>
    </div>
}));
"#;

/// Builds the same refresh as a browser that echoes one text input.
pub(super) fn refresh(
    tab: &Socket,
    app: &App,
    nonce: u8,
    signer: u8,
    name: &str,
    text: &str,
) -> EventMessage {
    let relation = RelationId(app.lock.relations.active["entry#Page/PerSession"]);
    let partition = u32::from_le_bytes(id(signer)[..4].try_into().unwrap()).max(1);
    let row = client::session_key(app.address.1, relation, partition);
    edit_field(tab, app, nonce, row, name, text)
}

/// Encodes the selected row and field exactly as supplied by the browser.
fn edit_field(
    tab: &Socket,
    app: &App,
    nonce: u8,
    row: RowKey,
    name: &str,
    text: &str,
) -> EventMessage {
    let mut edit = socket::browser_event(tab, 10, app.plan, &[nonce; 32]);
    edit.instance = app.address.1.to_vec();
    edit.handler = client::views::REFRESH;
    edit.target = Some(client::Target::Refresh);
    edit.arguments.clear();
    let field = FieldId(app.lock.fields[&row.relation.0].active[name]);
    let value = Datum::new(Input::Text(text.into()), LabelDictionary::new().public());
    edit.session_values.fields.insert((row, field), value);
    let bytes = commonfabric_core_abi::Core::encode_event(&edit).unwrap();
    let ClientMessage::Event(message) = ClientMessage::decode(&bytes).unwrap() else {
        panic!("Expected a refresh")
    };
    message
}

/// Opens the editor page beside the root of the space.
async fn open() -> (Desk, App, Socket) {
    let (mut desk, _) = Desk::rooted(PAGE).await;
    let app = desk.install(EDITORS).await;
    let tab = socket::authenticate_url(format!("ws://{}/ws", desk.server.addr), 1).await;
    let (tab, _) = socket::subscription(
        tab,
        app.address.0.to_vec(),
        app.address.1.to_vec(),
        false,
        app.page,
    )
    .await;
    (desk, app, tab)
}

/// Returns the row that has the given value in a page update, finished or stored.
fn showing(frame: &FrameMessage, expected: Stored) -> [u8; 32] {
    use commonfabric_core_protocol::payload::Edit;
    let Received { edits, rows } = Received::read(&frame.deltas[0].delta, true);
    let shown = edits.values().flatten().find_map(|edit| match edit {
        Edit::Update { id, fields, .. }
            if fields
                .values()
                .flatten()
                .any(|f| f.value.as_ref() == Some(&expected)) =>
        {
            Some(*id.as_bytes())
        }
        _ => None,
    });
    let stored = rows.iter().find(|(_, values)| values.contains(&expected));
    shown
        .or(stored.map(|(id, _)| *id))
        .unwrap_or_else(|| panic!("Missing {expected:?} in {edits:?} and {rows:?}"))
}

/// Checks the full reply, including the reason the browser receives.
async fn invalid(tab: &mut Socket, edit: EventMessage) {
    let frame = invoke(tab, edit).await;
    assert_eq!(
        frame.replies[0].kind,
        Outcome::Rejected {
            reason: Reason::new(ReasonClass::Invalid)
        }
    );
    assert!(frame.deltas.is_empty());
}

/// A refresh returns a unit receipt without allocating any row.
fn committed(frame: &FrameMessage) {
    let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
        panic!("Expected a receipt, got {frame:?}");
    };
    let Disposition::Committed { result, minted, .. } = &receipt.disposition else {
        panic!("Expected a commit, got {receipt:?}");
    };
    assert_eq!(result, &Shown::Value(Value::Unit));
    assert!(minted.is_empty());
}

#[tokio::test]
async fn an_input_inside_a_list_uses_the_session_row() {
    let (mut desk, app, mut tab) = open().await;
    let add = unit_event(&mut desk.owner, app.address, "add", 1).await;
    let row = showing(&invoke(&mut tab, add).await, Stored::text(&"Item".into()));
    let mut owned = refresh(&tab, &app, 2, 1, "note", "wrong");
    owned.owning_row = Some(row.to_vec());
    invalid(&mut tab, owned).await;
    let item = RowKey {
        relation: RelationId(app.lock.relations.active["entry#Page.rows"]),
        id: Id::from_bytes(row),
    };
    let stored = edit_field(&tab, &app, 3, item, "title", "wrong");
    invalid(&mut tab, stored).await;
    let edit = refresh(&tab, &app, 4, 1, "note", "typed");
    let frame = invoke(&mut tab, edit).await;
    committed(&frame);
    assert_eq!(showing(&frame, Stored::text(&"typed".into())), row);
    drop(tab);
    desk.server.stop().await;
}

#[tokio::test]
async fn a_hidden_control_keeps_its_session_input() {
    let (mut desk, app, mut tab) = open().await;
    let hide = unit_event(&mut desk.owner, app.address, "toggle", 1).await;
    let show = unit_event(&mut desk.owner, app.address, "toggle", 3).await;
    let hidden = invoke(&mut tab, hide).await;
    let control = showing(&hidden, Stored::Bool(false));
    let edit = refresh(&tab, &app, 2, 1, "draft", "while hidden");
    let frame = invoke(&mut tab, edit).await;
    committed(&frame);
    showing(&frame, Stored::text(&"while hidden".into()));
    let shown = invoke(&mut tab, show).await;
    assert_eq!(showing(&shown, Stored::Bool(true)), control);
    drop(tab);
    desk.server.stop().await;
}

#[tokio::test]
async fn a_refresh_cannot_write_a_field_that_requires_a_reviewed_press() {
    let (desk, app, mut tab) = open().await;
    // Even the correct session key for this relation cannot make a stored
    // field a session input.
    let relation = RelationId(app.lock.relations.active["entry#Page/PerSpace"]);
    let partition = u32::from_le_bytes(id(1)[..4].try_into().unwrap()).max(1);
    let row = client::session_key(app.address.1, relation, partition);
    let edit = edit_field(&tab, &app, 1, row, "saved", "unreviewed");
    invalid(&mut tab, edit).await;
    drop(tab);
    desk.server.stop().await;
}

#[tokio::test]
async fn a_refresh_cannot_use_another_persons_session_key() {
    let (desk, app, mut tab) = open().await;
    let other = refresh(&tab, &app, 1, 2, "draft", "another person");
    invalid(&mut tab, other).await;
    drop(tab);
    desk.server.stop().await;
}

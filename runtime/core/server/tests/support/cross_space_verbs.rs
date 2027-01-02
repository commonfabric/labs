//! A view in one space calls a verb of an instance in another space.

use super::instance_bindings::{instance, pattern};
use super::*;
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_identity::Covered;
use commonfabric_core_ir::{
    identity::Id,
    plan::{Number, PlanHash, Text},
};
use commonfabric_core_protocol::{
    argument::{Argument, encode_arguments},
    describe::{Export, Type},
};
use commonfabric_core_store::instances::ExternalInstance;
use std::collections::BTreeMap;

const BOARD: &str = r#"
import {pattern,handler,type PatternState,type Default,type Principal,type RequiresOwner,UI}
    from "@commonfabric/pattern-language";
type State = {n:Default<number,0>;last?:Principal};
const add = handler<{by:number},State>(({by},s,{issuer})=>{
    if (by===13) throw new Error("Thirteen is not allowed.");
    if (by===14) s.n=Number(by.toFixed(200));
    s.n=s.n+by;
    s.last=issuer;
});
const reset = handler<RequiresOwner<{}>,State>((_,s)=>{s.n=100;});
export const Board = pattern((s:PatternState<State>)=>({
    n:s.n,last:s.last,add:add(s),reset:reset(s),[UI]:<p>{s.n}</p>
}));
"#;

const VIEW: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,type Default,UI}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number;add:Verb<{by:number}>;reset:Verb<{}>}>;
type State = {board?:Board; saved:Default<number,5>};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const addOne = handler<void,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.add({by:1});
});
const addTyped = handler<{by:number},State>(({by},{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.add({by});
});
const addSame = handler<void,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.add({by:board.n});
});
const addSaved = handler<void,State>((_,s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.add({by:s.saved});
});
const addTwice = handler<void,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.add({by:1});
    board.add({by:1});
});
const addAndSave = handler<void,State>((_,s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.add({by:1});
    s.saved=6;
});
const reset = handler<void,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.reset({});
});
export const View = pattern((s:PatternState<State>)=>{
    const {board}=s;
    return {
        connect:connect(s), addOne:addOne(s), addTyped:addTyped(s), addSame:addSame(s),
        addSaved:addSaved(s), addTwice:addTwice(s), addAndSave:addAndSave(s),
        reset:reset(s), seen:board?.n, saved:s.saved,
        [UI]:<div>
            <button onClick={addOne(s)}>Handler</button>
            {board!==undefined && <button onClick={()=>board.add({by:1})}>Direct</button>}
        </div>
    };
});
"#;

/// A view that has only the button which calls the board itself.
const BUTTON_VIEW: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,UI}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number;add:Verb<{by:number}>}>;
type State = {board?:Board};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
export const View = pattern((s:PatternState<State>)=>{
    const {board}=s;
    return {
        connect:connect(s),
        [UI]:<div>
            {board!==undefined && <button onClick={()=>board.add({by:1})}>Direct</button>}
        </div>
    };
});
"#;

const HOME: &str = r#"
import {pattern,type PatternState,type Default} from "@commonfabric/pattern-language";
export const Home = pattern((s:PatternState<{note:Default<string,"">}>)=>({
    note:s.note,alias:"person"
}));
"#;

/// A Home that names a board for the person's views.
const NAMING_HOME: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number;add:Verb<{by:number}>}>;
type State = {board?:Board};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
export const Home = pattern((s:PatternState<State>)=>({connect:connect(s),board:s.board}));
"#;

/// Installs a pattern. `inputs` names the inputs it is created with.
async fn installed(
    server: &Server,
    number: u8,
    source: &str,
    inputs: &[(&str, Value)],
) -> (Space, Space, PlanLock) {
    let (frame, lock, space) = install_instance(
        server,
        number,
        "main.tsx",
        &[("main.tsx", source)],
        |lock| {
            let input = |name| lock.exports.active[&format!("input:entry#{name}")];
            let inputs = inputs.iter();
            inputs.map(|(name, v)| (input(name), v.clone())).collect()
        },
        false,
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let instance = (space.0, instance.as_slice().try_into().unwrap());
    (space, instance, lock)
}

/// Looks an instance up by its address. A session does this before it sends the
/// instance as an argument.
async fn find(server: &Server, socket: &mut Socket, (space, instance): Space) {
    let (space, instance) = (did(&space), hex::encode(instance));
    let address = format!("cf://{}/{space}/cfrow1:{instance}", server.addr);
    let found = lookup_address(socket, address).await;
    assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
}

pub(super) async fn described(socket: &mut Socket, (space, instance): Space) -> Described {
    let describe = Describe {
        request_id: 1,
        space,
        instance,
    };
    let bytes = describe.encode().unwrap();
    Described::decode(&exchange(socket, bytes).await).unwrap()
}

fn export<'a>(description: &'a Described, name: &str) -> &'a Export {
    let mut exports = description.exports.iter();
    exports.find(|export| export.name == name).unwrap()
}

/// A board in space 10 and a view of it in space 11. Person 1 owns both, and
/// person 2 writes in both.
struct Spaces {
    dir: tempfile::TempDir,
    server: Option<Server>,
    owner: Socket,
    tab: Socket,
    home: Space,
    board: Space,
    view: Space,
    view_home: Space,
    board_shape: Described,
    view_shape: Described,
    board_lock: PlanLock,
    view_lock: PlanLock,
    nonce: u8,
    /// What a server that starts again has on record.
    revoked: Vec<commonfabric_core_identity::Target>,
}

impl Spaces {
    async fn new(source: &str) -> Self {
        Self::with(BOARD, source).await
    }

    async fn with(board: &str, source: &str) -> Self {
        Self::configured(serde_json::json!({}), board, source, &[]).await
    }

    async fn configured(
        mut settings: serde_json::Value,
        board: &str,
        source: &str,
        inputs: &[(&str, Value)],
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        // Up to three spaces and the Home of person 1.
        settings["creators"] = serde_json::json!({(did(&id(1))): 4});
        fs::write(dir.path().join("creation.json"), settings.to_string()).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (home, board, board_lock) = installed(&server, 10, board, &[]).await;
        let (view_home, view, view_lock) = installed(&server, 11, source, inputs).await;
        let mut owner = server.connect(1).await;
        let mut tab = server.connect(2).await;
        for socket in [&mut owner, &mut tab] {
            find(&server, socket, board).await;
        }
        let board_shape = described(&mut tab, board).await;
        let view_shape = described(&mut tab, view).await;
        let mut spaces = Self {
            dir,
            server: Some(server),
            owner,
            tab,
            home,
            board,
            view,
            view_home,
            board_shape,
            view_shape,
            board_lock,
            view_lock,
            nonce: 20,
            revoked: vec![],
        };
        let receiver = spaces.receiver();
        let connected = spaces.verb("connect", [receiver]).await;
        assert!(matches!(connected, Outcome::Receipt(_)), "{connected:?}");
        spaces
    }

    fn receiver(&self) -> Argument {
        Argument::ExternalInstance {
            space: self.board.0,
            instance: self.board.1,
        }
    }

    fn next(&mut self) -> u8 {
        self.nonce += 1;
        self.nonce
    }

    fn event(
        &mut self,
        target: Space,
        plan: PlanHash,
        handler: u32,
        arguments: BTreeMap<u32, Argument>,
    ) -> EventMessage {
        let arguments = encode_arguments(&arguments).unwrap();
        let mut event = event(target, self.next(), SpaceVerbId::Leave, arguments, None);
        event.plan = Some(plan.0);
        event.handler = handler;
        event
    }

    fn call(&mut self, on_board: bool, name: &str, arguments: Vec<Argument>) -> EventMessage {
        let (target, shape) = if on_board {
            (self.board, &self.board_shape)
        } else {
            (self.view, &self.view_shape)
        };
        let verb = export(shape, name);
        let fields = match &verb.event {
            Some(Type::Record(fields)) => fields.iter().map(|field| field.id).collect(),
            _ => vec![],
        };
        assert_eq!(fields.len(), arguments.len(), "{verb:?}");
        let arguments = fields.into_iter().zip(arguments).collect();
        let (plan, handler) = (shape.plan_hash, verb.id);
        self.event(target, plan, handler, arguments)
    }

    /// The event of an exported verb of the view.
    fn exported<const N: usize>(&mut self, name: &str, arguments: [Argument; N]) -> EventMessage {
        self.call(false, name, arguments.into())
    }

    /// The event of a button that runs one of the view's handlers.
    fn press(&mut self, name: &str) -> EventMessage {
        let handler = self.view_lock.handlers.active[&format!("entry#{name}")];
        let plan = self.view_shape.plan_hash;
        self.event(self.view, plan, handler, BTreeMap::new())
    }

    /// The same event from a page that holds a draft.
    fn submit(&mut self, page: &Socket, name: &str, draft: f64) -> EventMessage {
        use commonfabric_core_exec::Value;
        self.submit_with(page, name, "draft", Value::Number(Number::new(draft)))
    }

    /// The same event from a page that holds the board in its field `open`.
    fn submit_open(&mut self, page: &Socket, name: &str) -> EventMessage {
        use commonfabric_core_exec::{Reference, Value};
        let (space, instance) = self.board;
        let instance = Id::from_bytes(instance);
        let board = ExternalInstance { space, instance }.handle();
        self.submit_with(
            page,
            name,
            "open",
            Value::Reference(Reference::Handle(board)),
        )
    }

    /// The same event of person 2 from a page that holds `value` in `field`.
    fn submit_with(
        &mut self,
        page: &Socket,
        name: &str,
        field: &str,
        value: commonfabric_core_exec::Value,
    ) -> EventMessage {
        use commonfabric_core_exec::{Datum, client};
        use commonfabric_core_ir::plan::{FieldId, HandlerId, RelationId};
        let pressed = self.press(name);
        let plan = self.view_shape.plan_hash;
        let mut event = socket::browser_event(page, 11, plan, &pressed.client_event_id);
        event.space = pressed.space;
        event.handler = HandlerId(pressed.handler);
        event.arguments.clear();
        let relation = self.view_lock.relations.active["entry#View/PerSession"];
        let field = self.view_lock.fields[&relation].active[field];
        let partition = u32::from_le_bytes(id(2)[..4].try_into().unwrap()).max(1);
        let row = client::session_key(self.view.1, RelationId(relation), partition);
        let public = commonfabric_core_kernel::LabelDictionary::new().public();
        let value = Datum::new(value, public);
        (event.session_values.fields).insert((row, FieldId(field)), value);
        let bytes = commonfabric_core_abi::Core::encode_event(&event).unwrap();
        match ClientMessage::decode(&bytes).unwrap() {
            ClientMessage::Event(event) => event,
            other => panic!("{other:?}"),
        }
    }

    async fn verb<const N: usize>(&mut self, name: &str, arguments: [Argument; N]) -> Outcome {
        let event = self.exported(name, arguments);
        reply(&mut self.tab, event).await
    }

    /// The event of a button that calls the board's `add` itself.
    fn button(&mut self, by: f64) -> EventMessage {
        let handlers = &self.view_lock.handlers.active;
        let mut found = handlers
            .iter()
            .filter(|(name, _)| name.starts_with("interface:") && name.ends_with(".add"));
        let (Some((_, &handler)), None) = (found.next(), found.next()) else {
            panic!("{handlers:?}")
        };
        // A page names the board by the handle that the view shows it.
        let (space, instance) = self.board;
        let instance = Id::from_bytes(instance);
        let board = ExternalInstance { space, instance }.handle();
        let board = Argument::Handle(*board.as_bytes());
        let arguments = [Argument::Number(Number::new(by)), board];
        let arguments = (0..).zip(arguments).collect();
        self.event(self.view, self.view_shape.plan_hash, handler, arguments)
    }

    /// A call of the board's own verb, without the view.
    async fn direct(&mut self, name: &str, arguments: Vec<Argument>) -> Outcome {
        let event = self.call(true, name, arguments);
        reply(&mut self.tab, event).await
    }

    /// A page that shows the view to a person.
    async fn page(&self, viewer: u8) -> Socket {
        let url = format!("ws://{}/ws", self.server.as_ref().unwrap().addr);
        let socket = socket::authenticate_url(url, viewer).await;
        let view = self.view_lock.views.active["entry#View.[UI]"];
        let (space, instance) = self.view;
        socket::subscription(socket, space.to_vec(), instance.to_vec(), false, view)
            .await
            .0
    }

    /// Changes the role of person 2 in the board's space.
    async fn role(&mut self, role: Option<Role>) {
        self.role_in(self.home, role).await;
    }

    /// Changes the role of person 2 in the space that `home` administers.
    async fn role_in(&mut self, home: Space, role: Option<Role>) {
        let nonce = self.next();
        let revoke = SpaceVerb::Revoke(person(2));
        commit(&mut self.owner, home, nonce, revoke).await;
        if let Some(role) = role {
            let nonce = self.next();
            let grant = SpaceVerb::Grant(person(2), role);
            commit(&mut self.owner, home, nonce, grant).await;
        }
    }

    async fn board_shows(&mut self, view: &str, value: Value) {
        let view = export(&self.board_shape, view).id;
        let shown = read_rows(&mut self.owner, self.board, view).await;
        assert_value(&shown, value);
    }

    /// Checks the field of the board that only person 2 can read.
    async fn kept(&mut self, value: f64) {
        let view = export(&self.board_shape, "kept").id;
        let shown = read_rows(&mut self.tab, self.board, view).await;
        assert_value(&shown, Value::Number(value.to_bits()));
    }

    fn open_view(&self) {
        self.open(self.view);
    }

    /// Lets everybody read a stopped space.
    fn open(&self, space: Space) {
        let file = self.file(space);
        let mut store = commonfabric_core_store::binding::Store::open(file).unwrap();
        store
            .set_member(Subject::Everyone, Some(Role::Reader))
            .unwrap();
    }

    async fn count(&mut self, n: f64) {
        self.board_shows("n", Value::Number(n.to_bits())).await;
    }

    /// The path of a space's database.
    fn file(&self, space: Space) -> std::path::PathBuf {
        sharded_path(&self.dir.path().join("spaces/data"), space.0).join("space.sqlite")
    }

    /// Opens a stopped space's database.
    fn database(&self, space: Space) -> rusqlite::Connection {
        rusqlite::Connection::open(self.file(space)).unwrap()
    }

    /// Stops the server, changes its files, and starts it again.
    async fn restart(&mut self, change: impl FnOnce(&Self)) {
        self.stop().await;
        change(self);
        let (dir, revoked) = (self.dir.path(), self.revoked.clone());
        let server = Server::revoked(dir, 99, Default::default(), revoked).await;
        self.owner = server.connect(1).await;
        self.tab = server.connect(2).await;
        self.server = Some(server);
    }

    async fn stop(&mut self) {
        self.server.take().unwrap().stop().await;
    }
}

pub(super) async fn reply(socket: &mut Socket, event: EventMessage) -> Outcome {
    answer(socket, event).await.1
}

/// The outcome of an event and the frame that brought it.
async fn answer(socket: &mut Socket, event: EventMessage) -> (FrameMessage, Outcome) {
    // A call can still hold the other space for a moment. The server says when
    // to send the event again. It opens a closed space at least every 30 seconds.
    let start = std::time::Instant::now();
    loop {
        let frame = invoke(socket, event.clone()).await;
        let reply = frame.replies.first().unwrap_or(&frame.outcomes[0]);
        let outcome = reply.kind.clone();
        let Outcome::Busy { retry_after_ms } = outcome else {
            return (frame, outcome);
        };
        assert!(
            start.elapsed().as_secs() < 90,
            "The event waits without an end"
        );
        tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
    }
}

/// Reads a view once. A call or a rule can hold the space for a moment, and the
/// server then says when to ask again.
pub(super) async fn read_rows(socket: &mut Socket, instance: Space, view: u32) -> Vec<u8> {
    match answered(socket, instance, view).await {
        ServerMessage::First(first) => first.rows,
        other => panic!("{other:?}"),
    }
}

/// Reads a view again while the server says that a space is busy.
async fn answered(socket: &mut Socket, instance: Space, view: u32) -> ServerMessage {
    loop {
        let reply = read(socket, instance, view, vec![], None).await;
        let Some(wait) = busy_for(&reply) else {
            return reply;
        };
        tokio::time::sleep(wait).await;
    }
}

/// How long to wait before a request that the server answered with `busy`.
fn busy_for(reply: &ServerMessage) -> Option<std::time::Duration> {
    match reply {
        ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::Busy { retry_after_ms },
            ..
        }) => Some(std::time::Duration::from_millis((*retry_after_ms).into())),
        _ => None,
    }
}

/// Whether a frame brings a page this text.
fn shows(frame: &FrameMessage, text: &str) -> bool {
    frame.deltas.iter().any(|d| holds(&d.delta, text))
}

fn subscribing(space: [u8; 32], instance: [u8; 32], sub_id: u32, view: u32) -> ClientMessage {
    let request = ClientMessage::decode(&subscription(space, instance, view)).unwrap();
    let ClientMessage::Subscribe(mut request) = request else {
        panic!("{request:?}")
    };
    request.sub_id = sub_id;
    ClientMessage::Subscribe(request)
}

pub(super) fn holds(bytes: &[u8], text: &str) -> bool {
    let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(text.len()).any(|w| w == text)
}

/// Whether a frame brings a page the values that an event left in its tab. They
/// name the event.
fn returns(frame: &FrameMessage, event: &[u8]) -> bool {
    let mut deltas = frame.deltas.iter();
    deltas.any(|d| d.delta.windows(event.len()).any(|w| w == event))
}

/// The class of a refusal, or `None` for a call that committed.
pub(super) fn refused(outcome: &Outcome) -> Option<ReasonClass> {
    match outcome {
        Outcome::Refused { reason } | Outcome::Rejected { reason } => Some(reason.class()),
        Outcome::Committed { .. } => None,
        Outcome::Receipt(receipt) => match &receipt.disposition {
            Disposition::Committed { .. } => None,
            Disposition::Refused { reason } => Some(reason.class()),
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    }
}

/// Whether the called verb no longer takes the arguments of the call.
pub(super) fn plan_changed(outcome: &Outcome) -> bool {
    match outcome {
        Outcome::PlanChanged => true,
        Outcome::Receipt(receipt) => matches!(receipt.disposition, Disposition::PlanChanged),
        _ => false,
    }
}

#[tokio::test]
async fn a_view_calls_a_board_in_another_space() {
    let mut spaces = Spaces::new(VIEW).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(
        refused(&called),
        None,
        "a handler on a row session: {called:?}"
    );
    spaces.count(1.0).await;

    let mut page = spaces.page(2).await;
    let press = spaces.press("addOne");
    let called = reply(&mut page, press).await;
    assert_eq!(refused(&called), None, "a handler on a page: {called:?}");
    spaces.count(2.0).await;

    let press = spaces.button(3.0);
    let called = reply(&mut page, press).await;
    assert_eq!(refused(&called), None, "a button: {called:?}");
    spaces.count(5.0).await;
    let person = Text::from(did(&id(2)).as_str());
    let issuer = Value::Opaque(person.index_key().to_vec());
    spaces.board_shows("last", issuer).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_carries_typed_input_and_the_boards_own_data() {
    let mut spaces = Spaces::new(VIEW).await;
    let by = Argument::Number(Number::new(4.0));
    let called = spaces.verb("addTyped", [by]).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(4.0).await;
    let called = spaces.verb("addSame", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(8.0).await;
    spaces.stop().await;
}

/// A view that requires its boards, so its handlers get as inputs what they
/// read of them.
const READING_VIEW: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,type Default}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number;add:Verb<{by:number}>}>;
type State = {board:Board; other:Board; saved:Default<number,5>};
const addNext = handler<void,State>((_,s)=>{s.board.add({by:s.board.n+1});});
const addIfOne = handler<void,State>((_,s)=>{if (s.board.n===1) s.board.add({by:1});});
const addOther = handler<void,State>((_,s)=>{s.board.add({by:s.other.n});});
const addSaved = handler<void,State>((_,s)=>{s.board.add({by:s.board.n+s.saved});});
export const View = pattern((s:PatternState<State>)=>({
    addNext:addNext(s), addIfOne:addIfOne(s), addOther:addOther(s), addSaved:addSaved(s)
}));
"#;

/// What a handler read of the board goes back to it without a label of the
/// view's space. The view names the same board twice, which is data of its own
/// space.
#[tokio::test]
async fn a_call_carries_what_its_handler_gets_of_the_board_as_an_input() {
    let dir = tempfile::tempdir().unwrap();
    let settings = serde_json::json!({"creators": {(did(&id(1))): 3}});
    fs::write(dir.path().join("creation.json"), settings.to_string()).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (_, board, _) = installed(&server, 10, BOARD, &[]).await;
    let address = format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&board.0),
        hex::encode(board.1)
    );
    let address = Value::text(&address.as_str().into());
    let inputs = [("View.board", address.clone()), ("View.other", address)];
    let (_, view, _) = installed(&server, 11, READING_VIEW, &inputs).await;
    let mut owner = server.connect(1).await;
    let count = export(&described(&mut owner, board).await, "n").id;
    for (nonce, (name, expected, n)) in (20..).zip([
        ("addNext", None, 1.0f64),
        ("addIfOne", None, 2.0),
        ("addOther", Some(ReasonClass::Label), 2.0),
        ("addSaved", Some(ReasonClass::Label), 2.0),
    ]) {
        let event = unit_event(&mut owner, view, name, nonce).await;
        let called = reply(&mut owner, event).await;
        assert_eq!(refused(&called), expected, "{name}: {called:?}");
        let shown = read_rows(&mut owner, board, count).await;
        assert_value(&shown, Value::Number(n.to_bits()));
    }
    server.stop().await;
}

#[tokio::test]
async fn a_call_carries_a_structured_argument() {
    let item = "{items:{name:string;n:number}[]}";
    let put = format!(
        "const put = handler<{item},State>(({{items}},s)=>{{
            let sum = 0;
            for (const item of items) sum += item.name===\"b\" ? item.n*10 : item.n;
            s.n=s.n+sum;
        }});
        const reset ="
    );
    let board = BOARD
        .replace("const reset =", &put)
        .replace("add:add(s),", "add:add(s),put:put(s),");
    let view = VIEW
        .replace("reset:Verb<", &format!("put:Verb<{item}>;reset:Verb<"))
        .replace(
            "const reset =",
            r#"const put = handler<void,State>((_,{board})=>{
                if (board===undefined) throw new Error("Not connected.");
                board.put({items:[{name:"a",n:2},{name:"b",n:3}]});
            });
            const reset ="#,
        )
        .replace("reset:reset(s),", "reset:reset(s),put:put(s),");
    let mut spaces = Spaces::with(&board, &view).await;
    let called = spaces.verb("put", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(32.0).await;
    spaces.stop().await;
}

/// A board can keep an instance without reading it, or read it in the call.
const SHELF: &str = r#"
import {handler,pattern,type PatternState,type InstanceRef,type Vector,type Default,principalOf}
    from "@commonfabric/pattern-language";
type Page = InstanceRef<{n:number}>;
type State = {saved?:Page;point?:Vector<"numbers">;n:Default<number,7>};
type Item = {page:Page;point:Vector<"numbers">};
const keep = handler<{items:Item[]},State>(({items},s)=>{
    for (const item of items) {
        s.saved=item.page;
        s.point=item.point;
    }
});
const see = handler<{page?:Page},State>(({page},s)=>{s.n=page===undefined ? -1 : page.n;});
export const Shelf = pattern((s:PatternState<State>)=>({
    keep:keep(s),see:see(s),saved:s.saved,point:s.point,n:s.n,seen:s.saved?.n,
    signed:principalOf(s.point,"authored-by")!==undefined
}));
"#;

const SHARING: &str = r#"
import {handler,pattern,type PatternState,type InstanceRef,type Verb,type Vector,toVector,type Default}
    from "@commonfabric/pattern-language";
type Page = InstanceRef<{n:number}>;
type Item = {page:Page;point:Vector<"numbers">};
type Board = InstanceRef<{n:number;keep:Verb<{items:Item[]}>;see:Verb<{page?:Page}>}>;
type State = {board?:Board;previous?:Page;stored:Default<number,9>};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const share = handler<{page:Page},State>(({page},s)=>{
    if (s.board!==undefined) s.board.keep({items:[{page,point:toVector([-2,0.125,3])}]});
});
const shareStored = handler<{page:Page},State>(({page},s)=>{
    if (s.board!==undefined) s.board.keep({items:[{page,point:toVector([s.stored,1])}]});
});
const see = handler<{page:Page},State>(({page},s)=>{
    if (s.board!==undefined) s.board.see({page:s.previous});
    s.previous=page;
});
export const View = pattern((s:PatternState<State>)=>({
    connect:connect(s),share:share(s),shareStored:shareStored(s),see:see(s),n:42
}));
"#;

#[tokio::test]
async fn a_call_returns_a_reference_to_its_space_with_a_vector() {
    let mut spaces = Spaces::with(SHELF, SHARING).await;
    let called = spaces.verb("share", [spaces.receiver()]).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces
        .board_shows("saved", Value::Ref(spaces.board.1))
        .await;
    let bits = [-2.0f32, 0.125, 3.0].map(f32::to_bits);
    spaces
        .board_shows("point", Value::Vector(bits.into()))
        .await;
    spaces.board_shows("signed", Value::Bool(false)).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_vector_in_a_call_keeps_the_label_of_its_components() {
    let mut spaces = Spaces::with(SHELF, SHARING).await;
    let called = spaces.verb("shareStored", [spaces.receiver()]).await;
    assert_eq!(refused(&called), Some(ReasonClass::Label), "{called:?}");
    spaces.restart(Spaces::open_view).await;
    find(
        spaces.server.as_ref().unwrap(),
        &mut spaces.tab,
        spaces.board,
    )
    .await;
    let called = spaces.verb("shareStored", [spaces.receiver()]).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let bits = [9.0f32, 1.0].map(f32::to_bits);
    spaces
        .board_shows("point", Value::Vector(bits.into()))
        .await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_carries_a_local_reference_without_giving_access_to_its_space() {
    let mut spaces = Spaces::with(SHELF, SHARING).await;
    let (space, row) = spaces.view;
    let page = Argument::Handle(row);
    let called = spaces.verb("share", [page]).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let target = ExternalInstance {
        space,
        instance: Id::from_bytes(row),
    };
    let saved = Value::Ref(*target.handle().as_bytes());
    spaces.restart(|_| {}).await;
    spaces.board_shows("saved", saved).await;
    spaces
        .board_shows("seen", Value::Number(42f64.to_bits()))
        .await;
    let nonce = spaces.next();
    commit(
        &mut spaces.owner,
        spaces.home,
        nonce,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let mut reader = spaces.server.as_ref().unwrap().connect(3).await;
    let field = |name| export(&spaces.board_shape, name).id;
    let shown = read_rows(&mut reader, spaces.board, field("n")).await;
    assert_value(&shown, Value::Number(7f64.to_bits()));
    assert_hidden(&mut reader, spaces.board, field("seen")).await;
    let address = format!(
        "cf://{}/{}/cfrow1:{}",
        spaces.server.as_ref().unwrap().addr,
        did(&space),
        hex::encode(row)
    );
    assert_eq!(
        lookup_address(&mut reader, address).await,
        Resolved::NotFound
    );
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_keeps_the_address_of_a_third_space_and_checks_access_at_read_time() {
    let mut spaces = Spaces::with(SHELF, SHARING).await;
    let server = spaces.server.as_ref().unwrap();
    let (home, other, _) = installed(server, 12, BOARD, &[]).await;
    find(server, &mut spaces.tab, other).await;
    let (space, instance) = other;
    let page = Argument::ExternalInstance { space, instance };
    let called = spaces.verb("share", [page]).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let target = ExternalInstance {
        space,
        instance: Id::from_bytes(instance),
    };
    spaces
        .board_shows("saved", Value::Ref(*target.handle().as_bytes()))
        .await;
    let seen = export(&spaces.board_shape, "seen").id;
    let shown = read_rows(&mut spaces.tab, spaces.board, seen).await;
    assert_value(&shown, Value::Number(0f64.to_bits()));
    spaces.role_in(home, None).await;
    assert_hidden(&mut spaces.tab, spaces.board, seen).await;
    spaces
        .board_shows("seen", Value::Number(0f64.to_bits()))
        .await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_called_verb_reads_an_optional_instance_when_present() {
    let mut spaces = Spaces::with(SHELF, SHARING).await;
    spaces.restart(Spaces::open_view).await;
    find(
        spaces.server.as_ref().unwrap(),
        &mut spaces.tab,
        spaces.view,
    )
    .await;
    for expected in [-1., 42.] {
        let page = Argument::Handle(spaces.view.1);
        let called = spaces.verb("see", [page]).await;
        assert_eq!(refused(&called), None, "{called:?}");
        spaces.count(expected).await;
    }
    spaces.stop().await;
}

/// The view with a draft, and a button that sends it.
fn drafting() -> String {
    VIEW.replace("type Default,", "type Default,type PerSession,")
        .replace(
            "saved:Default<number,5>};",
            r#"saved:Default<number,5>;draft:PerSession<Default<number,0>>;
                note:PerSession<Default<string,"">>};"#,
        )
        .replace(
            "const reset =",
            r#"const send = handler<void,State>((_,s)=>{
                if (s.board===undefined) throw new Error("Not connected.");
                s.board.add({by:s.draft});
                s.note="Sent";
            });
            const reset ="#,
        )
        .replace(
            "<button onClick={addOne(s)}>Handler</button>",
            "<button onClick={send(s)}>Send</button><p>{s.note}</p>",
        )
        .replace("reset:reset(s),", "reset:reset(s), send:send(s),")
}

/// A page that shows what the board exports reads it in a window of its own.
/// Without that, a page gets its rows from the engine of the view's space.
fn both_pages(shown: String) -> [String; 2] {
    let hidden = shown
        .replace("seen:board?.n, ", "")
        .replace("by:board.n", "by:2");
    assert!(!hidden.contains("board.n") && !hidden.contains("board?.n"));
    [shown, hidden]
}

/// Whoever installs a view chooses the values it is created with, and a call
/// without a page reads them.
#[tokio::test]
async fn a_call_labels_a_draft_that_the_view_was_created_with() {
    let settings = || serde_json::json!({});
    let draft = [("View.draft", Value::Number(7.0f64.to_bits()))];
    let mut spaces = Spaces::configured(settings(), BOARD, &drafting(), &draft).await;
    let called = spaces.verb("send", []).await;
    assert_eq!(refused(&called), Some(ReasonClass::Label), "{called:?}");
    spaces.count(0.0).await;
    spaces.restart(Spaces::open_view).await;
    let called = spaces.verb("send", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(7.0).await;
    spaces.stop().await;
}

/// A page sends what the person typed with its event. The handler's change to
/// the draft takes effect only if the board accepts the call. The answer brings
/// the change (CLIENT-54).
#[tokio::test]
async fn a_draft_changes_only_with_a_call_that_commits() {
    for source in both_pages(drafting()) {
        let mut spaces = Spaces::new(&source).await;
        let mut page = spaces.page(2).await;
        let press = spaces.submit(&page, "send", 13.0);
        let event = press.client_event_id.clone();
        let (frame, called) = answer(&mut page, press).await;
        assert!(refused(&called).is_some(), "{called:?}");
        assert!(!shows(&frame, "Sent"), "{frame:?}");
        assert!(!returns(&frame, &event), "{frame:?}");
        spaces.count(0.0).await;

        let press = spaces.submit(&page, "send", 4.0);
        let event = press.client_event_id.clone();
        let (frame, called) = answer(&mut page, press).await;
        assert_eq!(refused(&called), None, "{called:?}");
        assert!(shows(&frame, "Sent"), "{frame:?}");
        assert!(returns(&frame, &event), "{frame:?}");
        spaces.count(4.0).await;
        spaces.stop().await;
    }
}

/// The view with a button that reads the board which the tab holds. The other
/// one could read it too, and does not.
fn opening() -> String {
    VIEW.replace("type Default,", "type Default,type PerSession,")
        .replace(
            "saved:Default<number,5>};",
            "saved:Default<number,5>;passed:Default<number,0>;open?:PerSession<Board>};",
        )
        .replace(
            "const reset =",
            r#"const look = handler<void,State>((_,s)=>{
                if (s.open!==undefined) s.saved=s.open.n;
            });
            const pass = handler<void,State>((_,s)=>{
                if (s.saved>100 && s.open!==undefined) s.saved=s.open.n;
                s.passed+=1;
            });
            const reset ="#,
        )
        .replace(
            "<button onClick={addOne(s)}>Handler</button>",
            "<button onClick={look(s)}>Look</button><button onClick={pass(s)}>Pass</button>",
        )
        .replace("reset:reset(s),", "reset:reset(s), passed:s.passed,")
}

/// Only a read of the instance that a tab holds needs its space.
#[tokio::test]
async fn a_press_reads_the_board_that_its_tab_holds() {
    let mut spaces = Spaces::new(&opening()).await;
    // The view stores a number of the board where more people can read it.
    spaces.restart(|s| s.open(s.board)).await;
    let by = Argument::Number(Number::new(3.0));
    let called = spaces.direct("add", vec![by]).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let mut page = spaces.page(2).await;
    let look = spaces.submit_open(&page, "look");
    let looked = reply(&mut page, look).await;
    assert_eq!(refused(&looked), None, "{looked:?}");
    view_shows(&mut spaces, "saved", 3.0).await;

    // The server holds the space of the board, and cannot open it.
    let file = spaces.file(spaces.board);
    let aside = file.with_extension("aside");
    let close = |_: &Spaces| {
        std::fs::rename(&file, &aside).unwrap();
        std::fs::create_dir(&file).unwrap();
    };
    spaces.restart(close).await;
    let mut page = spaces.page(2).await;
    let pass = spaces.submit_open(&page, "pass");
    let passed = reply(&mut page, pass).await;
    assert_eq!(refused(&passed), None, "{passed:?}");
    let look = spaces.submit_open(&page, "look");
    let mut frame = invoke(&mut page, look.clone()).await;
    let waits = frame.replies.pop();
    let waits = waits.unwrap_or_else(|| frame.outcomes.remove(0)).kind;
    assert!(matches!(waits, Outcome::Busy { .. }), "{waits:?}");
    view_shows(&mut spaces, "saved", 3.0).await;

    let reopen = |_: &Spaces| {
        std::fs::remove_dir(&file).unwrap();
        std::fs::rename(&aside, &file).unwrap();
    };
    spaces.restart(reopen).await;
    let mut page = spaces.page(2).await;
    let looked = reply(&mut page, look).await;
    assert_eq!(refused(&looked), None, "{looked:?}");
    view_shows(&mut spaces, "passed", 1.0).await;
    spaces.stop().await;
}

/// A person who lost their access to the board can still use the buttons that
/// do not read it.
#[tokio::test]
async fn a_press_does_not_read_a_board_that_is_closed_to_the_person() {
    let mut spaces = Spaces::new(&opening()).await;
    let mut page = spaces.page(2).await;
    spaces.role(None).await;
    let pass = spaces.submit_open(&page, "pass");
    let passed = reply(&mut page, pass).await;
    assert_eq!(refused(&passed), None, "{passed:?}");
    let look = spaces.submit_open(&page, "look");
    let looked = reply(&mut page, look).await;
    assert_eq!(refused(&looked), Some(ReasonClass::NotFound), "{looked:?}");
    view_shows(&mut spaces, "passed", 1.0).await;
    view_shows(&mut spaces, "saved", 5.0).await;
    spaces.stop().await;
}

/// Checks a number that the view exports.
async fn view_shows(spaces: &mut Spaces, name: &str, value: f64) {
    let view = export(&spaces.view_shape, name).id;
    let shown = read_rows(&mut spaces.owner, spaces.view, view).await;
    assert_value(&shown, Value::Number(value.to_bits()));
}

#[tokio::test]
async fn a_call_needs_the_persons_own_access_to_the_board() {
    let mut spaces = Spaces::new(VIEW).await;
    let mut page = spaces.page(2).await;
    for role in [Some(Role::Reader), None] {
        spaces.role(role).await;
        let direct = refused(
            &spaces
                .direct("add", vec![Argument::Number(Number::new(1.0))])
                .await,
        );
        let expected = if role.is_some() {
            ReasonClass::Role(Role::Writer)
        } else {
            ReasonClass::NotFound
        };
        assert_eq!(direct, Some(expected), "{role:?} may not call the board");
        let called = spaces.verb("addOne", []).await;
        assert_eq!(refused(&called), direct, "{role:?} calls with a handler");
        let press = spaces.press("addOne");
        let called = reply(&mut page, press).await;
        assert_eq!(refused(&called), direct, "{role:?} presses the handler");
        let press = spaces.button(1.0);
        let called = reply(&mut page, press).await;
        assert_eq!(refused(&called), direct, "{role:?} calls with a button");
        spaces.count(0.0).await;
    }
    spaces.role(Some(Role::Writer)).await;
    let direct = refused(&spaces.direct("reset", vec![]).await);
    assert_eq!(direct, Some(ReasonClass::Role(Role::Owner)));
    assert_eq!(refused(&spaces.verb("reset", []).await), direct);
    spaces.count(0.0).await;
    spaces.role(Some(Role::Owner)).await;
    assert_eq!(refused(&spaces.verb("reset", []).await), None);
    spaces.count(100.0).await;
    spaces.stop().await;
}

// A verb that is the writer of a reviewed field needs the evidence of a press,
// also when it would not write that field. A call from another space gets the
// answer of a direct call.
#[tokio::test]
async fn a_call_gets_the_answer_of_a_direct_call_from_a_verb_that_needs_a_review() {
    let view = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{last:string;sign:Verb<void>}>;
type State = {board?:Board};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const sign = handler<void,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.sign();
});
export const View = pattern((s:PatternState<State>)=>({connect:connect(s),sign:sign(s)}));
"#;
    let writing = super::instance_bindings::CONFIRMED;
    let quiet = writing.replace("Default<boolean,false>", "Default<boolean,true>");
    for board in [writing, &quiet] {
        let mut spaces = Spaces::with(board, view).await;
        let direct = spaces.direct("sign", vec![]).await;
        assert_eq!(refused(&direct), Some(ReasonClass::Evidence), "{direct:?}");
        let called = spaces.verb("sign", []).await;
        assert_eq!(refused(&called), Some(ReasonClass::Evidence), "{called:?}");
        spaces.board_shows("last", Value::Text("none".into())).await;
        spaces.stop().await;
    }
}

/// The review belongs to the caller. The board receives the argument alone.
const REVIEWED_VIEW: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,type Default,
    type TrustedActionWrite,UI} from "@commonfabric/pattern-language";
type Board = InstanceRef<{add:Verb<{by:number}>}>;
type State = {board?:Board; title:TrustedActionWrite<Default<string,"Board">,typeof addOne,"Add","Board">};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const addOne = handler<void,State>((_,s)=>{
    const {board}=s;
    if (board===undefined) s.title="Not connected";
    else board.add({by:1});
});
const addTyped = handler<{by:number},State>(({by},{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.add({by});
});
export const View = pattern((s:PatternState<State>)=>({
    connect:connect(s),addOne:addOne(s),addTyped:addTyped(s),
    [UI]:<section data-ui-pattern="Board" data-ui-event-integrity="Board">
        <p>{s.title}</p>
        <button data-ui-action="Add" discloses={[s.title]} onClick={addOne(s)}>Add</button>
    </section>
}));
"#;

async fn pressed(spaces: &mut Spaces, source: &str) -> Vec<u8> {
    use commonfabric_core_abi::space::TemplateReview;
    use commonfabric_core_kernel::trusted::SignedGesture;
    let plan = super::instance_bindings::compiled(source, &spaces.view_lock);
    let template = plan
        .templates
        .values()
        .find(|t| t.reviewed(0).is_some())
        .unwrap();
    let hash = commonfabric_core_ir::plan::template_hash(template).unwrap();
    let (space, instance) = spaces.view;
    let browser = socket::authenticate(spaces.server.as_ref().unwrap().addr, 11, 2).await;
    let (browser, first) = socket::subscription(
        browser,
        space.to_vec(),
        instance.to_vec(),
        true,
        template.view.0,
    )
    .await;
    spaces.tab = browser;
    let request = Review {
        request_id: 5,
        space_id: space,
        verb_id: spaces.view_lock.handlers.active["entry#addOne"],
    }
    .encode_template(
        instance,
        TemplateReview {
            owning_row: instance,
            template_hash: hash,
            action_node: 0,
            positions: first.positions,
        },
    )
    .unwrap();
    let challenge = Nonce::decode(&exchange(&mut spaces.tab, request).await).unwrap();
    let mut positions = serde_json::json!({"space": first.positions.space});
    if let Some(user) = first.positions.user {
        positions["user"] = serde_json::json!(user);
    }
    let instance = hex::encode(instance);
    let payload = serde_json::json!({
        "plan_hash": hex::encode(spaces.view_shape.plan_hash.0),
        "template_hash": hex::encode(hash),
        "action_node": "0",
        "instance": instance,
        "owning_row": instance,
        "positions": positions,
        "disclosed_digest": hex::encode(content_hash(br#"[["0","Board"]]"#)),
        "user_inputs": {},
        "nonce": hex::encode(challenge.nonce),
        "gesture_time": now().max(challenge.expires_at_ms - 60_000)
    })
    .to_string();
    let signature = key(2).try_sign(&SignedGesture::to_be_signed(&payload));
    SignedGesture {
        payload,
        key: key(2).public_key().to_vec(),
        signature: signature.unwrap().to_vec(),
    }
    .encode_evidence()
}

fn confirmed(spaces: &mut Spaces, press: &[u8]) -> EventMessage {
    let mut message = spaces.press("addOne");
    message.evidence = Some(press.to_vec());
    message.session_values = vec![0; 4];
    message
}

#[tokio::test]
async fn a_reviewed_press_calls_another_space_once() {
    let mut spaces = Spaces::new(REVIEWED_VIEW).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), Some(ReasonClass::Evidence), "{called:?}");

    spaces.role(Some(Role::Reader)).await;
    let press = pressed(&mut spaces, REVIEWED_VIEW).await;
    let event = confirmed(&mut spaces, &press);
    let called = reply(&mut spaces.tab, event).await;
    let writer = Some(ReasonClass::Role(Role::Writer));
    assert_eq!(refused(&called), writer, "{called:?}");
    spaces.role(Some(Role::Writer)).await;
    let event = confirmed(&mut spaces, &press);
    let called = reply(&mut spaces.tab, event.clone()).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(1.0).await;

    // The same event gets its outcome again. Another one does not run.
    let called = reply(&mut spaces.tab, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let event = confirmed(&mut spaces, &press);
    let called = reply(&mut spaces.tab, event).await;
    assert_eq!(refused(&called), Some(ReasonClass::Evidence), "{called:?}");
    spaces.count(1.0).await;
    spaces.stop().await;
}

// LABEL-77. An out-of-range argument to toFixed fails in the handler.
// It commits nothing, so the same evidence can reach that computation again.
#[tokio::test]
async fn a_fault_of_the_board_does_not_use_up_the_review() {
    let view = REVIEWED_VIEW.replacen("board.add({by:1});", "board.add({by:14});", 1);
    let mut spaces = Spaces::new(&view).await;
    let press = pressed(&mut spaces, &view).await;
    for _ in 0..2 {
        let event = confirmed(&mut spaces, &press);
        let called = reply(&mut spaces.tab, event).await;
        assert_eq!(refused(&called), Some(ReasonClass::Handler), "{called:?}");
    }
    spaces.count(0.0).await;
    spaces.stop().await;
}

// A second event with the same evidence does not run while the first one waits
// for the board, and the restart does not lose the review of the first.
#[tokio::test]
async fn a_call_that_waits_holds_its_review() {
    let mut spaces = Spaces::new(REVIEWED_VIEW).await;
    let hold = |s: &Spaces| {
        stuck(s, 2, s.board.0, 1);
    };
    // The table exists once a call has been made.
    let called = spaces
        .verb("addTyped", [Argument::Number(Number::new(1.0))])
        .await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.restart(hold).await;
    let press = pressed(&mut spaces, REVIEWED_VIEW).await;
    let waiting = confirmed(&mut spaces, &press);
    send(&mut spaces, &waiting).await;
    assert_eq!(settled(&mut spaces, &waiting).await, SettledState::Admitted);
    let event = confirmed(&mut spaces, &press);
    let called = reply(&mut spaces.tab, event).await;
    assert_eq!(refused(&called), Some(ReasonClass::Evidence), "{called:?}");

    let removed = |s: &Spaces| {
        let removed = "DELETE FROM outgoing_calls WHERE record=x''";
        assert_eq!(s.database(s.view).execute(removed, []).unwrap(), 1);
    };
    spaces.restart(removed).await;
    let called = reply(&mut spaces.tab, waiting).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(2.0).await;
    spaces.stop().await;
    // The policy plane has the review now, so the call does not hold it.
    let held = "SELECT count(*) FROM outgoing_reviews";
    let held: i64 = spaces
        .database(spaces.view)
        .query_row(held, [], |row| row.get(0))
        .unwrap();
    assert_eq!(held, 0);
}

/// Handlers of a view that need more than the right to read its page.
const NOT_FOR_READERS: &str = r#"
const save = handler<void,State>((_,s)=>{s.saved=6;});
const addAndLog = handler<void,State>((_,s)=>{
    if (s.board===undefined) throw new Error("Not connected.");
    s.board.add({by:1});
    s.log.push({by:1});
});
const addAsOwner = handler<RequiresOwner<void>,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.add({by:1});
});
"#;

/// A handler that returns to the board what it reads of it.
const DOUBLE: &str = r#"
const double = handler<void,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.add({by:board.n});
});
"#;

/// The view's space gives a person the right to read the page. Whether the
/// person may write is a question for the board, since a press writes nothing
/// beside the view.
#[tokio::test]
async fn a_reader_of_a_view_calls_a_board_where_they_may_write() {
    let button = "<button onClick={addOne(s)}>Handler</button>";
    let saving = "const reset =";
    for source in both_pages(drafting()) {
        let source = source
            .replace(
                "<button onClick={send(s)}>Send</button>",
                &format!(
                    "<button onClick={{send(s)}}>Send</button>{button}
                     <button onClick={{double(s)}}>Double</button>
                     <button onClick={{save(s)}}>Save</button>
                     <button onClick={{addAndSave(s)}}>Both</button>
                     <button onClick={{addAndLog(s)}}>Log</button>
                     <button onClick={{addAsOwner(s)}}>Owner</button>
                     <button onClick={{reset(s)}}>Reset</button>"
                ),
            )
            .replacen(saving, &format!("{DOUBLE}{NOT_FOR_READERS}{saving}"), 1)
            .replace("type Default,", "type Default,type RequiresOwner,")
            .replace(
                "type State = {",
                "type State = {log:Default<{by:number}[],[]>;",
            );
        let mut spaces = Spaces::new(&source).await;
        spaces.role_in(spaces.view_home, Some(Role::Reader)).await;
        let mut page = spaces.page(2).await;

        let press = spaces.press("addOne");
        let called = reply(&mut page, press).await;
        assert_eq!(refused(&called), None, "{called:?}");
        let press = spaces.button(2.0);
        let called = reply(&mut page, press).await;
        assert_eq!(refused(&called), None, "{called:?}");
        let press = spaces.submit(&page, "send", 4.0);
        let (frame, called) = answer(&mut page, press).await;
        assert_eq!(refused(&called), None, "{called:?}");
        assert!(shows(&frame, "Sent"), "{frame:?}");
        spaces.count(7.0).await;
        let press = spaces.press("double");
        let called = reply(&mut page, press).await;
        assert_eq!(refused(&called), None, "{called:?}");
        spaces.count(14.0).await;

        // These can change what is saved beside the view, or are for its owner.
        for (name, needed) in [
            ("save", Role::Writer),
            ("addAndSave", Role::Writer),
            ("addAndLog", Role::Writer),
            ("addAsOwner", Role::Owner),
        ] {
            let press = spaces.press(name);
            let called = reply(&mut page, press).await;
            assert_eq!(refused(&called), Some(ReasonClass::Role(needed)), "{name}");
        }
        // The board admits only its owner to this verb.
        let press = spaces.press("reset");
        let called = reply(&mut page, press).await;
        assert_eq!(
            refused(&called),
            Some(ReasonClass::Role(Role::Owner)),
            "{called:?}"
        );

        spaces.role(Some(Role::Reader)).await;
        for press in [spaces.press("addOne"), spaces.button(1.0)] {
            let called = reply(&mut page, press).await;
            assert_eq!(
                refused(&called),
                Some(ReasonClass::Role(Role::Writer)),
                "{called:?}"
            );
        }
        spaces.count(14.0).await;
        spaces.stop().await;
    }
}

/// A board whose `add` a sender may call and creates a row, on a server with
/// `limits` for senders.
async fn sending(limits: serde_json::Value) -> Spaces {
    sending_from(limits, VIEW).await
}

async fn sending_from(mut limits: serde_json::Value, view: &str) -> Spaces {
    let board = BOARD
        .replace(
            "type RequiresOwner,",
            "type RequiresOwner,type AdmitsSender,",
        )
        .replace("handler<{by:number},", "handler<AdmitsSender<{by:number}>,")
        .replace(
            "type State = {",
            "type State = {calls:Default<{by:number}[],[]>;",
        )
        .replace("s.n=s.n+by;", "s.n=s.n+by; s.calls.push({by});");
    limits["sender_role"] = true.into();
    let mut spaces = Spaces::configured(limits, &board, view, &[]).await;
    spaces.role(Some(Role::Sender)).await;
    spaces
}

/// A sender's call from another space makes an event of the board due. It runs
/// as the creator of the board, with a verb that a sender may not call.
#[tokio::test]
async fn a_call_of_a_sender_starts_the_events_of_the_creator() {
    let board = BOARD
        .replace(
            "type RequiresOwner,",
            "type RequiresOwner,type AdmitsSender,once,",
        )
        .replace("handler<{by:number},", "handler<AdmitsSender<{by:number}>,")
        .replace(
            "const reset =",
            "const note = handler<{by:number},State>(({by},s)=>{s.n=s.n+by;});\nconst reset =",
        )
        .replace(
            "=>({\n",
            "=>{const noting=note(s); return {\n    noting,done:once(noting,s.n===1?{by:10}:undefined).pending,\n",
        )
        .replace("</p>\n}));", "</p>\n}});");
    let limits = serde_json::json!({ "sender_role": true });
    let mut spaces = Spaces::configured(limits, &board, VIEW, &[]).await;
    spaces.role(Some(Role::Sender)).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(11.0).await;
    spaces.stop().await;
}

/// The board refuses the same call for one reason, also when it comes from
/// another space. A person who may not read the board learns nothing about it.
#[tokio::test]
async fn only_a_person_who_can_read_learns_which_role_a_verb_needs() {
    let mut spaces = sending(serde_json::json!({})).await;
    for role in [
        None,
        Some(Role::Sender),
        Some(Role::Reader),
        Some(Role::Writer),
    ] {
        spaces.role(role).await;
        let expected = if role.is_some_and(Role::can_read) {
            ReasonClass::Role(Role::Owner)
        } else {
            ReasonClass::NotFound
        };
        let direct = spaces.direct("reset", vec![]).await;
        assert_eq!(refused(&direct), Some(expected), "{role:?}: {direct:?}");
        let called = spaces.verb("reset", []).await;
        assert_eq!(refused(&called), Some(expected), "{role:?}: {called:?}");
    }
    spaces.count(0.0).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_counts_against_the_rate_of_a_sender() {
    let mut spaces = sending(serde_json::json!({"sender_rate": 0})).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), Some(ReasonClass::Budget), "{called:?}");
    spaces.count(0.0).await;
    spaces.role(Some(Role::Writer)).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(1.0).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_over_the_rate_waits_for_the_next_second() {
    let mut spaces = sending(serde_json::json!({"sender_rate": 1})).await;
    for n in [1.0, 2.0, 3.0] {
        let called = spaces.verb("addOne", []).await;
        assert_eq!(refused(&called), None, "{called:?}");
        spaces.count(n).await;
    }
    spaces.stop().await;
}

async fn next(page: &mut Socket) -> ServerMessage {
    ServerMessage::decode(&receive(page).await).unwrap()
}

/// Sends messages of a page and gives the outcomes of the events among them.
/// An event that is answered `busy` is sent again, as a client does, until it
/// has another outcome. Then this gives nothing.
pub(super) async fn outcomes(
    page: &mut Socket,
    mut messages: Vec<ClientMessage>,
) -> Option<Vec<Outcome>> {
    let mut repeated = false;
    loop {
        for message in &messages {
            let bytes = message.encode().unwrap();
            page.send(Message::Binary(bytes.into())).await.unwrap();
        }
        messages.retain(|message| matches!(message, ClientMessage::Event(_)));
        let mut outcomes = vec![];
        while outcomes.len() < messages.len() {
            if let ServerMessage::Frame(frame) = next(page).await {
                outcomes.extend(frame.outcomes);
            }
        }
        let busy = |outcome: &EventOutcome| match outcome.kind {
            Outcome::Busy { retry_after_ms } => Some(retry_after_ms),
            _ => None,
        };
        let Some(wait) = outcomes.iter().filter_map(busy).max() else {
            let kinds = outcomes.into_iter().map(|outcome| outcome.kind);
            return (!repeated).then(|| kinds.collect());
        };
        repeated = true;
        outcomes.retain(|outcome| busy(outcome).is_some());
        messages.retain(|message| {
            let ClientMessage::Event(event) = message else {
                unreachable!()
            };
            let mut again = outcomes.iter();
            again.any(|outcome| outcome.client_event_id == event.client_event_id)
        });
        tokio::time::sleep(std::time::Duration::from_millis(wait.into())).await;
    }
}

/// Opens the view once more in the tab of a page. Gives the rows that it shows.
async fn opened(spaces: &Spaces, page: &mut Socket, sub_id: u32) -> Vec<u8> {
    let (space, instance) = spaces.view;
    let view = spaces.view_lock.views.active["entry#View.[UI]"];
    let request = subscribing(space, instance, sub_id, view);
    loop {
        let bytes = request.encode().unwrap();
        page.send(Message::Binary(bytes.into())).await.unwrap();
        let wait = loop {
            match next(page).await {
                ServerMessage::First(first) => return first.rows,
                ServerMessage::Refusal(refusal) => match refusal.reason {
                    Refusal::Busy { retry_after_ms } => break retry_after_ms,
                    reason => panic!("{reason:?}"),
                },
                _ => {}
            }
        };
        tokio::time::sleep(std::time::Duration::from_millis(wait.into())).await;
    }
}

/// A call over the rate of a sender waits for the next second. The person can
/// change the same field of the page in the meantime.
#[tokio::test]
async fn a_change_made_while_a_call_waits_stays() {
    let source = drafting()
        .replace(
            "const send =",
            r#"const edit = handler<void,State>((_,s)=>{s.note=s.draft>0?"Later":"";});
            const send ="#,
        )
        .replace(
            "<button onClick={send(s)}>Send</button>",
            "<button onClick={send(s)}>Send</button><button onClick={edit(s)}>Edit</button>",
        );
    assert!(source.contains("onClick={edit(s)}"));
    for source in both_pages(source) {
        let mut spaces = sending_from(serde_json::json!({"sender_rate": 1}), &source).await;
        let mut page = spaces.page(2).await;
        let press = spaces.submit(&page, "send", 1.0);
        let called = reply(&mut page, press).await;
        assert_eq!(refused(&called), None, "{called:?}");
        let made = loop {
            let events = ["send", "edit"].map(|name| spaces.submit(&page, name, 1.0));
            let events = events.map(ClientMessage::Event).into();
            if let Some(made) = outcomes(&mut page, events).await {
                break made;
            }
        };
        for outcome in &made {
            assert_eq!(refused(outcome), None, "{outcome:?}");
        }
        let rows = opened(&spaces, &mut page, 2).await;
        assert!(holds(&rows, "Later") && !holds(&rows, "Sent"));
        spaces.stop().await;
    }
}

/// As above, but the person closes the page and opens it again in the same tab.
#[tokio::test]
async fn a_call_changes_no_page_that_was_opened_after_it() {
    for source in both_pages(drafting()) {
        let mut spaces = sending_from(serde_json::json!({"sender_rate": 1}), &source).await;
        let mut page = spaces.page(2).await;
        let mut sub_id = 1;
        let press = spaces.submit(&page, "send", 1.0);
        let called = reply(&mut page, press).await;
        assert_eq!(refused(&called), None, "{called:?}");
        let made = loop {
            let press = spaces.submit(&page, "send", 1.0);
            let close = ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id });
            sub_id += 1;
            let (space, instance) = spaces.view;
            let view = spaces.view_lock.views.active["entry#View.[UI]"];
            let open = subscribing(space, instance, sub_id, view);
            let messages = vec![ClientMessage::Event(press), close, open];
            if let Some(made) = outcomes(&mut page, messages).await {
                break made;
            }
        };
        assert_eq!(refused(&made[0]), None, "{made:?}");
        let rows = opened(&spaces, &mut page, sub_id + 1).await;
        assert!(!holds(&rows, "Sent"));
        spaces.stop().await;
    }
}

#[tokio::test]
async fn a_call_counts_against_the_rows_of_a_sender() {
    let limits = serde_json::json!({"sender_rate": 10, "sender_rows_per_principal": 3});
    let mut spaces = sending(limits).await;
    let mut ran = 0.0;
    let mut last = None;
    // Every call creates a row. The first one can create the board's state too.
    for _ in 0..4 {
        let called = spaces.verb("addOne", []).await;
        last = refused(&called);
        if last.is_none() {
            ran += 1.0;
        }
    }
    assert!(ran > 0.0);
    assert_eq!(last, Some(ReasonClass::Budget));
    spaces.count(ran).await;
    spaces.role(Some(Role::Writer)).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.stop().await;
}

/// A board whose `add` refuses a person whose Home has no alias.
fn board_that_reads_homes() -> String {
    let alias = r#"last?:Principal;alias?:Wish<string,"home","alias">}"#;
    BOARD
        .replace("type Principal,", "type Principal,type Wish,")
        .replace("last?:Principal}", alias)
        .replace("by===13", "s.alias===undefined")
}

/// Installs the Home of person 1, and returns the identifier of its space.
async fn install_home(spaces: &Spaces, source: &str) -> [u8; 32] {
    let server = spaces.server.as_ref().unwrap();
    let modules = [("main.tsx", source)];
    install_instance(
        server,
        1,
        "main.tsx",
        &modules,
        |_| Default::default(),
        true,
    )
    .await
    .2
    .0
}

#[tokio::test]
async fn a_called_verb_reads_the_home_of_the_caller() {
    let mut spaces = Spaces::with(&board_that_reads_homes(), VIEW).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), Some(ReasonClass::Handler), "{called:?}");

    install_home(&spaces, HOME).await;
    // No request has loaded the Home when the call arrives.
    spaces.restart(|_| ()).await;
    let event = spaces.exported("addOne", []);
    let called = reply(&mut spaces.owner, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// A view that calls a [`board_that_reads_homes`], and the paths from and to
/// which the database of the caller's Home was moved.
async fn beside_a_closed_home() -> (Spaces, [std::path::PathBuf; 2]) {
    let mut spaces = Spaces::with(&board_that_reads_homes(), VIEW).await;
    let home = install_home(&spaces, HOME).await;
    let file = spaces.file((home, Default::default()));
    let aside = file.with_extension("aside");
    let obstruct = |_: &Spaces| {
        std::fs::rename(&file, &aside).unwrap();
        std::fs::create_dir(&file).unwrap();
    };
    spaces.restart(obstruct).await;
    (spaces, [file, aside])
}

#[tokio::test]
async fn a_called_verb_that_reads_no_home_runs_while_the_home_is_closed() {
    let (mut spaces, _) = beside_a_closed_home().await;
    let event = spaces.exported("reset", []);
    let called = reply(&mut spaces.owner, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(100.0).await;
    spaces.stop().await;
}

/// The call is delivered as soon as the Home opens again. The person need not
/// call twice.
#[tokio::test]
async fn a_called_verb_waits_for_a_home_that_cannot_open() {
    let (mut spaces, [file, aside]) = beside_a_closed_home().await;
    let event = spaces.exported("addOne", []);
    let called = {
        let mut called = std::pin::pin!(reply(&mut spaces.owner, event));
        let wait = std::time::Duration::from_millis(500);
        let early = tokio::time::timeout(wait, &mut called).await;
        assert!(early.is_err(), "{early:?}");
        std::fs::remove_dir(&file).unwrap();
        std::fs::rename(&aside, &file).unwrap();
        called.await
    };
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// A view that stores references to boards. Only `look` reads a board.
const KEEPER: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Default,UI}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number}>;
type Entry = {board:Board;note:string};
type State = {board?:Board;kept:Default<Entry[],[]>;chosen:Default<number,0>;seen:Default<number,0>};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const choose = handler<{board:Board},State>(({board},s)=>{s.board=board;s.chosen+=1;});
const keep = handler<{entry:Entry},State>(({entry},s)=>{s.kept.push({board:entry.board,note:entry.note});});
const look = handler<void,State>((_,s)=>{s.seen=(s.board?.n??-1)+1;});
export const View = pattern((s:PatternState<State>)=>{
    const {board}=s;
    return {
    connect:connect(s),choose:choose(s),keep:keep(s),look:look(s),
    chosen:s.chosen,kept:s.kept.length,seen:s.seen,
    [UI]:<div>
        {board!==undefined && <button onClick={()=>choose(s)({board})}>Choose</button>}
        <button onClick={look(s)}>Look</button>
    </div>
    };
});
"#;

/// A [`KEEPER`] with a reference to a board whose space the server cannot open,
/// and the paths from and to which the database of that space was moved.
async fn beside_a_closed_board() -> (Spaces, [std::path::PathBuf; 2]) {
    beside_the_closed_board_of(KEEPER).await
}

async fn beside_the_closed_board_of(keeper: &str) -> (Spaces, [std::path::PathBuf; 2]) {
    let spaces = Spaces::with(BOARD, keeper).await;
    close_the_board(spaces).await
}

async fn close_the_board(mut spaces: Spaces) -> (Spaces, [std::path::PathBuf; 2]) {
    let file = spaces.file(spaces.board);
    let aside = file.with_extension("aside");
    let obstruct = |s: &Spaces| {
        // The view stores a number of the board where more people can read it.
        s.open(s.board);
        std::fs::rename(&file, &aside).unwrap();
        std::fs::create_dir(&file).unwrap();
    };
    spaces.restart(obstruct).await;
    (spaces, [file, aside])
}

/// Sends an event once. The server makes the later events of a page wait after
/// it answered one with `busy`.
pub(super) async fn sent(page: &mut Socket, event: &EventMessage) -> Outcome {
    let mut frame = invoke(page, event.clone()).await;
    let reply = frame.replies.pop();
    reply.unwrap_or_else(|| frame.outcomes.remove(0)).kind
}

/// SERVER-36. An event can store a reference to an instance in a space that the
/// server cannot open. One that reads a value from there waits.
#[tokio::test]
async fn an_event_stores_a_reference_to_an_instance_in_a_closed_space() {
    let (mut spaces, [file, aside]) = beside_a_closed_board().await;
    let (space, instance) = spaces.board;
    let instance = Id::from_bytes(instance);
    let handle = *ExternalInstance { space, instance }.handle().as_bytes();
    let keep = export(&spaces.view_shape, "keep").event.as_ref();
    let Some(Type::Record(fields)) = keep else {
        panic!("{keep:?}")
    };
    let Type::Record(fields) = &fields[0].ty else {
        panic!("{fields:?}")
    };
    let entry = fields.iter().map(|field| match field.name.as_str() {
        "board" => (field.id, Argument::Handle(handle)),
        _ => (field.id, Argument::Text("Note".into())),
    });
    let entry = Argument::Record(entry.collect());

    let mut page = spaces.page(2).await;
    let chosen = spaces.exported("choose", [Argument::Handle(handle)]);
    let kept = spaces.exported("keep", [entry]);
    for event in [chosen, kept] {
        // Sending the event again finds the first outcome.
        for _ in 0..2 {
            let answer = reply(&mut page, event.clone()).await;
            assert_eq!(refused(&answer), None, "{answer:?}");
        }
    }
    let look = spaces.exported("look", []);
    let answer = sent(&mut page, &look).await;
    assert!(matches!(answer, Outcome::Busy { .. }), "{answer:?}");

    std::fs::remove_dir(&file).unwrap();
    std::fs::rename(&aside, &file).unwrap();
    let looked = reply(&mut page, look).await;
    assert_eq!(refused(&looked), None, "{looked:?}");
    for (name, count) in [("chosen", 1.0_f64), ("kept", 1.0), ("seen", 1.0)] {
        let view = export(&spaces.view_shape, name).id;
        let shown = read_rows(&mut spaces.tab, spaces.view, view).await;
        assert_value(&shown, Value::Number(count.to_bits()));
    }
    spaces.stop().await;
}

/// SERVER-36. The event of a button that reads a value from a closed space waits
/// as the call of a verb does.
#[tokio::test]
async fn a_button_that_reads_a_closed_space_waits_for_it() {
    press_beside_a_closed_board(beside_a_closed_board().await).await;
}

/// A page with a shared text gets its rows, and sends its events, through the
/// page engine.
#[tokio::test]
async fn a_button_beside_a_shared_text_waits_for_a_closed_space_that_it_reads() {
    let keeper = KEEPER
        .replace("type Default,UI", "type Default,type Text,UI")
        .replace("type State = {", r#"type State = {body:Default<Text,"">;"#)
        .replace("[UI]:<div>", "[UI]:<div><cf-code-editor $value={s.body}/>");
    press_beside_a_closed_board(beside_the_closed_board_of(&keeper).await).await;
}

async fn press_beside_a_closed_board(
    (mut spaces, [file, aside]): (Spaces, [std::path::PathBuf; 2]),
) {
    let mut page = spaces.page(1).await;
    let look = spaces.press("look");
    let answer = sent(&mut page, &look).await;
    assert!(matches!(answer, Outcome::Busy { .. }), "{answer:?}");

    // Another change of the same page waits for its turn (SERVER-21) for at most
    // five seconds, and not until the space reopens.
    let (space, instance) = spaces.board;
    let instance = Id::from_bytes(instance);
    let handle = *ExternalInstance { space, instance }.handle().as_bytes();
    let choose = spaces.exported("choose", [Argument::Handle(handle)]);
    let limit = std::time::Duration::from_secs(20);
    let chosen = tokio::time::timeout(limit, reply(&mut page, choose)).await;
    let chosen = chosen.expect("An unrelated change waits for the closed space");
    assert_eq!(refused(&chosen), None, "{chosen:?}");

    std::fs::remove_dir(&file).unwrap();
    std::fs::rename(&aside, &file).unwrap();
    let looked = reply(&mut page, look).await;
    assert_eq!(refused(&looked), None, "{looked:?}");
    let view = export(&spaces.view_shape, "seen").id;
    let shown = read_rows(&mut spaces.tab, spaces.view, view).await;
    assert_value(&shown, Value::Number(1.0_f64.to_bits()));
    spaces.stop().await;
}

#[tokio::test]
async fn a_view_calls_a_board_that_the_persons_home_names() {
    let view = BUTTON_VIEW
        .replace("type Verb,UI", "type Verb,type Wish,UI")
        .replace(
            "board?:Board}",
            r#"board?:Board;wished?:Wish<Board,"home","board">}"#,
        )
        .replace("const {board}=s;", "const board=s.wished;")
        .replace(
            "export const View",
            r#"const addOne = handler<void,State>((_,{wished})=>{
                if (wished===undefined) throw new Error("Not connected.");
                wished.add({by:1});
            });
            export const View"#,
        )
        .replace(
            "connect:connect(s),",
            "connect:connect(s),addOne:addOne(s),",
        )
        .replace(
            "[UI]:<div>",
            "[UI]:<div><button onClick={addOne(s)}>Handler</button>",
        );
    let mut spaces = Spaces::new(&view).await;
    let server = spaces.server.as_ref().unwrap();
    let modules = [("main.tsx", NAMING_HOME)];
    let (frame, _, home) = install_instance(
        server,
        1,
        "main.tsx",
        &modules,
        |_| Default::default(),
        true,
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let home = (home.0, instance.as_slice().try_into().unwrap());
    let shape = described(&mut spaces.owner, home).await;
    let connect = export(&shape, "connect");
    let Some(Type::Record(fields)) = &connect.event else {
        panic!("{connect:?}")
    };
    let arguments = [(fields[0].id, spaces.receiver())].into();
    let event = spaces.event(home, shape.plan_hash, connect.id, arguments);
    let connected = reply(&mut spaces.owner, event).await;
    assert_eq!(refused(&connected), None, "{connected:?}");

    let event = spaces.exported("addOne", []);
    let called = reply(&mut spaces.owner, event).await;
    assert_eq!(refused(&called), None, "a handler: {called:?}");
    let mut page = spaces.page(1).await;
    let press = spaces.press("addOne");
    let called = reply(&mut page, press).await;
    assert_eq!(refused(&called), None, "a handler on a page: {called:?}");
    let press = spaces.button(1.0);
    let called = reply(&mut page, press).await;
    assert_eq!(refused(&called), None, "a button: {called:?}");
    spaces.count(3.0).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_refusal_by_the_board_reaches_the_caller_with_its_text() {
    let mut spaces = Spaces::new(VIEW).await;
    let by = Argument::Number(Number::new(13.0));
    let called = spaces.verb("addTyped", [by]).await;
    assert_board_refusal(&called, ReasonClass::Handler);
    spaces.count(0.0).await;
    spaces.stop().await;
}

/// The clauses on the outcome that the stopped view recorded last.
fn recorded(spaces: &Spaces) -> Option<Vec<commonfabric_core_kernel::Clause>> {
    use commonfabric_core_store::log::EventOutcome;
    let last = "SELECT outcome FROM events WHERE outcome IS NOT NULL ORDER BY ingress DESC";
    let outcome: Vec<u8> = spaces
        .database(spaces.view)
        .query_row(last, [], |row| row.get(0))
        .unwrap();
    match EventOutcome::decode(&outcome).unwrap() {
        EventOutcome::Invocation { receipt, .. } => {
            receipt.observation.map(|o| o.label.confidentiality)
        }
        other => panic!("{other:?}"),
    }
}

/// The label of a refusal's text can name what the verb read.
#[tokio::test]
async fn a_call_records_the_label_of_refusal_text_the_person_may_read() {
    let board = board_that_reads_homes().replace("s.alias===undefined", "s.alias!==undefined");
    let mut spaces = Spaces::with(&board, VIEW).await;
    let home = HOME
        .replace(
            "type Default}",
            "type Default,type Confidential,type CurrentPrincipal}",
        )
        .replace(
            r#"Default<string,"">"#,
            r#"Confidential<Default<string,"person">,readonly [
                {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}
            ]>"#,
        )
        .replace(r#"alias:"person""#, "alias:s.note");
    install_home(&spaces, &home).await;
    let event = spaces.exported("addOne", []);
    let called = reply(&mut spaces.owner, event).await;
    assert_eq!(refused(&called), Some(ReasonClass::Handler), "{called:?}");
    spaces.stop().await;
    let clauses = recorded(&spaces).unwrap();
    let owner = commonfabric_core_kernel::Atom::User(did(&id(1)));
    assert!(
        clauses
            .iter()
            .any(|clause| clause.as_slice() == std::slice::from_ref(&owner)),
        "{clauses:?}"
    );
}

/// The composer clears its draft with each call. Another instance in the tab can
/// call its verbs too, and its argument is data of the view's space.
fn composing(exports: &str) -> String {
    drafting()
        .replace(r#"s.note="Sent";"#, r#"s.draft=0; s.note="Sent";"#)
        .replace(
            "const reset =",
            "const edit = handler<{by:number},State>(({by},s)=>{s.draft=by;});
            const reset =",
        )
        .replace("send:send(s),", exports)
        .replace(
            "<p>{s.note}</p>",
            "<p>{s.note}</p><button onClick={()=>edit(s)({by:3})}>Edit</button>",
        )
}

#[tokio::test]
async fn an_exported_verb_can_send_a_draft_and_clear_it() {
    for exports in ["send:send(s),", "send:send(s),edit:edit(s),"] {
        let mut spaces = Spaces::new(&composing(exports)).await;
        let mut page = spaces.page(2).await;
        for draft in [4.0, 5.0] {
            let press = spaces.submit(&page, "send", draft);
            let called = reply(&mut page, press).await;
            assert_eq!(refused(&called), None, "{exports}: {draft}: {called:?}");
        }
        spaces.count(9.0).await;
        spaces.stop().await;
    }
}

#[tokio::test]
async fn a_verb_that_another_instance_calls_can_call_another_space() {
    let caller = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb} from "@commonfabric/pattern-language";
type Composer = InstanceRef<{send:Verb<void>;edit:Verb<{by:number}>}>;
type State = {composer:Composer};
const ask = handler<void,State>((_,{composer})=>{composer.send();});
const fill = handler<void,State>((_,{composer})=>{composer.edit({by:3});});
export const Page = pattern((s:PatternState<State>)=>({ask:ask(s),fill:fill(s)}));
"#;
    let mut spaces = Spaces::new(&composing("send:send(s),edit:edit(s),")).await;
    spaces.restart(Spaces::open_view).await;
    let lock = pattern(&mut spaces.owner, spaces.view_home, caller, 200).await;
    let bound = [("composer", Value::Ref(spaces.view.1))];
    let caller = instance(&mut spaces.owner, spaces.view_home, &lock, 201, &bound).await;
    let shape = described(&mut spaces.tab, caller).await;
    for name in ["fill", "ask"] {
        let verb = export(&shape, name).id;
        let event = spaces.event(caller, shape.plan_hash, verb, BTreeMap::new());
        let called = reply(&mut spaces.tab, event).await;
        assert_eq!(refused(&called), None, "{name}: {called:?}");
    }
    spaces.stop().await;
    // Only the second one has called the board.
    assert_receipts(&spaces, 1);
}

/// A verb of the composer that another instance called fills the draft with data of
/// the view's space. The draft then gets the label of that space when the person
/// sends it to the board, also from a new session, and in no other tab.
#[tokio::test]
async fn a_draft_that_another_instance_filled_keeps_its_space() {
    use super::gesture::{Harness, click};
    let caller = r#"
import {pattern,handler,type Default,type PatternState,type InstanceRef,type Verb,UI}
    from "@commonfabric/pattern-language";
type State = {composer:InstanceRef<{edit:Verb<{by:number}>;send:Verb<void>}>;secret:Default<number,7>};
const fill = handler<void,State>((_,s)=>{s.composer.edit({by:s.secret});});
const ask = handler<void,State>((_,s)=>{s.composer.send();});
const both = handler<void,State>((_,s)=>{s.composer.edit({by:s.secret});s.composer.send();});
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<main><button onClick={fill(s)}>Fill</button><button onClick={ask(s)}>Ask</button>
        <button onClick={both(s)}>Both</button></main>
}));
"#;
    let composer =
        composing("send:send(s),edit:edit(s),").replace("<p>{s.note}</p>", "<b>{s.draft}</b>");
    let mut spaces = Spaces::new(&composer).await;
    let lock = pattern(&mut spaces.owner, spaces.view_home, caller, 200).await;
    let bound = [("composer", Value::Ref(spaces.view.1))];
    let caller = instance(&mut spaces.owner, spaces.view_home, &lock, 201, &bound).await;
    let page = lock.views.active["entry#Page.[UI]"];
    let view = spaces.view_lock.views.active["entry#View.[UI]"];
    let addr = spaces.server.as_ref().unwrap().addr;
    let mut tab = Harness::visit(addr, &[(spaces.view, view, 2); 4]).await;
    let draft = |tab: &Harness, index| tab.view(index).one("b").text.clone();

    let label = Some(ReasonClass::Label);
    tab.turn(0, caller, page).await;
    let sent = tab.fire(0, click("Both")).await.outcome.unwrap();
    assert_eq!(refused(&sent), label, "{sent:?}");
    // A press can name one whose answer is on its way (CLIENT-53). The server then puts
    // the draft in and states where it is from, also in a session that did not fill it.
    for reconnected in [false, true] {
        let index = 2 + usize::from(reconnected);
        // The tab holds a draft, so the press knows that the other one can change it.
        tab.fire(index, click("Edit")).await;
        tab.turn(index, caller, page).await;
        let [fill, ask] = ["Fill", "Ask"].map(|name| tab.submit(index, click(name)));
        assert!(ask.event.is_some());
        tab.miss_reply(&fill).await;
        if reconnected {
            tab.reconnect_at(index, caller, page).await;
            // The page sends both again. The first one has run already.
            tab.send(&fill).await;
            let filled = tab.answer(&fill).await;
            assert_eq!(refused(&filled), None, "{filled:?}");
        }
        tab.send(&ask).await;
        let sent = tab.answer(&ask).await;
        assert_eq!(refused(&sent), label, "{reconnected}: {sent:?}");
    }
    let filled = tab.fire(0, click("Fill")).await.outcome.unwrap();
    assert_eq!(refused(&filled), None, "{filled:?}");
    tab.turn(0, spaces.view, view).await;
    assert_eq!(draft(&tab, 0), "7");
    for reconnected in [false, true] {
        if reconnected {
            tab.reconnect_at(0, spaces.view, view).await;
            assert_eq!(draft(&tab, 0), "7");
        }
        let sent = tab.fire(0, click("Send")).await.outcome.unwrap();
        assert_eq!(refused(&sent), label, "{reconnected}: {sent:?}");
        // The browser says so for a composer that another instance calls too.
        tab.turn(0, caller, page).await;
        let sent = tab.fire(0, click("Ask")).await.outcome.unwrap();
        assert_eq!(refused(&sent), label, "{reconnected}: {sent:?}");
        tab.turn(0, spaces.view, view).await;
    }
    spaces.count(0.0).await;

    tab.fire(1, click("Edit")).await;
    let sent = tab.fire(1, click("Send")).await.outcome.unwrap();
    assert_eq!(refused(&sent), None, "{sent:?}");
    spaces.count(3.0).await;
    spaces.stop().await;
}

/// Another instance in the tab can start the call of the composer. It sends the draft
/// that the person typed there, and the composer clears it if the board accepts it.
#[tokio::test]
async fn a_call_from_another_instance_sends_the_draft_and_clears_it() {
    use super::gesture::{Harness, click};
    let caller = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,UI}
    from "@commonfabric/pattern-language";
type State = {composer:InstanceRef<{send:Verb<void>}>};
const ask = handler<void,State>((_,{composer})=>{composer.send();});
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<button onClick={ask(s)}>Ask</button>
}));
"#;
    // The board refuses 13.
    for (by, refusal, left, sum) in [
        ("3", None, "0", 3.0),
        ("13", Some(ReasonClass::Handler), "13", 0.0),
    ] {
        let composer = composing("send:send(s),")
            .replace("<p>{s.note}</p>", "<b>{s.draft}</b>")
            .replace("edit(s)({by:3})", &format!("edit(s)({{by:{by}}})"));
        let mut spaces = Spaces::new(&composer).await;
        spaces.restart(Spaces::open_view).await;
        let lock = pattern(&mut spaces.owner, spaces.view_home, caller, 200).await;
        let bound = [("composer", Value::Ref(spaces.view.1))];
        let caller = instance(&mut spaces.owner, spaces.view_home, &lock, 201, &bound).await;
        let page = lock.views.active["entry#Page.[UI]"];
        let view = spaces.view_lock.views.active["entry#View.[UI]"];
        let addr = spaces.server.as_ref().unwrap().addr;
        let shown = (spaces.view, view, 2);
        let mut tab = Harness::visit(addr, &[shown, shown]).await;
        let draft = |tab: &Harness, index| tab.view(index).one("b").text.clone();

        for index in [0, 1] {
            tab.fire(index, click("Edit")).await;
            assert_eq!(draft(&tab, index), by);
        }
        tab.turn(0, caller, page).await;
        let asked = tab.fire(0, click("Ask")).await.outcome.unwrap();
        assert_eq!(refused(&asked), refusal, "{by}: {asked:?}");
        spaces.count(sum).await;
        tab.turn(0, spaces.view, view).await;
        assert_eq!(draft(&tab, 0), left);
        assert_eq!(draft(&tab, 1), by);
        spaces.stop().await;
    }
}

/// A board with a field that only the person who wrote it can read.
fn keeping() -> String {
    BOARD
        .replace(
            "type Principal,",
            "type Principal,type Confidential,type CurrentPrincipal,",
        )
        .replace(
            "last?:Principal}",
            r#"last?:Principal;kept:Confidential<Default<number,0>,readonly [
                {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}
            ]>}"#,
        )
        .replace(
            "const reset =",
            "const keep = handler<{by:number},State>(({by},s)=>{s.kept=by;});
            const touch = handler<{by:number},State>((_,s)=>{s.n=s.n+1;});
            const reset =",
        )
        .replace(
            "add:add(s),",
            "add:add(s),keep:keep(s),touch:touch(s),kept:s.kept,",
        )
}

/// A view that calls that board with what it has stored and what it reads.
fn storing() -> String {
    let bodies = [
        ("keepSaved", "s.board.keep({by:s.saved});"),
        ("touchSaved", "s.board.touch({by:s.saved});"),
        ("addIfSaved", "if (s.saved===5) s.board.add({by:1});"),
        ("keepIfSaved", "if (s.saved===5) s.board.keep({by:1});"),
        ("addKept", "s.board.add({by:s.board.kept});"),
        ("keepKept", "s.board.keep({by:s.board.kept+1});"),
        ("addSecret", "s.board.add({by:s.board.n+s.secret});"),
        ("keepShown", "s.secret=s.board.n;"),
        ("approveShown", "s.approved=s.board.n;"),
        (
            "addOther",
            r#"if (s.other===undefined) throw new Error("Not connected.");
            s.board.add({by:s.other.n+1});"#,
        ),
        (
            "keepOther",
            r#"if (s.other===undefined) throw new Error("Not connected.");
            s.other.keep({by:2});"#,
        ),
    ];
    // A copy keeps a certificate only where the handler does nothing else.
    let copies = [
        ("checkApproved", "s.checked=s.approved;"),
        ("signApproved", "s.signed=s.approved;"),
        ("signSecret", "s.signed=s.secret;"),
    ];
    let connected = r#"if (s.board===undefined) throw new Error("Not connected.");"#;
    let guarded = bodies.map(|(name, body)| (name, format!("{connected} {body}")));
    let plain = copies.map(|(name, body)| (name, body.to_owned()));
    let mut handlers = String::new();
    let mut exports = String::new();
    for (name, body) in guarded.iter().chain(&plain) {
        handlers += &format!("const {name} = handler<void,State>((_,s)=>{{ {body} }});\n");
        exports += &format!("{name}:{name}(s),");
    }
    VIEW.replace(
        "reset:Verb<{}>}>",
        "reset:Verb<{}>;kept:number;keep:Verb<{by:number}>;touch:Verb<{by:number}>}>",
    )
    .replace(
        "type Default,",
        "type Default,type AddIntegrity,type RequiresIntegrity,type Confidential,type CurrentPrincipal,",
    )
    .replace(
        "board?:Board;",
        r#"board?:Board; other?:Board; secret:Confidential<Default<number,3>,readonly [
            {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}
        ]>; approved:Confidential<AddIntegrity<Default<number,3>,"approved">,readonly [
            {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}
        ]>; checked:Confidential<RequiresIntegrity<Default<number,3>,["approved"]>,readonly [
            {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}
        ]>; signed:Confidential<AddIntegrity<
            RequiresIntegrity<Default<number,3>,["approved"]>,"signed"
        >,readonly [
            {type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}
        ]>;"#,
    )
    .replace("s.board=board;", "s.board=board; s.other=board;")
    .replace("const reset =", &format!("{handlers}const reset ="))
    .replace(
        "reset:reset(s),",
        &format!("reset:reset(s),secret:s.secret,approved:s.approved,signed:s.signed,{exports}"),
    )
}

/// What a view reads in its own space keeps the label of that space, and the
/// field that receives it decides, as for a read in the other direction.
#[tokio::test]
async fn a_call_carries_data_stored_beside_the_view_with_its_label() {
    let mut spaces = Spaces::with(&keeping(), &storing()).await;
    // Everybody who can read the view's space includes the person, and only
    // the person can read `kept`.
    for (name, kept) in [("keepSaved", 5.0), ("keepIfSaved", 1.0), ("keepOther", 2.0)] {
        let called = spaces.verb(name, []).await;
        assert_eq!(refused(&called), None, "{name}: {called:?}");
        spaces.kept(kept).await;
    }
    // The board gives `n` the label of its own space, which has less
    // protection. That is so even if the called handler ignores the value.
    // That a second reference names the same board is data of the view.
    for name in ["addSaved", "addIfSaved", "touchSaved", "addOther"] {
        let called = spaces.verb(name, []).await;
        assert_eq!(
            refused(&called),
            Some(ReasonClass::Label),
            "{name}: {called:?}"
        );
    }
    spaces.count(0.0).await;

    spaces.restart(Spaces::open_view).await;
    for (name, n) in [
        ("addSaved", 5.0),
        ("addIfSaved", 6.0),
        ("touchSaved", 7.0),
        ("addOther", 15.0),
    ] {
        let called = spaces.verb(name, []).await;
        assert_eq!(refused(&called), None, "{name}: {called:?}");
        spaces.count(n).await;
    }
    spaces.stop().await;
}

/// Whether a verb changed something can tell what it read. A session whose limit does not
/// admit that learns nothing about its call, and neither does the view that made it.
#[tokio::test]
async fn a_limited_session_learns_nothing_from_a_call_that_reads_beyond_its_limit() {
    let start = BOARD.find("const add =").unwrap();
    let end = BOARD.find("const reset =").unwrap();
    let mut board = BOARD.replace("last?:Principal}", "last?:Principal;kept:Kept}");
    let toggle = r#"type Kept = Confidential<Default<number,0>,readonly [
    {type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}
]>;
const add = handler<{by:number},State>(({by},s)=>{
    if (s.kept===0) {s.kept=by;} else {s.kept=0;}
});
"#;
    board = board
        .replace(&BOARD[start..end], &toggle.replace("OWNER", &did(&id(1))))
        .replace("type Principal,", "type Principal,type Confidential,");
    let mut spaces = Spaces::with(&board, VIEW).await;
    let limit = Scope {
        reads: Some(vec![key(2).did().clone()]),
        ..Scope::ALL
    };
    let limit = Some(limit.encode().unwrap());
    let server = spaces.server.as_ref().unwrap();
    let (mut limited, _) = server.scoped(1, vec![], limit).await;
    for on_board in [true, false] {
        let mut call = || match on_board {
            true => spaces.call(true, "add", vec![Argument::Number(Number::new(1.0))]),
            false => spaces.exported("addOne", []),
        };
        let (first, second) = (call(), call());
        let told = format!("{:?}", reply(&mut spaces.owner, first).await);
        assert!(told.contains("Committed"), "{told}");
        assert!(told.contains(&did(&id(1))), "{told}");
        let told = format!("{:?}", reply(&mut limited, second).await);
        assert!(told.contains("Undisclosed"), "{told}");
        assert!(!told.contains(&did(&id(1))), "{told}");
    }
    spaces.stop().await;
}

/// Persons 1 and 2 can read the board, and person 3 only the view. The space of
/// the view has not stored a value with the readers of the board before. The field
/// `approved` also adds a certificate to its values, without a reviewed press.
#[tokio::test]
async fn an_event_stores_a_value_whose_label_is_new_to_its_space() {
    let mut spaces = Spaces::with(&keeping(), &storing()).await;
    let nonce = spaces.next();
    let grant = SpaceVerb::Grant(person(3), Role::Reader);
    commit(&mut spaces.owner, spaces.view_home, nonce, grant).await;
    let mut other = spaces.server.as_ref().unwrap().connect(3).await;
    let added = spaces.verb("addOne", []).await;
    assert_eq!(refused(&added), None, "{added:?}");
    for (name, field) in [("keepShown", "secret"), ("approveShown", "approved")] {
        let field = export(&spaces.view_shape, field).id;
        let before = read_rows(&mut other, spaces.view, field).await;
        assert_value(&before, Value::Number(3f64.to_bits()));
        for _ in 0..2 {
            let kept = spaces.verb(name, []).await;
            assert_eq!(refused(&kept), None, "{name}: {kept:?}");
        }
        // Person 2 stored the value. Person 1 can read the board too, but
        // the field names only the writer. Person 3 can read only the view.
        let shown = read_rows(&mut spaces.tab, spaces.view, field).await;
        assert_value(&shown, Value::Number(1f64.to_bits()));
        for reader in [&mut spaces.owner, &mut other] {
            assert_hidden(reader, spaces.view, field).await;
        }
    }
    // `checked` and `signed` accept only a value with the certificate of `approved`,
    // and a copy keeps it. The space has stored that label, but not the one with
    // both certificates, of which `signed` adds its own. `secret` has none.
    for (name, expected) in [
        ("signSecret", Some(ReasonClass::Evidence)),
        ("checkApproved", None),
        ("signApproved", None),
    ] {
        let copied = spaces.verb(name, []).await;
        assert_eq!(refused(&copied), expected, "{name}: {copied:?}");
    }
    let signed = export(&spaces.view_shape, "signed").id;
    let shown = read_rows(&mut spaces.tab, spaces.view, signed).await;
    assert_value(&shown, Value::Number(1f64.to_bits()));
    spaces.stop().await;
}

/// The board's only reader is also the only one who can read `kept`, so the
/// two labels are equal.
#[tokio::test]
async fn a_call_returns_private_data_of_the_board_with_its_label() {
    let mut spaces = Spaces::with(&keeping(), &storing()).await;
    spaces.role(None).await;
    for (name, expected) in [
        ("addSame", None),
        ("addKept", Some(ReasonClass::Label)),
        ("keepKept", None),
    ] {
        let event = spaces.exported(name, []);
        let called = reply(&mut spaces.owner, event).await;
        assert_eq!(refused(&called), expected, "{name}: {called:?}");
    }
    spaces
        .board_shows("kept", Value::Number(1f64.to_bits()))
        .await;
    spaces.count(0.0).await;
    spaces.stop().await;
}

/// Only one person can read the board, and only that person can read `secret`.
/// The board's data loses the board's label, and `secret` keeps its own.
#[tokio::test]
async fn a_call_keeps_a_label_of_the_view_that_equals_the_boards() {
    let mut spaces = Spaces::with(&keeping(), &storing()).await;
    spaces.role(None).await;
    spaces.restart(Spaces::open_view).await;
    for (name, expected) in [("addSame", None), ("addSecret", Some(ReasonClass::Label))] {
        let event = spaces.exported(name, []);
        let called = reply(&mut spaces.owner, event).await;
        assert_eq!(refused(&called), expected, "{name}: {called:?}");
    }
    spaces.count(0.0).await;
    spaces.stop().await;
}

/// A row that the handler does not read can hold a label that equals the
/// board's. The call then keeps that label, also if the handler changes
/// something of the session as well.
#[tokio::test]
async fn a_call_keeps_the_boards_label_if_a_row_of_the_view_has_it() {
    let view = VIEW
        .replace(
            "type Default,",
            "type Default,type PerSession,type Confidential,type AnyOf,type CurrentPrincipal,",
        )
        .replace(
            "saved:Default<number,5>};",
            r#"saved:Default<number,5>;note:PerSession<Confidential<Default<string,"">,readonly [User<CurrentPrincipal>]>>;
                log:Confidential<Default<{n:number}[],[]>,Readers>};
                type User<S> = {type:"https://commonfabric.org/cfc/atom/User"; subject:S};
                type Readers = readonly [AnyOf<readonly [User<"OWNER">,User<CurrentPrincipal>]>];"#,
        )
        .replace(
            "const reset =",
            r#"const addSum = handler<void,State>((_,s)=>{
                if (s.board===undefined) throw new Error("Not connected.");
                s.board.add({by:s.board.n+s.saved});
            });
            const addSumAndNote = handler<void,State>((_,s)=>{
                const {board}=s;
                if (board===undefined) throw new Error("Not connected.");
                s.note="Sent";
                board.add({by:board.n+s.saved});
            });
            const logShown = handler<void,State>((_,s)=>{
                if (s.board===undefined) throw new Error("Not connected.");
                s.log.push({n:s.board.n});
            });
            const reset ="#,
        )
        .replace(
            "reset:reset(s),",
            "reset:reset(s),addSum:addSum(s),addSumAndNote:addSumAndNote(s),logShown:logShown(s),",
        )
        .replace("OWNER", &did(&id(1)));
    let mut spaces = Spaces::new(&view).await;
    spaces.restart(Spaces::open_view).await;
    for (name, n) in [("addSum", 5.0), ("addSumAndNote", 15.0)] {
        let event = spaces.exported(name, []);
        let called = reply(&mut spaces.owner, event).await;
        assert_eq!(refused(&called), None, "{name}: {called:?}");
        spaces.count(n).await;
    }
    // Person 2 stores the row. Its readers are now 1 and 2, like the
    // board's. For person 1 the declaration alone names only person 1.
    let logged = spaces.verb("logShown", []).await;
    assert_eq!(refused(&logged), None, "{logged:?}");
    for name in ["addSum", "addSumAndNote"] {
        let event = spaces.exported(name, []);
        let called = reply(&mut spaces.owner, event).await;
        assert_eq!(
            refused(&called),
            Some(ReasonClass::Label),
            "{name}: {called:?}"
        );
    }
    spaces.count(15.0).await;
    spaces.stop().await;
}

/// The event of a button has the value alone. The view's own source shows that
/// the value comes from stored data.
#[tokio::test]
async fn a_button_sends_stored_data_with_its_label() {
    let direct = BUTTON_VIEW
        .replace("type Verb,", "type Verb,type Default,")
        .replace("board?:Board}", "board?:Board;saved:Default<number,5>}")
        .replace("by:1", "by:s.saved");
    let handled = VIEW.replace(
        "onClick={addOne(s)}",
        "onClick={()=>addTyped(s)({by:s.saved})}",
    );
    for (view, direct) in [(direct, true), (handled, false)] {
        let mut spaces = Spaces::new(&view).await;
        let press = |spaces: &mut Spaces| {
            if direct {
                return spaces.button(5.0);
            }
            let by = Argument::Number(Number::new(5.0));
            let mut press = spaces.exported("addTyped", [by]);
            press.handler = spaces.view_lock.handlers.active["entry#addTyped"];
            press
        };
        let mut page = spaces.page(2).await;
        let event = press(&mut spaces);
        let called = reply(&mut page, event).await;
        assert_eq!(refused(&called), Some(ReasonClass::Label), "{called:?}");
        spaces.count(0.0).await;
        spaces.restart(Spaces::open_view).await;
        let mut page = spaces.page(2).await;
        let event = press(&mut spaces);
        let called = reply(&mut page, event).await;
        assert_eq!(refused(&called), None, "{called:?}");
        spaces.count(5.0).await;
        spaces.stop().await;
    }
}

/// What the called handler does in its own space does not depend on where the
/// call comes from.
#[tokio::test]
async fn a_called_verb_can_create_an_instance() {
    let board = BOARD
        .replace("{pattern,", "{pattern,type InstanceRef,")
        .replace(
            "type State = {",
            r#"interface Shown {}
            type NoteState = {title:Default<string,"Note">};
            export const Note = pattern<NoteState,Shown>((s:PatternState<NoteState>)=>({
                [UI]:<p>{s.title}</p>
            }));
            type State = {notes:Default<{note:InstanceRef<Shown>}[],[]>;"#,
        )
        .replace(
            "s.n=s.n+by;",
            r#"s.n=s.n+by;
            const note: InstanceRef<Shown> = Note({title:"Added"});
            s.notes.push({note});"#,
        )
        .replace("n:s.n,", "n:s.n,made:s.notes.length,");
    let mut spaces = Spaces::with(&board, VIEW).await;
    for n in [1.0, 2.0] {
        let called = spaces.verb("addOne", []).await;
        assert_eq!(refused(&called), None, "{called:?}");
        spaces.count(n).await;
        spaces
            .board_shows("made", Value::Number(f64::to_bits(n)))
            .await;
    }
    spaces.stop().await;
}

/// The person who calls has not acted in the called space before, so that space
/// has not stored a label that names them.
#[tokio::test]
async fn a_called_verb_can_create_an_instance_that_only_the_caller_reads() {
    let board = BOARD
        .replace(
            "{pattern,",
            "{pattern,type InstanceRef,type Confidential,type UserRole,",
        )
        .replace(
            "type State = {",
            r#"interface Shown {title:string}
            type LetterState = {
                reader:Principal; title:Default<string,"Letter">;
                text:Confidential<string,readonly [UserRole<"reader">]>;
            };
            export const Letter = pattern((s:PatternState<LetterState>)=>({
                title:s.title,text:s.text,[UI]:<p>{s.text}</p>
            }));
            type State = {letters:Default<{letter:InstanceRef<Shown>}[],[]>;"#,
        )
        .replace(
            "s.last=issuer;",
            r#"const letter: InstanceRef<Shown> = Letter({reader:issuer,text:"Hello"});
            s.letters.push({letter});"#,
        );
    assert!(board.contains("Letter({reader:issuer"));
    let mut spaces = Spaces::with(&board, VIEW).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let mut letter = None;
    let find = |s: &Spaces| {
        let query = "SELECT id FROM instances WHERE id<>?";
        let made = s
            .database(s.board)
            .query_row(query, [s.board.1], |row| row.get(0));
        letter = Some((s.board.0, made.unwrap()));
    };
    // A server that starts reads from its store who the reader is.
    spaces.restart(find).await;
    let letter = letter.unwrap();
    let shape = described(&mut spaces.tab, letter).await;
    let text = export(&shape, "text").id;
    let shown = read_rows(&mut spaces.tab, letter, text).await;
    assert_value(&shown, Value::text(&"Hello".into()));
    let owner = answered(&mut spaces.owner, letter, text).await;
    assert!(matches!(owner, ServerMessage::Refusal(_)), "{owner:?}");
    spaces.stop().await;
}

#[tokio::test]
async fn a_called_verb_can_belong_to_a_pattern_with_effects() {
    let board = BOARD
        .replace("{pattern,", "{pattern,fetchText,")
        .replace("type State = {", "type State = {path?:string;")
        .replace(
            "=>({\n    n:s.n,",
            "=>{
            const page = fetchText({url:s.path});
            return {n:s.n,",
        )
        .replace(
            "[UI]:<p>{s.n}</p>\n}));",
            "[UI]:<p>{s.n}{page.result}</p>};\n});",
        );
    assert!(board.contains("return {n:s.n"), "{board}");
    let mut spaces = Spaces::with(&board, VIEW).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// The scope of a grant to the agent of person 2.
fn scope(spaces: &[u8], verbs: Covered<([u8; 32], String)>, role: Ceiling) -> Scope {
    let spaces = spaces.iter().map(|&n| key(n).did().clone()).collect();
    Scope {
        spaces: Covered::Only(spaces),
        role,
        verbs,
        ..Scope::ALL
    }
}

/// A session of an agent that acts for person 2.
async fn agent(spaces: &Spaces, scope: Scope) -> Socket {
    delegate(spaces, Kind::ActsFor, scope).await
}

/// A session of another key that has a delegation from person 2.
async fn delegate(spaces: &Spaces, kind: Kind, scope: Scope) -> Socket {
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(2),
        key(4).did().clone(),
        Some(key(99).did().clone()),
        kind,
        scope,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let server = spaces.server.as_ref().unwrap();
    let (socket, control) = server.open(4, vec![link.encode().unwrap()]).await;
    assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
    socket
}

#[tokio::test]
async fn a_call_by_an_agent_has_the_limits_of_its_grant() {
    let mut spaces = Spaces::new(VIEW).await;
    let all = || Covered::All;
    let view = spaces.view_shape.lineage.0;
    let only = Covered::Only(vec![(view, "addOne".into())]);
    let scopes = [
        (scope(&[10, 11], all(), Ceiling::Writer), true),
        (scope(&[11], all(), Ceiling::Writer), false),
        (scope(&[10, 11], only, Ceiling::Writer), false),
    ];
    let mut count = 0.0;
    for (scope, permitted) in scopes {
        let mut agent = agent(&spaces, scope.clone()).await;
        let one = vec![Argument::Number(Number::new(1.0))];
        let event = spaces.call(true, "add", one);
        let direct = reply(&mut agent, event).await;
        assert_eq!(
            refused(&direct).is_none(),
            permitted,
            "{scope:?} {direct:?}"
        );
        let event = spaces.exported("addOne", []);
        let called = reply(&mut agent, event).await;
        assert_eq!(refused(&called), refused(&direct), "{scope:?} {called:?}");
        count += if permitted { 2.0 } else { 0.0 };
        spaces.count(count).await;
    }
    spaces.stop().await;
}

/// Starts a board whose verb `add` calls a counter in the space of the board.
async fn with_counter() -> Spaces {
    let board = r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,type Verb,UI}
    from "@commonfabric/pattern-language";
interface Counter {n:number;put:Verb<{by:number}>}
type CountState = {n:Default<number,0>};
const put = handler<{by:number},CountState>(({by},s)=>{s.n=s.n+by;});
export const Count = pattern<CountState,Counter>((s:PatternState<CountState>)=>({
    n:s.n,put:put(s),[UI]:<p>{s.n}</p>
}));
type State = {count?:InstanceRef<Counter>};
const start = handler<void,State>((_,s)=>{
    const count: InstanceRef<Counter> = Count({n:0});
    s.count=count;
});
const add = handler<{by:number},State>((_,{count})=>{
    if (count===undefined) throw new Error("Not started.");
    count.put({by:1});
});
const reset = handler<{},State>((_,s)=>{s.count=undefined;});
export const Board = pattern((s:PatternState<State>)=>({
    n:s.count?.n??0,add:add(s),start:start(s),reset:reset(s),[UI]:<p>{s.count?.n??0}</p>
}));
"#;
    let mut spaces = Spaces::with(board, VIEW).await;
    let started = spaces.direct("start", vec![]).await;
    assert_eq!(refused(&started), None, "{started:?}");
    spaces
}

/// The board's space runs the call from the view as an event of its own. Everybody who
/// reads the board's count would learn from it whether the person's limit is large. The
/// view's space has stored only the call before this is known.
#[tokio::test]
async fn a_called_space_does_not_show_whether_a_private_value_fails_a_nested_call() {
    for (limit, reason) in [(1, ReasonClass::Label), (100, ReasonClass::Handler)] {
        let board = BOARD
            .replace(
                "{pattern,",
                "{pattern,type InstanceRef,type Verb,type PerUser,type Confidential,type CurrentPrincipal,",
            )
            .replace(
                "type State = {",
                &format!(
                    r#"type Own = readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}}];
interface Checking {{check:Verb<void>}}
type Limits = {{limit:PerUser<Confidential<Default<number,{limit}>,Own>>}};
const check = handler<void,Limits>((_,s)=>{{
    if (s.limit>10) throw new Error("The limit is too large.");
}});
const Limited = pattern<Limits,Checking>((s:PatternState<Limits>)=>({{check:check(s)}}));
const start = handler<void,State>((_,s)=>{{
    const guard: InstanceRef<Checking> = Limited({{}});
    s.guard=guard;
}});
type State = {{guard?:InstanceRef<Checking>;"#
                ),
            )
            .replace("s.last=issuer;", "s.last=issuer;\n    const guard = s.guard;\n    if (guard!==undefined) guard.check();")
            .replace("add:add(s)", "add:add(s),start:start(s)");
        let mut spaces = Spaces::with(&board, VIEW).await;
        let started = spaces.direct("start", vec![]).await;
        assert_eq!(refused(&started), None, "{started:?}");
        let called = spaces.verb("addOne", []).await;
        assert_eq!(refused(&called), Some(reason), "{limit}: {called:?}");
        spaces.count(0.0).await;
        spaces.stop().await;
    }
}

/// The board gets a call only if the whole event of the view commits. So it would
/// learn whether a private limit made another call of the event fail.
#[tokio::test]
async fn a_board_does_not_learn_whether_a_private_value_fails_a_call_beside_it() {
    for (limit, reason) in [(1, ReasonClass::Label), (100, ReasonClass::Handler)] {
        let view = VIEW
            .replace(
                "{pattern,",
                "{pattern,type PerUser,type Confidential,type CurrentPrincipal,",
            )
            .replace(
                "type State = {board?:Board;",
                &format!(
                    r#"type Own = readonly [{{type:"https://commonfabric.org/cfc/atom/User";subject:CurrentPrincipal}}];
interface Checking {{check:Verb<void>;open:Verb<void>}}
type Limits = {{limit:PerUser<Confidential<Default<number,{limit}>,Own>>;size:Default<number,1>}};
const check = handler<void,Limits>((_,s)=>{{
    if (s.limit>10) throw new Error("The limit is too large.");
}});
const open = handler<void,Limits>((_,s)=>{{
    if (s.size>10) throw new Error("The size is too large.");
}});
const Limited = pattern<Limits,Checking>((s:PatternState<Limits>)=>({{
    check:check(s),open:open(s)
}}));
interface Passing {{take:Verb<{{board:Board}}>;pass:Verb<void>}}
type Passed = {{board?:Board}};
const take = handler<{{board:Board}},Passed>(({{board}},s)=>{{s.board=board;}});
const pass = handler<void,Passed>((_,{{board}})=>{{
    if (board===undefined) throw new Error("Not connected.");
    board.add({{by:1}});
}});
const Relay = pattern<Passed,Passing>((s:PatternState<Passed>)=>({{
    take:take(s),pass:pass(s)
}}));
type State = {{guard?:InstanceRef<Checking>;relay?:InstanceRef<Passing>;board?:Board;"#
                ),
            )
            .replace(
                "const reset =",
                r#"const start = handler<void,State>((_,s)=>{
    const guard: InstanceRef<Checking> = Limited({});
    const relay: InstanceRef<Passing> = Relay({});
    s.guard=guard;
    s.relay=relay;
});
const link = handler<{board:Board},State>(({board},{relay})=>{
    if (relay===undefined) throw new Error("Not started.");
    relay.take({board});
});
const first = handler<void,State>((_,{board,guard})=>{
    if (board===undefined || guard===undefined) throw new Error("Not connected.");
    board.add({by:1});
    board.add({by:1});
    guard.check();
});
const last = handler<void,State>((_,{board,guard})=>{
    if (board===undefined || guard===undefined) throw new Error("Not connected.");
    guard.check();
    board.add({by:1});
});
const onward = handler<void,State>((_,{relay,guard})=>{
    if (relay===undefined || guard===undefined) throw new Error("Not connected.");
    relay.pass();
    guard.check();
});
const beside = handler<void,State>((_,{board,relay,guard})=>{
    if (board===undefined || relay===undefined || guard===undefined)
        throw new Error("Not connected.");
    board.add({by:1});
    relay.pass();
    guard.open();
});
const reset ="#,
            )
            .replace(
                "reset:reset(s),",
                "start:start(s),link:link(s),first:first(s),last:last(s),onward:onward(s),beside:beside(s),\
                 reset:reset(s),",
            );
        let mut spaces = Spaces::new(&view).await;
        let started = spaces.verb("start", []).await;
        assert_eq!(refused(&started), None, "{started:?}");
        let receiver = spaces.receiver();
        let linked = spaces.verb("link", [receiver]).await;
        assert_eq!(refused(&linked), None, "{linked:?}");
        // Everybody may know what the view has, so only the limit can matter.
        spaces.restart(Spaces::open_view).await;
        for name in ["first", "last", "onward"] {
            let called = spaces.verb(name, []).await;
            assert_eq!(
                refused(&called),
                Some(reason),
                "{limit}: {name}: {called:?}"
            );
            spaces.count(0.0).await;
        }
        let called = spaces.verb("beside", []).await;
        assert_eq!(refused(&called), None, "{limit}: {called:?}");
        spaces.count(2.0).await;
        spaces.stop().await;
    }
}

/// Only the members of the view's space may know its data. The handler reads none, but a
/// verb beside the call does, and the board gets the call only if that one commits.
#[tokio::test]
async fn a_board_does_not_learn_what_a_closed_space_decided_beside_its_call() {
    let view = VIEW
        .replace(
            "type State = {board?:Board;",
            r#"interface Checking {check:Verb<void>;still:Verb<void>}
type Limits = {size:Default<number,1>};
const check = handler<void,Limits>((_,s)=>{
    if (s.size>10) throw new Error("The size is too large.");
});
const still = handler<void,Limits>(()=>{});
const grow = handler<void,Limits>((_,s)=>{s.size=100;});
const Limited = pattern((s:PatternState<Limits>)=>({
    check:check(s),still:still(s),grow:grow(s)
}));
type State = {guard?:InstanceRef<Checking>;board?:Board;"#,
        )
        .replace(
            "const reset =",
            r#"const start = handler<void,State>((_,s)=>{
    const guard: InstanceRef<Checking> = Limited({});
    s.guard=guard;
});
type Both = {board:Board;guard:InstanceRef<Checking>};
const first = handler<Both,State>(({board,guard})=>{ board.add({by:1}); guard.check(); });
const last = handler<Both,State>(({board,guard})=>{ guard.check(); board.add({by:1}); });
const quiet = handler<Both,State>(({board,guard})=>{ board.add({by:1}); guard.still(); });
const reset ="#,
        )
        .replace(
            "reset:reset(s),",
            "start:start(s),first:first(s),last:last(s),quiet:quiet(s),reset:reset(s),",
        );
    let mut spaces = Spaces::new(&view).await;
    let started = spaces.verb("start", []).await;
    assert_eq!(refused(&started), None, "{started:?}");
    let query = "SELECT id FROM instances WHERE id<>?";
    let guard: [u8; 32] = spaces
        .database(spaces.view)
        .query_row(query, [spaces.view.1], |row| row.get(0))
        .unwrap();
    // The session learns the guard's address before it names it.
    let shape = described(&mut spaces.tab, (spaces.view.0, guard)).await;
    let both = |spaces: &Spaces| [spaces.receiver(), Argument::Handle(guard)];
    let given = both(&spaces);
    let quiet = spaces.verb("quiet", given).await;
    assert_eq!(refused(&quiet), None, "{quiet:?}");
    spaces.count(1.0).await;
    for name in ["first", "last"] {
        let given = both(&spaces);
        let called = spaces.verb(name, given).await;
        assert_eq!(
            refused(&called),
            Some(ReasonClass::Label),
            "{name}: {called:?}"
        );
        spaces.count(1.0).await;
    }
    let guard = (spaces.view.0, guard);
    let grow = export(&shape, "grow").id;
    let grow = spaces.event(guard, shape.plan_hash, grow, BTreeMap::new());
    let grown = reply(&mut spaces.tab, grow).await;
    assert_eq!(refused(&grown), None, "{grown:?}");
    for name in ["first", "last"] {
        let given = both(&spaces);
        let called = spaces.verb(name, given).await;
        assert_eq!(refused(&called), Some(ReasonClass::Handler), "{called:?}");
        spaces.count(1.0).await;
    }
    spaces.stop().await;
}

#[tokio::test]
async fn a_called_verb_can_call_another_instance() {
    let mut spaces = with_counter().await;
    let event = spaces.exported("addOne", []);
    for _ in 0..2 {
        let called = reply(&mut spaces.tab, event.clone()).await;
        assert_eq!(refused(&called), None, "{called:?}");
        spaces.count(1.0).await;
    }
    // The runtime does not pass on the readers of the view's data yet.
    let called = spaces.verb("addSaved", []).await;
    assert_eq!(refused(&called), Some(ReasonClass::Label), "{called:?}");
    spaces.role(Some(Role::Reader)).await;
    let called = spaces.verb("addOne", []).await;
    assert!(refused(&called).is_some(), "{called:?}");
    spaces.count(1.0).await;
    spaces.stop().await;
}

#[tokio::test]
async fn an_agent_calls_a_verb_that_calls_another_instance() {
    let mut spaces = with_counter().await;
    let query = "SELECT id FROM instances WHERE id<>?";
    let made = spaces
        .database(spaces.board)
        .query_row(query, [spaces.board.1], |row| row.get(0));
    let counter = (spaces.board.0, made.unwrap());
    let counter = described(&mut spaces.tab, counter).await;
    let mut verbs = vec![
        (spaces.view_shape.lineage.0, "addOne".into()),
        (spaces.board_shape.lineage.0, "add".into()),
    ];
    for (n, expected) in [(0.0, Some(ReasonClass::SCOPE)), (1.0, None)] {
        verbs.sort();
        let covered = Covered::Only(verbs.clone());
        let mut agent = agent(&spaces, scope(&[10, 11], covered, Ceiling::Writer)).await;
        let event = spaces.exported("addOne", []);
        let called = reply(&mut agent, event).await;
        assert_eq!(refused(&called), expected, "{called:?}");
        spaces.count(n).await;
        verbs.push((counter.lineage.0, "put".into()));
    }
    spaces.stop().await;
}

/// A board with a verb that gives a pattern to another instance of its space. One
/// input of the pattern is already bound.
async fn with_shelf() -> Spaces {
    let board = r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,type PatternRef,type Verb,type JSX,UI}
    from "@commonfabric/pattern-language";
interface Shown {[UI]:JSX.Element}
interface Shelf {n:number;made:number;install:Verb<{kind:Kind}>;add:Verb<{by:number}>;reset:Verb<{}>}
type Kind = PatternRef<{sign:Verb<void>},Shown>;
type CardState = {shelf:InstanceRef<Shelf>;sign:Verb<void>};
const press = handler<void,CardState>((_,s)=>{s.sign();});
export const Card = pattern<CardState,Shown>((s:PatternState<CardState>)=>({
    [UI]:<button onClick={press(s)}>Sign for {s.shelf.n}</button>
}));
interface Entry {signed:Default<boolean,false>;card?:InstanceRef<Shown>}
type ShelfState = {
    kinds:Default<{kind:Kind}[],[]>;entries:Default<Entry[],[]>;resets:Default<number,0>;
};
const sign = handler<void,{entry:Entry}>((_,{entry})=>{entry.signed=true;});
const install = handler<{kind:Kind},ShelfState>(({kind},s)=>{s.kinds.push({kind});});
const open = handler<{by:number},ShelfState>((_,s)=>{
    const choice=s.kinds.at(0);
    if (choice===undefined) throw new Error("Nothing is installed.");
    s.entries.push({signed:false});
    const entry=s.entries.at(-1);
    if (entry===undefined) throw new Error("No entry.");
    const card: InstanceRef<Shown> = choice.kind({sign:sign({entry})});
    entry.card=card;
});
const clear = handler<{},ShelfState>((_,s)=>{s.resets=s.resets+1;});
export const Shelves = pattern<ShelfState,Shelf>((s:PatternState<ShelfState>)=>({
    n:s.kinds.length,made:s.entries.length,install:install(s),add:open(s),reset:clear(s),
    [UI]:<p>{s.entries.length}</p>
}));
type State = {shelf?:InstanceRef<Shelf>;resets:Default<number,0>};
const start = handler<void,State>((_,s)=>{
    const shelf: InstanceRef<Shelf> = Shelves({});
    s.shelf=shelf;
});
const add = handler<{by:number},State>((_,{shelf})=>{
    if (shelf===undefined) throw new Error("Not started.");
    shelf.install({kind:Card.bind({shelf})});
});
const reset = handler<{},State>((_,s)=>{s.resets=s.resets+1;});
export const Board = pattern((s:PatternState<State>)=>({
    n:s.shelf?.n??0,add:add(s),start:start(s),reset:reset(s),[UI]:<p>{s.shelf?.n??0}</p>
}));
"#;
    let mut spaces = Spaces::with(board, VIEW).await;
    let started = spaces.direct("start", vec![]).await;
    assert_eq!(refused(&started), None, "{started:?}");
    spaces
}

#[tokio::test]
async fn a_called_verb_can_give_another_instance_a_pattern_with_arguments() {
    let mut spaces = with_shelf().await;
    for n in [1.0, 2.0] {
        let called = spaces.verb("addOne", []).await;
        assert_eq!(refused(&called), None, "{called:?}");
        spaces.count(n).await;
    }
    spaces.stop().await;
}

#[tokio::test]
async fn a_called_verb_can_create_an_instance_that_calls_back() {
    let mut spaces = with_shelf().await;
    let installed = spaces
        .direct("add", vec![Argument::Number(Number::new(1.0))])
        .await;
    assert_eq!(refused(&installed), None, "{installed:?}");
    let query = "SELECT id FROM instances WHERE id<>?";
    let shelf = spaces
        .database(spaces.board)
        .query_row(query, [spaces.board.1], |row| row.get(0));
    spaces.board.1 = shelf.unwrap();
    spaces.board_shape = described(&mut spaces.tab, spaces.board).await;
    let shelf = spaces.receiver();
    let connected = spaces.verb("connect", [shelf]).await;
    assert_eq!(refused(&connected), None, "{connected:?}");

    let instances = |spaces: &Spaces| -> i64 {
        let count = "SELECT count(*) FROM instances";
        let database = spaces.database(spaces.board);
        database.query_row(count, [], |row| row.get(0)).unwrap()
    };
    let before = instances(&spaces);
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces
        .board_shows("made", Value::Number(1.0_f64.to_bits()))
        .await;
    assert_eq!(instances(&spaces), before + 1);
    spaces.stop().await;
}

/// The board first counts from an instance beside it, and then from one in a third
/// space.
#[tokio::test]
async fn a_called_verb_can_read_another_instance() {
    let board = r#"
import {pattern,handler,type PatternState,type Default,type InstanceRef,UI}
    from "@commonfabric/pattern-language";
interface Counter {n:number}
type CountState = {n:Default<number,0>};
export const Count = pattern<CountState,Counter>((s:PatternState<CountState>)=>({
    n:s.n,[UI]:<p>{s.n}</p>
}));
type State = {n:Default<number,0>;count?:InstanceRef<Counter>};
const start = handler<void,State>((_,s)=>{
    const count: InstanceRef<Counter> = Count({n:3});
    s.count=count;
});
const follow = handler<{count:InstanceRef<Counter>},State>(({count},s)=>{s.count=count;});
const add = handler<{by:number},State>(({by},s)=>{
    const {count}=s;
    if (count===undefined) return;
    if (count.n===0) throw new Error("Nothing is counted.");
    s.n=count.n+by;
});
const reset = handler<{},State>((_,s)=>{s.n=0;});
export const Board = pattern((s:PatternState<State>)=>({
    n:s.n,add:add(s),start:start(s),follow:follow(s),reset:reset(s),[UI]:<p>{s.n}</p>
}));
"#;
    let mut spaces = Spaces::with(board, VIEW).await;
    let started = spaces.direct("start", vec![]).await;
    assert_eq!(refused(&started), None, "{started:?}");
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(4.0).await;

    let server = spaces.server.as_ref().unwrap();
    let (home, other, _) = installed(server, 12, BOARD, &[]).await;
    find(server, &mut spaces.tab, other).await;
    let (space, instance) = other;
    let argument = Argument::ExternalInstance { space, instance };
    let followed = spaces.direct("follow", vec![argument]).await;
    assert_eq!(refused(&followed), None, "{followed:?}");
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), Some(ReasonClass::Handler), "{called:?}");

    // Without the right to read the third space, a direct call and a called one get
    // the same refusal, whether the handler would refuse the number or store it.
    spaces.role_in(home, None).await;
    let shape = described(&mut spaces.owner, other).await;
    let add = export(&shape, "add");
    let Some(Type::Record(fields)) = &add.event else {
        panic!("{add:?}")
    };
    for changed in [false, true] {
        if changed {
            let by = BTreeMap::from([(fields[0].id, Argument::Number(Number::new(5.0)))]);
            let event = spaces.event(other, shape.plan_hash, add.id, by);
            let added = reply(&mut spaces.owner, event).await;
            assert_eq!(refused(&added), None, "{added:?}");
        }
        let by = Argument::Number(Number::new(1.0));
        let direct = spaces.direct("add", vec![by]).await;
        assert_eq!(refused(&direct), Some(ReasonClass::NotFound), "{direct:?}");
        let called = spaces.verb("addOne", []).await;
        assert_eq!(refused(&called), Some(ReasonClass::NotFound), "{called:?}");
    }
    spaces.count(4.0).await;
    spaces.stop().await;
}

/// A call changes what an instance in a third space reads. The event of its
/// `once` call runs as the creator of that instance, whoever made the change.
/// That of its `agent` call runs for the person who made it, within the grant of
/// the agent that acted for them.
#[tokio::test]
async fn the_grant_of_a_calling_agent_limits_only_what_a_rule_does_for_its_person() {
    use commonfabric_core_store::log::EventOutcome;
    let watcher = r#"
import {pattern,handler,once,agent,type PatternState,type InstanceRef,type Default,UI}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number}>;
type State = {board?:Board;seen:Default<number,0>};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const note = handler<{n:number},State>(({n},s)=>{s.seen=n;});
export const Watcher = pattern((s:PatternState<State>)=>{
    const {board}=s;
    const send = note(s);
    const event = board!==undefined && board.n>0 ? {n:board.n} : undefined;
    const sent = once(send, event, board!==undefined ? board.n : 0);
    const asked = agent<string>(
        board!==undefined && board.n>0 ? {prompt:"Look",key:board.n} : undefined);
    return {connect:connect(s),send,seen:s.seen,pending:sent.pending||asked.pending,
        [UI]:<p>{s.seen}</p>};
});
"#;
    let mut spaces = Spaces::new(VIEW).await;
    let server = spaces.server.as_ref().unwrap();
    let (_, watcher, _) = installed(server, 12, watcher, &[]).await;
    let shape = described(&mut spaces.tab, watcher).await;
    let connect = export(&shape, "connect");
    let Some(Type::Record(fields)) = &connect.event else {
        panic!("{connect:?}")
    };
    let arguments = BTreeMap::from([(fields[0].id, spaces.receiver())]);
    let event = spaces.event(watcher, shape.plan_hash, connect.id, arguments);
    let connected = reply(&mut spaces.tab, event).await;
    assert_eq!(refused(&connected), None, "{connected:?}");
    // The watcher stores the count where more people can read it.
    spaces.restart(|s| s.open(s.board)).await;
    // Somebody reads the rule's call, in case the rule needs a reader. When a
    // rule needs one is not the subject of this test.
    let server = spaces.server.as_ref().unwrap();
    let (mut waiting, mut reader) = (server.connect(1).await, server.connect(1).await);
    let [pending, seen] = ["pending", "seen"].map(|name| export(&shape, name).id);
    subscribe(&mut waiting, watcher, pending).await;
    subscribe(&mut reader, watcher, seen).await;

    // The first agent may also write in the watcher's space, and the second may
    // not. The last call is the person's own.
    for (count, covered) in [
        (1.0_f64, Some(&[10, 11, 12][..])),
        (2.0, Some(&[10, 11][..])),
        (3.0, None),
    ] {
        let mut agent = match covered {
            Some(numbers) => {
                let limited = scope(numbers, Covered::All, Ceiling::Writer);
                Some(agent(&spaces, limited).await)
            }
            None => None,
        };
        let event = spaces.exported("addOne", []);
        let caller = agent.as_mut().unwrap_or(&mut spaces.tab);
        let called = reply(caller, event).await;
        assert_eq!(refused(&called), None, "{count} {called:?}");
        let count = Value::Number(count.to_bits());
        while !contains_value(
            &read_rows(&mut spaces.owner, watcher, seen).await,
            count.clone(),
        ) {
            receive(&mut reader).await;
        }
    }
    spaces.stop().await;
    let database = spaces.database(watcher);
    // The target of a run ends with its marker, and that of a scan for rules
    // with the plan.
    let mut runs = database
        .prepare(
            "SELECT principal,outcome FROM events WHERE substr(target,1,32)=?1
             AND length(target)=68 AND substr(target,37)<>?2 AND outcome IS NOT NULL",
        )
        .unwrap();
    let targets = [&watcher.1[..], &shape.plan_hash.0[..]];
    let runs = runs.query_map(targets, |row| {
        Ok((row.get::<_, [u8; 32]>(0)?, row.get::<_, Vec<u8>>(1)?))
    });
    let mut people = [1, 2].map(|person| (key(person).did().digest(), 0));
    for run in runs.unwrap() {
        let (principal, outcome) = run.unwrap();
        if EventOutcome::decode(&outcome).unwrap().applied() {
            let person = people.iter_mut().find(|(id, _)| *id == principal);
            person.unwrap().1 += 1;
        }
    }
    let [creator, caller] = people.map(|(_, runs)| runs);
    assert_eq!((creator, caller), (3, 2), "no agent after the second call");
}

/// A rule can send 64 events in a second. The others follow after the call has
/// been answered.
#[tokio::test]
async fn events_over_a_rules_rate_run_after_a_call_by_a_device() {
    let board = r#"
import {pattern,handler,once,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
type State = {tasks:Default<{text:string}[],[]>;n:Default<number,0>};
const fill = handler<{rows:number[]},State>(({rows},s)=>{
    for (const row of rows) {
        for (const column of [0,1,2,3,4,5,6,7,8,9]) s.tasks.push({text:`${row}${column}`});
    }
});
const tell = handler<{text:string},State>((_,s)=>{s.n=s.n+1;});
export const Board = pattern((s:PatternState<State>)=>{
    const send=tell(s);
    return {n:s.n,fill:fill(s),send,[UI]:<p>{s.n}</p>,
        tasks:s.tasks.map(task=>({pending:once(send,{text:task.text}).pending}))};
});
"#;
    let view = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,UI}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{n:number;fill:Verb<{rows:number[]}>}>;
type State = {board?:Board};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const start = handler<void,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.fill({rows:[0,1,2,3,4,5,6]});
});
export const View = pattern((s:PatternState<State>)=>({
    connect:connect(s),start:start(s),[UI]:<button onClick={start(s)}>Start</button>
}));
"#;
    let mut spaces = Spaces::with(board, view).await;
    let mut device = delegate(&spaces, Kind::Represents, Scope::ALL).await;
    let mut reader = spaces.server.as_ref().unwrap().connect(1).await;
    let (board, n) = (spaces.board, export(&spaces.board_shape, "n").id);
    subscribe(&mut reader, board, n).await;
    let event = spaces.exported("start", []);
    let called = reply(&mut device, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let all = Value::Number(70.0_f64.to_bits());
    while !contains_value(&read_rows(&mut spaces.owner, board, n).await, all.clone()) {
        receive(&mut reader).await;
    }
    spaces.stop().await;
}

/// The session of the agent ends with the server. Its limits hold for the call,
/// and nothing else that the person may do.
#[tokio::test]
async fn a_waiting_call_by_an_agent_keeps_its_limits_after_a_restart() {
    let both = || scope(&[10, 11], Covered::All, Ceiling::Writer);
    let view = scope(&[11], Covered::All, Ceiling::Writer);
    enum Restart {
        Keep,
        Revoke,
        LoseLimits,
    }
    for (scope, restart, refusal) in [
        (both(), Restart::Keep, None),
        (view.clone(), Restart::Keep, Some(ReasonClass::NotFound)),
        (both(), Restart::Revoke, Some(ReasonClass::ENDED)),
        (view, Restart::LoseLimits, Some(ReasonClass::Unavailable)),
    ] {
        let mut spaces = Spaces::new(VIEW).await;
        // Create the queue, then hold the agent's call behind its first entry.
        assert_eq!(refused(&spaces.verb("addOne", []).await), None);
        spaces.restart(|s| stuck(s, 2, s.board.0, 1)).await;
        spaces.tab = agent(&spaces, scope.clone()).await;
        let event = spaces.exported("addOne", []);
        send(&mut spaces, &event).await;
        assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
        if matches!(restart, Restart::Revoke) {
            let agent = key(4).did().clone();
            spaces.revoked = vec![commonfabric_core_identity::Target::Delegate(agent)];
        }
        spaces
            .restart(|s| {
                let remove = "DELETE FROM outgoing_calls WHERE record=x''";
                assert_eq!(s.database(s.view).execute(remove, []).unwrap(), 1);
                if matches!(restart, Restart::LoseLimits) {
                    let forget = "DELETE FROM outgoing_limits";
                    assert_eq!(s.database(s.view).execute(forget, []).unwrap(), 1);
                }
            })
            .await;
        // A retry from the person's own session cannot replace missing limits.
        if matches!(restart, Restart::Keep) {
            spaces.tab = agent(&spaces, scope.clone()).await;
        }
        let called = reply(&mut spaces.tab, event).await;
        assert_eq!(refused(&called), refusal, "{scope:?} {called:?}");
        spaces
            .count(if refusal.is_none() { 2.0 } else { 1.0 })
            .await;
        spaces.stop().await;
    }
}

const REMINDER: &str = r#"
import {pattern,handler,once,type PatternState,type InstanceRef,type Verb,type Default}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{add:Verb<{by:number}>}>;
type State = {board?:Board; due:Default<boolean,false>};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const remind = handler<void,State>((_,s)=>{s.due=true;});
const send = handler<{by:number},State>(({by},s)=>{
    if (s.board!==undefined) s.board.add({by});
});
export const View = pattern((s:PatternState<State>)=>{
    const notify=send(s);
    const sent=once(notify,s.due?{by:1}:undefined);
    return {connect:connect(s),remind:remind(s),notify,pending:sent.pending};
});
"#;

/// The creator can write to the board. The agent that changes the view can
/// write only in the view's space.
#[tokio::test]
async fn a_rule_calls_the_board_once_as_its_creator() {
    let mut spaces = Spaces::new(REMINDER).await;
    // The board can show everyone that the reminder came due.
    spaces.restart(Spaces::open_view).await;
    let mut watcher = spaces.server.as_ref().unwrap().connect(1).await;
    let count = export(&spaces.board_shape, "n").id;
    subscribe(&mut watcher, spaces.board, count).await;
    spaces.tab = agent(&spaces, scope(&[11], Covered::All, Ceiling::Writer)).await;
    let remind = spaces.exported("remind", []);
    assert_eq!(refused(&reply(&mut spaces.tab, remind).await), None);
    receive(&mut watcher).await;
    let remind = spaces.exported("remind", []);
    assert_eq!(refused(&reply(&mut spaces.tab, remind).await), None);
    spaces.count(1.0).await;
    let creator = Text::from(did(&id(1)).as_str());
    spaces
        .board_shows("last", Value::Opaque(creator.index_key().to_vec()))
        .await;
    spaces.restart(|_| ()).await;
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// A grant to read for the creator leaves the event in the user's name.
#[tokio::test]
async fn a_rule_calls_as_its_user_while_reading_for_the_creator() {
    let source = REMINDER
        .replace("type Default}", "type Default,type PerUser}")
        .replace("once(notify", "once<PerUser<boolean>>(notify");
    let mut spaces = Spaces::new(&source).await;
    spaces.restart(Spaces::open_view).await;
    let server = spaces.server.as_ref().unwrap();
    let mut watcher = server.connect(1).await;
    let count = export(&spaces.board_shape, "n").id;
    subscribe(&mut watcher, spaces.board, count).await;
    let url = format!("ws://{}/ws", server.addr);
    let grant = observations::read_grant_for(&[10, 11], false);
    spaces.tab = socket::open_with_scope(url, 2, Some(&grant), None).await;
    let remind = spaces.exported("remind", []);
    assert_eq!(refused(&reply(&mut spaces.tab, remind).await), None);
    receive(&mut watcher).await;
    spaces.count(1.0).await;
    let user = Text::from(did(&id(2)).as_str());
    spaces
        .board_shows("last", Value::Opaque(user.index_key().to_vec()))
        .await;
    spaces.stop().await;
}

/// Both branches are written by the owner with full access. The session
/// that merges the second one cannot reach the board.
#[tokio::test]
async fn a_branch_sends_its_calls_only_on_merge_and_with_the_mergers_limits() {
    for limited in [false, true] {
        let mut spaces = Spaces::new(VIEW).await;
        let target = spaces.view_home;
        let n = spaces.next();
        let branch = instance_bindings::fork_now(&mut spaces.owner, target, n).await;
        let edit = ClientMessage::Event(spaces.exported("addOne", []));
        let request = edit.encode_scoped(Some(branch)).unwrap();
        let bytes = exchange(&mut spaces.owner, request).await;
        let (frame, _) = FrameMessage::decode_batch(&bytes).unwrap();
        assert_eq!(result(&frame), &Value::Unit);
        spaces.count(0.0).await;
        let merge = event(
            target,
            spaces.next(),
            SpaceVerbId::Merge,
            one(branch.to_le_bytes()),
            None,
        );
        let server = spaces.server.as_ref().unwrap();
        let mut merger = if limited {
            let limit = scope(&[11], Covered::All, Ceiling::Owner);
            server
                .scoped(1, vec![], Some(limit.encode().unwrap()))
                .await
                .0
        } else {
            server.connect(1).await
        };
        let merged = invoke(&mut merger, merge.clone()).await;
        assert_merge(result(&merged), &[None]);
        assert_eq!(invoke(&mut merger, merge).await.replies, merged.replies);
        // Another call along the same route waits for the merge's call to
        // settle, including when the board refuses it.
        let next = spaces.exported("addOne", []);
        assert_eq!(refused(&reply(&mut spaces.owner, next).await), None);
        spaces.count(if limited { 1.0 } else { 2.0 }).await;
        spaces.stop().await;
        assert_receipts(&spaces, 2);
    }
}

#[tokio::test]
async fn a_call_without_evidence_does_not_name_an_author() {
    let board = BOARD
        .replace(
            "type Principal,",
            "type Principal,principalOf,type AuthoredByCurrentUser,type WriteAuthorizedBy,",
        )
        .replace(
            "n:Default<number,0>",
            "n:AuthoredByCurrentUser<WriteAuthorizedBy<Default<number,0>,typeof add>>",
        )
        .replace("s.n=s.n+by", "s.n=by")
        .replace("s.n=100", "s.last=undefined")
        .replace(
            "n:s.n,",
            r#"n:s.n,signed:principalOf(s.n,"authored-by")!==undefined,"#,
        );
    let mut spaces = Spaces::with(&board, VIEW).await;
    let by = |n| Argument::Number(Number::new(n));
    // A handler of the view chose the value, and no page shows who typed it.
    let called = spaces.verb("addTyped", [by(2.0)]).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(2.0).await;
    spaces.board_shows("signed", Value::Bool(false)).await;
    let direct = spaces.direct("add", vec![by(3.0)]).await;
    assert_eq!(refused(&direct), None, "{direct:?}");
    spaces.count(3.0).await;
    spaces.board_shows("signed", Value::Bool(true)).await;
    spaces.stop().await;
}

/// A reader of the board alone sees the count, but not a saved value that
/// came from the view in the same press that changed it.
#[tokio::test]
async fn a_call_with_a_write_keeps_the_limits_of_the_value_it_sends() {
    let view = storing().replace(
        "s.board.keep({by:s.saved});",
        "s.board.keep({by:s.saved}); s.saved=6;",
    );
    let mut spaces = Spaces::with(&keeping(), &view).await;
    let nonce = spaces.next();
    commit(
        &mut spaces.owner,
        spaces.home,
        nonce,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let called = spaces.verb("keepSaved", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.kept(5.).await;
    view_shows(&mut spaces, "saved", 6.).await;
    let mut reader = spaces.server.as_ref().unwrap().connect(3).await;
    let field = |name| export(&spaces.board_shape, name).id;
    let count = read_rows(&mut reader, spaces.board, field("n")).await;
    assert_value(&count, Value::Number(0f64.to_bits()));
    assert_hidden(&mut reader, spaces.board, field("kept")).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_handler_calls_twice_and_writes_with_a_call() {
    let mut spaces = Spaces::new(VIEW).await;
    let called = spaces.verb("addTwice", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    // Saving observes the view's row. Its readers must include the board's.
    spaces.restart(Spaces::open_view).await;
    let called = spaces.verb("addAndSave", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(3.0).await;
    view_shows(&mut spaces, "saved", 6.0).await;
    spaces.stop().await;
    assert_receipts(&spaces, 3);
}

fn assert_receipts(spaces: &Spaces, expected: u32) {
    let db = spaces.database(spaces.view);
    let count = |sql| db.query_row::<u32, _, _>(sql, [], |r| r.get(0)).unwrap();
    assert_eq!(count("SELECT count(*) FROM outgoing_calls"), 0);
    assert_eq!(count("SELECT count(*) FROM outgoing_receipts"), expected);
}

/// A missing board reveals no detail. The handler can show the person its error.
fn assert_board_refusal(called: &Outcome, expected: ReasonClass) {
    assert_eq!(refused(called), Some(expected), "{called:?}");
    let reason = match called {
        Outcome::Refused { reason } => reason,
        Outcome::Receipt(receipt) => {
            let Disposition::Refused { reason } = &receipt.disposition else {
                panic!("{called:?}")
            };
            reason
        }
        _ => panic!("{called:?}"),
    };
    assert_eq!(
        reason.detail(),
        (expected == ReasonClass::Handler)
            .then(
                || commonfabric_core_store::schema::outcome::Detail::Handler(
                    "Thirteen is not allowed.".encode_utf16().collect()
                )
            )
            .as_ref()
    );
}

/// A public view can name both boards. Each decides the person's role for itself.
async fn two_boards() -> (Spaces, Space, Space) {
    let view = VIEW
        .replace("board?:Board;", "board?:Board;second?:Board;")
        .replace(
            "const reset =",
            r#"
        const other = handler<{board:Board},State>(({board},s)=>{s.second=board;});
        const both = handler<void,State>((_,s)=>{
            const {board,second}=s;
            if (board===undefined || second===undefined) throw new Error("Not connected.");
            s.saved=s.saved+1;
            board.add({by:1});
            second.add({by:13});
        });
        const reset ="#,
        )
        .replace(
            "reset:reset(s),",
            "other:other(s),both:both(s),reset:reset(s),",
        );
    let mut spaces = Spaces::new(&view).await;
    let server = spaces.server.as_ref().unwrap();
    let (home, second, _) = installed(server, 12, BOARD, &[]).await;
    find(server, &mut spaces.tab, second).await;
    let other = Argument::ExternalInstance {
        space: second.0,
        instance: second.1,
    };
    let connected = spaces.verb("other", [other]).await;
    assert_eq!(refused(&connected), None, "{connected:?}");
    spaces.restart(Spaces::open_view).await;
    (spaces, home, second)
}

#[tokio::test]
async fn a_second_board_can_refuse_without_undoing_the_first_or_the_view() {
    let (mut spaces, home, second) = two_boards().await;
    for (n, expected) in [(1., ReasonClass::Handler), (2., ReasonClass::NotFound)] {
        if expected == ReasonClass::NotFound {
            spaces.role_in(home, None).await;
        }
        let event = spaces.exported("both", []);
        let called = reply(&mut spaces.tab, event.clone()).await;
        assert_board_refusal(&called, expected);
        spaces.restart(|_| ()).await;
        assert_eq!(reply(&mut spaces.tab, event).await, called);
        spaces.count(n).await;
        view_shows(&mut spaces, "saved", 5. + n).await;
        let view = export(&spaces.board_shape, "n").id;
        let shown = read_rows(&mut spaces.owner, second, view).await;
        assert_value(&shown, Value::Number(0f64.to_bits()));
    }
    spaces.stop().await;
    assert_receipts(&spaces, 4);
}

#[tokio::test]
async fn the_view_commits_before_delivery_and_recovers_each_answer_once() {
    let (mut spaces, _, second) = two_boards().await;
    spaces
        .restart(|s| {
            interrupt(&s.database(s.board), "INSERT ON events");
            interrupt(&s.database(second), "INSERT ON events");
        })
        .await;
    let event = spaces.exported("both", []);
    send(&mut spaces, &event).await;
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    view_shows(&mut spaces, "saved", 6.).await;
    spaces
        .restart(|s| {
            repair(&s.database(s.board));
            interrupt(&s.database(s.view), "DELETE ON outgoing_calls");
        })
        .await;
    let count = export(&spaces.board_shape, "n").id;
    let mut watcher = spaces.server.as_ref().unwrap().connect(1).await;
    let shown = subscribe(&mut watcher, spaces.board, count).await;
    send(&mut spaces, &event).await;
    if !contains_value(&shown.rows, Value::Number(1f64.to_bits())) {
        receive(&mut watcher).await;
    }
    spaces.count(1.).await;
    spaces
        .restart(|s| {
            repair(&s.database(s.view));
            repair(&s.database(second));
        })
        .await;
    let called = reply(&mut spaces.tab, event.clone()).await;
    assert_eq!(refused(&called), Some(ReasonClass::Handler), "{called:?}");
    spaces.restart(|_| ()).await;
    assert_eq!(reply(&mut spaces.tab, event).await, called);
    spaces.count(1.).await;
    view_shows(&mut spaces, "saved", 6.).await;
    spaces.stop().await;
    assert_receipts(&spaces, 2);
}

/// A later call to the same destination still runs after a refusal.
#[tokio::test]
async fn a_refusal_keeps_the_draft_and_does_not_cancel_the_next_call() {
    let view = drafting().replace(
        "s.board.add({by:s.draft});",
        "const board=s.board; board.add({by:s.draft}); board.add({by:1});",
    );
    let mut spaces = Spaces::new(&view).await;
    let mut page = spaces.page(2).await;
    let press = spaces.submit(&page, "send", 13.);
    let id = press.client_event_id.clone();
    let (frame, called) = answer(&mut page, press).await;
    assert_eq!(refused(&called), Some(ReasonClass::Handler), "{called:?}");
    assert!(!shows(&frame, "Sent"));
    assert!(!returns(&frame, &id));
    spaces.count(1.).await;
    spaces.stop().await;
    assert_receipts(&spaces, 2);
}

/// An exported verb that edits a tab column of a row.
fn tab_column() -> String {
    VIEW.replace("type Default,", "type Default,type PerSession,")
        .replace("type State = {",r#"type Item = {title:string; note:PerSession<Default<string,"empty">>};
            type State = {items:Default<Item[],[]>;"#)
        .replace("s.board=board;",r#"s.board=board; s.items.push({title:"row"});"#)
        .replace("const reset =",r#"
            const submit = handler<{by:number},State>(({by},s)=>{
                if(s.board===undefined) throw new Error("Not connected.");
                s.board.add({by});
                for(const row of s.items) row.note="sent";
            });
            const edit = handler<void,State>((_,s)=>{for(const row of s.items) row.note="later";});
            const reset ="#)
        .replace("reset:reset(s),",r#"submit:submit(s),edit:edit(s),notes:s.items.map(row=>row.note).join(""),reset:reset(s),"#)
}

#[tokio::test]
async fn a_tab_column_survives_unsubscribing_while_the_call_waits() {
    let mut spaces = Spaces::new(&tab_column()).await;
    spaces
        .restart(|s| {
            s.open_view();
            interrupt(&s.database(s.board), "INSERT ON events");
        })
        .await;
    let notes = export(&spaces.view_shape, "notes").id;
    subscribe(&mut spaces.tab, spaces.view, notes).await;
    let event = spaces.exported("submit", [Argument::Number(Number::new(1.))]);
    send(&mut spaces, &event).await;
    let close = ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: notes });
    spaces
        .tab
        .send(Message::Binary(close.encode().unwrap().into()))
        .await
        .unwrap();
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    repair(&spaces.database(spaces.board));
    let called = reply(&mut spaces.tab, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let shown = read_rows(&mut spaces.tab, spaces.view, notes).await;
    assert!(holds(&shown, "sent"), "{shown:?}");
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_changes_a_tab_column_only_if_it_is_still_current() {
    let mut spaces = sending_from(serde_json::json!({"sender_rate":1}), &tab_column()).await;
    spaces.restart(Spaces::open_view).await;
    let notes = export(&spaces.view_shape, "notes").id;
    let by = |n| Argument::Number(Number::new(n));
    for (n, class, text) in [
        (13., Some(ReasonClass::Handler), "empty"),
        (1., None, "sent"),
    ] {
        let called = spaces.verb("submit", [by(n)]).await;
        assert_eq!(refused(&called), class, "{called:?}");
        let shown = read_rows(&mut spaces.tab, spaces.view, notes).await;
        assert!(holds(&shown, text), "{shown:?}");
    }
    let events = [
        spaces.exported("submit", [by(1.)]),
        spaces.exported("edit", []),
    ];
    if let Some(results) = outcomes(&mut spaces.tab, events.map(ClientMessage::Event).into()).await
    {
        for result in results {
            assert_eq!(refused(&result), None, "{result:?}");
        }
    }
    let shown = read_rows(&mut spaces.tab, spaces.view, notes).await;
    assert!(holds(&shown, "later"), "{shown:?}");
    spaces.stop().await;
}

#[tokio::test]
async fn a_circle_of_calls_stops_at_the_step_limit() {
    let source = BOARD
        .replace("type Default,", "type Default,type Verb,type InstanceRef,")
        .replace(
            "type State = {",
            r#"type Link = InstanceRef<{add:Verb<{by:number}>}>;
            type State = {board?:Link;"#,
        )
        .replace(
            "const reset =",
            r#"
            const connect = handler<{board:Link},State>(({board},s)=>{s.board=board;});
            const done = handler<void, State>((_,s)=>{if(s.board!==undefined) s.board.add({by:0});});
            const reset ="#,
        )
        .replace(
            "s.last=issuer;",
            "s.last=issuer; if(by!==0 && s.board!==undefined) s.board.add({by:1});",
        )
        .replace("n:s.n,last:", "done:done(s),connect:connect(s),n:s.n,last:");
    let mut spaces = Spaces::with(&source, &source).await;
    find(
        spaces.server.as_ref().unwrap(),
        &mut spaces.tab,
        spaces.view,
    )
    .await;
    let other = Argument::ExternalInstance {
        space: spaces.view.0,
        instance: spaces.view.1,
    };
    let connected = spaces.direct("connect", vec![other]).await;
    assert_eq!(refused(&connected), None, "{connected:?}");
    spaces
        .restart(|s| {
            s.open_view();
            s.open(s.board);
        })
        .await;
    let mut watcher = spaces.server.as_ref().unwrap().connect(1).await;
    let count = export(&spaces.view_shape, "n").id;
    subscribe(&mut watcher, spaces.view, count).await;
    let called = spaces
        .verb("add", [Argument::Number(Number::new(1.))])
        .await;
    assert_eq!(refused(&called), None, "{called:?}");
    let limit = commonfabric_core_exec::firing::HOP_LIMIT;
    let last = f64::from(1 + limit / 2);
    loop {
        receive(&mut watcher).await;
        let shown = read_rows(&mut spaces.owner, spaces.view, count).await;
        if contains_value(&shown, Value::Number(last.to_bits())) {
            break;
        }
    }
    // Each zero follows every call on its route and does not call on.
    assert_eq!(refused(&spaces.verb("done", []).await), None);
    assert_eq!(refused(&spaces.direct("done", vec![]).await), None);
    spaces.count(f64::from(limit.div_ceil(2))).await;
    view_shows(&mut spaces, "n", last).await;
    spaces.stop().await;
    assert_receipts(&spaces, limit / 2 + 2);
    #[derive(serde::Deserialize)]
    struct Recorded {
        refusal: Option<Disposition>,
    }
    let bytes: Vec<u8> = spaces
        .database(spaces.view)
        .query_row(
            "SELECT answer FROM outgoing_receipts ORDER BY sequence DESC LIMIT 1 OFFSET 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let answer: Recorded = rmp_serde::from_slice(&bytes).unwrap();
    assert!(
        matches!(answer.refusal,Some(Disposition::Refused { reason }) if reason.class()==ReasonClass::Budget)
    );
}

#[tokio::test]
async fn a_call_into_a_deleted_space_is_refused() {
    let mut spaces = Spaces::new(VIEW).await;
    let nonce = spaces.next();
    let delete = SpaceVerb::Delete(spaces.home.0);
    commit(&mut spaces.owner, spaces.home, nonce, delete).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), Some(ReasonClass::NotFound), "{called:?}");
    spaces.stop().await;
}

#[tokio::test]
async fn a_repeated_call_runs_once() {
    let mut spaces = Spaces::new(VIEW).await;
    let event = spaces.exported("addOne", []);
    let first = reply(&mut spaces.tab, event.clone()).await;
    assert_eq!(refused(&first), None, "{first:?}");
    assert_eq!(reply(&mut spaces.tab, event.clone()).await, first);
    spaces.restart(|_| ()).await;
    assert_eq!(reply(&mut spaces.tab, event).await, first);
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// Asks what became of an event.
async fn settled(spaces: &mut Spaces, event: &EventMessage) -> SettledState {
    let query = OutcomeQuery {
        request_id: 9,
        space_id: spaces.view.0,
        target: event.outcome_target().unwrap(),
        client_event_id: event.client_event_id.as_slice().try_into().unwrap(),
    };
    let query = query.encode().unwrap();
    let response = exchange(&mut spaces.tab, query).await;
    Settled::decode(&response)
        .unwrap_or_else(|| {
            panic!(
                "event {} returned {:?}",
                event.client_event_id[0],
                ServerMessage::decode(&response)
            )
        })
        .state
}

/// Sends an event whose outcome does not arrive before the server stops.
async fn send(spaces: &mut Spaces, event: &EventMessage) {
    let bytes = ClientMessage::Event(event.clone()).encode().unwrap();
    spaces
        .tab
        .send(Message::Binary(bytes.into()))
        .await
        .unwrap();
}

/// A call can outlive its view and connection. An outcome query on a new
/// connection can still recover the answer when the board commits (CLIENT-144).
#[tokio::test]
async fn a_call_returns_its_answer_after_the_original_view_closes() {
    for source in both_pages(drafting()) {
        let mut spaces = Spaces::new(&source).await;
        spaces
            .restart(|s| interrupt(&s.database(s.board), "INSERT ON events"))
            .await;
        let mut page = spaces.page(2).await;
        let press = spaces.submit(&page, "send", 4.0);
        let close = ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 1 });
        for message in [ClientMessage::Event(press.clone()), close] {
            page.send(Message::Binary(message.encode().unwrap().into()))
                .await
                .unwrap();
        }
        // The next subscription on this connection follows the unsubscribe.
        let rows = opened(&spaces, &mut page, 2).await;
        assert!(!holds(&rows, "Sent"));
        page.close(None).await.unwrap();
        drop(page);
        assert_eq!(settled(&mut spaces, &press).await, SettledState::Admitted);

        repair(&spaces.database(spaces.board));
        let called = reply(&mut spaces.tab, press.clone()).await;
        assert_eq!(refused(&called), None, "{called:?}");
        // Only a request for this event gets the values of the original tab.
        let mut again = spaces.page(2).await;
        let query = OutcomeQuery {
            request_id: 9,
            space_id: spaces.view.0,
            target: press.outcome_target().unwrap(),
            client_event_id: press.client_event_id.as_slice().try_into().unwrap(),
        };
        let bytes = exchange(&mut again, query.encode().unwrap()).await;
        let ServerMessage::Frame(frame) = ServerMessage::decode(&bytes).unwrap() else {
            panic!("Expected the values of the call before its receipt")
        };
        assert!(returns(&frame, &press.client_event_id));
        assert!(shows(&frame, "Sent"));
        let settled = Settled::decode(&receive(&mut again).await).unwrap();
        assert!(matches!(settled.state, SettledState::Found(_)));
        spaces.count(4.0).await;
        spaces.stop().await;
    }
}

/// Makes a table of a stopped space refuse a change, as a failing disk would.
fn interrupt(database: &rusqlite::Connection, change: &str) {
    database
        .execute_batch(&format!(
            "CREATE TRIGGER interrupted BEFORE {change}
             BEGIN SELECT RAISE(ABORT, 'interrupted'); END"
        ))
        .unwrap();
}

fn repair(database: &rusqlite::Connection) {
    database.execute_batch("DROP TRIGGER interrupted").unwrap();
}

#[tokio::test]
async fn a_call_waits_while_the_other_space_fails_and_then_runs_once() {
    let mut spaces = Spaces::new(VIEW).await;
    let broken = |s: &Spaces| interrupt(&s.database(s.board), "INSERT ON events");
    spaces.restart(broken).await;
    let event = spaces.exported("addOne", []);
    send(&mut spaces, &event).await;
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    let repaired = |s: &Spaces| repair(&s.database(s.board));
    spaces.restart(repaired).await;
    let called = reply(&mut spaces.tab, event.clone()).await;
    assert_eq!(refused(&called), None, "{called:?}");
    let state = settled(&mut spaces, &event).await;
    assert!(matches!(state, SettledState::Found(_)), "{state:?}");
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// CLIENT-53. The call of a press waits for a closed space. The browser cannot tell
/// what else that press calls, so the next one names it. The page sends that one
/// again when the call has its outcome. Until then the person can use the rest of the
/// page.
#[tokio::test]
async fn a_press_behind_a_call_into_a_closed_space_stops_no_other() {
    for leaves_a_value in [true, false] {
        press_behind_a_call(leaves_a_value, Role::Writer).await;
    }
}

/// The board refuses the call when it opens. The next press then runs with the
/// values that the page had.
#[tokio::test]
async fn a_press_behind_a_refused_call_into_a_closed_space_runs() {
    press_behind_a_call(true, Role::Reader).await;
}

async fn press_behind_a_call(leaves_a_value: bool, role: Role) {
    use super::gesture::{Harness, click};
    let left = if leaves_a_value { "s.asked=1;" } else { "" };
    let source = VIEW
        .replace("type Default,", "type Default,type PerSession,")
        .replace(
            "type State = {",
            r#"type SlipState = {seen:Default<string,"">;mark:PerSession<Default<string,"none">>};
            const take = handler<void,SlipState>((_,s)=>{s.seen=`${s.seen}${s.mark} `;s.mark="taken";});
            const Slip = pattern((s:PatternState<SlipState>)=>({take:take(s),[UI]:<p>{s.seen}</p>}));
            type State = {slip?:InstanceRef<{take:Verb<void>}>;asked:PerSession<Default<number,0>>;"#,
        )
        .replace(
            "const reset =",
            "const make = handler<void,State>((_,s)=>{const slip:InstanceRef<{take:Verb<void>}>=Slip({});s.slip=slip;});
            const press = handler<void,State>((_,s)=>{if (s.slip) s.slip.take();});
            const save = handler<void,State>((_,s)=>{s.saved=6;});
            const reset =",
        )
        .replace("reset:reset(s),", "reset:reset(s), make:make(s),")
        .replace(
            "[UI]:<div>",
            "[UI]:<div>{s.slip}<button onClick={press(s)}>Take</button>
            <button onClick={save(s)}>Save</button><b>{s.saved}</b>",
        )
        .replace(
            "addOne = handler<void,State>((_,{board})=>{",
            "addOne = handler<void,State>((_,s)=>{const {board}=s;LEFT",
        )
        .replace("LEFT", left);
    let mut spaces = Spaces::new(&source).await;
    let made = spaces.verb("make", []).await;
    assert_eq!(refused(&made), None, "{made:?}");
    spaces.role(Some(role)).await;
    let (mut spaces, [file, aside]) = close_the_board(spaces).await;
    let view = spaces.view_lock.views.active["entry#View.[UI]"];
    let addr = spaces.server.as_ref().unwrap().addr;
    let mut tab = Harness::visit(addr, &[(spaces.view, view, 2)]).await;

    let [call, take] = ["Handler", "Take"].map(|name| tab.submit(0, click(name)));
    tab.send_to_closed_space(&call).await;
    let lacking = tab.settle(take).await;
    let answer = lacking.outcome.unwrap();
    assert_eq!(
        refused(&answer),
        Some(ReasonClass::Dependency),
        "{answer:?}"
    );
    // Another press of the page waits for its turn (SERVER-21) for at most five
    // seconds, and not until the board reopens.
    let start = std::time::Instant::now();
    let mut saving = tab.submit(0, click("Save"));
    let saved = loop {
        let answer = tab.settle(saving).await;
        match answer.outcome.unwrap() {
            Outcome::Busy { retry_after_ms } if start.elapsed().as_secs() < 20 => {
                tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
                saving = answer.submission;
            }
            outcome => break outcome,
        }
    };
    assert_eq!(refused(&saved), None, "{saved:?}");
    assert_eq!(tab.view(0).one("b").text, "6");

    std::fs::remove_dir(&file).unwrap();
    std::fs::rename(&aside, &file).unwrap();
    // This request opens the board.
    let count = export(&spaces.board_shape, "n").id;
    read_rows(&mut spaces.owner, spaces.board, count).await;
    let called = tab.answer(&call).await;
    let needs = (role < Role::Writer).then_some(ReasonClass::Role(Role::Writer));
    assert_eq!(refused(&called), needs, "{called:?}");
    let again = tab.restated(lacking.submission);
    let taken = tab.settle(again).await.outcome.unwrap();
    assert_eq!(refused(&taken), None, "{taken:?}");
    assert_eq!(tab.view(0).one("p").text, "none ");
    spaces.count(if needs.is_none() { 1.0 } else { 0.0 }).await;
    spaces.stop().await;
}

const TRANSFERS: &str = r#"
import {pattern,handler,type PatternState,type Default,UI} from "@commonfabric/pattern-language";
type State = {shown:Default<string,"none">};
const transfer = handler<{from:string;to:string},State>(({from,to},s)=>{
    s.shown=`${from} to ${to}`;
});
export const Board = pattern((s:PatternState<State>)=>({
    shown:s.shown,transfer:transfer(s),[UI]:<p>{s.shown}</p>
}));
"#;

const TRANSFERRING: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb,UI}
    from "@commonfabric/pattern-language";
type Board = InstanceRef<{shown:string;transfer:Verb<{from:string;to:string}>}>;
type State = {board?:Board};
const connect = handler<{board:Board},State>(({board},s)=>{s.board=board;});
const send = handler<void,State>((_,{board})=>{
    if (board===undefined) throw new Error("Not connected.");
    board.transfer({from:"Ann",to:"Bob"});
});
export const View = pattern((s:PatternState<State>)=>({
    connect:connect(s),send:send(s),[UI]:<p>{s.board?.shown}</p>
}));
"#;

/// CALL-8, XSPACE-38. An update gives each number of the caller's arguments to
/// another argument. A call finds its arguments by name, whether it is made
/// after the update or waited across it.
#[tokio::test]
async fn a_call_into_another_space_finds_its_arguments_by_name() {
    let wider = TRANSFERS
        .replace("{from:string;", "{amount?:number;from:string;")
        .replace("({from,to},s)", "({amount,from,to},s)")
        .replace("${from} to ${to}", "${from} to ${to} ${amount ?? 0}");
    let renamed = TRANSFERS
        .replace("{from:string;to:string}", "{receiver:string;sender:string}")
        .replace("({from,to},s)", "({receiver,sender},s)")
        .replace("${from} to ${to}", "${sender} to ${receiver}");
    let required = TRANSFERS.replace("{from:string;", "{amount:number;from:string;");
    for (board, shown) in [
        (&wider, "Ann to Bob 0"),
        (&renamed, "none"),
        (&required, "none"),
    ] {
        let mut spaces = Spaces::with(TRANSFERS, TRANSFERRING).await;
        let broken = |s: &Spaces| interrupt(&s.database(s.board), "INSERT ON events");
        spaces.restart(broken).await;
        let waiting = spaces.exported("send", []);
        send(&mut spaces, &waiting).await;
        assert_eq!(settled(&mut spaces, &waiting).await, SettledState::Admitted);
        let repaired = |s: &Spaces| {
            repair(&s.database(s.board));
            // The call runs when the view opens. A server opens the spaces at
            // its start that were open when it stopped.
            let catalog = s.dir.path().join("spaces/catalog.sqlite");
            let catalog = rusqlite::Connection::open(catalog).unwrap();
            let parked = "DELETE FROM active WHERE space_id=?";
            catalog.execute(parked, [s.view.0]).unwrap();
        };
        spaces.restart(repaired).await;
        let (owner, target, lock) = (&mut spaces.owner, spaces.board, &spaces.board_lock);
        let saved = super::instance_bindings::upgrade(owner, target, board, lock, 90, 1).await;
        assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");

        let waited = reply(&mut spaces.tab, waiting).await;
        let later = spaces.verb("send", []).await;
        for called in [&waited, &later] {
            if shown == "none" {
                assert!(plan_changed(called), "{called:?}");
            } else {
                assert_eq!(refused(called), None, "{called:?}");
            }
        }
        let value = Value::text(&shown.into());
        spaces.board_shows("shown", value).await;
        // A reader can call the verb but cannot make the shared write.
        spaces.role(Some(Role::Reader)).await;
        let called = spaces.verb("send", []).await;
        if shown == "none" {
            assert!(plan_changed(&called), "{called:?}");
        } else {
            assert_eq!(refused(&called), Some(ReasonClass::Role(Role::Writer)));
        }
        spaces.role(None).await;
        let hidden = spaces.verb("send", []).await;
        assert_eq!(refused(&hidden), Some(ReasonClass::NotFound), "{hidden:?}");
        spaces.stop().await;
    }
}

/// LIFE-98. A call ends as unavailable, whether the plan that does not run is
/// that of the board or that of the view that made the call. Somebody who may
/// not see the board learns as much as of a removed one.
#[tokio::test]
async fn a_call_ends_where_the_plan_of_the_view_or_the_board_does_not_run() {
    use commonfabric_core_ir::plan::UNREADABLE;
    use commonfabric_core_verify::REFUSED;
    #[derive(Debug, PartialEq)]
    enum Case {
        Refused,
        Undecodable,
        PartRefused,
    }
    let cases = [
        (true, Case::Refused),
        (true, Case::Undecodable),
        (true, Case::PartRefused),
        (false, Case::Refused),
        (false, Case::Undecodable),
    ];
    for (n, (of_board, case)) in (101..).zip(cases) {
        // Other tests run the same patterns at the same time.
        let board = BOARD
            .replace("s.n=100", &format!("s.n={n}"))
            .replace(
                "export const Board",
                &format!(
                    "const Count = pattern((s:PatternState<{{n:number}}>)=>({{
    [UI]:<b>{n}: {{s.n}}</b>
}}));
export const Board"
                ),
            )
            .replace("<p>{s.n}</p>", "<p><Count n={s.n}/></p>");
        let view = VIEW.replace("s.saved=6", &format!("s.saved={n}"));
        let limits = serde_json::json!({ "sender_role": true });
        let mut spaces = Spaces::configured(limits, &board, &view, &[]).await;
        let broken = |s: &Spaces| interrupt(&s.database(s.board), "INSERT ON events");
        spaces.restart(broken).await;
        let event = spaces.exported("addOne", []);
        send(&mut spaces, &event).await;
        assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);

        let shape = if of_board {
            &spaces.board_shape
        } else {
            &spaces.view_shape
        };
        let mut plan = PlanHash(shape.plan_hash.0);
        if case == Case::PartRefused {
            plan = refused_plans::linked_by(&spaces.database(spaces.board), plan);
        }
        let list = match case {
            Case::Undecodable => &UNREADABLE,
            Case::Refused | Case::PartRefused => &REFUSED,
        };
        list.lock().unwrap().insert(plan);
        let repaired = |s: &Spaces| repair(&s.database(s.board));
        spaces.restart(repaired).await;
        let waited = reply(&mut spaces.tab, event).await;
        let later = spaces.verb("addOne", []).await;
        // This handler reads the board before it calls it, and gets the answer
        // for a removed one.
        let reads = spaces.verb("addSame", []).await;
        let class = if of_board {
            ReasonClass::NotFound
        } else {
            ReasonClass::Unavailable
        };
        assert_eq!(refused(&reads), Some(class), "{case:?} {reads:?}");
        if of_board {
            // Whoever may only send learns the reason too.
            spaces.role(Some(Role::Sender)).await;
            let sent = spaces.verb("addOne", []).await;
            assert_eq!(
                refused(&sent),
                Some(ReasonClass::Unavailable),
                "{case:?} {sent:?}"
            );
            spaces.role(None).await;
            let hidden = spaces.verb("addOne", []).await;
            assert_eq!(
                refused(&hidden),
                Some(ReasonClass::NotFound),
                "{case:?} {hidden:?}"
            );
            spaces.role(Some(Role::Writer)).await;
        } else {
            spaces.count(0.0).await;
        }
        for called in [&waited, &later] {
            assert_eq!(
                refused(called),
                Some(ReasonClass::Unavailable),
                "{case:?} {called:?}"
            );
        }

        list.lock().unwrap().remove(&plan);
        spaces.restart(|_| ()).await;
        let called = spaces.verb("addOne", []).await;
        assert_eq!(refused(&called), None, "{case:?} {called:?}");
        spaces.count(1.0).await;
        spaces.stop().await;
    }
}

#[tokio::test]
async fn a_waiting_call_runs_when_a_request_opens_only_the_caller() {
    let mut spaces = Spaces::new(VIEW).await;
    assert_eq!(refused(&spaces.verb("addOne", []).await), None);
    spaces.restart(|s| stuck(s, 2, s.board.0, 1)).await;
    let event = spaces.exported("addOne", []);
    send(&mut spaces, &event).await;
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    spaces
        .restart(|s| {
            let remove = "DELETE FROM outgoing_calls WHERE record=x''";
            assert_eq!(s.database(s.view).execute(remove, []).unwrap(), 1);
            let catalog = s.dir.path().join("spaces/catalog.sqlite");
            let catalog = rusqlite::Connection::open(catalog).unwrap();
            for space in [s.view, s.board] {
                catalog
                    .execute("DELETE FROM active WHERE space_id=?", [space.0])
                    .unwrap();
            }
        })
        .await;
    // Asking about the original press reaches only the view.
    assert_eq!(refused(&reply(&mut spaces.tab, event).await), None);
    spaces.count(2.0).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_waiting_call_runs_when_a_request_opens_the_board() {
    opened_board(Spaces::new(VIEW).await, 2).await;
}

#[tokio::test]
async fn a_waiting_call_runs_when_the_called_board_is_a_home() {
    let mut spaces = Spaces::new(VIEW).await;
    let server = spaces.server.as_ref().unwrap();
    let (_, board, _) = installed(server, 1, BOARD, &[]).await;
    spaces.board = board;
    find(server, &mut spaces.owner, board).await;
    let receiver = spaces.receiver();
    let connect = spaces.exported("connect", [receiver]);
    assert_eq!(refused(&reply(&mut spaces.owner, connect).await), None);
    opened_board(spaces, 1).await;
}

/// Reading the board opens it. The view gets no request.
async fn opened_board(mut spaces: Spaces, actor: u8) {
    let file = spaces.file(spaces.board);
    let away = file.with_extension("away");
    let closed = |s: &Spaces| {
        // A server opens the spaces at its start that were open when it stopped.
        let catalog = s.dir.path().join("spaces/catalog.sqlite");
        let catalog = rusqlite::Connection::open(catalog).unwrap();
        let parked = "DELETE FROM active WHERE space_id=?";
        catalog.execute(parked, [s.board.0]).unwrap();
        fs::rename(&file, &away).unwrap();
    };
    spaces.restart(closed).await;
    spaces.tab = spaces.server.as_ref().unwrap().connect(actor).await;
    let event = spaces.exported("addOne", []);
    send(&mut spaces, &event).await;
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    // This request waits for its turn behind the delivery that is running.
    let server = spaces.server.as_ref().unwrap();
    let mut refused = server.connect(1).await;
    let (space, instance) = spaces.board;
    let count = export(&spaces.board_shape, "n").id;
    exchange(&mut refused, subscription(space, instance, count)).await;
    fs::rename(&away, &file).unwrap();
    // The board stays closed until the server tries to open it again. The call
    // can then run before this session sees the board.
    let mut watcher = server.connect(1).await;
    let shown = loop {
        let request = subscription(space, instance, count);
        let reply = exchange(&mut watcher, request).await;
        match ServerMessage::decode(&reply).unwrap() {
            ServerMessage::First(first) => break first.rows,
            reply => tokio::time::sleep(busy_for(&reply).unwrap()).await,
        }
    };
    if !contains_value(&shown, Value::Number(1.0_f64.to_bits())) {
        receive(&mut watcher).await;
    }
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// An upgrade of the view does not hide a call that an open page made.
#[tokio::test]
async fn a_page_with_an_older_plan_gets_the_outcome_of_its_call() {
    let mut spaces = Spaces::new(VIEW).await;
    let broken = |s: &Spaces| interrupt(&s.database(s.board), "INSERT ON events");
    spaces.restart(broken).await;
    spaces.tab = spaces.page(2).await;
    let mut event = spaces.press("addOne");
    send(&mut spaces, &event).await;
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    event.plan = Some([9; 32]);
    send(&mut spaces, &event).await;
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    let repaired = |s: &Spaces| repair(&s.database(s.board));
    spaces.restart(repaired).await;
    spaces.tab = spaces.page(2).await;
    let called = reply(&mut spaces.tab, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// Adds calls to a stopped view that stay without an outcome, because their
/// records cannot be read.
fn stuck(spaces: &Spaces, person: u8, destination: [u8; 32], calls: i64) {
    let made = spaces.database(spaces.view).execute(
        "WITH RECURSIVE n(i) AS (VALUES (1) UNION ALL SELECT i+1 FROM n WHERE i<?)
         INSERT INTO outgoing_calls(principal, target, event, destination, record)
         SELECT ?, zeroblob(32), randomblob(32), ?, x'' FROM n",
        rusqlite::params![calls, id(person).as_slice(), destination.as_slice()],
    );
    assert_eq!(made.unwrap(), calls as usize);
}

#[tokio::test]
async fn a_person_can_make_a_call_while_many_others_wait() {
    let mut spaces = Spaces::new(VIEW).await;
    assert_eq!(refused(&spaces.verb("addOne", []).await), None);
    spaces.restart(|s| stuck(s, 2, s.board.0, 100)).await;
    let event = spaces.exported("addOne", []);
    send(&mut spaces, &event).await;
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    let removed = |s: &Spaces| {
        let removed = "DELETE FROM outgoing_calls WHERE record=x''";
        let removed = s.database(s.view).execute(removed, []);
        assert_eq!(removed.unwrap(), 100);
    };
    spaces.restart(removed).await;
    let called = reply(&mut spaces.tab, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(2.0).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_does_not_wait_for_the_calls_of_another_person() {
    let mut spaces = Spaces::new(VIEW).await;
    assert_eq!(refused(&spaces.verb("addOne", []).await), None);
    let waiting = |s: &Spaces| stuck(s, 1, s.board.0, 1);
    spaces.restart(waiting).await;
    let called = spaces.verb("addOne", []).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(2.0).await;
    spaces.stop().await;
}

/// Makes a call that the board runs while the view cannot record the outcome.
async fn unsettled(spaces: &mut Spaces) -> EventMessage {
    assert_eq!(refused(&spaces.verb("addOne", []).await), None);
    let broken = |s: &Spaces| interrupt(&s.database(s.view), "DELETE ON outgoing_calls");
    spaces.restart(broken).await;
    let count = export(&spaces.board_shape, "n").id;
    let mut watcher = spaces.server.as_ref().unwrap().connect(1).await;
    subscribe(&mut watcher, spaces.board, count).await;
    let event = spaces.exported("addOne", []);
    send(spaces, &event).await;
    receive(&mut watcher).await;
    spaces.count(2.0).await;
    event
}

/// The answer to `event` once the view can record outcomes again.
async fn recovered(spaces: &mut Spaces, event: EventMessage) -> Outcome {
    let repaired = |s: &Spaces| repair(&s.database(s.view));
    spaces.restart(repaired).await;
    reply(&mut spaces.tab, event).await
}

#[tokio::test]
async fn a_call_runs_once_when_recording_its_outcome_fails() {
    let mut spaces = Spaces::new(VIEW).await;
    let event = unsettled(&mut spaces).await;
    let called = recovered(&mut spaces, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.count(2.0).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_that_ran_is_reported_as_committed_after_the_board_is_removed() {
    let mut spaces = Spaces::new(VIEW).await;
    let event = unsettled(&mut spaces).await;
    // The space keeps another instance, which holds its pattern.
    let lineage = Value::Bytes(vec![42; 32]);
    let inputs = Value::Record(Default::default());
    let another = [(1, lineage), (2, inputs), (3, Value::Bool(false))];
    let changes = [
        (
            SpaceVerbId::Instantiate,
            arguments(&another.into()).unwrap(),
        ),
        (SpaceVerbId::Remove, one(spaces.board.1)),
    ];
    for (verb, arguments) in changes {
        let nonce = spaces.next();
        let change = super::event(spaces.home, nonce, verb, arguments, None);
        let changed = reply(&mut spaces.owner, change).await;
        assert_eq!(refused(&changed), None, "{changed:?}");
    }
    let called = recovered(&mut spaces, event).await;
    assert_eq!(refused(&called), None, "{called:?}");
    spaces.stop().await;
}

#[tokio::test]
async fn a_call_whose_space_was_deleted_has_no_known_outcome() {
    let mut spaces = Spaces::new(VIEW).await;
    let event = unsettled(&mut spaces).await;
    let nonce = spaces.next();
    let delete = SpaceVerb::Delete(spaces.home.0);
    commit(&mut spaces.owner, spaces.home, nonce, delete).await;
    let called = recovered(&mut spaces, event).await;
    assert_eq!(refused(&called), Some(ReasonClass::Expired), "{called:?}");
    spaces.stop().await;
}

#[tokio::test]
async fn a_waiting_call_needs_access_when_it_runs() {
    let mut spaces = Spaces::new(VIEW).await;
    let broken = |s: &Spaces| interrupt(&s.database(s.board), "INSERT ON events");
    spaces.restart(broken).await;
    let event = spaces.exported("addOne", []);
    send(&mut spaces, &event).await;
    assert_eq!(settled(&mut spaces, &event).await, SettledState::Admitted);
    let revoked = |s: &Spaces| {
        repair(&s.database(s.board));
        let mut store = commonfabric_core_store::binding::Store::open(s.file(s.board)).unwrap();
        store.set_member(person(2), None).unwrap();
    };
    spaces.restart(revoked).await;
    let called = reply(&mut spaces.tab, event).await;
    assert_eq!(refused(&called), Some(ReasonClass::NotFound), "{called:?}");
    spaces.count(0.0).await;
    spaces.stop().await;
}

#[tokio::test]
async fn a_delegation_limited_to_sender_calls_only_verbs_that_admit_senders() {
    let mut spaces = sending(serde_json::json!({})).await;
    spaces.role(Some(Role::Writer)).await;
    let mut limited = agent(&spaces, scope(&[10, 11], Covered::All, Ceiling::Sender)).await;
    let add = spaces.call(true, "add", vec![Argument::Number(Number::new(1.0))]);
    let sent = reply(&mut limited, add).await;
    assert_eq!(refused(&sent), None, "{sent:?}");
    let ordinary = spaces.exported("addOne", []);
    assert!(refused(&reply(&mut limited, ordinary).await).is_some());
    let owner = spaces.call(true, "reset", vec![]);
    assert!(refused(&reply(&mut limited, owner).await).is_some());
    spaces.count(1.0).await;
    spaces.stop().await;
}

/// An agent calls the view. Its verb calls a board in another space and
/// the board calls the counter it created there. All three verbs need to
/// be in the delegation, whichever writer the test server uses.
#[tokio::test]
async fn event_paths_preserve_the_scope_of_a_nested_call_to_another_space() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let mut spaces = with_counter().await;
    let mut verbs = vec![
        (spaces.view_shape.lineage.0, "addOne".into()),
        (spaces.board_shape.lineage.0, "add".into()),
    ];
    verbs.sort();
    let denied = scope(&[10, 11], Covered::Only(verbs.clone()), Ceiling::Writer);
    let counter = spaces
        .database(spaces.board)
        .query_row(
            "SELECT id FROM instances WHERE id<>?",
            [spaces.board.1],
            |row| row.get(0),
        )
        .unwrap();
    let shape = described(&mut spaces.tab, (spaces.board.0, counter)).await;
    verbs.push((shape.lineage.0, "put".into()));
    verbs.sort();
    let permitted = scope(&[10, 11], Covered::Only(verbs), Ceiling::Writer);
    let calls = [
        (
            denied,
            spaces.exported("addOne", []),
            Some(ReasonClass::SCOPE),
        ),
        (permitted, spaces.exported("addOne", []), None),
    ];
    spaces.stop().await;
    let mut other = tempfile::tempdir().unwrap();
    stopped::copy_world(spaces.dir.path(), other.path());
    let count = Arc::new(AtomicUsize::new(0));
    let mut results = vec![];
    for writer in [None, Some(count.clone())] {
        let config = Server::delegations(SessionConfig::default());
        let server = Server::with_writer(spaces.dir.path(), 99, config, writer).await;
        spaces.owner = server.connect(1).await;
        spaces.server = Some(server);
        let mut frames = vec![];
        for (grant, event, expected) in &calls {
            let mut client = agent(&spaces, grant.clone()).await;
            let (frame, outcome) = answer(&mut client, event.clone()).await;
            assert_eq!(refused(&outcome), *expected, "{outcome:?}");
            spaces
                .count(if expected.is_some() { 0.0 } else { 1.0 })
                .await;
            frames.push(frame);
        }
        spaces.stop().await;
        let rows = [spaces.board, spaces.view].map(|space| stopped::rows(&spaces.file(space)));
        results.push((frames, rows));
        std::mem::swap(&mut spaces.dir, &mut other);
    }
    assert_eq!(count.load(Ordering::Relaxed), 0);
    assert_eq!(results[0], results[1]);
}

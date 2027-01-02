//! A part of a page that looks up the viewer's name or profile by itself.

use super::{
    cross_space_verbs::described,
    edited_roles::{answer, press},
    instance_bindings::{address, instance, open_view, pattern, root_instance},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_ir::plan::Number;
use commonfabric_core_protocol::{
    argument::{Argument, encode_arguments},
    describe::Type,
};

const TYPES: &str = r#"
import {pattern,handler,UI,isUnavailable,type PatternState,type Default,type Wish,type InstanceRef,type Principal,type Text,type Writable,type PerSession,type RequiresIntegrity,type CurrentPrincipal} from "@commonfabric/pattern-language";
type ProfileView = {profile?:{principal:Principal;displayName:string}};
type Name = {name?:Wish<string,"home","title">};
type Own = {profile?:Wish<InstanceRef<ProfileView>,"home","profile">};
type Count = {count?:Wish<number,"home","title">};
type Attested = RequiresIntegrity<string,readonly [{kind:"represents-principal";subject:CurrentPrincipal}]>;
"#;

/// Each part comes after the parts that it uses.
const PARTS: [(&str, &str); 13] = [
    (
        "ByName",
        r#"
const ByName = pattern((s:PatternState<Name>)=>({[UI]:<p>{s.name ?? "no name"}</p>}));
"#,
    ),
    (
        "ByProfile",
        r#"
const ByProfile = pattern((s:PatternState<Own>)=>({[UI]:<p>{
    s.profile===undefined ? "no profile" : isUnavailable(s.profile.profile) ? "unavailable"
        : s.profile.profile?.displayName ?? "empty"}</p>}));
"#,
    ),
    (
        "Kept",
        r#"
const Kept = pattern((s:PatternState<Name & {own:PerSession<Default<string,"Kept">>}>)=>({[UI]:<p>{s.own}{s.name ?? "no name"}{
    isUnavailable(s.name) ? "unavailable" : ""}</p>}));
"#,
    ),
    (
        "Held",
        r#"
const Held = pattern((s:PatternState<{name?:string;own:PerSession<Default<string,"Kept">>}>)=>({
    [UI]:<p>{s.own}{s.name ?? "no name"}</p>}));
"#,
    ),
    (
        "Outer",
        r#"
const Outer = pattern((_s:PatternState<{}>)=>({[UI]:<section><ByName/><ByProfile/></section>}));
"#,
    ),
    (
        "Row",
        r#"
const Row = pattern((s:PatternState<{text:string}>)=>({[UI]:<li>{s.text}<ByName/><ByProfile/></li>}));
"#,
    ),
    // The home offers a text.
    (
        "Number",
        r#"
const Number = pattern((s:PatternState<Count>)=>({[UI]:<p>{s.count===undefined ? "no name" : "counted"}</p>}));
"#,
    ),
    (
        "Guarded",
        r#"
const Guarded = pattern((s:PatternState<Count>)=>({[UI]:<p>{
    isUnavailable(s.count) ? "unavailable" : s.count===undefined ? "no name" : "counted"}</p>}));
"#,
    ),
    (
        "Given",
        r#"
const Given = pattern((s:PatternState<{count?:number}>)=>({[UI]:<p>{s.count===undefined ? "no name" : "counted"}</p>}));
"#,
    ),
    (
        "Computed",
        r#"
const Computed = pattern((s:PatternState<{known:boolean}>)=>({[UI]:<p>{s.known ? "counted" : "no name"}</p>}));
"#,
    ),
    (
        "Passing",
        r#"
const Passing = pattern((s:PatternState<Count>)=>({
    [UI]:<section><i>empty</i><Given count={s.count}/><Computed known={s.count!==undefined}/></section>
}));
"#,
    ),
    (
        "Floor",
        r#"
const Floor = pattern((s:PatternState<{name?:Wish<Attested,"home","title">}>)=>({[UI]:<p>{s.name ?? "no name"}</p>}));
"#,
    ),
    (
        "Motto",
        r#"
const Motto = pattern((s:PatternState<{motto?:Wish<string,"space","motto">}>)=>({[UI]:<p>{s.motto ?? "no motto"}</p>}));
"#,
    ),
];

const HOME: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Default,type Principal} from "@commonfabric/pattern-language";
type ProfileView = {profile?:{principal:Principal;displayName:string}};
type State = {title:Default<string,"Ada">;profiles:Default<{target:InstanceRef<ProfileView>;address:string}[],[]>};
const addProfile = handler<{root:string;target:InstanceRef<ProfileView>},State>(
    ({root,target},s)=>{s.profiles.push({target,address:root});});
const rename = handler<{title:string},Pick<State,"title">>(({title},s)=>{s.title=title;});
export const Home = pattern((s:PatternState<State>)=>({
    addProfile:addProfile(s), rename:rename(s), title:s.title, profile:s.profiles.at(0)?.target
}));
"#;

const PROFILE: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {name:Default<string,"Grace">};
const rename = handler<{name:string},State>(({name},s)=>{s.name=name;});
export const Profile = pattern((s:PatternState<State>,{viewer})=>({
    rename:rename(s), profile:{principal:viewer,displayName:s.name}
}));
"#;

/// The text that the pages of these tests can show.
const SHOWN: [&str; 13] = [
    "Ada",
    "Second",
    "Lovelace",
    "Grace",
    "Hopper",
    "no name",
    "no profile",
    "empty",
    "unavailable",
    "Kept",
    "no motto",
    "counted",
    "not available",
];

/// Sends an event with named arguments to an exported verb, which accepts it.
pub(super) async fn call(
    caller: &mut Socket,
    target: Space,
    verb: &str,
    n: u8,
    arguments: Vec<(&str, Argument)>,
) {
    let refusal = send(caller, target, verb, n, arguments).await;
    assert_eq!(refusal, None, "{verb}");
}

/// Sends an event with named arguments to an exported verb. Returns the class of
/// the refusal, if there is one.
pub(super) async fn send(
    caller: &mut Socket,
    target: Space,
    verb: &str,
    n: u8,
    arguments: Vec<(&str, Argument)>,
) -> Option<ReasonClass> {
    send_on(caller, target, verb, n, arguments, None).await
}

/// Sends an event to the instance as a branch has it, or as the space has it.
pub(super) async fn send_on(
    caller: &mut Socket,
    target: Space,
    verb: &str,
    n: u8,
    arguments: Vec<(&str, Argument)>,
    branch: Option<u64>,
) -> Option<ReasonClass> {
    let reply = verb_reply_on(caller, target, verb, n, arguments, branch).await;
    match &reply
        .outcomes
        .first()
        .or(reply.replies.first())
        .unwrap()
        .kind
    {
        Outcome::Committed { .. } => None,
        Outcome::Refused { reason } => Some(reason.class()),
        other => panic!("{other:?}"),
    }
}

/// Invokes a verb and returns its final outcome, including a handler fault.
pub(super) async fn outcome(
    caller: &mut Socket,
    target: Space,
    verb: &str,
    n: u8,
    arguments: Vec<(&str, Argument)>,
) -> Outcome {
    verb_reply(caller, target, verb, n, arguments)
        .await
        .outcomes[0]
        .kind
        .clone()
}

/// Returns the whole frame so callers can distinguish a rejection from a refusal.
pub(super) async fn verb_reply(
    caller: &mut Socket,
    target: Space,
    verb: &str,
    n: u8,
    arguments: Vec<(&str, Argument)>,
) -> FrameMessage {
    verb_reply_on(caller, target, verb, n, arguments, None).await
}

async fn verb_reply_on(
    caller: &mut Socket,
    target: Space,
    verb: &str,
    n: u8,
    arguments: Vec<(&str, Argument)>,
    branch: Option<u64>,
) -> FrameMessage {
    let describe = Describe {
        request_id: 1,
        space: target.0,
        instance: target.1,
    };
    let described = Described::decode(&exchange(caller, describe.encode().unwrap()).await).unwrap();
    let verb = described.exports.iter().find(|e| e.name == verb).unwrap();
    let Some(Type::Record(fields)) = &verb.event else {
        panic!("{verb:?}")
    };
    let arguments = arguments
        .into_iter()
        .map(|(name, value)| (fields.iter().find(|f| f.name == name).unwrap().id, value))
        .collect();
    let arguments = encode_arguments(&arguments).unwrap();
    let mut message = event(target, n, SpaceVerbId::Leave, arguments, None);
    message.handler = verb.id;
    message.plan = Some(described.plan_hash.0);
    loop {
        let reply = match branch {
            None => invoke(caller, message.clone()).await,
            Some(branch) => {
                let request = ClientMessage::Event(message.clone());
                let bytes = request.encode_scoped(Some(branch)).unwrap();
                let mut bytes = exchange(caller, bytes).await;
                loop {
                    let frame = FrameMessage::decode_batch(&bytes).unwrap().0;
                    if let Some(reply) = frame.replies.first() {
                        assert_eq!(reply.client_event_id, message.client_event_id);
                        break frame;
                    }
                    bytes = receive(caller).await;
                }
            }
        };
        // A reply about a branch has no outcome for the space.
        let outcome = reply.outcomes.first().or(reply.replies.first());
        match &outcome.unwrap().kind {
            Outcome::Busy { retry_after_ms } => {
                let time = std::time::Duration::from_millis((*retry_after_ms).into());
                tokio::time::sleep(time).await;
            }
            _ => return reply,
        }
    }
}

/// Installs a home for the first person and a profile in a space of its own.
async fn home(server: &Server, caller: &mut Socket) -> [Space; 2] {
    offer(server, 1, caller, [(1, HOME), (11, PROFILE)]).await
}

/// Installs a home and a profile, each in a space of `owner`, and adds the
/// profile to the home. The caller is a session of that person.
async fn offer(
    server: &Server,
    owner: u8,
    caller: &mut Socket,
    sources: [(u8, &str); 2],
) -> [Space; 2] {
    let mut installed = vec![];
    for (space, source) in sources {
        let modules = [("main.tsx", source)];
        let bindings = |_: &PlanLock| [].into();
        let (frame, _, _) =
            install_instance_of(server, owner, space, "main.tsx", &modules, bindings, true).await;
        let Value::Bytes(root) = result(&frame) else {
            panic!("{frame:?}")
        };
        installed.push((id(space), root.as_slice().try_into().unwrap()));
    }
    let [home, profile] = installed.try_into().unwrap();
    let address = format!(
        "cf://{}/{}/cfrow1:{}",
        server.addr,
        did(&profile.0),
        hex::encode(profile.1)
    );
    let found = lookup_address(caller, address.clone()).await;
    assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
    let target = Argument::ExternalInstance {
        space: profile.0,
        instance: profile.1,
    };
    let root = Argument::Text(address.as_str().into());
    let arguments = vec![("root", root), ("target", target)];
    call(caller, home, "addProfile", 90, arguments).await;
    [home, profile]
}

/// A page, the home lookup it declares itself, and what its content shows.
struct Page {
    name: &'static str,
    lookup: &'static str,
    content: &'static str,
    shows: &'static [&'static str],
    without_home: &'static [&'static str],
}

const PAGES: [Page; 15] = [
    Page {
        name: "a name",
        lookup: "",
        content: "<ByName/>",
        shows: &["Ada"],
        without_home: &["no name"],
    },
    Page {
        name: "a profile",
        lookup: "",
        content: "<ByProfile/>",
        shows: &["Grace"],
        without_home: &["no profile"],
    },
    Page {
        name: "a name that one use of a part looks up and another is given",
        lookup: "",
        content: "<ByName/>{s.rows.map(row=><ByName name={row.text}/>)}",
        shows: &["Ada", "Second"],
        without_home: &["Second", "no name"],
    },
    // The browser composes this page, because only it has the part's field. It
    // cannot look anything up.
    Page {
        name: "a name in a part that keeps a field",
        lookup: "",
        content: "<Kept/>",
        shows: &["unavailable", "Kept"],
        without_home: &["unavailable", "Kept"],
    },
    Page {
        name: "both beside an editor",
        lookup: "",
        content: "<ByName/><ByProfile/><cf-code-editor $value={s.note} />",
        shows: &["Ada", "Grace"],
        without_home: &["no name", "no profile"],
    },
    Page {
        name: "both in a part of a part",
        lookup: "",
        content: "<Outer/>",
        shows: &["Ada", "Grace"],
        without_home: &["no name", "no profile"],
    },
    Page {
        name: "both in each row",
        lookup: "",
        content: "{s.rows.map(row=><Row text={row.text}/>)}",
        shows: &["Ada", "Ada", "Second", "Grace", "Grace"],
        without_home: &["Second", "no name", "no name", "no profile", "no profile"],
    },
    Page {
        name: "both, which the page looks up too",
        lookup: "name?:Wish<string,\"home\",\"title\">;profile?:Wish<InstanceRef<ProfileView>,\"home\",\"profile\">;",
        content: "<ByName/><ByProfile/><p>{s.name ?? \"no name\"}</p>",
        shows: &["Ada", "Ada", "Grace"],
        without_home: &["no name", "no name", "no profile"],
    },
    Page {
        name: "both, which the page passes on",
        lookup: "name?:Wish<string,\"home\",\"title\">;profile?:Wish<InstanceRef<ProfileView>,\"home\",\"profile\">;",
        content: "<ByName name={s.name}/><ByProfile profile={s.profile}/>",
        shows: &["Ada", "Grace"],
        without_home: &["no name", "no profile"],
    },
    Page {
        name: "a name, which the page passes to a part that keeps a field",
        lookup: "name?:Wish<string,\"home\",\"title\">;",
        content: "<Held name={s.name}/>",
        shows: &["Ada", "Kept"],
        without_home: &["no name", "Kept"],
    },
    // A lookup without a value leaves the rest of its page as it is.
    Page {
        name: "a value of another type",
        lookup: "",
        content: "<i>Kept</i><Number/><Guarded/>",
        shows: &["unavailable", "Kept"],
        without_home: &["no name", "no name", "Kept"],
    },
    Page {
        name: "a value of another type, passed on",
        lookup: "",
        content: "<i>Kept</i><Passing/>",
        shows: &["empty", "Kept"],
        without_home: &["no name", "no name", "empty", "Kept"],
    },
    Page {
        name: "a value below the floor of the part",
        lookup: "",
        content: "<i>Kept</i><Floor/>",
        shows: &["no name", "Kept"],
        without_home: &["no name", "Kept"],
    },
    Page {
        name: "a profile beside failed lookups",
        lookup: "",
        content: "<i>Kept</i><ByProfile/><Passing/>",
        shows: &["Grace", "empty", "Kept"],
        without_home: &["no name", "no name", "no profile", "empty", "Kept"],
    },
    Page {
        name: "a profile beside a space without a root",
        lookup: "",
        content: "<ByProfile/><Motto/>",
        shows: &["Grace", "no motto"],
        without_home: &["no profile", "no motto"],
    },
];

impl Page {
    /// Includes only the parts that the content uses. An unused pattern would
    /// be a second candidate for the entry.
    fn source(&self) -> String {
        let mut parts = String::new();
        for (name, source) in PARTS.iter().rev() {
            let used = format!("<{name}");
            if self.content.contains(&used) || parts.contains(&used) {
                parts.insert_str(0, source);
            }
        }
        format!(
            "{TYPES}{parts}export const Page = pattern((s:PatternState<{{\
             note:Default<Text,\"\">;rows:Default<{{text:string}}[],[{{text:\"Row\"}},{{text:\"Second\"}}]>;{}}}>)=>({{\
             [UI]:<div>{}</div>}}));",
            self.lookup, self.content
        )
    }
}

/// A page in the first viewer's browser.
pub(super) struct Tab {
    pub(super) socket: Socket,
    browser: commonfabric_core_abi::Core,
    /// The message that opened the page.
    pub(super) first: Vec<u8>,
    /// Every message about the page, one after the other.
    received: Vec<u8>,
    delivered: u64,
    subscription: u32,
    pub(super) missing: usize,
    pub(super) viewless: usize,
}

impl Tab {
    /// Opens a page and returns what it paints first.
    pub(super) async fn open(
        server: &Server,
        page: &str,
        app: Space,
        lock: &PlanLock,
    ) -> (Self, Vec<u8>) {
        let features = &["base", "failed-parts"];
        Self::open_as(server, features, page, app, lock).await
    }

    /// Opens a page in a browser that understands these features.
    pub(super) async fn open_as(
        server: &Server,
        understands: &[&str],
        page: &str,
        app: Space,
        lock: &PlanLock,
    ) -> (Self, Vec<u8>) {
        let url = format!("ws://{}/ws", server.addr);
        let understands = understands.iter().map(|&name| name.into()).collect();
        let kind = socket::browser();
        let (socket, _) = socket::open_with_features(url, 1, kind, None, understands).await;
        Self::show(socket, page, app, lock).await
    }

    /// Opens a page on a connection and returns what it paints first.
    pub(super) async fn show(
        socket: Socket,
        page: &str,
        app: Space,
        lock: &PlanLock,
    ) -> (Self, Vec<u8>) {
        Self::show_on(socket, page, app, lock, None).await
    }

    /// Opens a page as a branch has it, or as the space has it.
    pub(super) async fn show_on(
        socket: Socket,
        page: &str,
        app: Space,
        lock: &PlanLock,
        branch: Option<u64>,
    ) -> (Self, Vec<u8>) {
        let shown = Self::attempt_on(socket, app, lock, branch).await;
        shown.unwrap_or_else(|reason| panic!("{page}: {reason:?}"))
    }

    /// Opens a page, or gives the reason why the server does not.
    pub(super) async fn attempt(
        socket: Socket,
        app: Space,
        lock: &PlanLock,
    ) -> Result<(Self, Vec<u8>), Refusal> {
        Self::attempt_on(socket, app, lock, None).await
    }

    async fn attempt_on(
        socket: Socket,
        app: Space,
        lock: &PlanLock,
        branch: Option<u64>,
    ) -> Result<(Self, Vec<u8>), Refusal> {
        let mut tab = Self {
            socket,
            browser: Default::default(),
            first: vec![],
            received: vec![],
            delivered: 0,
            subscription: 100,
            missing: 0,
            viewless: 0,
        };
        let view = lock.views.active["entry#Page.[UI]"];
        let request = ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap();
        let request = request.encode_scoped(branch).unwrap();
        let reply = open_view(&mut tab.socket, request).await;
        if let ServerMessage::Refusal(refusal) = reply {
            return Err(refusal.reason);
        }
        assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
        tab.first = reply.encode().unwrap();
        let mut render = tab.paint(&tab.first.clone());
        tab.open_parts(&mut render, branch).await;
        Ok((tab, render))
    }

    /// Opens the addresses in a drawing, as separate subscriptions on this session.
    async fn open_parts(&mut self, render: &mut Vec<u8>, branch: Option<u64>) {
        use commonfabric_core_exec::client::views::Opening;
        let mut pending: Vec<_> = socket::part_addresses(render)
            .into_iter()
            .map(|part| (1, part))
            .collect();
        while let Some((depth, (opening, space, instance))) = pending.pop() {
            if depth > 16 {
                continue;
            }
            self.subscription += 1;
            let choice = if opening == Opening::Public {
                Choice::Public
            } else {
                Choice::Private
            };
            let options = ReadOptions {
                page: Some(choice),
                ..Default::default()
            };
            let ClientMessage::Subscribe(mut part) =
                ClientMessage::decode(&subscription(space, instance, 0)).unwrap()
            else {
                panic!()
            };
            part.sub_id = self.subscription;
            part.request_id = self.subscription;
            let bytes = part.encode_scoped(&options, branch).unwrap();
            match open_view(&mut self.socket, bytes).await {
                ServerMessage::First(first) => {
                    assert_eq!(first.sub_id, self.subscription);
                    let bytes = ServerMessage::First(first).encode().unwrap();
                    let shown = self.paint(&bytes);
                    pending.extend(
                        socket::part_addresses(&shown)
                            .into_iter()
                            .map(|part| (depth + 1, part)),
                    );
                    render.extend(shown);
                }
                ServerMessage::Refusal(r)
                    if matches!(r.reason, Refusal::NotFound | Refusal::Refused) =>
                {
                    self.missing += 1
                }
                ServerMessage::Refusal(r) if r.reason == Refusal::NoView => self.viewless += 1,
                reply => panic!("{reply:?}"),
            }
        }
    }

    /// Presses a button of the open page that runs a handler without arguments.
    pub(super) async fn press(
        &mut self,
        describer: &mut Socket,
        page: Space,
        lock: &PlanLock,
        handler: &str,
        n: u8,
    ) -> Outcome {
        let none = encode_arguments(&Default::default()).unwrap();
        let mut message = event(page, n, SpaceVerbId::Leave, none, None);
        message.handler = lock.handlers.active[&format!("entry#{handler}")];
        message.plan = Some(described(describer, page).await.plan_hash.0);
        press(&mut self.socket, &message).await;
        answer(&mut self.socket, &message).await
    }

    /// Reads messages as the browser of a session with `mount-reuse` does, until one
    /// paints the text. Returns the size of that message.
    async fn reuse(&mut self, text: &str, removed: Option<&str>) -> usize {
        loop {
            let message = timeout(std::time::Duration::from_secs(20), self.socket.next()).await;
            let message = message.expect(text).expect(text).unwrap();
            let Message::Binary(message) = message else {
                continue;
            };
            let mut message = message.to_vec();
            // The host marks a frame whose windows can refer to the policy before.
            assert_eq!(message[5], 5);
            message[5] = 0x55;
            let render = self.paint(&message);
            if paints(&render, text) && !removed.is_some_and(|name| paints(&render, name)) {
                return message.len();
            }
        }
    }

    /// Whether a message had the text, painted or not.
    pub(super) fn received(&self, text: &str) -> bool {
        super::cross_space_verbs::holds(&self.received, text)
    }

    pub(super) fn paint(&mut self, message: &[u8]) -> Vec<u8> {
        self.received.extend(message);
        // The core counts deliveries. The socket also counts refusals,
        // for example when the preceding instance has no view.
        self.delivered += 1;
        let mut delivery = message.to_vec();
        delivery[10..18].copy_from_slice(&self.delivered.to_le_bytes());
        socket::paint(&mut self.browser, &delivery)
    }

    /// Waits until the open page has painted each text, and returns what it
    /// painted last.
    pub(super) async fn follow(&mut self, page: &str, mut texts: Vec<&str>) -> Vec<u8> {
        let mut render = vec![];
        while !texts.is_empty() {
            let update = self.socket.next();
            let Ok(message) = timeout(std::time::Duration::from_secs(20), update).await else {
                panic!("{page}: no view with {texts:?}")
            };
            let message = match message {
                Some(Ok(Message::Binary(message))) => message,
                Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                other => panic!("{page}: {other:?} before a view with {texts:?}"),
            };
            render = self.paint(&message);
            self.open_parts(&mut render, None).await;
            texts.retain(|text| !paints(&render, text));
        }
        render
    }
}

pub(super) fn paints(render: &[u8], text: &str) -> bool {
    times(render, text) > 0
}

pub(super) fn times(render: &[u8], text: &str) -> usize {
    let text: Vec<_> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
    let parts = render.windows(text.len());
    parts.filter(|part| *part == text).count()
}

/// The painted texts that say what the lookups of a page found, each as often
/// as it is painted.
fn shown(render: &[u8]) -> Vec<&'static str> {
    let mut shown = vec![];
    for text in SHOWN {
        shown.extend(std::iter::repeat_n(text, times(render, text)));
    }
    shown
}

/// Installs each page. An installation ends the open sessions of the space, so
/// it comes before the first tab.
async fn installed(owner: &mut Socket, space: Space) -> Vec<(&'static Page, Space, PlanLock)> {
    let mut pages = vec![];
    for (n, page) in PAGES.iter().enumerate() {
        let n = 2 * n as u8 + 1;
        let lock = pattern(owner, space, &page.source(), n).await;
        let app = instance(owner, space, &lock, n + 1, &[]).await;
        pages.push((page, app, lock));
    }
    pages
}

#[tokio::test]
async fn a_part_finds_what_the_viewers_home_offers() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let [home, profile] = home(&server, &mut owner).await;
    let mut tabs = vec![];
    for (page, app, lock) in installed(&mut owner, space).await {
        let (tab, first) = Tab::open(&server, page.name, app, &lock).await;
        assert_eq!(shown(&first), page.shows, "{}", page.name);
        tabs.push((page, tab));
    }
    // Every open view follows a change of what the home offers.
    let text = |s: &str| Argument::Text(s.into());
    let title = vec![("title", text("Lovelace"))];
    call(&mut owner, home, "rename", 91, title).await;
    let name = vec![("name", text("Hopper"))];
    call(&mut owner, profile, "rename", 92, name).await;
    for (page, mut tab) in tabs {
        let renamed = [("Ada", "Lovelace"), ("Grace", "Hopper")].into_iter();
        let texts = renamed.filter(|(old, _)| page.shows.contains(old));
        tab.follow(page.name, texts.map(|(_, new)| new).collect())
            .await;
    }
}

#[tokio::test]
async fn a_part_finds_nothing_for_a_viewer_without_a_home() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    for (page, app, lock) in installed(&mut owner, space).await {
        let (_, first) = Tab::open(&server, page.name, app, &lock).await;
        assert_eq!(shown(&first), page.without_home, "{}", page.name);
    }
}

/// A profile that reads for a person has a home of its own, which offers its
/// own profile and no name. The person's home offers the name.
#[tokio::test]
async fn a_part_finds_the_own_profile_of_a_viewer_that_reads_for_a_person() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    commit(
        &mut owner,
        space,
        80,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    home(&server, &mut owner).await;
    let own = HOME.replace(" title:s.title,", "");
    let other = PROFILE.replace("Grace", "Hopper");
    let mut viewer = server.connect(2).await;
    offer(&server, 2, &mut viewer, [(2, &own), (13, &other)]).await;
    let both = PAGES.iter().filter(|page| {
        ["both in a part of a part", "both, which the page passes on"].contains(&page.name)
    });
    let mut pages = vec![];
    for (n, page) in both.enumerate() {
        let n = 2 * n as u8 + 1;
        let lock = pattern(&mut owner, space, &page.source(), n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        pages.push((page.name, app, lock));
    }
    assert_eq!(pages.len(), 2);
    let grant = observations::read_grant(1, false);
    for (page, app, lock) in pages {
        let url = format!("ws://{}/ws", server.addr);
        let (socket, _) = socket::open_with_reader(url, 2, socket::browser(), Some(&grant)).await;
        let (_, first) = Tab::show(socket, page, app, &lock).await;
        assert_eq!(shown(&first), ["Ada", "Hopper"], "{page}");
    }
}

const ROOT: &str = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {motto:Default<string,"Festina lente">};
const rename = handler<{motto:string},State>(({motto},s)=>{s.motto=motto;});
export const Root = pattern((s:PatternState<State>)=>({rename:rename(s), motto:s.motto}));
"#;

/// What each page and its parts look up. The root of the space offers a motto
/// but no banner.
const MOTTO_TYPES: &str = r#"
import {pattern,UI,isUnavailable,type PatternState,type Wish,type InstanceRef} from "@commonfabric/pattern-language";
type Lookups = {motto?:Wish<string,"space","motto">; banner?:Wish<string,"space","banner">};
type Own = {profile?:Wish<InstanceRef<{displayName:string}>,"home","profile">};
"#;
const MOTTO_PARTS: [(&str, &str); 2] = [
    (
        "<Lines/>",
        r#"
const Lines = pattern((s:PatternState<Lookups>)=>({
    [UI]:<p>{isUnavailable(s.motto) ? "unavailable" : s.motto ?? "no motto"}<i>{s.banner ?? "no banner"}</i></p>
}));
"#,
    ),
    (
        "<ByProfile/>",
        r#"
const ByProfile = pattern((s:PatternState<Own>)=>({[UI]:<p>{s.profile?.displayName ?? "no profile"}</p>}));
"#,
    ),
];
/// The content of each page, and the texts that it shows.
const MOTTOS: [(&str, [&str; 2]); 3] = [
    (
        r#"{s.motto ?? "no motto"}<i>{s.banner ?? "no banner"}</i>"#,
        ["Festina lente", "no banner"],
    ),
    ("<Lines/>", ["Festina lente", "no banner"]),
    ("<ByProfile/><Lines/>", ["Festina lente", "no banner"]),
];

/// Creates a space with a root and with pages of these contents. Returns the space, its
/// root and the pages.
async fn mottos<'a>(
    server: &Server,
    owner: &mut Socket,
    root: &str,
    contents: impl IntoIterator<Item = &'a str>,
) -> (Space, Space, Vec<(Space, PlanLock)>) {
    let modules = [("main.tsx", root)];
    let (frame, _, space) =
        install_instance(server, 12, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let root = (space.0, root.as_slice().try_into().unwrap());
    let mut pages = vec![];
    for (n, content) in contents.into_iter().enumerate() {
        let n = 2 * n as u8 + 20;
        let parts = MOTTO_PARTS
            .iter()
            .filter(|(used, _)| content.contains(used));
        let parts: String = parts.map(|(_, source)| *source).collect();
        let source = format!(
            "{MOTTO_TYPES}{parts}export const Page = pattern((s:PatternState<Lookups>)=>({{\
             [UI]:<main>{content}</main>}}));"
        );
        let lock = pattern(owner, space, &source, n).await;
        pages.push((instance(owner, space, &lock, n + 1, &[]).await, lock));
    }
    (space, root, pages)
}

#[tokio::test]
async fn a_part_finds_what_the_root_of_the_space_offers() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let contents = MOTTOS.map(|(content, _)| content);
    let (_, root, pages) = mottos(&server, &mut owner, ROOT, contents).await;
    let mut tabs = vec![];
    for ((content, shows), (app, lock)) in MOTTOS.into_iter().zip(pages) {
        let (tab, first) = Tab::open(&server, content, app, &lock).await;
        let texts = ["Festina lente", "unavailable", "no motto", "no banner"];
        let shown = texts.into_iter().filter(|text| paints(&first, text));
        assert_eq!(shown.collect::<Vec<_>>(), shows, "{content}");
        tabs.push((content, tab));
    }
    let motto = Argument::Text("Carpe diem".into());
    call(&mut owner, root, "rename", 91, vec![("motto", motto)]).await;
    for (content, mut tab) in tabs {
        tab.follow(content, vec!["Carpe diem"]).await;
    }
}

/// The page names each card and has a place for its view.
const VIEWLESS: &str = r#"
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState} from "@commonfabric/pattern-language";
interface Shown {title:string}
type State = {cards:Default<{card:InstanceRef<Shown>}[],[]>};
const Plain = pattern((s:PatternState<{name:string}>)=>({title:s.name}));
const Drawn = pattern((s:PatternState<{name:string}>)=>({title:s.name,[UI]:<b>{s.name}</b>}));
const plain = handler<{name:string},State>(({name},s)=>{
    const card:InstanceRef<Shown> = Plain({name}); s.cards.push({card});
});
const drawn = handler<{name:string},State>(({name},s)=>{
    const card:InstanceRef<Shown> = Drawn({name}); s.cards.push({card});
});
export const Page = pattern((s:PatternState<State>)=>({
    plain:plain(s),drawn:drawn(s),[UI]:<ul>{s.cards.map(c=><li>{c.card.title}{c.card}</li>)}</ul>
}));
"#;

#[tokio::test]
async fn a_page_names_a_created_instance_that_has_no_view() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, VIEWLESS, 20).await;
    let app = instance(&mut owner, space, &lock, 21, &[]).await;
    for (n, name) in [(30, "plain"), (31, "drawn")] {
        let title = Argument::Text(name.into());
        call(&mut owner, app, name, n, vec![("name", title)]).await;
    }
    let (tab, render) = Tab::open(&server, "the page", app, &lock).await;
    assert_eq!(tab.viewless, 1);
    let texts = [
        "plain",
        "drawn",
        "This page does not exist, or you cannot open it.",
    ];
    assert_eq!(texts.map(|text| times(&render, text)), [1, 2, 0]);
}

/// The root of the space offers a motto that only one person may read. A page and its
/// part show it to this person, and say to another member that it is unavailable, whether
/// or not the page shows an instance.
#[tokio::test]
async fn a_part_finds_a_private_text_of_the_root_only_for_its_reader() {
    const PRIVATE: &str = r#"
import {pattern,handler,type Confidential,type Default,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {motto:Confidential<Default<string,"Festina lente">,Owner>};
type Offers = {rename:Verb<{motto:string}>; motto:Confidential<string,Owner>};
const rename = handler<{motto:string},State>(({motto},s)=>{s.motto=motto;});
export const Root = pattern((s:PatternState<State>):Offers=>({rename:rename(s), motto:s.motto}));
"#;
    const OWN: &str = r#"<b>{isUnavailable(s.motto) ? "unavailable" : s.motto ?? "no motto"}</b>"#;
    let both = format!("{OWN}<ByProfile/><Lines/>");
    let contents = [(OWN, 1), ("<Lines/>", 1), (&both, 2)];

    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let root = PRIVATE.replace("OWNER", &did(&id(1)));
    let sources = contents.map(|(content, _)| content);
    let (space, _, pages) = mottos(&server, &mut owner, &root, sources).await;
    let member = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 80, member).await;
    let url = format!("ws://{}/ws", server.addr);
    for ((content, count), (app, lock)) in contents.into_iter().zip(&pages) {
        for (reader, text, other) in [
            (2, "unavailable", "Festina lente"),
            (1, "Festina lente", "unavailable"),
        ] {
            let socket = socket::authenticate_url(url.clone(), reader).await;
            let (_, first) = Tab::show(socket, content, *app, lock).await;
            let shows = [text, other, "no motto"].map(|text| times(&first, text));
            assert_eq!(shows, [count, 0, 0], "{reader}: {content}");
        }
        // Nothing beside the texts of the page has the motto either.
        let mut socket = socket::authenticate_url(url.clone(), 2).await;
        let view = lock.views.active["entry#Page.[UI]"];
        let reply = open_view(&mut socket, subscription(app.0, app.1, view)).await;
        assert!(!paints(&reply.encode().unwrap(), "Festina"), "{content}");
    }
}

/// The server composes the pages with an editor, and gives each instance that
/// they show labels of its own.
#[tokio::test]
async fn every_instance_that_a_page_shows_reads_the_members_of_the_space() {
    const TYPES: &str = r#"
import {pattern,members,UI,type JSX,type PatternState,type InstanceRef,type Default,type Text} from "@commonfabric/pattern-language";
type Shown = InstanceRef<{[UI]:JSX.Element}>;
type Named = {name:Default<string,"">};
const Count = pattern((s:PatternState<{name:string}>)=>({[UI]:<p>{`${s.name} ${members().length}`}</p>}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let mut shown = vec![];
    for (n, content) in [
        (1, "<p>{`${s.name} ${members().length}`}</p>"),
        (4, "<Count name={s.name}/>"),
    ] {
        let source = format!(
            "{TYPES}const Page = pattern((s:PatternState<Named>)=>({{[UI]:{content}}}));
export default Page;"
        );
        let lock = pattern(&mut owner, space, &source, n).await;
        for n in [n + 1, n + 2] {
            let name = Value::text(&format!("shown {n}").as_str().into());
            shown.push(instance(&mut owner, space, &lock, n, &[("name", name)]).await);
        }
    }

    let editor = "<cf-code-editor $value={s.note}/>";
    let all = "<i>{`all ${members().length}`}</i>";
    let part = "<Count name=\"part\"/>";
    let mut failed = vec![];
    for (n, content) in [
        String::new(),
        all.into(),
        part.into(),
        editor.into(),
        [editor, all].concat(),
        [editor, part].concat(),
    ]
    .into_iter()
    .enumerate()
    {
        let source = format!(
            "{TYPES}type State = {{note:Default<Text,\"abc\">;a:Shown;b:Shown;c:Shown;d:Shown}};
const Page = pattern((s:PatternState<State>)=>({{[UI]:<main>{content}{{s.a}}{{s.b}}{{s.c}}{{s.d}}</main>}}));
export default Page;"
        );
        let n = 10 * (n as u8 + 1);
        let lock = pattern(&mut owner, space, &source, n).await;
        let bound: Vec<_> = ["a", "b", "c", "d"]
            .into_iter()
            .zip(&shown)
            .map(|(name, &instance)| (name, address(&server, instance)))
            .collect();
        let app = instance(&mut owner, space, &lock, n + 1, &bound).await;
        let (_, painted) = Tab::open(&server, "Page", app, &lock).await;
        let texts = ["shown 2 1", "shown 3 1", "shown 5 1", "shown 6 1"];
        let shows = texts.map(|text| paints(&painted, text));
        let own = [(all, "all 1"), (part, "part 1")];
        let own = own.map(|(source, text)| paints(&painted, text) == content.contains(source));
        if shows != [true; 4] || own != [true; 2] {
            failed.push((content, shows, own));
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

const GREETING: &str = r#"
import {pattern,handler,UI,type Default,type InstanceRef,type JSX,type PatternState,type PerUser} from "@commonfabric/pattern-language";
const Greeting = pattern((s:PatternState<{name:string}>)=>({result:`Hello ${s.name}`}));
type Greets = InstanceRef<{result:string;[UI]?:JSX.Element}>;
const Shown = pattern((s:PatternState<{greeting:Greets}>)=>({[UI]:<p>{s.greeting.result}</p>}));
const Around = pattern((s:PatternState<{greeting:Greets}>)=>({[UI]:<section><Shown greeting={s.greeting}/></section>}));
const Card = pattern((s:PatternState<{name:string}>)=>{
    const greeting = Greeting({name:s.name});
    return {[UI]:<li><Shown greeting={greeting}/></li>};
});
type State = {name:Default<string,"Ada">;mine:PerUser<Default<string,"nobody">>;people:Default<{name:string}[],[{name:"Bea"},{name:"Cyd"}]>};
const rename = handler<{name:string},State>(({name},s)=>{s.name=name;});
const own = handler<{name:string},State>(({name},s)=>{s.mine=name;});
const hire = handler<{name:string},State>(({name},s)=>{s.people.push({name});});
"#;

/// A page creates an instance that has only computed values, and passes it to a
/// part. The part can pass it on, or can itself be the one that creates it.
#[tokio::test]
async fn a_part_shows_what_an_instance_without_a_page_computes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let reader = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 80, reader).await;
    // The person who renames sees the third column. Everybody else sees the last one.
    let pages = [
        (
            "<Shown greeting={shared}/>",
            "Hello Ada",
            "Hello Eve",
            "Hello Eve",
        ),
        (
            "<Around greeting={shared}/>",
            "Hello Ada",
            "Hello Eve",
            "Hello Eve",
        ),
        (
            "<Card name={s.name}/>",
            "Hello Ada",
            "Hello Eve",
            "Hello Eve",
        ),
        (
            "<Shown greeting={private_}/>",
            "Hello nobody",
            "Hello Eve",
            "Hello nobody",
        ),
        (
            "<ul>{s.people.map((one)=><Card name={one.name}/>)}</ul>",
            "Hello Cyd",
            "Hello Eve",
            "Hello Eve",
        ),
        (
            "<Shown greeting={shared}/><Shown greeting={private_}/>",
            "Hello nobody",
            "Hello Eve",
            "Hello nobody",
        ),
    ];
    let mut failed = vec![];
    for (n, (content, before, after, others)) in pages.into_iter().enumerate() {
        let n = 10 * n as u8 + 20;
        let created = ["shared", "private_"].into_iter().zip(["name", "mine"]);
        let created: String = created
            .filter(|(name, _)| content.contains(name))
            .map(|(name, field)| format!("const {name} = Greeting({{name:s.{field}}});"))
            .collect();
        let source = format!(
            "{GREETING}export const Page = pattern((s:PatternState<State>)=>{{{created}\
             return {{rename:rename(s),own:own(s),hire:hire(s),[UI]:<main>{content}</main>}};}});\
             export default Page;"
        );
        let page = async {
            let lock = pattern(&mut owner, space, &source, n).await;
            let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
            let (mut tab, first) = Tab::open(&server, content, app, &lock).await;
            assert_eq!(times(&first, before), 1, "{content}");
            let verb = if content.contains("people") {
                "hire"
            } else if content.contains("private_") {
                "own"
            } else {
                "rename"
            };
            let name = Argument::Text("Eve".into());
            call(&mut owner, app, verb, n + 2, vec![("name", name)]).await;
            tab.follow(content, vec![after]).await;

            let url = format!("ws://{}/ws", server.addr);
            let socket = socket::authenticate_url(url, 2).await;
            let (_, first) = Tab::show(socket, content, app, &lock).await;
            assert_eq!(times(&first, others), 1, "{content}");
        };
        if attempt(page).await.is_err() {
            failed.push(content);
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// Several instances of one pattern, created by parts of one pattern or by the page.
/// Each part shows what its own instance computes.
#[tokio::test]
async fn parts_show_their_own_instances_of_one_pattern() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let cards = "<Card name={s.name}/>{s.people.map((one)=><Card name={one.name}/>)}";
    let two = "<Shown greeting={shared}/><Shown greeting={private_}/>";
    let created =
        "const shared = Greeting({name:s.name}); const private_ = Greeting({name:s.mine});";
    for (n, (created, content, before, after)) in [
        (
            "",
            cards,
            vec!["Ada", "Bea", "Cyd"],
            vec!["Eve", "Bea", "Cyd"],
        ),
        (created, two, vec!["Ada", "nobody"], vec!["Eve", "nobody"]),
    ]
    .into_iter()
    .enumerate()
    {
        let n = 10 * n as u8 + 20;
        let source = format!(
            "{GREETING}export const Page = pattern((s:PatternState<State>)=>{{{created}\
             return {{rename:rename(s),[UI]:<main>{content}</main>}};}});\
             export default Page;"
        );
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        for names in [before, after] {
            let (_, painted) = Tab::open(&server, content, app, &lock).await;
            for name in &names {
                let text = format!("Hello {name}");
                assert_eq!(times(&painted, &text), 1, "{text}: {content}");
            }
            assert_eq!(times(&painted, "Hello "), names.len(), "{content}");
            if names[0] == "Ada" {
                let name = Argument::Text("Eve".into());
                call(&mut owner, app, "rename", n + 2, vec![("name", name)]).await;
            }
        }
    }
}

/// Reports a panic, so that a test can go on with its next page.
async fn attempt<T>(page: impl Future<Output = T>) -> std::thread::Result<T> {
    futures_util::FutureExt::catch_unwind(std::panic::AssertUnwindSafe(page)).await
}

/// A link that a person may not follow does not take the rest of such a page away.
#[tokio::test]
async fn a_private_link_beside_an_instance_without_a_page_withholds_only_itself() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let reader = SpaceVerb::Grant(person(2), Role::Reader);
    commit(&mut owner, space, 80, reader).await;
    let link = r#"link:Confidential<Default<string,"mailto:hidden@example.org">,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}]>"#
        .replace("OWNER", &did(&id(1)));
    let greeting = GREETING.replace("type Default,", "type Confidential,type Default,");
    let address = "hidden@example.org";
    let mut failed = vec![];
    for (n, content) in [
        "<a href={s.link}>Link</a><p>Hello {s.name}</p>",
        "<Shown greeting={greeting}/>",
        "<Shown greeting={greeting}/><a href={s.link}>Link</a>",
    ]
    .into_iter()
    .enumerate()
    {
        let n = 10 * n as u8 + 20;
        let created = match content.contains("{greeting}") {
            true => "const greeting = Greeting({name:s.name});",
            false => "",
        };
        let source = format!(
            "{greeting}export const Page = pattern((s:PatternState<{{name:Default<string,\"Ada\">;{link}}}>)=>{{\
             {created}return {{[UI]:<main>{content}</main>}};}});\
             export default Page;"
        );
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        for person in [1, 2] {
            let page = async {
                let url = format!("ws://{}/ws", server.addr);
                let socket = socket::authenticate_url(url, person).await;
                let (_, first) = Tab::show(socket, "a private link", app, &lock).await;
                assert_eq!(times(&first, "Ada"), 1);
                let mut parts = first.windows(address.len());
                let found = paints(&first, address) || parts.any(|part| part == address.as_bytes());
                assert_eq!(found, person == 1 && content.contains("link"));
            };
            if attempt(page).await.is_err() {
                failed.push((content, person));
            }
        }
    }
    assert!(failed.is_empty(), "{failed:#?}");
}

/// The server reads the instances of a space for such a page. The identity of the
/// instance that the page makes comes from the query all the same.
#[tokio::test]
async fn an_instance_without_a_page_works_beside_a_list_of_instances() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let greeting = GREETING
        .replace("type Default,", "type Default,type Members,")
        .replace(
            "type State = {",
            "interface Named {label:string}\ntype State = {cards:Members<Named>;",
        );
    let source = format!(
        "{greeting}export const Page = pattern((s:PatternState<State>)=>{{\
         const greeting = Greeting({{name:s.name}});\
         return {{[UI]:<main><Shown greeting={{greeting}}/>\
         {{s.cards.map(card=><b>{{card.label}}</b>)}}</main>}};}});export default Page;"
    );
    let modules = [("main.tsx", source.as_str())];
    let (made, lock, space) =
        install_instance(&server, 10, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&made) else {
        panic!("{made:?}")
    };
    let app = (space.0, root.as_slice().try_into().unwrap());
    let (_, first) = Tab::open(&server, "a page with a list", app, &lock).await;
    assert_eq!(times(&first, "Hello Ada"), 1);
}

/// Each row of the list shows a part that shows another part.
const NESTED: &str = r#"
import {handler,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {rows:Default<{name:string}[],[]>};
const Name = pattern((s:PatternState<{name:string}>)=>({[UI]:<b>{s.name}</b>}));
const Row = pattern((s:PatternState<{name:string}>)=>({[UI]:<p><Name name={s.name}/></p>}));
const add = handler<{name:string;count:number},State>(({name,count},s)=>{
    for (let n = 0; n < count; n++) s.rows.push({name:`${name} ${n}`});
});
const remove = handler<{name:string},State>(({name},s)=>{
    for (const row of s.rows) if (row.name===name) s.rows.remove(row);
});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), remove:remove(s), [UI]:<div>
        <b>{`size ${s.rows.length}!`}</b>
        <ul>{s.rows.map(r=><li><Row name={r.name}/></li>)}</ul>
    </div>
}));
"#;

/// CONN-5. A new row moves the parts of the other rows. The server refers to them in a
/// few bytes, and the browser shows them in their new places.
#[tokio::test]
async fn a_new_row_does_not_send_the_parts_of_the_others_again() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, NESTED, 1).await;
    let app = instance(&mut owner, space, &lock, 2, &[]).await;
    let mut n = 10;
    let mut additions = vec![];
    let mut removals = vec![];
    let mut stored = 0;
    for rows in [10, 100] {
        let more = |name: &str, count: usize| {
            let count = Argument::Number(Number::new(count as f64));
            vec![("name", Argument::Text(name.into())), ("count", count)]
        };
        call(&mut owner, app, "add", n, more("row", rows - stored)).await;
        stored = rows;
        let features = ["base", "mount-reuse", "mount-moves"];
        let (mut tab, _) = Tab::open_as(&server, &features, "the page", app, &lock).await;
        let new = format!("new {rows}");
        call(&mut owner, app, "add", n + 1, more(&new, 1)).await;
        additions.push(tab.reuse(&format!("{new} 0"), None).await);
        let later = format!("later {rows}");
        call(&mut owner, app, "add", n + 2, more(&later, 1)).await;
        tab.reuse(&format!("{later} 0"), None).await;
        for (name, left) in [(new, rows + 1), (later, rows)] {
            let removed = format!("{name} 0");
            let args = vec![("name", Argument::Text(removed.as_str().into()))];
            n += 1;
            call(&mut owner, app, "remove", n + 2, args).await;
            // An unchanged row can be absent from an incremental paint.
            removals.push(tab.reuse(&format!("size {left}!"), Some(&removed)).await);
        }
        n += 3;
    }
    // Two parts for each row, with at most twelve bytes for each part.
    let growth = 90 * 2 * 12 + 100;
    assert!(additions[1] <= additions[0] + growth, "{additions:?}");
    for i in 0..2 {
        assert!(removals[i + 2] <= removals[i] + growth, "{removals:?}");
    }
    server.stop().await;
}

/// The root of a Home, which offers a value of the person who looks at it.
const COUNTER: &str = r#"
import {pattern,handler,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {mine:PerUser<Default<number,0>>};
const count = handler<void,State>((_,s)=>{s.mine += 1;});
export const Page = pattern((s:PatternState<State>)=>({count:count(s), shown:`mine ${s.mine}`}));
"#;

/// Looks the value up from another instance in the Home. The instance that can
/// be absent makes the directory compute the page.
const LOOKUP: &str = r#"
import {pattern,isUnavailable,UI,type InstanceRef,type PatternState,type Wish} from "@commonfabric/pattern-language";
type State = {topic?:InstanceRef<{title:string}>; shown?:Wish<string,"home","shown">};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]:<main><b>{s.shown===undefined||isUnavailable(s.shown)?"nothing":`home ${s.shown}`}</b>
        <p>{s.topic===undefined||isUnavailable(s.topic.title)?"no topic":s.topic.title}</p></main>
}));
"#;

#[tokio::test]
async fn an_open_page_in_a_home_follows_what_it_looks_up_there() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let modules = [("main.tsx", COUNTER)];
    let made = install_instance(&server, 1, "main.tsx", &modules, |_| [].into(), true);
    let (frame, _, space) = made.await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let root: Space = (space.0, root.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let lock = pattern(&mut owner, space, LOOKUP, 21).await;
    let app = instance(&mut owner, space, &lock, 22, &[]).await;
    let page = "a page in the Home";
    let (mut tab, first) = Tab::open(&server, page, app, &lock).await;
    assert!(paints(&first, "home mine 0"));
    for n in 1..=2 {
        invoke_unit(&mut owner, root, "count", 30 + n).await;
        tab.follow(page, vec![&format!("home mine {n}")]).await;
    }
    server.stop().await;
}

const BOARD: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type InstanceRef,type PerSession} from "@commonfabric/pattern-language";
type Shown = {title:string};
type State = {notes:Default<{note:InstanceRef<Shown>}[],[]>};
const Form = pattern((s:PatternState<{own:PerSession<Default<string,"Kept">>}>)=>({[UI]:<i>{s.own}</i>}));
const add = handler<{note:InstanceRef<Shown>},State>(({note},s)=>{s.notes.push({note});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), [UI]:<main><Form/>{s.notes.map(({note})=><section>{note}</section>)}</main>
}));
"#;

const NOTE: &str = r#"
import {pattern,UI,type PatternState,type Default} from "@commonfabric/pattern-language";
export const Note = pattern((s:PatternState<{text:Default<string,"Ada">}>)=>({title:s.text,[UI]:<p>{s.text}</p>}));
"#;

/// The directory draws the page of an instance that is not the root of its space.
#[tokio::test]
async fn a_part_keeps_a_field_beside_the_instances_that_the_page_shows() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, space) = setup(&server).await;
    let lock = pattern(&mut owner, space, NOTE, 1).await;
    let note = instance(&mut owner, space, &lock, 2, &[]).await;
    let lock = pattern(&mut owner, space, BOARD, 3).await;
    let board = instance(&mut owner, space, &lock, 4, &[]).await;
    let (_, first) = Tab::open(&server, "without a note", board, &lock).await;
    assert_eq!(shown(&first), ["Kept"]);
    let note = vec![("note", Argument::Handle(note.1))];
    call(&mut owner, board, "add", 90, note).await;
    let (_, first) = Tab::open(&server, "with a note", board, &lock).await;
    assert_eq!(shown(&first), ["Ada", "Kept"]);
}

/// A browser that draws a part needs the columns of its session fields. The
/// engine serves these pages, or the directory. The directory serves another
/// instance that has a place for instances, and each page that shows the answer
/// of a model.
#[tokio::test]
async fn a_tab_draws_a_part_with_a_session_field_on_each_page() {
    const NOTES: &str = "{s.notes.map(({note})=><section>{note}</section>)}";
    const ANSWER: &str = r#"<b>{generateText({prompt:""}).result ?? "no answer"}</b>"#;
    for beside in [NOTES, "", ANSWER] {
        let source = BOARD.replace(NOTES, beside);
        let source = source.replace("{pattern,", "{pattern,generateText,");
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let modules = [("main.tsx", source.as_str())];
        let (mut owner, lock, space) = save_first(&server, 1, 1, "main.tsx", &modules, true).await;
        let root = root_instance(&mut owner, space, &lock, 2).await;
        let other = instance(&mut owner, space, &lock, 3, &[]).await;
        for (page, app) in [("the root", root), ("another instance", other)] {
            let features = ["base", "presence", "parts"];
            let (_, first) = Tab::open_as(&server, &features, page, app, &lock).await;
            let missing = times(&first, "This page does not exist");
            assert_eq!(
                (shown(&first), missing),
                (vec!["Kept"], 0),
                "{page}: {source}"
            );
        }
        server.stop().await;
    }
}

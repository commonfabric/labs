//! A part of a page that looks up the viewer's name or profile by itself.

use super::{
    instance_bindings::{address, instance, open_view, pattern},
    *,
};
use commonfabric_core_compiler::PlanLock;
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
const SHOWN: [&str; 12] = [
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
];

/// Sends an event with named arguments to an exported verb.
pub(super) async fn call(
    caller: &mut Socket,
    target: Space,
    verb: &str,
    n: u8,
    arguments: Vec<(&str, Argument)>,
) {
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
        let reply = invoke(caller, message.clone()).await;
        match reply.outcomes[0].kind {
            Outcome::Busy { retry_after_ms } => {
                tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
            }
            Outcome::Committed { .. } => return,
            _ => panic!("{reply:?}"),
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
    socket: Socket,
    browser: commonfabric_core_abi::Core,
}

impl Tab {
    /// Opens a page and returns what it paints first.
    pub(super) async fn open(
        server: &Server,
        page: &str,
        app: Space,
        lock: &PlanLock,
    ) -> (Self, Vec<u8>) {
        let url = format!("ws://{}/ws", server.addr);
        let socket = socket::authenticate_url(url, 1).await;
        Self::show(socket, page, app, lock).await
    }

    /// Opens a page on a connection and returns what it paints first.
    pub(super) async fn show(
        socket: Socket,
        page: &str,
        app: Space,
        lock: &PlanLock,
    ) -> (Self, Vec<u8>) {
        let mut tab = Self {
            socket,
            browser: Default::default(),
        };
        let view = lock.views.active["entry#Page.[UI]"];
        let reply = open_view(&mut tab.socket, subscription(app.0, app.1, view)).await;
        assert!(
            matches!(reply, ServerMessage::First(_)),
            "{page}: {reply:?}"
        );
        let render = tab.paint(&reply.encode().unwrap());
        (tab, render)
    }

    fn paint(&mut self, message: &[u8]) -> Vec<u8> {
        let reply = self.browser.deliver(message);
        assert!(reply.starts_with(b"CRAB\x01\x00"), "{reply:?}");
        let clock = [b"CRAB\x01".as_slice(), &0f64.to_le_bytes()].concat();
        let render = self.browser.tick(&clock);
        assert!(render.starts_with(b"CRAB\x01\x00"), "{render:?}");
        render
    }

    /// Waits until the open page has painted each text.
    pub(super) async fn follow(&mut self, page: &str, mut texts: Vec<&str>) {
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
            let render = self.paint(&message);
            texts.retain(|text| !paints(&render, text));
        }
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
    // A page that shows an instance has no value of the root.
    ("<ByProfile/><Lines/>", ["unavailable", "no banner"]),
];

#[tokio::test]
async fn a_part_finds_what_the_root_of_the_space_offers() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let modules = [("main.tsx", ROOT)];
    let (frame, _, space) =
        install_instance(&server, 12, "main.tsx", &modules, |_| [].into(), true).await;
    let Value::Bytes(root) = result(&frame) else {
        panic!("{frame:?}")
    };
    let root = (space.0, root.as_slice().try_into().unwrap());
    let mut pages = vec![];
    for (n, (content, shows)) in MOTTOS.iter().enumerate() {
        let n = 2 * n as u8 + 20;
        let parts = MOTTO_PARTS
            .iter()
            .filter(|(used, _)| content.contains(used));
        let parts: String = parts.map(|(_, source)| *source).collect();
        let source = format!(
            "{MOTTO_TYPES}{parts}export const Page = pattern((s:PatternState<Lookups>)=>({{\
             [UI]:<main>{content}</main>}}));"
        );
        let lock = pattern(&mut owner, space, &source, n).await;
        let app = instance(&mut owner, space, &lock, n + 1, &[]).await;
        pages.push((content, shows, app, lock));
    }
    let mut tabs = vec![];
    for (content, shows, app, lock) in pages {
        let (tab, first) = Tab::open(&server, content, app, &lock).await;
        let texts = ["Festina lente", "unavailable", "no motto", "no banner"];
        let shown = texts.into_iter().filter(|text| paints(&first, text));
        assert_eq!(shown.collect::<Vec<_>>(), shows, "{content}");
        if shows.contains(&"Festina lente") {
            tabs.push((content, tab));
        }
    }
    let motto = Argument::Text("Carpe diem".into());
    call(&mut owner, root, "rename", 91, vec![("motto", motto)]).await;
    for (content, mut tab) in tabs {
        tab.follow(content, vec!["Carpe diem"]).await;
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
        println!("Page {content}");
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
            println!("Page {content} for {person}");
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

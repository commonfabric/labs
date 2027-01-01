//! Instances that find each other, or themselves, through a lookup (XSPACE-59).

use super::{
    cross_space_verbs::{refused, reply, sent},
    instance_bindings::{
        self, bind_input, designate, each_front, instance, pattern, save_as, space_for_root,
    },
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// The most cards that one page reads, one inside the other: its own, and sixteen
/// below it.
const MOST: usize = 17;
/// What the place of an instance or a part shows that is not drawn.
const NOT_DRAWN: &str = "This page does not exist, or you cannot open it.";

/// What a card gives to the one that finds it.
const CARD: &str = "{title:string;finds:string}";
/// The same, with a query and a list.
const CARD_THAT_ANSWERS: &str =
    "{title:string;finds:string;hit:(q:{of:string})=>string;names:{name:string}[]}";

/// A root that offers a text, and the instances of the type `card` added to it as `c0`, `c1`, and
/// so on.
fn home(card: &str) -> String {
    let offers = (0..MOST + 4).map(|n| format!("c{n}:s.cards.at({n})?.card,"));
    r#"
import {pattern,handler,type PatternState,type InstanceRef,type Default} from "@commonfabric/pattern-language";
type Card = CARD;
type State = {cards:Default<{card:InstanceRef<Card>}[],[]>};
const add = handler<{card:InstanceRef<Card>},State>(({card},s)=>{s.cards.push({card});});
export const Home = pattern((s:PatternState<State>)=>({OFFERS mark:"marked",add:add(s)}));
"#
    .replace("OFFERS", &offers.collect::<String>())
    .replace("CARD", card)
}

/// A card that finds another through a lookup, or that stores a reference to it
/// if `finds` is empty. It shows its own title, the title of the card it finds,
/// and what that card finds. Its note is for the first person, who alone reads the
/// spaces.
fn card(finds: &str) -> String {
    let source = r#"
import {pattern,handler,UI,isUnavailable,type PatternState,type InstanceRef,type Confidential,type Default,type Wish} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type State = {title:string;note:Confidential<Default<string,"no note">,Owner>;card?:Wish<InstanceRef<Card>,"home","FINDS">};
const copy = handler<{},State>((_,s)=>{s.note="note: "+(s.card===undefined ? "nothing" : s.card.finds);});
const mark = handler<{},State>((_,s)=>{s.note="note: ";});
export const Page = pattern((s:PatternState<State>)=>({
    copy:copy(s), mark:mark(s), title:s.title,
    finds:s.card===undefined ? "nothing" : isUnavailable(s.card.title) ? "unavailable" : s.card.title,
    [UI]: <ol>
        <li>{s.title}</li>
        <li>{s.card===undefined ? "nothing" : isUnavailable(s.card.title) ? "unavailable" : s.card.title}</li>
        <li>{s.card===undefined ? "nothing" : isUnavailable(s.card.finds) ? "unavailable" : s.card.finds}</li>
        <li>{s.note}</li>
    </ol>
}));
"#
    .replace("FINDS", finds)
    .replace("OWNER", &did(&id(1)));
    if finds.is_empty() {
        source
            .replace(
                r#"card?:Wish<InstanceRef<Card>,"home","">"#,
                "card:InstanceRef<Card>",
            )
            .replace(r#"s.card===undefined ? "nothing" : "#, "")
    } else {
        source
    }
}

/// A [`card`] whose note is for everybody who may read the card.
fn public_card(finds: &str) -> String {
    let note = r#"Default<string,"no note">"#;
    card(finds).replace(&format!("Confidential<{note},Owner>"), note)
}

const TEXTS: [&str; 10] = [
    "Ada",
    "Grace",
    "unavailable",
    "nothing",
    "no note",
    "note: ",
    "marked",
    "no role",
    "role: owner",
    "role: reader",
];

/// Each text of the page, as often as it is painted.
fn shown(render: &[u8]) -> Vec<&'static str> {
    let texts = TEXTS.into_iter();
    texts
        .flat_map(|text| std::iter::repeat_n(text, times(render, text)))
        .collect()
}

struct Cards {
    dir: tempfile::TempDir,
    server: Server,
    owner: Socket,
    home: Space,
    /// The space of the home, which takes patterns and makes instances, and then that of
    /// each card.
    spaces: Vec<Space>,
    cards: Vec<(Space, PlanLock)>,
}

impl Cards {
    /// Makes the first person's home and a card for each entry, which names the
    /// card's space, its title and the export of the home that it looks up. The
    /// home offers the cards in this order. A card of the home's space without a
    /// lookup refers to the card before it.
    async fn new(cards: &[(u8, &str, &str)]) -> Self {
        Self::of(cards, card).await
    }

    async fn of(cards: &[(u8, &str, &str)], card: impl Fn(&str) -> String) -> Self {
        Self::offered(CARD, cards, card).await
    }

    async fn offered(
        kind: &str,
        cards: &[(u8, &str, &str)],
        card: impl Fn(&str) -> String,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":12}"#).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let source = home(kind);
        let modules = [("main.tsx", source.as_str())];
        let (frame, _, space) =
            install_instance_of(&server, 1, 1, "main.tsx", &modules, |_| [].into(), true).await;
        let Value::Bytes(root) = result(&frame) else {
            panic!("{frame:?}")
        };
        let home = (space.0, root.as_slice().try_into().unwrap());
        let mut spaces = vec![space];
        let mut made: Vec<(Space, PlanLock)> = vec![];
        for (n, &(number, title, finds)) in cards.iter().enumerate() {
            let title = Value::text(&title.into());
            let source = card(finds);
            if number == 1 {
                let n = 2 * n as u8 + 20;
                let lock = pattern(&mut owner, space, &source, n).await;
                let mut bindings = vec![("title", title)];
                if finds.is_empty() {
                    bindings.push(("card", Value::Ref(made.last().unwrap().0.1)));
                }
                let app = instance(&mut owner, space, &lock, n + 1, &bindings).await;
                spaces.push(spaces[0]);
                made.push((app, lock));
            } else {
                let bindings = |lock: &PlanLock| {
                    [(lock.exports.active["input:entry#Page.title"], title)].into()
                };
                let modules = [("main.tsx", source.as_str())];
                let (frame, lock, space) =
                    install_instance_of(&server, 1, number, "main.tsx", &modules, bindings, false)
                        .await;
                let Value::Bytes(app) = result(&frame) else {
                    panic!("{frame:?}")
                };
                spaces.push(space);
                made.push(((space.0, app.as_slice().try_into().unwrap()), lock));
            }
        }
        let mut cards = Self {
            dir,
            server,
            owner,
            home,
            spaces,
            cards: made,
        };
        for n in 0..cards.cards.len() {
            cards.offer(cards.cards[n].0, n as u8).await;
        }
        cards
    }

    /// Looks up an instance, so that the owner's events can name it.
    async fn find(&mut self, app: Space) {
        let address = format!(
            "cf://{}/{}/cfrow1:{}",
            self.server.addr,
            did(&app.0),
            hex::encode(app.1)
        );
        let found = lookup_address(&mut self.owner, address).await;
        assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
    }

    /// Adds a card to the home, which offers it as `c` and `n`.
    async fn offer(&mut self, app: Space, n: u8) {
        self.find(app).await;
        let card = if app.0 == self.home.0 {
            Argument::Handle(app.1)
        } else {
            Argument::ExternalInstance {
                space: app.0,
                instance: app.1,
            }
        };
        let card = vec![("card", card)];
        call(&mut self.owner, self.home, "add", 90 + n, card).await;
    }

    /// Opens the page of a card and returns the texts that it paints first.
    async fn open(&self, card: usize) -> Vec<&'static str> {
        let (app, lock) = &self.cards[card];
        shown(&Tab::open(&self.server, "a card", *app, lock).await.1)
    }
}

/// The card is unavailable where its own lookup leads back to it. The page opens
/// again after the server restarts.
#[tokio::test]
async fn a_card_that_finds_itself_opens() {
    let mut cards = Cards::new(&[(1, "Ada", "c0")]).await;
    let expected = ["Ada", "unavailable", "unavailable", "no note"];
    assert_eq!(cards.open(0).await, expected);
    cards.server.stop().await;
    cards.server = Server::start(cards.dir.path(), 99).await;
    assert_eq!(cards.open(0).await, expected);
}

/// Each card shows the other's title. The other card finds this one, which is
/// unavailable there.
#[tokio::test]
async fn two_cards_that_find_each_other_open() {
    let cards = Cards::new(&[(1, "Ada", "c1"), (1, "Grace", "c0")]).await;
    let expected = ["Ada", "Grace", "unavailable", "no note"];
    assert_eq!(cards.open(0).await, expected);
    assert_eq!(cards.open(1).await, expected);
}

/// The same, where the other card stores a reference to this one.
#[tokio::test]
async fn a_card_that_finds_one_that_refers_to_it_opens() {
    let cards = Cards::new(&[(1, "Ada", "c1"), (1, "Grace", "")]).await;
    let expected = ["Ada", "Grace", "unavailable", "no note"];
    assert_eq!(cards.open(0).await, expected);
    assert_eq!(cards.open(1).await, expected);
}

/// The same, where both cards are outside the home's space.
#[tokio::test]
async fn cards_of_two_spaces_that_find_each_other_open() {
    let cards = Cards::new(&[(11, "Ada", "c1"), (12, "Grace", "c0")]).await;
    let expected = ["Ada", "Grace", "unavailable", "no note"];
    assert_eq!(cards.open(0).await, expected);
    assert_eq!(cards.open(1).await, expected);
}

/// The same, where only the other card is outside the home's space.
#[tokio::test]
async fn a_card_in_the_home_and_one_outside_that_find_each_other_open() {
    let mut cards = Cards::new(&[(1, "Ada", "c1"), (12, "Grace", "c0")]).await;
    let expected = ["Ada", "Grace", "unavailable", "no note"];
    assert_eq!(cards.open(0).await, expected);
    assert_eq!(cards.open(1).await, expected);

    // A handler of the card outside reads the one in the home. While it runs, nothing
    // else reads its space, so the card in the home does not find the one outside.
    let app = cards.cards[1].0;
    call(&mut cards.owner, app, "copy", 81, vec![]).await;
    let expected = ["Ada", "Grace", "unavailable", "unavailable", "note: "];
    assert_eq!(cards.open(1).await, expected);
}

/// The home gets the card while the page that looks it up is open.
#[tokio::test]
async fn a_card_that_the_home_gets_later_reaches_an_open_page() {
    let mut cards = Cards::new(&[(12, "Grace", "c1")]).await;
    let (app, lock) = &cards.cards[0];
    let (mut tab, first) = Tab::open(&cards.server, "a card", *app, lock).await;
    assert_eq!(shown(&first), ["Grace", "nothing", "nothing", "no note"]);

    let (home, space) = (cards.home, cards.spaces[0]);
    let lock = pattern(&mut cards.owner, space, &card("c1"), 40).await;
    let title = [("title", Value::text(&"Ada".into()))];
    let added = instance(&mut cards.owner, space, &lock, 41, &title).await;
    let added = vec![("card", Argument::Handle(added.1))];
    call(&mut cards.owner, home, "add", 95, added).await;
    // The added card finds itself.
    let expected = ["Ada", "Grace", "unavailable", "no note"];
    tab.follow("the card", vec!["Ada", "unavailable"]).await;
    assert_eq!(cards.open(0).await, expected);
}

/// A person who loses the access to a card keeps the page that looks it up, and the
/// handlers that do not read the card (LANG-114, VIEW-84).
#[tokio::test]
async fn a_handler_runs_without_the_card_that_it_does_not_read() {
    let mut cards = Cards::new(&[(11, "Ada", "c1"), (12, "Grace", "c0")]).await;
    let (app, other) = (cards.cards[0].0, cards.spaces[2]);
    let grant = SpaceVerb::Grant(person(2), Role::Owner);
    commit(&mut cards.owner, other, 70, grant).await;
    commit(&mut cards.owner, other, 71, SpaceVerb::Leave).await;
    let expected = ["Ada", "unavailable", "unavailable", "no note"];
    assert_eq!(cards.open(0).await, expected);

    let reads = unit_event(&mut cards.owner, app, "copy", 80).await;
    let reply = invoke(&mut cards.owner, reads).await;
    let refused = matches!(reply.outcomes[0].kind, Outcome::Refused { .. });
    assert!(refused, "{reply:?}");
    call(&mut cards.owner, app, "mark", 81, vec![]).await;
    let expected = ["Ada", "unavailable", "unavailable", "note: "];
    assert_eq!(cards.open(0).await, expected);
}

/// A handler of a card reads what its lookup finds, also if that is the card
/// itself.
#[tokio::test]
async fn a_handler_of_a_card_that_finds_itself_runs() {
    let mut cards = Cards::new(&[(1, "Ada", "c0")]).await;
    let app = cards.cards[0].0;
    call(&mut cards.owner, app, "copy", 81, vec![]).await;
    // The note holds what the card finds on its own page.
    let expected = ["Ada", "unavailable", "unavailable", "unavailable", "note: "];
    assert_eq!(cards.open(0).await, expected);
}

#[tokio::test]
async fn a_handler_of_a_card_that_finds_another_runs() {
    let mut cards = Cards::new(&[(1, "Ada", "c1"), (1, "Grace", "c0")]).await;
    let app = cards.cards[0].0;
    call(&mut cards.owner, app, "copy", 81, vec![]).await;
    let expected = ["Ada", "Ada", "Grace", "unavailable", "note: "];
    assert_eq!(cards.open(0).await, expected);
}

/// A page that shows what another card finds, with a text editor if `editing`.
fn page_of_a_card(editing: bool) -> String {
    let source = r#"
import {pattern,UI,type PatternState,type InstanceRef,type Default,type Text} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
export const Page = pattern((s:PatternState<{near:InstanceRef<Card>;body:Default<Text,"">}>)=>({
    [UI]: <ol>EDITOR<li>{"near "+s.near.finds}</li><li>end</li></ol>
}));
"#;
    let editor = "<li><cf-code-editor $value={s.body}/></li>";
    source.replace("EDITOR", if editing { editor } else { "" })
}

/// The home of the page's reader offers the card that the other card finds.
#[tokio::test]
async fn a_page_reads_what_a_card_finds_through_the_home() {
    reads_what_cards_find(false).await;
}

#[tokio::test]
async fn a_page_with_a_text_editor_reads_what_a_card_finds_through_the_home() {
    reads_what_cards_find(true).await;
}

async fn reads_what_cards_find(editing: bool) {
    each_front(|rooted, elsewhere| async move {
        // The home is the root of its space, so no other page is.
        if elsewhere || !rooted {
            reads_what_a_card_finds(editing, rooted, elsewhere).await;
        }
    })
    .await;
}

/// The page and the card that is found are in the home's space, or the page has a
/// space of its own and the card is in one of the third person, who later excludes
/// the reader.
async fn reads_what_a_card_finds(editing: bool, rooted: bool, elsewhere: bool) {
    let mut cards = Cards::new(&[]).await;
    let place = if elsewhere {
        space_for_root(&mut cards.owner).await
    } else {
        cards.spaces[0]
    };
    let source = card("c0");
    let lock = pattern(&mut cards.owner, place, &source, 30).await;
    let title = |title: &str| Value::text(&title.into());
    let near = [("title", title("Ada"))];
    let near = instance(&mut cards.owner, place, &lock, 31, &near).await;

    let mut third = cards.server.connect(3).await;
    let (found, target, input) = if elsewhere {
        let bindings = |lock: &PlanLock| {
            let input = lock.exports.active["input:entry#Page.title"];
            [(input, title("Grace"))].into()
        };
        let modules = [("main.tsx", source.as_str())];
        let (frame, lock, space) =
            install_instance_of(&cards.server, 3, 12, "main.tsx", &modules, bindings, false).await;
        let Value::Bytes(app) = result(&frame) else {
            panic!("{frame:?}")
        };
        let grant = SpaceVerb::Grant(person(1), Role::Reader);
        commit_as(&mut third, space, 32, grant, 3).await;
        let found = (space.0, app.as_slice().try_into().unwrap());
        (found, space, lock.exports.active["input:entry#Page.title"])
    } else {
        let bindings = [("title", title("Grace"))];
        let found = instance(&mut cards.owner, place, &lock, 32, &bindings).await;
        (found, place, lock.exports.active["input:entry#Page.title"])
    };
    cards.offer(found, 0).await;

    let source = page_of_a_card(editing);
    let page = save_as(&mut cards.owner, place, &source, 34, rooted).await;
    let bindings = [("near", Value::Ref(near.1))];
    let app = instance(&mut cards.owner, place, &page, 35, &bindings).await;
    if rooted {
        designate(&mut cards.owner, app).await;
    }
    let (mut tab, first) = Tab::open(&cards.server, "the page", app, &page).await;
    let shows = |render: &[u8], text| (times(render, text), times(render, "end"));
    assert_eq!(shows(&first, "near Grace"), (1, 1));

    let owner = if elsewhere {
        &mut third
    } else {
        &mut cards.owner
    };
    bind_input(owner, target, found.1, input, 36, title("Hopper")).await;
    tab.follow("the page", vec!["near Hopper"]).await;
    if elsewhere {
        commit_as(&mut third, target, 37, SpaceVerb::Revoke(person(1)), 3).await;
        tab.follow("the page", vec!["near unavailable"]).await;
        let (_, first) = Tab::open(&cards.server, "the page", app, &page).await;
        assert_eq!(shows(&first, "near unavailable"), (1, 1));
        assert_eq!(times(&first, "Hopper"), 0);
    }
}

/// While the server cannot open the space of the card that a lookup finds, an event
/// whose handler reads that card waits, and one that does not read it runs (SERVER-36).
#[tokio::test]
async fn only_a_handler_that_reads_the_card_waits_for_its_closed_space() {
    let mut cards = Cards::new(&[(11, "Ada", "c1"), (12, "Grace", "c0")]).await;
    let (app, other) = (cards.cards[0].0, cards.spaces[2]);
    let data = cards.dir.path().join("spaces/data");
    let file = sharded_path(&data, other.0).join("space.sqlite");
    let aside = file.with_extension("aside");
    cards.server.stop().await;
    fs::rename(&file, &aside).unwrap();
    fs::create_dir(&file).unwrap();
    cards.server = Server::start(cards.dir.path(), 99).await;
    cards.owner = cards.server.connect(1).await;

    let mark = unit_event(&mut cards.owner, app, "mark", 80).await;
    // The server answers `busy` while it tries to open the other space.
    let marked = reply(&mut cards.owner, mark).await;
    assert_eq!(refused(&marked), None, "{marked:?}");
    let copy = unit_event(&mut cards.owner, app, "copy", 81).await;
    let answer = sent(&mut cards.owner, &copy).await;
    assert!(matches!(answer, Outcome::Busy { .. }), "{answer:?}");

    fs::remove_dir(&file).unwrap();
    fs::rename(&aside, &file).unwrap();
    let copied = reply(&mut cards.owner, copy).await;
    assert_eq!(refused(&copied), None, "{copied:?}");
    // The note holds what the other card found while the handler ran.
    let expected = ["Ada", "Grace", "unavailable", "unavailable", "note: "];
    assert_eq!(cards.open(0).await, expected);
}

/// A part of a page can find the page that it is on.
#[tokio::test]
async fn a_part_shows_the_page_that_it_is_on() {
    let page = |_: &str| {
        String::from(
            r#"
import {pattern,UI,isUnavailable,type PatternState,type InstanceRef,type Wish} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
const Own = pattern((s:PatternState<{card?:Wish<InstanceRef<Card>,"home","c0">}>)=>({
    [UI]: <li>{s.card===undefined ? "nothing" : isUnavailable(s.card.title) ? "unavailable" : s.card.title}</li>
}));
export const Page = pattern((s:PatternState<{title:string}>)=>({
    title:s.title, finds:"itself", [UI]: <ol><li>{s.title}</li><Own/></ol>
}));
"#,
        )
    };
    let cards = Cards::of(&[(1, "Ada", "c0")], page).await;
    assert_eq!(cards.open(0).await, ["Ada", "Ada"]);
}

/// A session that reads for a person finds what that person's home offers.
#[tokio::test]
async fn a_reader_for_a_person_opens_a_card_that_finds_itself() {
    let cards = Cards::of(&[(1, "Ada", "c0")], public_card).await;
    let (app, lock) = &cards.cards[0];
    let url = format!("ws://{}/ws", cards.server.addr);
    let grant = observations::read_grant(1, false);
    let (viewer, _) = socket::open_with_reader(url, 2, socket::browser(), Some(&grant)).await;
    let (_, first) = Tab::show(viewer, "for a person", *app, lock).await;
    let expected = ["Ada", "unavailable", "unavailable", "no note"];
    assert_eq!(shown(&first), expected);
}

/// A card with many fields that reads the titles of all cards behind it. It
/// stores a reference to the next one if `finds` is empty.
fn wide(finds: &str) -> String {
    let each = |text: fn(usize) -> String| (0..56).map(text).collect::<String>();
    let (card, none) = if finds.is_empty() {
        ("card:InstanceRef<Card>".into(), "")
    } else {
        let card = format!(r#"card?:Wish<InstanceRef<Card>,"home","{finds}">"#);
        (card, "s.card===undefined || ")
    };
    r#"
import {pattern,handler,UI,isUnavailable,type PatternState,type InstanceRef,type Default,type Wish} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
type State = {FIELDS title:string;note:Default<string,"">;CARD};
const copy = handler<{},State>((_,s)=>{s.note="note: "+(NONE isUnavailable(s.card.finds) ? "." : s.card.finds);});
export const Page = pattern((s:PatternState<State>)=>({
    EXPORTS copy:copy(s), title:s.title,
    finds:s.title+(NONE isUnavailable(s.card.finds) ? "." : s.card.finds),
    [UI]: <ol>VIEWS
        <li>{s.title+(NONE isUnavailable(s.card.finds) ? "." : s.card.finds)}</li>
        <li>{s.note}</li>
    </ol>
}));
"#
    .replace("FIELDS", &each(|n| format!("f{n}:Default<string,\"field {n}\">;")))
    .replace("VIEWS", &each(|n| format!("<li>{{s.f{n}}}</li>")))
    .replace("EXPORTS", &each(|n| format!("f{n}:s.f{n},")))
    .replace("CARD", &card)
    .replace("NONE", none)
}

/// Counts the levels that a page reads in each space.
fn read(parts: &[(&str, usize)]) -> String {
    let names = parts.iter().map(|(name, times)| name.repeat(*times));
    names.collect::<String>() + "."
}

impl Cards {
    /// Makes a card named `name` from `source` in a space of its own. Returns the
    /// address of the space, the card and its lock.
    async fn apart(&self, number: u8, name: &str, source: &str) -> (Space, Space, PlanLock) {
        let modules = [("main.tsx", source)];
        let bindings = |lock: &PlanLock| {
            let title = lock.exports.active["input:entry#Page.title"];
            [(title, Value::text(&name.into()))].into()
        };
        let made = install_instance_of(
            &self.server,
            1,
            number,
            "main.tsx",
            &modules,
            bindings,
            false,
        );
        let (frame, lock, space) = made.await;
        let Value::Bytes(app) = result(&frame) else {
            panic!("{frame:?}")
        };
        (space, (space.0, app.as_slice().try_into().unwrap()), lock)
    }

    /// Adds cards named `name` to a space of their own, from the last to the
    /// first. Each stores a reference to the one before it in the list. The home
    /// offers the first card of chain `n` as `c{n}`. The last card of a chain finds
    /// the first one of the chain that was added before, and nothing in chain 0.
    /// Returns the address of the space, the cards and the lock of all but the last.
    async fn chain(
        &mut self,
        n: u8,
        name: &str,
        length: usize,
        card: fn(&str) -> String,
    ) -> (Space, Vec<Space>, PlanLock) {
        let finds = format!("c{}", n.checked_sub(1).unwrap_or(MOST as u8 + 3));
        let (space, last, _) = self.apart(11 + n, name, &card(&finds)).await;
        let mut apps = vec![last];
        let lock = pattern(&mut self.owner, space, &card(""), 20).await;
        for level in 1..length {
            let title = Value::text(&name.into());
            let bindings = [("title", title), ("card", Value::Ref(apps[level - 1].1))];
            let number = 20 + level as u8;
            apps.push(instance(&mut self.owner, space, &lock, number, &bindings).await);
        }
        self.offer(apps[length - 1], n).await;
        (space, apps, lock)
    }
}

/// A page and a handler have the stack for the most levels of a read, each through
/// a lookup by a card with many fields.
#[tokio::test]
async fn the_most_levels_through_lookups_are_read() {
    let finds: Vec<_> = (1..=MOST + 2).map(|n| format!("c{n}")).collect();
    let list: Vec<_> = finds.iter().map(|next| (1, "a", next.as_str())).collect();
    let mut cards = Cards::of(&list, wide).await;
    let (app, lock) = cards.cards[0].clone();
    let expected = read(&[("a", MOST)]);
    let (_, page) = Tab::open(&cards.server, "lookups", app, &lock).await;
    assert_eq!(times(&page, &expected), 1);
    call(&mut cards.owner, app, "copy", 120, vec![]).await;
    let (_, page) = Tab::open(&cards.server, "lookups", app, &lock).await;
    assert_eq!(times(&page, &format!("note: {expected}")), 1);
}

/// A read through several spaces has as many levels as one inside a space. The
/// rest of the page and of the values is there.
#[tokio::test]
async fn a_chain_through_four_spaces_has_as_many_levels_as_one_in_a_space() {
    let mut cards = Cards::of(&[], wide).await;
    cards.chain(0, "d", 12, wide).await;
    let (space, c, _) = cards.chain(1, "c", 12, wide).await;
    cards.chain(2, "b", 12, wide).await;
    let (_, a, lock) = cards.chain(3, "a", 12, wide).await;
    let (_, page) = Tab::open(&cards.server, "a chain", a[11], &lock).await;
    assert_eq!(times(&page, &read(&[("a", 12), ("b", MOST - 12)])), 1);

    // A page reads the last space completely through one card, which leaves the
    // values here. The longer way through another card reads as much of the space
    // as it would without them.
    let near = c[..4].iter().min_by_key(|card| card.1).unwrap();
    let far = c[4..].iter().max_by_key(|card| card.1).unwrap();
    assert!(
        near.1 < far.1,
        "The page reads its cards in the order of their identifiers"
    );
    let both = pattern(&mut cards.owner, space, &both(), 60).await;
    let title = Value::text(&"near ".into());
    let bindings = [
        ("title", title),
        ("far", Value::Ref(far.1)),
        ("card", Value::Ref(near.1)),
    ];
    let app = instance(&mut cards.owner, space, &both, 61, &bindings).await;
    let (_, page) = Tab::open(&cards.server, "two ways", app, &both).await;
    let level = |card: &Space| 1 + c.iter().position(|other| other == card).unwrap();
    let expected = read(&[("c", level(near)), ("d", 12)]);
    assert_eq!(times(&page, &format!("near {expected}")), 1);
    let expected = read(&[("c", level(far)), ("d", MOST - 1 - level(far))]);
    assert_eq!(times(&page, &format!("far {expected}")), 1);
}

/// A card that refers to two others and shows what each of them finds.
fn both() -> String {
    wide("")
        .replace(
            "card:InstanceRef<Card>",
            "card:InstanceRef<Card>;far:InstanceRef<Card>",
        )
        .replace(
            "{s.note}",
            r#"{"far "+(isUnavailable(s.far.finds) ? "." : s.far.finds)}"#,
        )
}

/// A card that also shows the next one.
fn drawn(finds: &str) -> String {
    let next = if finds.is_empty() {
        "{s.card}</ol>"
    } else {
        "</ol>"
    };
    wide(finds).replace("</ol>", next)
}

/// The levels of a window count from the page. The place of a card that is too
/// deep says so, and the cards around it are drawn.
#[tokio::test]
async fn cards_inside_each_other_are_drawn_to_the_same_level() {
    let mut cards = Cards::of(&[], wide).await;
    let (_, a, lock) = cards.chain(0, "a", MOST + 2, drawn).await;
    let (_, page) = Tab::open(&cards.server, "windows", a[MOST + 1], &lock).await;
    for level in 1..=MOST {
        assert_eq!(
            times(&page, &read(&[("a", level)])),
            MOST + 1 - level,
            "{level}"
        );
    }
    assert_eq!(times(&page, NOT_DRAWN), 1);
}

/// What a window reads in another space ends at the same level of the page.
#[tokio::test]
async fn a_window_reads_another_space_to_the_same_level() {
    let mut cards = Cards::of(&[], wide).await;
    cards.chain(0, "b", 12, wide).await;
    let (_, a, lock) = cards.chain(1, "a", 10, drawn).await;
    let (_, page) = Tab::open(&cards.server, "windows", a[9], &lock).await;
    // The deeper a window is, the fewer cards it reads here, so that all of them
    // end at the same card there.
    assert_eq!(times(&page, &read(&[("a", 10), ("b", MOST - 10)])), 1);
    assert_eq!(times(&page, &read(&[("a", 1), ("b", MOST - 10)])), 10);
    assert_eq!(times(&page, &"b".repeat(MOST - 9)), 0);
    assert_eq!(times(&page, NOT_DRAWN), 0);
}

/// The parts of a pattern count as instances do. The server draws the parts of
/// a page if one of them looks something up.
#[tokio::test]
async fn parts_inside_each_other_are_drawn_to_the_same_level() {
    let page = |_: &str| {
        let part = |n: usize| {
            let inner = if n == MOST {
                String::new()
            } else {
                format!("<P{} text={{s.text}}/>", n + 1)
            };
            format!(
                "const P{n} = pattern((s:PatternState<{{text:string}}>)=>({{[UI]: <li>{{\"part {n}\"+s.text}}{inner}</li>}}));\n"
            )
        };
        let parts: String = (1..=MOST).rev().map(part).collect();
        format!(
            r#"
import {{pattern,UI,type PatternState,type InstanceRef,type Wish}} from "@commonfabric/pattern-language";
type Card = {{title:string;finds:string}};
const Own = pattern((s:PatternState<{{card?:Wish<InstanceRef<Card>,"home","c0">}}>)=>({{
    [UI]: <li>{{s.card===undefined ? "nothing" : s.card.title}}</li>
}}));
{parts}
export const Page = pattern((s:PatternState<{{title:string}}>)=>({{
    title:s.title, finds:"", [UI]: <ol><li>{{s.title}}</li><Own/><P1 text=";"/></ol>
}}));
"#
        )
    };
    let cards = Cards::of(&[(1, "Ada", "c0")], page).await;
    let (app, lock) = &cards.cards[0];
    let (_, page) = Tab::open(&cards.server, "parts", *app, lock).await;
    assert_eq!(times(&page, "Ada"), 2);
    assert_eq!(times(&page, &format!("part {};", MOST - 1)), 1);
    assert_eq!(times(&page, &format!("part {MOST};")), 0);
    assert_eq!(times(&page, NOT_DRAWN), 1);
}

/// A page that does not ask whether a card is available keeps all but the texts
/// that need it.
#[tokio::test]
async fn a_card_that_is_not_read_leaves_only_its_own_places_empty() {
    let page = |_: &str| {
        String::from(
            r#"
import {pattern,UI,type PatternState,type InstanceRef,type Wish} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
export const Page = pattern((s:PatternState<{title:string;card?:Wish<InstanceRef<Card>,"home","c0">}>)=>({
    title:s.title, finds:"itself",
    [UI]: <ol>
        <li>{s.title}</li>
        <li>{s.card===undefined ? "nothing" : "found "+s.card.title}</li>
        <li>{s.card===undefined ? "nothing" : "found "+s.card.finds}</li>
        <li>end</li>
    </ol>
}));
"#,
        )
    };
    let cards = Cards::of(&[(1, "Ada", "c0")], page).await;
    let (app, lock) = &cards.cards[0];
    let (_, page) = Tab::open(&cards.server, "unguarded", *app, lock).await;
    let texts = ["Ada", "end", "found", "nothing"].map(|text| times(&page, text));
    assert_eq!(texts, [1, 1, 0, 0]);
}

/// Takes `finds` from another card, and has a title of its own.
const WRAPPER: &str = r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type State = {page:InstanceRef<{finds:string}>;title:string};
export const Page = pattern(({page,title}:PatternState<State>)=>({...page, title}));
"#;

/// A page that reads a wrapper of itself, found and stored, keeps the title that the
/// wrapper has of its own.
#[tokio::test]
async fn a_wrapper_keeps_its_own_fields_where_the_trail_ends() {
    let shown = |card: &str| {
        let field = |name| format!("(isUnavailable({card}.{name}) ? \".\" : {card}.{name})");
        format!("{}+\", \"+{}", field("title"), field("finds"))
    };
    let page = |_: &str| {
        r#"
import {pattern,handler,UI,isUnavailable,type PatternState,type InstanceRef,type Default,type Wish} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
type Entry = {card:InstanceRef<Card>};
type State = {title:string;found?:Wish<InstanceRef<Card>,"home","c1">;cards:Default<Entry[],[]>};
const add = handler<Entry,State>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), title:s.title, finds:"itself",
    [UI]: <ol>
        <li>{s.found===undefined ? "nothing" : "found "+FOUND}</li>
        {s.cards.map(row=><li>{"stored "+STORED}</li>)}
    </ol>
}));
"#
        .replace("FOUND", &shown("s.found"))
        .replace("STORED", &shown("row.card"))
    };
    let mut cards = Cards::of(&[(1, "Ada", "c1")], page).await;
    let (app, lock) = cards.cards[0].clone();
    let wrapper = pattern(&mut cards.owner, cards.spaces[0], WRAPPER, 70).await;
    let bindings = [
        ("page", Value::Ref(app.1)),
        ("title", Value::text(&"Grace".into())),
    ];
    let wrapper = instance(&mut cards.owner, cards.spaces[0], &wrapper, 71, &bindings).await;
    cards.offer(wrapper, 1).await;
    let card = vec![("card", Argument::Handle(wrapper.1))];
    call(&mut cards.owner, app, "add", 72, card).await;
    let (_, page) = Tab::open(&cards.server, "a wrapper", app, &lock).await;
    for shown in ["found Grace, .", "stored Grace, ."] {
        assert_eq!(times(&page, shown), 1, "{shown}");
    }
}

/// A page that lists cards and shows their titles.
const SHELF: &str = r#"
import {pattern,handler,UI,isUnavailable,type PatternState,type InstanceRef,type Default} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
type State = {title:string;cards:Default<{card:InstanceRef<Card>}[],[]>};
const add = handler<{card:InstanceRef<Card>},State>(({card},s)=>{s.cards.push({card});});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), title:s.title, finds:"itself",
    [UI]: <ol>
        <li>{s.title}</li>
        {s.cards.map(row=><li>{isUnavailable(row.card.title) ? "unavailable" : row.card.title}</li>)}
    </ol>
}));
"#;

/// A page that shows the title of one card and the viewer's role in the card's space.
const SINGLE: &str = r#"
import {pattern,handler,UI,isUnavailable,myRole,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
type State = {title:string;card?:InstanceRef<Card>};
const add = handler<{card:InstanceRef<Card>},State>(({card},s)=>{s.card=card;});
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s), title:s.title, finds:"itself",
    [UI]: <ol>
        <li>{s.title}</li>
        <li>{s.card===undefined ? "nothing" : isUnavailable(s.card.title) ? "unavailable" : s.card.title}</li>
        <li>{s.card===undefined ? "nothing" : isUnavailable(myRole(s.card)) ? "no role" : "role: "+myRole(s.card)}</li>
    </ol>
}));
"#;

/// A page that reads a card without asking whether it is available. The space's
/// engine draws it.
const PLAIN: &str = r#"
import {pattern,UI,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
export const Page = pattern((s:PatternState<{title:string;card:InstanceRef<Card>}>)=>({
    title:s.title, finds:s.card.title,
    [UI]: <ol><li>{s.title}</li><li>{s.card.title}</li></ol>
}));
"#;

impl Cards {
    /// Makes a page in space `number`, which the second person may read, and adds
    /// `card` to it.
    async fn shared(
        &mut self,
        number: u8,
        name: &str,
        source: &str,
        card: Option<Space>,
    ) -> (Space, PlanLock) {
        let (space, app, lock) = self.apart(number, name, source).await;
        let reader = SpaceVerb::Grant(person(2), Role::Reader);
        commit(&mut self.owner, space, 80 + number, reader).await;
        if let Some((space, instance)) = card {
            let card = vec![("card", Argument::ExternalInstance { space, instance })];
            call(&mut self.owner, app, "add", 130 + number, card).await;
        }
        (app, lock)
    }

    /// Opens a page and returns its texts, or the reason of the refusal.
    async fn look(
        &self,
        (app, lock): &(Space, PlanLock),
        viewer: u8,
        grant: Option<&[u8]>,
    ) -> String {
        let url = format!("ws://{}/ws", self.server.addr);
        let (socket, _) = socket::open_with_reader(url, viewer, socket::browser(), grant).await;
        match Tab::attempt(socket, *app, lock).await {
            Ok((_, page)) => shown(&page).join(", "),
            Err(reason) => format!("{reason:?}"),
        }
    }
}

/// A session that reads for a person shows the cards of that person's home as the
/// person sees them (IDENT-24), also where only the person may know of the card.
#[tokio::test]
async fn a_reader_for_a_person_sees_the_cards_that_the_person_sees() {
    let cards = Cards::of(&[(1, "Ada", "c1"), (1, "Grace", "")], public_card).await;
    let grant = observations::read_grant(1, false);
    for (n, page) in cards.cards.iter().enumerate() {
        let own = cards.look(page, 1, None).await;
        assert!(own.contains("Ada") && own.contains("Grace"), "{n}: {own}");
        assert_eq!(cards.look(page, 2, Some(&grant)).await, own, "page {n}");
    }

    let plain = |card: &str| {
        if card.is_empty() {
            PLAIN.into()
        } else {
            public_card(card)
        }
    };
    let list = [(1, "Grace", "c9"), (1, "Ada", ""), (1, "Ada", "c0")];
    let mut known = Cards::of(&list, plain).await;
    for protected in [false, true] {
        if protected {
            known.server.stop().await;
            instance_bindings::protect(known.dir.path(), known.cards[0].0);
            known.server = Server::start(known.dir.path(), 99).await;
        }
        for (n, page) in known.cards[1..].iter().enumerate() {
            let own = known.look(page, 1, None).await;
            assert!(own.contains("Grace"), "{n}, {protected}: {own}");
            let read = known.look(page, 2, Some(&grant)).await;
            assert_eq!(read, own, "page {n}, {protected}");
        }
    }
}

/// What a page outside a person's home shows of a card in the home and of one in
/// another space. The card has its place on every page, and "unavailable" stands there
/// if the session may not read it or the page may not show it. Reading for a person
/// gives no role in the card's space (LANG-125).
#[tokio::test]
async fn a_page_outside_a_home_shows_the_cards_that_its_viewer_may_see() {
    let mut cards = Cards::of(&[(1, "Grace", "c9")], public_card).await;
    let kept = cards.cards[0].0;
    let other = cards.shared(12, "Grace", &public_card("c9"), None).await.0;
    cards.find(other).await;
    // Because of the lookup, a session that reads the home for its owner may show the
    // owner's values on this page.
    let beside = SINGLE
        .replace("card?:", "mark?:Wish<string,\"home\",\"mark\">;card?:")
        .replace("type InstanceRef}", "type InstanceRef,type Wish}")
        .replace(
            "</ol>",
            "<li>{isUnavailable(s.mark) ? \"unavailable\" : s.mark ?? \"nothing\"}</li></ol>",
        );
    let pages = [
        ("no card", 13, SHELF.into(), None),
        ("a card of the home", 14, SHELF.into(), Some(kept)),
        ("one card of the home", 15, SINGLE.into(), Some(kept)),
        ("the same beside a lookup", 16, beside, Some(kept)),
        ("a card of a space", 17, SHELF.into(), Some(other)),
        ("one card of a space", 18, SINGLE.into(), Some(other)),
        ("a lookup", 19, public_card("c0"), None),
    ];
    let mut seen = vec![];
    for (name, number, source, card) in pages {
        let page = cards.shared(number, "Ada", &source, card).await;
        let mut texts = vec![
            cards.look(&page, 1, None).await,
            cards.look(&page, 2, None).await,
        ];
        for spaces in [&[1][..], &[1, number]] {
            for bounded in [false, true] {
                let grant = observations::read_grant_for(spaces, bounded);
                texts.push(cards.look(&page, 2, Some(&grant)).await);
            }
        }
        seen.push(format!("{name}: {}", texts.join(" | ")));
    }
    // The owner of the home, another reader of the page, and that reader's sessions
    // that read for the owner: in the home, there with a bound that names nobody, in
    // the home and on the page, and there with this bound. A lookup does not ask the
    // owner's home under a bound that does not name the owner, so it finds nothing.
    let expected = [
        "no card: Ada | Ada | Ada | Ada | Ada | Ada",
        "a card of the home: Ada, Grace | Ada, unavailable | Ada, unavailable \
         | Ada, unavailable | Ada, Grace | Ada, unavailable",
        "one card of the home: Ada, Grace, role: owner | Ada, unavailable, no role \
         | Ada, unavailable, no role | Ada, unavailable, no role \
         | Ada, Grace, no role | Ada, unavailable, no role",
        "the same beside a lookup: Ada, Grace, marked, role: owner \
         | Ada, unavailable, nothing, no role \
         | Ada, Grace, marked, no role | Ada, unavailable, nothing, no role \
         | Ada, Grace, marked, no role | Ada, unavailable, nothing, no role",
        "a card of a space: Ada, Grace | Ada, Grace | Ada, Grace | Ada, Grace \
         | Ada, Grace | Ada, Grace",
        "one card of a space: Ada, Grace, role: owner | Ada, Grace, role: reader \
         | Ada, Grace, role: reader | Ada, Grace, role: reader \
         | Ada, Grace, role: reader | Ada, Grace, role: reader",
        "a lookup: Ada, Grace, nothing, no note | Ada, nothing, nothing, no note \
         | Ada, Grace, nothing, no note | Ada, nothing, nothing, no note \
         | Ada, Grace, nothing, no note | Ada, nothing, nothing, no note",
    ];
    assert_eq!(seen, expected);
}

/// Another person cannot open a card of the home. A session that reads for its
/// owner does, until the grant is revoked.
#[tokio::test]
async fn a_revoked_grant_ends_the_session_that_shows_a_card() {
    let mut cards = Cards::of(&[(1, "Grace", "c9")], public_card).await;
    let page = cards.cards[0].clone();
    assert_eq!(cards.look(&page, 2, None).await, "NotFound");

    let grant = observations::read_grant(1, false);
    let url = format!("ws://{}/ws", cards.server.addr);
    let open = socket::open_with_reader(url, 2, socket::browser(), Some(&grant));
    let (mut tab, first) = Tab::show(open.await.0, "for its owner", page.0, &page.1).await;
    let expected = ["Grace", "nothing", "nothing", "no note"];
    assert_eq!(shown(&first), expected);

    let id = commonfabric_core_identity::ReadDelegation::decode(&grant)
        .unwrap()
        .id;
    let issuer = key(1).did().clone();
    let revoked = commonfabric_core_identity::Revocation::sign(&key(1), issuer, Target::Id(id));
    let revoked = one(revoked.unwrap().encode().unwrap());
    let revoke = event(
        cards.spaces[0],
        81,
        SpaceVerbId::RevokeDelegation,
        revoked,
        None,
    );
    assert_eq!(
        result(&invoke(&mut cards.owner, revoke).await),
        &Value::Unit
    );
    let reason = loop {
        if let Some(Control::Closing { reason, .. }) =
            Control::decode(&receive(&mut tab.socket).await)
        {
            break reason;
        }
    };
    assert!(matches!(
        reason,
        commonfabric_core_abi::session::Closing::Authority
    ));
    let chain = vec![multiplex::control()];
    let again = multiplex::further_at(&mut cards.owner, cards.server.addr, chain, Some(&grant));
    assert!(matches!(again.await.1, Control::Refused { .. }));
}

/// A query and a list that a wrapper takes from an instance that is not read are
/// missing alone, also where the page does not ask for them. The wrapper is found, and
/// stored.
#[tokio::test]
async fn a_query_and_a_list_are_missing_alone_where_the_trail_ends() {
    let shown = |card: &str| {
        r#"
        <li>{ABSENT ? "nothing" : "asked "+CARD.title+", "+(isUnavailable(CARD.hit({of:"hit "})) ? "." : CARD.hit({of:"hit "}))}</li>
        <li>{ABSENT ? "nothing" : "answer "+CARD.hit({of:"hit "})}</li>
        <li>{ABSENT ? "nothing" : isUnavailable(CARD.names) ? "no list" : "a list"}</li>"#
            .replace("ABSENT", "CARD===undefined")
            .replace("CARD", card)
    };
    let page = |_: &str| {
        r#"
import {pattern,handler,UI,isUnavailable,type PatternState,type InstanceRef,type Default,type Wish} from "@commonfabric/pattern-language";
type Card = CARD;
type State = {title:string;names:Default<{name:string}[],[]>;found?:Wish<InstanceRef<Card>,"home","c1">;stored?:InstanceRef<Card>};
const keep = handler<{card:InstanceRef<Card>},State>(({card},s)=>{s.stored=card;});
const name = handler<{},State>((_,s)=>{s.names.push({name:s.title});});
export const Page = pattern((s:PatternState<State>)=>({
    keep:keep(s), name:name(s), title:s.title, finds:"itself",
    names:s.names.map(row=>({name:row.name})),
    hit:(q:{of:string})=>q.of+s.title,
    [UI]: <ol><li>{s.title}</li>FOUNDSTORED<li>end</li></ol>
}));
"#
        .replace("CARD", CARD_THAT_ANSWERS)
        .replace("FOUND", &shown("s.found"))
        .replace("STORED", &shown("s.stored"))
    };
    let mut cards = Cards::offered(CARD_THAT_ANSWERS, &[(1, "Ada", "c1")], page).await;
    let (app, lock) = cards.cards[0].clone();
    call(&mut cards.owner, app, "name", 69, vec![]).await;
    let source = WRAPPER.replace(
        "{finds:string}",
        &CARD_THAT_ANSWERS.replace("title:string;", ""),
    );
    let wrapper = pattern(&mut cards.owner, cards.spaces[0], &source, 70).await;
    let bindings = [
        ("page", Value::Ref(app.1)),
        ("title", Value::text(&"Grace".into())),
    ];
    let wrapper = instance(&mut cards.owner, cards.spaces[0], &wrapper, 71, &bindings).await;
    cards.offer(wrapper, 1).await;
    let card = vec![("card", Argument::Handle(wrapper.1))];
    call(&mut cards.owner, app, "keep", 72, card).await;
    let (_, page) = Tab::open(&cards.server, "a query", app, &lock).await;
    let texts = [
        ("asked Grace, .", 2),
        ("no list", 2),
        ("answer ", 0),
        ("hit ", 0),
        ("nothing", 0),
        ("Ada", 1),
        ("end", 1),
    ];
    for (text, expected) in texts {
        assert_eq!(times(&page, text), expected, "{text}");
    }
}

/// An answer that a wrapper takes from its page is as deep as the wrapper, also on the
/// last level. One level further down the card that asks lacks the whole wrapper.
#[tokio::test]
async fn an_answer_through_a_wrapper_is_as_deep_as_the_wrapper() {
    let source = r#"
import {pattern,UI,isUnavailable,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Card = CARD;
export const Page = pattern((s:PatternState<{title:string;card:InstanceRef<Card>}>)=>({
    title:s.title, finds:s.title+READ, [UI]: <ol><li>{s.title+READ}</li><li>end</li></ol>
}));
"#;
    let ends = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({
    title:s.title, finds:"itself", hit:(q:{of:string})=>q.of+s.title
}));
"#;
    let answers = "{title:string;finds:string;hit:(q:{of:string})=>string}";
    let mut cards = Cards::of(&[], wide).await;
    let space = cards.spaces[0];
    let owner = &mut cards.owner;
    let step = source.replace("CARD", CARD).replace(
        "READ",
        r#"s.card.title+(isUnavailable(s.card.finds) ? "." : s.card.finds)"#,
    );
    let step = pattern(owner, space, &step, 20).await;
    let ends = pattern(owner, space, ends, 21).await;
    let wrapper = WRAPPER.replace(
        "{finds:string}",
        "{finds:string;hit:(q:{of:string})=>string}",
    );
    let wrapper = pattern(owner, space, &wrapper, 22).await;
    let title = |name: &str| ("title", Value::text(&name.into()));
    let last = instance(owner, space, &ends, 23, &[title("b")]).await;
    let bindings = [("page", Value::Ref(last.1)), title("w")];
    let wrapper = instance(owner, space, &wrapper, 24, &bindings).await;
    let guarded =
        r#"s.card.title+(isUnavailable(s.card.hit({of:"hit"})) ? "," : s.card.hit({of:"hit"}))"#;
    let open = r#"s.card.title+s.card.hit({of:"hit"})"#;
    for (n, read) in [(30, guarded), (60, open)] {
        let asks = source.replace("CARD", answers).replace("READ", read);
        let asks = pattern(owner, space, &asks, n).await;
        let bindings = [("card", Value::Ref(wrapper.1)), title("q")];
        let mut app = instance(owner, space, &asks, n + 1, &bindings).await;
        let (tab, page) = Tab::open(&cards.server, "asks", app, &asks).await;
        assert_eq!(times(&page, "qwhitb"), 1);
        drop(tab);
        // The wrapper has the last level below `MOST - 2` cards and the one that asks.
        for level in 1..MOST {
            let bindings = [("card", Value::Ref(app.1)), title("a")];
            app = instance(owner, space, &step, n + 1 + level as u8, &bindings).await;
            let end = match level {
                _ if level == MOST - 2 => "qqwhitb",
                _ if level == MOST - 1 => "q.",
                _ => continue,
            };
            let (_, page) = Tab::open(&cards.server, "levels", app, &step).await;
            // Each step shows its title, and the next one's before what that finds.
            let shown = format!("{}{end}", "aa".repeat(level).split_off(1));
            assert_eq!(times(&page, &shown), 1, "{level}: {read}");
            assert_eq!(times(&page, "end"), 1);
        }
    }
}

//! Instances that find each other, or themselves, through a lookup (XSPACE-59).

use super::{
    instance_bindings::{
        bind_input, designate, each_front, instance, pattern, save_as, space_for_root,
    },
    part_lookups::{Tab, call, times},
    *,
};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_protocol::argument::Argument;

/// A root that offers the first two instances added to it.
const HOME: &str = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Default} from "@commonfabric/pattern-language";
type Card = {title:string;finds:string};
type State = {cards:Default<{card:InstanceRef<Card>}[],[]>};
const add = handler<{card:InstanceRef<Card>},State>(({card},s)=>{s.cards.push({card});});
export const Home = pattern((s:PatternState<State>)=>({
    add:add(s), c0:s.cards.at(0)?.card, c1:s.cards.at(1)?.card
}));
"#;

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

const TEXTS: [&str; 6] = [
    "Ada",
    "Grace",
    "unavailable",
    "nothing",
    "no note",
    "note: ",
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
    /// The space of the home, and then that of each card.
    spaces: Vec<Space>,
    cards: Vec<(Space, PlanLock)>,
}

impl Cards {
    /// Makes the first person's home and a card for each entry, which names the
    /// card's space, its title and the export of the home that it looks up. The
    /// home offers the cards in this order. A card of the home's space without a
    /// lookup refers to the card before it.
    async fn new(cards: &[(u8, &str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"default":4}"#).unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let modules = [("main.tsx", HOME)];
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
            cards: vec![],
        };
        for (n, (app, _)) in made.iter().enumerate() {
            cards.offer(*app, 90 + n as u8).await;
        }
        cards.cards = made;
        cards
    }

    /// Has the first person's home offer a card.
    async fn offer(&mut self, app: Space, n: u8) {
        let address = format!(
            "cf://{}/{}/cfrow1:{}",
            self.server.addr,
            did(&app.0),
            hex::encode(app.1)
        );
        let found = lookup_address(&mut self.owner, address).await;
        assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
        let card = if app.0 == self.home.0 {
            Argument::Handle(app.1)
        } else {
            Argument::ExternalInstance {
                space: app.0,
                instance: app.1,
            }
        };
        call(&mut self.owner, self.home, "add", n, vec![("card", card)]).await;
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

/// The same, where one or both of the cards are outside the home's space.
#[tokio::test]
async fn cards_of_two_spaces_that_find_each_other_open() {
    let cards = Cards::new(&[(11, "Ada", "c1"), (12, "Grace", "c0")]).await;
    let expected = ["Ada", "Grace", "unavailable", "no note"];
    assert_eq!(cards.open(0).await, expected);
    assert_eq!(cards.open(1).await, expected);
}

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
    cards.offer(found, 33).await;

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

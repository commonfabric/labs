//! A list that a pattern exports and another instance reads, when a save
//! changes its order (XSPACE-37).

use super::{
    instance_bindings::{instance, open_view, pattern, space_for_root, upgrade},
    older_indexes::Lists,
    part_lookups::call,
    *,
};
use commonfabric_core_abi::session::Closing;
use commonfabric_core_protocol::argument::Argument;

const NOTES: &str = r#"
import {handler,pattern,type Default,type PatternState} from "@commonfabric/pattern-language";
type State = {notes:Default<{text:string;at:number}[],[]>};
const add = handler<{text:string},State>(({text},s)=>{ s.notes.push({text,at:s.notes.length}); });
export const Page = pattern((s:PatternState<State>)=>({
    add:add(s),
    notes:s.notes.toSorted((a,b)=>a.at-b.at).map(note=>({text:note.text}))
}));
"#;

const READER: &str = r#"
import {pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type Notes = {notes:{text:string}[]};
export const Page = pattern((s:PatternState<{list:InstanceRef<Notes>}>)=>({
    [UI]: <main>{s.list.notesSHOWN.map(note=><p>{note.text}</p>)}</main>
}));
"#;

/// An open page. A save in its space can end it, and it then connects again,
/// as the browser does.
struct Tab {
    url: String,
    request: Vec<u8>,
    socket: Socket,
    lists: Lists,
}

impl Tab {
    async fn open(url: String, request: Vec<u8>) -> Self {
        let mut socket = socket::authenticate_url(url.clone(), 1).await;
        let ServerMessage::First(first) = open_view(&mut socket, request.clone()).await else {
            panic!("The page is refused")
        };
        let mut lists = Lists::default();
        lists.apply(&first.rows, false);
        Self {
            url,
            request,
            socket,
            lists,
        }
    }

    /// Follows the page until it shows these texts.
    async fn until(&mut self, texts: &[&str]) {
        while self.lists.texts() != texts {
            let bytes = receive(&mut self.socket).await;
            if let Some(Control::Closing { reason, .. }) = Control::decode(&bytes) {
                assert_eq!(reason, Closing::Restart);
                *self = Self::open(self.url.clone(), self.request.clone()).await;
                continue;
            }
            let (frame, ended) = FrameMessage::decode_batch(&bytes).unwrap();
            assert!(ended.is_empty(), "{:?}", self.lists.texts());
            for delta in &frame.deltas {
                self.lists.apply(&delta.delta, true);
            }
        }
    }
}

/// A page that shows the whole list and one that shows the first three rows
/// were open during the save. Both show the new order after it, without a gap
/// and without a row twice.
#[tokio::test]
async fn an_open_reader_follows_a_save_that_changes_the_order_of_its_list() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let space = space_for_root(&mut owner).await;
    let notes = pattern(&mut owner, space, NOTES, 1).await;
    let list = instance(&mut owner, space, &notes, 2, &[]).await;
    let mut nonce = 10;
    let mut add = async |owner: &mut Socket, text: &str| {
        let text = vec![("text", Argument::Text(text.into()))];
        call(owner, list, "add", nonce, text).await;
        nonce += 1;
    };
    for text in ["one", "two", "three", "four", "five"] {
        add(&mut owner, text).await;
    }
    let mut tabs = vec![];
    for (n, shown) in [(30, ""), (40, ".slice(0,3)")] {
        let source = READER.replace("SHOWN", shown);
        let lock = pattern(&mut owner, space, &source, n).await;
        let bindings = [("list", Value::Ref(list.1))];
        let page = instance(&mut owner, space, &lock, n + 1, &bindings).await;
        let url = format!("ws://{}/ws", server.addr);
        let request = subscription(page.0, page.1, lock.views.active["entry#Page.[UI]"]);
        let shown = if shown.is_empty() { 8 } else { 3 };
        tabs.push((shown, Tab::open(url, request).await));
    }
    let mut texts = vec!["one", "two", "three", "four", "five"];
    for (shown, tab) in &mut tabs {
        tab.until(&texts[..texts.len().min(*shown)]).await;
    }
    let newest = NOTES.replace("a.at-b.at", "b.at-a.at");
    let saved = upgrade(&mut owner, space, &newest, &notes, 50, 1).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    texts.reverse();
    for (shown, tab) in &mut tabs {
        tab.until(&texts[..texts.len().min(*shown)]).await;
    }
    for text in ["six", "seven"] {
        add(&mut owner, text).await;
        texts.insert(0, text);
        for (shown, tab) in &mut tabs {
            tab.until(&texts[..texts.len().min(*shown)]).await;
        }
    }
    server.stop().await;
}

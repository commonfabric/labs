
/// Prints what each message of one subscription shows. The card is in the page's own
/// space, and a button connects it before or after the page opens.
#[tokio::test]
async fn probe_editor_page() {
    let provider = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title, name:s.title}));
"#;
    let reader = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string;name:string}>;
type State = {card?:Card;log:Default<string,"empty">;body:Default<Text,"">};
const connect = handler<{card:Card},Pick<State,"card">>(({card},s)=>{s.card=card;});
const asks = handler<void,State>((_,s)=>{s.log=s.card===undefined ? "no" : isUnavailable(s.card.name) ? "lacks" : "has";});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s),ASKS
    [UI]:<div>EDITOR<p>{s.card===undefined?"none":isUnavailable(s.card.name)?"gone":s.card.name}</p></div>
}));
"#;
    let shown = |message: &ServerMessage| {
        let message = format!("{message:?}");
        let words = ["none", "gone", "first"].into_iter().filter(|word| {
            let bytes = word.encode_utf16().flat_map(u16::to_le_bytes);
            let bytes: Vec<_> = bytes.map(|byte| byte.to_string()).collect();
            message.contains(&bytes.join(", "))
        });
        let kind = message.split(['(', ' ', '{']).next().unwrap().to_owned();
        format!("{kind}{:?}", words.collect::<Vec<_>>())
    };
    // Whether the type of the wrapper's input lists the field that the page reads.
    let mut cases = vec![];
    for kind in ["listed", "not listed", "not listed, private"] {
        for asks in [false, true] {
            for before in [true, false] {
                cases.push((kind, asks, before));
            }
        }
    }
    for editing in [true, false] {
        for &(kind, asks, before) in &cases {
            let (dir, server, mut owner, [near, ..]) = three_spaces().await;
            let cards = pattern(&mut owner, near, provider, 1).await;
            let mut card = instance(&mut owner, near, &cards, 2, &[("title", text("first"))]).await;
            {
                let listed = if kind == "listed" { "{title:string;name:string}" } else { "{title:string}" };
                let source = probe_wrapping(listed, kind.ends_with("private"));
                let wrapper = pattern(&mut owner, near, &source, 5).await;
                let named = [("card", Value::Ref(card.1))];
                card = instance(&mut owner, near, &wrapper, 6, &named).await;
            }
            let editor = "<cf-code-editor $value={s.body}/>";
            let source = reader
                .replace("EDITOR", if editing { editor } else { "" })
                .replace("ASKS", if asks { " asks:asks(s)," } else { "" });
            let page = pattern(&mut owner, near, &source, 3).await;
            let app = instance(&mut owner, near, &page, 4, &[]).await;
            if before {
                call_connect(&server, dir.path(), near, app, card).await;
            }
            let mut tab = server.connect(1).await;
            let view = page.views.active["entry#Page.[UI]"];
            let reply = open_view(&mut tab, subscription(app.0, app.1, view)).await;
            let mut seen = vec![shown(&reply)];
            if !before {
                call_connect(&server, dir.path(), near, app, card).await;
            }
            let quiet = std::time::Duration::from_secs(5);
            while let Ok(message) = tokio::time::timeout(quiet, socket::receive(&mut tab)).await {
                seen.push(shown(&message));
            }
            let mut again = server.connect(1).await;
            let reply = open_view(&mut again, subscription(app.0, app.1, view)).await;
            println!(
                "PROBE editor={editing} {kind}, handler reads it={asks}, connected before open={before} | {} | opened again {}",
                seen.join(" "),
                shown(&reply)
            );
            server.stop().await;
        }
    }
}

fn probe_wrapping(fields: &str, private: bool) -> String {
    let source = r#"
import {pattern,type Confidential,type InstanceRef,type PatternState,type Verb} from "@commonfabric/pattern-language";
type Owner = readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"OWNER"}];
type Card = InstanceRef<FIELDS>;
export const Page = pattern(({card}:PatternState<{card:DECLARED}>)=>({...card}));
"#;
    let declared = if private {
        "Confidential<Card,Owner>"
    } else {
        "Card"
    };
    source
        .replace("OWNER", &did(&id(1)))
        .replace("DECLARED", declared)
        .replace("FIELDS", fields)
}

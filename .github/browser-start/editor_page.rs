
/// Prints what each message of one subscription shows. The card is in the page's own
/// space, and a button connects it before or after the page opens.
#[tokio::test]
async fn probe_editor_page() {
    let provider = r#"
import {pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s:PatternState<{title:string}>)=>({title:s.title}));
"#;
    let reader = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type Text,UI} from "@commonfabric/pattern-language";
type Card = InstanceRef<{title:string}>;
type State = {card?:Card;body:Default<Text,"">};
const connect = handler<{card:Card},Pick<State,"card">>(({card},s)=>{s.card=card;});
export const Page = pattern((s:PatternState<State>)=>({
    connect:connect(s),
    [UI]:<div>EDITOR<p>{s.card===undefined?"none":isUnavailable(s.card.title)?"gone":s.card.title}</p></div>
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
    for editing in [false, true] {
        for before in [true, false] {
            let (dir, server, mut owner, [near, ..]) = three_spaces().await;
            let cards = pattern(&mut owner, near, provider, 1).await;
            let card = instance(&mut owner, near, &cards, 2, &[("title", text("first"))]).await;
            let editor = if editing { "<cf-code-editor $value={s.body}/>" } else { "" };
            let page = pattern(&mut owner, near, &reader.replace("EDITOR", editor), 3).await;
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
            let quiet = std::time::Duration::from_secs(8);
            while let Ok(message) = tokio::time::timeout(quiet, socket::receive(&mut tab)).await {
                seen.push(shown(&message));
            }
            let mut again = server.connect(1).await;
            let reply = open_view(&mut again, subscription(app.0, app.1, view)).await;
            println!(
                "PROBE editor={editing} connected_before_open={before} | {} | opened again {}",
                seen.join(" "),
                shown(&reply)
            );
            server.stop().await;
        }
    }
}

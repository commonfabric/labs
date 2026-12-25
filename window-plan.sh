python3 - <<'P'
p='server/src/exec_core/cursor/tests.rs'; s=open(p).read()
a='''        let named = view(&plan, root, &[], Some(10), &projected_windows(&plan)).unwrap();
        let loaded = named.windows.get(&items).and_then(|window| window.rows);
        assert_eq!(loaded, rows, "{maps}");'''
assert s.count(a)==1
s=s.replace(a,'''        println!("CASE {maps}");
        for (id, query) in &plan.queries {
            for node in &query.nodes { println!("NODE {id:?} {:?}", node.operator); }
            println!("LOOKUP {id:?} {} guards {} mode {:?} out {:?}", commonfabric_core_verify::row_lookup(&plan, *id).is_some(), query.guards.len(), query.row_set_mode, query.output);
        }
        for (i, f) in plan.functions.iter().enumerate() { println!("FUNCTION {i} {:?} READS {:?} BODY {:?}", f.kind, f.effects.reads, f.body); }
        println!("INDEXES {:?}", plan.relations[&items].indexes);
        println!("WINDOWS {:?}", projected_windows(&plan).keys().collect::<Vec<_>>());
        let named = view(&plan, root, &[], Some(10), &projected_windows(&plan)).unwrap();
        let loaded = named.windows.get(&items).and_then(|window| window.rows);
        println!("LOADED {loaded:?} WANTED {rows:?}");''')
open(p,'w').write(s)
p='server/src/directory/application/mod.rs'; s=open(p).read()
a='''        crate::exec_core::window::DeliveryKind::select(
            &installed.plan,
            request,
            installed.plan.windows(),
            mounts_instances,
            installed.plan.parts.composed(),
        )
'''
assert s.count(a)==1
s=s.replace(a,'''        let kind = crate::exec_core::window::DeliveryKind::select(
            &installed.plan,
            request,
            installed.plan.windows(),
            mounts_instances,
            installed.plan.parts.composed(),
        );
        let view = commonfabric_core_ir::plan::ViewId(request.view);
        let named = crate::exec_core::cursor::browser_view(&installed.plan, view, &[], Some(request.window.count), installed.plan.windows());
        let named = named.map(|(n, _)| (n.window_relations().collect::<Vec<_>>(), n.independent_windows(), format!("{:?}", n.relations)));
        let plan: &commonfabric_core_ir::plan::ExecutablePlan = &installed.plan;
        use std::io::Write as _; let mut out = std::fs::OpenOptions::new().create(true).append(true).open("/tmp/route.log").unwrap(); let _ = writeln!(out, "ROUTE {kind:?} view {} named {named:?} independent {} templates {}", request.view, crate::exec_core::cursor::session_independent(plan), plan.templates.len());
        kind
''')
open(p,'w').write(s)
p='server/src/exec_core/cursor.rs'; s=open(p).read()
s=s.replace('    relations: BTreeSet<RelationId>,','    pub(crate) relations: BTreeSet<RelationId>,',1).replace('pub(super) struct BrowserInputs','pub(crate) struct BrowserInputs').replace('pub(super) fn browser_view(','pub(crate) fn browser_view(',1); open(p,'w').write(s)
P
cargo test --locked -p commonfabric-core-server --lib a_window_whose_rows_are_mapped -- --nocapture
cat > server/tests/support/count_pages.rs <<'RUST'
//! Never merged: the rows that a page with the newest rows of a list decodes.
use super::*;

const SOURCE: &str = r#"
import {pattern,handler,UI,type PatternState,type Default,type PerUser,type Principal} from '@commonfabric/pattern-language';
interface Item {title:string; at:number}
interface State {owner:Principal; items:Default<Item[],[]>; next:Default<number,0>; ticks:Default<number,0>@FIELD@}
const fill = handler<{},State>((_,s)=>{
  for (let n=0;n<400;n++) s.items.push({title:`note${s.next+n}`,at:s.next+n});
  s.next=s.next+400;
});
const add = handler<{},State>((_,s)=>{s.items.push({title:"added",at:5000});});
const tick = handler<{},State>((_,s)=>{s.ticks=s.ticks+1;});
const change = handler<{},State>((_,s)=>{const i=s.items.find(x=>x.at===5); if(i) i.title="changed";});
@CHOOSE@
export const Page = pattern((s:PatternState<State>)=>({
  fill:fill(s), add:add(s), tick:tick(s), change:change(s), @EXPORT@
  [UI]:<main><b>{s.ticks}</b>@SHOW@{s.items.toSorted((a,b)=>b.at-a.at).slice(0,20)@LIST@}</main>
}));
"#;

#[tokio::test]
async fn count_rows_of_pages() {
    let map = ".map(i=><p>{i.title}</p>)";
    let views = ".map(i=>({text:`${i.title}!`})).map(i=><p>{i.text}</p>)";
    let field = "; selected:PerUser<Item|undefined>";
    let choose = "const choose=handler<{},State>((_,s)=>{const i=s.items.find(x=>x.at===7); if(i) s.selected=i;});";
    for (name, field, choose, show, list) in [
        ("plain", "", "", "", map),
        ("mapped", "", "", "", views),
        ("reference", field, choose, "", map),
        ("mapped, reference", field, choose, "", views),
        ("reference shown", field, choose, "<i>{s.selected?.title}</i>", map),
        (
            "found by number",
            "; chosen:PerUser<Default<number,0>>",
            "const choose=handler<{},State>((_,s)=>{s.chosen=7;});",
            "<i>{s.items.find(x=>x.at===s.chosen)?.title}</i>",
            map,
        ),
    ] {
        let source = SOURCE
            .replace("@FIELD@", field)
            .replace("@CHOOSE@", choose)
            .replace("@EXPORT@", if choose.is_empty() { "" } else { "choose:choose(s)," })
            .replace("@SHOW@", show)
            .replace("@LIST@", list);
        let dir = tempfile::tempdir().unwrap();
        let log = dir.path().join("work.jsonl");
        fs::write(&log, "").unwrap();
        let server = Binary::launch(dir.path(), serde_json::json!({}));
        let mut owner = server.socket(1).await;
        let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        let app = Inbox::install_source(&mut owner, target, &source).await;
        let mut next = 20;
        let press = async |owner: &mut Socket, n: u8, verb: &str| {
            let sent = invoke(owner, app.call(n, verb)).await;
            assert_eq!(result(&sent), &Value::Unit, "{name} {verb}");
        };
        for _ in 0..5 {
            press(&mut owner, next, "fill").await;
            next += 1;
        }
        let mut server = server;
        for with_page in [false, true] {
            drop(server);
            server = Binary::launch(dir.path(), serde_json::json!({}));
            owner = server.socket(1).await;
            fs::write(&log, "").unwrap();
            let mut seen = 0;
            let mut report = |step: &str| {
                let text = fs::read_to_string(&log).unwrap();
                let lines: Vec<_> = text.lines().skip(seen).collect();
                seen += lines.len();
                for line in lines {
                    let line: serde_json::Value = serde_json::from_str(line).unwrap();
                    let w = &line["writer"];
                    println!(
                        "ROWS {name} | page {with_page} | {step} | {} | own {} {} | writer {} {}",
                        line["request"], line["rows_decoded"], line["hydration_rows"],
                        w["rows_decoded"], w["hydration_rows"],
                    );
                }
            };
            let mut page = None;
            if with_page {
                let browser = socket::authenticate_url(format!("ws://{}/ws", server.1), 1).await;
                let (space, instance) = (app.app.0.to_vec(), app.app.1.to_vec());
                let view = app.export("[UI]");
                let (socket, first) =
                    socket::subscription(browser, space, instance, false, view).await;
                println!("SIZE {name} {} bytes", first.rows.len());
                page = Some(socket);
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                report("open");
            }
            let mut verbs = vec!["tick", "tick", "change", "change", "add", "add"];
            if !choose.is_empty() {
                verbs.extend(["choose", "tick", "change"]);
            }
            for verb in verbs {
                press(&mut owner, next, verb).await;
                next += 1;
                if let Some(page) = &mut page {
                    let wait = std::time::Duration::from_millis(1500);
                    let _ = tokio::time::timeout(wait, receive(page)).await;
                }
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                report(verb);
            }
        }
    }
}
RUST
printf '
#[path = "support/count_pages.rs"]
mod count_pages;
' >> server/tests/space_admin_wire.rs
cargo test --locked -p commonfabric-core-server --test space_admin_wire count_rows_of_pages -- --nocapture
uniq -c /tmp/route.log | sed "s/^/WAY /"

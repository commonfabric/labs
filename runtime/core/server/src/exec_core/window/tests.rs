use super::*;
use crate::http::PlanAssets;

/// Compiles a page and returns how its first view is delivered.
fn delivery(source: &str) -> DeliveryKind {
    let compiled = super::super::tests::compile(source);
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, bytes: &[u8]| {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    };
    let page = write("page.plan", &compiled.plan_bytes);
    let parts: Vec<_> = compiled
        .links
        .iter()
        .enumerate()
        .map(|(n, part)| write(&format!("part-{n}.plan"), &part.plan_bytes))
        .collect();
    let assets = PlanAssets::with_libraries(&[page], &parts).unwrap();
    let hash = PlanHash(compiled.plan_hash);
    let mut request =
        super::super::tests::scan_request(commonfabric_core_ir::identity::Id::from_bytes([1; 32]));
    request.view = compiled.updated_lock.views.active["entry#Page.[UI]"];
    let page = &assets.entries[&hash];
    DeliveryKind::select(
        &page.installed.verified(),
        &request,
        &BTreeMap::new(),
        assets.mounts_instances(hash).unwrap(),
        page.parts.composed(),
    )
}

/// Lists what the compiled entries of `CF_PLANS` hold, for the measuring branch.
#[test]
fn census() {
    let Some(root) = std::env::var_os("CF_PLANS") else {
        return;
    };
    let mut dirs = vec![std::path::PathBuf::from(&root)];
    let mut lines = vec![];
    while let Some(dir) = dirs.pop() {
        let files = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path());
        let files: Vec<_> = files.collect();
        dirs.extend(files.iter().filter(|f| f.is_dir()).cloned());
        let manifest = dir.join("manifest.json");
        if !manifest.is_file() {
            continue;
        }
        let entry = dir.strip_prefix(&root).unwrap().display().to_string();
        let manifest: serde_json::Value =
            serde_json::from_slice(&std::fs::read(manifest).unwrap()).unwrap();
        let page = dir.join("root.plan");
        let (parts, _): (Vec<_>, Vec<_>) = files.into_iter().partition(|f| {
            f.extension().is_some_and(|e| e == "plan") && f.file_name().unwrap() != "root.plan"
        });
        let read = |path: &std::path::Path| {
            commonfabric_core_ir::plan::decode_hashed_executable(&std::fs::read(path).unwrap())
                .unwrap()
        };
        let facts = |plan: &ExecutablePlan| {
            let mut facts = vec![];
            if !plan.interface.field_scopes.is_empty() {
                facts.push(format!("ROW-COLUMN({})", plan.interface.field_scopes.len()));
            }
            if super::super::collaborative::enabled(plan) {
                facts.push("TEXT".into());
            }
            if !plan.interface.text_contracts.is_empty() {
                facts.push("TEXT-CONTRACT".into());
            }
            if plan.views.keys().any(|&v| needs_responses(plan, v)) {
                facts.push("REQUESTS".into());
            }
            if !plan.interface.text_editors.is_empty() {
                facts.push("EDITOR".into());
            }
            if plan.rules.values().any(|rule| {
                matches!(
                    rule.principal,
                    commonfabric_core_ir::plan::RulePrincipal::Writer { .. }
                )
            }) {
                facts.push("CALLS".into());
            }
            if super::super::columns::private(plan) {
                facts.push("PRIVATE".into());
            }
            if plan
                .relations
                .values()
                .any(|r| r.scope != commonfabric_core_ir::plan::Scope::PerSpace)
            {
                facts.push("SCOPED-STATE".into());
            }
            facts.join(" ")
        };
        let (plan, hash) = read(&page);
        let mut line = format!("CENSUS {entry} views={} {}", plan.views.len(), facts(&plan));
        if let Some(view) = manifest["rootViewId"].as_u64() {
            let assets = PlanAssets::with_libraries(&[page], &parts).unwrap();
            let mut request = super::super::tests::scan_request(
                commonfabric_core_ir::identity::Id::from_bytes([1; 32]),
            );
            request.view = view as u32;
            let page = &assets.entries[&hash];
            let kind = DeliveryKind::select(
                &page.installed.verified(),
                &request,
                &BTreeMap::new(),
                assets.mounts_instances(hash).unwrap_or(true),
                page.parts.composed(),
            );
            line += &format!(" route={kind:?}");
        }
        for part in &parts {
            let facts = facts(&read(part).0);
            if !facts.is_empty() {
                line += &format!(" [part {facts}]");
            }
        }
        lines.push(line);
    }
    lines.sort();
    println!("{}\nCENSUS total {}", lines.join("\n"), lines.len());
}

#[test]
fn only_a_page_that_mounts_or_reads_an_instance_leaves_its_session() {
    let page = |lookup: &str, parts: &str, content: &str| {
        format!(
            r#"
import {{pattern,handler,UI,type PatternState,type Default,type Wish,type InstanceRef,type PatternRef}} from "@commonfabric/pattern-language";
type ProfileView = {{displayName:string}};
type Friends = Default<{{profile:InstanceRef<ProfileView>}}[],[]>;
type State = {{count:Default<number,0>; rows:Default<{{text:string}}[],[]>; {lookup}}};
const Row = pattern((s:PatternState<{{text:string}}>)=>({{[UI]:<li>{{s.text}}</li>}}));
{parts}
export const Page = pattern((s:PatternState<State>)=>({{
    [UI]:<div><p>{{s.count}}</p><ul>{{s.rows.map(row=><Row text={{row.text}}/>)}}</ul>{content}</div>
}}));
"#
        )
    };
    let profile = r#"profile?:Wish<InstanceRef<ProfileView>,"space","profile">"#;
    let kept = &format!("{profile};friends:Friends");
    let keep = r#"
const keep = handler<void,Pick<State,"profile"|"friends">>((_,s)=>{
    if (s.profile!==undefined) s.friends.push({profile:s.profile});
});
"#;
    let card = r#"
const Card = pattern((s:PatternState<{profile?:InstanceRef<ProfileView>}>)=>({
    [UI]:<p>{s.profile?.displayName}</p>
}));
"#;
    let own = r#"
const Own = pattern((s:PatternState<{profile?:Wish<InstanceRef<ProfileView>,"space","profile">}>)=>({
    [UI]:<p>{s.profile?.displayName}</p>
}));
"#;
    let outer = &format!(
        "{card}{}",
        r#"
const Outer = pattern((s:PatternState<{profile?:InstanceRef<ProfileView>}>)=>({
    [UI]:<section><Card profile={s.profile}/></section>
}));
"#
    );
    let kinds = "kinds:Default<{kind:PatternRef<{text:string},ProfileView>}[],[]>";
    for (name, source, expected) in [
        ("no lookup", page("", "", ""), DeliveryKind::Session),
        ("not read", page(profile, "", ""), DeliveryKind::Session),
        (
            "read by a handler only",
            page(kept, keep, "<button onClick={keep(s)}>Keep</button>"),
            DeliveryKind::Session,
        ),
        (
            "read",
            page(profile, "", "<p>{s.profile?.displayName}</p>"),
            DeliveryKind::Directory,
        ),
        (
            "mounted",
            page(
                profile,
                "",
                "{s.profile===undefined ? <p>None</p> : <div>{s.profile}</div>}",
            ),
            DeliveryKind::Directory,
        ),
        (
            "passed to a part",
            page(profile, card, "<Card profile={s.profile}/>"),
            DeliveryKind::Directory,
        ),
        (
            "passed on to a part of a part",
            page(profile, outer, "<Outer profile={s.profile}/>"),
            DeliveryKind::Directory,
        ),
        (
            "looked up by a part",
            page("", own, "<Own/>"),
            DeliveryKind::Directory,
        ),
        (
            "mounted in each row",
            page(
                "friends:Friends",
                "",
                "<ul>{s.friends.map(f=><li>{f.profile}</li>)}</ul>",
            ),
            DeliveryKind::Directory,
        ),
        (
            "a pattern that a row chooses",
            page(
                kinds,
                "",
                "<ul>{s.kinds.map(k=><li><k.kind text=\"A\"/></li>)}</ul>",
            ),
            DeliveryKind::Directory,
        ),
    ] {
        assert_eq!(delivery(&source), expected, "{name}");
    }
}

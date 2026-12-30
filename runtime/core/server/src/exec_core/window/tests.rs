use super::*;
use crate::http::PlanAssets;

#[test]
fn two_scans_agree_on_the_check_even_when_their_label_ids_differ() {
    use commonfabric_core_exec::Refusal;
    use commonfabric_core_kernel::{Atom, Clearance, Label, make_principal};

    let scan = || {
        let mut labels = LabelDictionary::new();
        let private = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("ada".into())]],
                integrity: vec![],
            })
            .unwrap();
        let reader = Clearance::new(&make_principal(0, &[]), &[], Default::default(), None);
        let failure = |access| ReadFailure {
            cause: Refusal::checked(access).unwrap_err(),
            bound: None,
        };
        let read = failure(labels.check_read(&reader, &private).unwrap());
        let write = failure(labels.check_write(&private, &labels.public()).unwrap());
        (read, write)
    };
    let (read, write) = scan();
    let (mut other, _) = scan();
    assert_ne!(read, other);
    assert_eq!(read.comparison(), other.comparison());
    assert_ne!(read.comparison(), write.comparison());
    other.bound = Some((call::Limit::Fuel, 1));
    assert_ne!(read.comparison(), other.comparison());
}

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
        page.windows(),
        assets.mounts_instances(hash).unwrap(),
        page.parts.composed(),
    )
}

#[test]
fn a_room_and_its_open_items_use_the_index_on_a_page() {
    let source = r#"
import {pattern, UI, type PatternState, type Default} from "@commonfabric/pattern-language";
type State = {items:Default<{room:number,open:boolean,rank:number}[],[]>;room:Default<number,0>};
export const Page = pattern((s: PatternState<State>) => ({
    [UI]: <div><p>{s.room}</p>
        {s.items.filter(r=>r.room===s.room&&r.open).map(r=><p>{r.rank}</p>)}
    </div>
}));"#;
    assert_eq!(delivery(source), DeliveryKind::Indexed);
    let flags = source
        .replace("type Default", "type Default, type PerUser")
        .replace(
            "rank:number",
            "rank:number,pinned:PerUser<Default<boolean,false>>",
        )
        .replace("{r.rank}", "{r.pinned ? 1 : 0}");
    assert_eq!(delivery(&flags), DeliveryKind::Directory);
    let shared = source.replace("{s.room}", "{s.room} {s.items.length}");
    assert_eq!(delivery(&shared), DeliveryKind::Session);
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

#[test]
fn a_page_needs_more_than_addresses_for_members_or_nested_instance_inputs() {
    use commonfabric_core_ir::plan::{RefKind, TypeDef, TypeId, decode_executable};

    let source = r#"
import {pattern, members, UI, type InstanceRef, type PatternState, type Default} from "@commonfabric/pattern-language";
type State = {title:Default<string,"Cards">; cards:Default<{card:InstanceRef<{likes:number}>}[],[]>};
export const Page = pattern((s:PatternState<State>)=>({
    [UI]: <main><p>{s.title}</p>{s.cards.map(entry=><section>{entry.card}</section>)}</main>
}));
"#;
    let page = |source: &str| {
        let compiled = super::super::tests::compile(source);
        decode_executable(&compiled.plan_bytes).unwrap()
    };
    let mut plan = page(source);
    assert!(addresses_only(&plan));
    let members = page(&source.replace("{s.title}", "{members().length}"));
    assert!(members.reads_space_members());
    assert!(!addresses_only(&members));

    // A lock can supply exports through a binding. Put the same interface
    // inside a composite input, leaving the view operations unchanged.
    let interface = *plan.interface.requires.keys().next().unwrap();
    let element = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Reference {
        kind: RefKind::Instance { interface },
    });
    let array = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::Array { element });
    plan.inputs.values_mut().next().unwrap().ty = array;
    assert!(!addresses_only(&plan));
}

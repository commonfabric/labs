//! For each plan in two folders: whether a reader bound to every exported view
//! and query of the first plan can stay bound to the second one.
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::{upgrade::ConsumerContract, verify_plan};

/// Installs the plans that a pattern links to, each after those it links to.
fn install_links(imports: &mut std::collections::BTreeMap<PlanHash, commonfabric_core_verify::InstalledPlan>, folder: &std::path::Path) {
    let links: Vec<_> = std::fs::read_dir(folder).unwrap().map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("link-") && p.extension().is_some_and(|e| e == "plan"))
        .map(|p| std::fs::read(p).unwrap()).collect();
    for _ in 0..links.len() {
        for bytes in &links {
            let (_, hash) = decode_hashed_executable(bytes).unwrap();
            let plan = commonfabric_core_verify::InstalledPlan::install_with_imports(bytes, hash, &imports.values().collect::<Vec<_>>());
            if let Ok(plan) = plan { imports.insert(hash, plan); }
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let (old, new) = (args.next().unwrap(), args.next().unwrap());
    let mut todo = vec![std::path::PathBuf::from(&old)];
    let mut imports = std::collections::BTreeMap::new();
    let (mut same, mut fits, mut broken, mut skipped) = (0, 0, 0, 0);
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { todo.push(path); continue }
            if path.extension().is_none_or(|e| e != "plan") { continue }
            let name = path.strip_prefix(&old).unwrap().to_owned();
            let Ok(next) = std::fs::read(std::path::Path::new(&new).join(&name)) else { println!("missing {}", name.display()); skipped += 1; continue };
            for folder in [path.parent().unwrap(), std::path::Path::new(&new).join(&name).parent().unwrap()] { install_links(&mut imports, folder) }
            let before = std::fs::read(&path).unwrap();
            if before == next { same += 1; continue }
            let (a, _) = decode_hashed_executable(&before).unwrap();
            let (b, _) = decode_hashed_executable(&next).unwrap();
            let verified = commonfabric_core_verify::with_plan_imports(&mut imports, || (verify_plan(&a), verify_plan(&b)));
            let (Ok(a), Ok(b)) = verified else { println!("unverified {}", name.display()); skipped += 1; continue };
            let mut bad = vec![];
            for (id, output) in &a.interface.outputs {
                if !a.views.contains_key(id) { continue }
                let contract = ConsumerContract { consumer: LineageId([9; 32]), bound: &a, verbs: Default::default(), views: [(*id, output.fields.keys().copied().collect())].into(), read: Default::default(), queries: Default::default() };
                if !contract.accepts(&b) { bad.push(format!("output {:?}", output.name.current)) }
            }
            for (id, query) in &a.interface.queries {
                let TypeDef::Row { fields } = &a.types[query.row_type.0 as usize] else { continue };
                let contract = ConsumerContract { consumer: LineageId([9; 32]), bound: &a, verbs: Default::default(), views: Default::default(), read: Default::default(), queries: [(*id, fields.keys().copied().collect())].into() };
                if !contract.accepts(&b) { bad.push(format!("query {id:?}")) }
            }
            if bad.is_empty() { fits += 1 } else { broken += 1; println!("{} {bad:?}", name.display()) }
        }
    }
    println!("same bytes {same}, changed and fits {fits}, changed and broken {broken}, skipped {skipped}");
}

cat >> server/src/exec_core/cursor/tests.rs <<'RUST'

/// Never merged: prints which windows of the repository's patterns are loaded
/// as a window, and what stops the others.
#[test]
fn count_windows_of_patterns() {
    use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
    use std::{collections::BTreeMap, path::{Path, PathBuf}};
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() { walk(&p, out) } else { out.push(p) }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../patterns");
    let mut files = vec![];
    walk(&root, &mut files);
    files.sort();
    let text: BTreeMap<String, String> = files.iter().filter_map(|p| {
        let name = p.strip_prefix(&root).unwrap().to_str()?.to_string();
        std::fs::read_to_string(p).ok().map(|t| (name, t))
    }).collect();
    let normal = |from: &str, spec: &str| {
        let mut parts: Vec<&str> = from.split('/').collect();
        parts.pop();
        for part in spec.split('/') {
            match part { "." => {}, ".." => { parts.pop(); }, p => parts.push(p) }
        }
        parts.join("/")
    };
    let mut totals = BTreeMap::<String, u32>::new();
    let mut add = |s: String| *totals.entry(s).or_default() += 1;
    let mut seen = BTreeSet::new();
    for (name, body) in &text {
        if !name.ends_with("main.tsx") { continue }
        let mut modules = BTreeMap::new();
        let mut pending = vec![name.clone()];
        while let Some(m) = pending.pop() {
            let Some(t) = text.get(&m) else { continue };
            if modules.insert(m.clone(), t.clone()).is_some() { continue }
            for q in ["\"", "'"] {
                for piece in t.split(&format!("from {q}")).skip(1).chain(t.split(&format!("import {q}")).skip(1)) {
                    let spec = piece.split(q).next().unwrap();
                    if spec.starts_with('.') { pending.push(normal(&m, spec)) }
                }
            }
        }
        let _ = body;
        let response = compile_in_process(&CompileRequest {
            entry: name.clone(), modules: modules.into_iter().collect(), lock: None,
            edits: Default::default(), lock_mode: LockMode::Init, limits: Default::default(),
        });
        let CompileResponse::Analyzed { executable: Some(compiled), diagnostics, .. } = response else {
            println!("SKIP {name}: not analyzed"); add("patterns not compiled".into()); continue
        };
        let _ = diagnostics;
        let (plan, _) = commonfabric_core_ir::plan::decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let lock = compiled.updated_lock;
        add("patterns compiled".into());
        let json = lock.to_json().unwrap();
        let rel = |r: RelationId| lock.relations.active.iter().find(|(_, n)| **n == r.0).map_or(format!("{}", r.0), |(p, _)| p.clone());
        let singles: BTreeSet<_> = singletons(&plan, &lock).map(|(_, _, r, _)| r).collect();
        let mut dragged = singles.clone();
        include_targets(&plan, &mut dragged);
        dragged.retain(|r| !singles.contains(r));
        if !dragged.is_empty() {
            add("patterns whose single values can refer to a list".into());
            println!("REF {name}: {:?}", dragged.iter().map(|r| rel(*r)).collect::<Vec<_>>());
        }
        let projected = projected_windows(&plan);
        let bytes = Some(json.as_bytes());
        // Every view that reads through a slice or a sorted slice.
        for (label, &number) in &lock.views.active {
            let id = ViewId(number);
            let Some(def) = plan.views.get(&id) else { continue };
            let mut views = BTreeSet::from([id]);
            views.extend(mounted(&plan, id, false).into_iter().flat_map(|(v, _)| v));
            let sliced: Vec<ViewId> = views.iter().copied().filter(|v| plan.queries[&plan.views[v].query].nodes.iter()
                .any(|n| matches!(n.operator, Operator::Window { .. }))).collect();
            if sliced.is_empty() { continue }
            let _ = def;
            let named = view(&plan, id, &[], Some(20), &projected);
            for v in sliced {
                let q = plan.views[&v].query;
                if !seen.insert((name.clone(), label.clone(), v)) { continue }
                let read = collections(&plan, plan.queries[&q].inputs.iter().cloned());
                let window = sorted_window_for(&plan, q, &[]).or_else(|| projected.get(&q).cloned());
                let relation = window.as_ref().map(|w| w.relation);
                let is_loaded = |load: &Loaded| relation.is_some_and(|r| load.windows.contains_key(&r));
                let load = named.clone().and_then(|n| loaded(&plan, bytes, n, None));
                let reason = if load.as_ref().is_some_and(is_loaded) { "window".to_string() }
                else if window.is_none() {
                    let lookup = commonfabric_core_verify::row_lookup(&plan, q);
                    match lookup {
                        Some(l) if !commonfabric_core_exec::eval::indexed::plain_columns(&plan, &plan.relations[&l.relation]) => "rows hold more than single values".into(),
                        Some(l) if plan.relations[&l.relation].scope != Scope::PerSpace => "list of one person".into(),
                        Some(_) => "lookup without a usable bound or index".into(),
                        None if read.len() > 1 => format!("shape, query reads {} lists", read.len()),
                        None if read.is_empty() => "shape, query reads no list".into(),
                        None => {
                            let ops: Vec<String> = plan.queries[&q].nodes.iter().map(|n| format!("{:?}", n.operator).split([' ', '{']).next().unwrap().to_string()).collect();
                            format!("shape {}", ops.join(">"))
                        }
                    }
                } else if named.is_none() { "page is not bounded".into() }
                else {
                    let w = window.unwrap();
                    let n = named.as_ref().unwrap();
                    if !n.windows.contains_key(&w.relation) {
                        if !(w.rows.is_some() || w.first.is_some() || plan.interface.index_reads.contains_key(&q)) { "no declared index".to_string() }
                        else if !shared_order(&plan, &w) { "field of a person or session".into() }
                        else { "list is read twice by the page".into() }
                    } else if load.is_none() { "load is not bounded".into() }
                    else if dragged.contains(&w.relation) { "stored reference".into() }
                    else { "single value, rule or capture".into() }
                };
                let also = if relation.is_some_and(|r| dragged.contains(&r)) && reason != "stored reference" { " (+stored reference)" } else { "" };
                println!("LIST {name} {label} q{}: {reason}{also} {:?}", q.0, read.iter().map(|r| rel(*r)).collect::<Vec<_>>());
                add(format!("list: {reason}{also}"));
            }
        }
        for (&id, h) in &plan.handlers {
            let _ = h;
            let label = lock.handlers.active.iter().find(|(_, n)| **n == id.0).map_or(String::new(), |(p, _)| p.clone());
            let Some(named) = handler(&plan, id, Default::default()) else { add("handler: loads every list".into()); println!("PRESS {name} {label}: loads every list"); continue };
            let wanted = named.clone();
            let Some(load) = loaded(&plan, bytes, named, None) else { add("handler: load is not bounded".into()); println!("PRESS {name} {label}: load is not bounded"); continue };
            let extra: Vec<_> = load.scanned.iter().filter(|r| dragged.contains(r) && !wanted.relations.contains(r)).map(|r| rel(*r)).collect();
            if extra.is_empty() { add("handler: nothing extra through a reference".into()) } else {
                add("handler: loads a list whole only through a stored reference".into());
                println!("PRESS {name} {label}: whole only through a reference {extra:?}");
            }
        }
    }
    for (k, v) in totals { println!("TOTAL {v} {k}") }
}
RUST
cargo test --locked -p commonfabric-core-server --lib count_windows_of_patterns -- --nocapture

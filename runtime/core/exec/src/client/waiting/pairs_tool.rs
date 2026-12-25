//! Lists the pairs of presses that wait. This is a probe and never merged.
use super::*;
use commonfabric_core_compiler as compiler;
use std::collections::{BTreeMap, BTreeSet};

struct One {
    name: String,
    row: bool,
    view: ViewId,
    sent: Vec<(u32, Sent)>,
    read: Vec<FieldUse>,
    writes: Vec<FieldUse>,
    surely: bool,
}

fn walk<'a>(node: &'a TemplateNode, out: &mut Vec<(&'a Text, &'a EventBinding, u32, String)>, at: &mut u32) {
    let (events, children, name): (Option<_>, &[TemplateNode], String) = match node {
        TemplateNode::Element { events, children, tag, .. } => (Some(events), children, format!("{tag:?}")),
        TemplateNode::Component { events, children, component, .. } => (Some(events), children, format!("{component:?}")),
        TemplateNode::Guest { events, .. } => (Some(events), &[], "guest".into()),
        TemplateNode::Fragment { children } => (None, children, String::new()),
        _ => (None, &[], String::new()),
    };
    for (event, binding) in events.into_iter().flatten() {
        out.push((event, binding, *at, name.clone()));
        *at += 1;
    }
    for child in children { walk(child, out, at); }
}

fn analyse(root: &str, bytes: &[u8], lock: &compiler::PlanLock) {
    let plan = commonfabric_core_ir::plan::decode_executable(bytes).unwrap();
    let plan = &plan;
    let mut names: BTreeMap<(u32, u32), String> = BTreeMap::new();
    let mut policy = BrowserPolicy::default();
    for (path, &rel) in &lock.relations.active {
        let Some(def) = plan.relations.get(&RelationId(rel)) else { continue };
        let Some(fields) = lock.fields.get(&rel) else { continue };
        for (field, &id) in &fields.active {
            names.insert((rel, id), format!("{path}/{field}"));
            if def.scope != Scope::PerSession { continue; }
            for (export, &input) in &lock.exports.active {
                let Some(rest) = export.strip_prefix("input:").or_else(|| export.strip_prefix("state:")) else { continue };
                let Some((owner, last)) = rest.rsplit_once('.') else { continue };
                if last == field && *path == format!("{owner}/PerSession") && plan.inputs.contains_key(&InputId(input)) {
                    policy.inputs.insert(InputId(input), FieldUse { relation: RelationId(rel), field: FieldId(id) });
                }
            }
        }
    }
    let label = |slot: &FieldUse| names.get(&(slot.relation.0, slot.field.0)).cloned().unwrap_or_else(|| format!("{}/{}", slot.relation.0, slot.field.0));
    let handlers: BTreeMap<u32, String> = lock.handlers.active.iter().map(|(name, &id)| (id, name.clone())).collect();
    let session: Vec<String> = plan.relations.iter().filter(|(_, d)| d.scope == Scope::PerSession && !d.presence()).flat_map(|(r, d)| d.fields.keys().map(move |f| FieldUse { relation: *r, field: *f })).map(|f| format!("{}{}", label(&f), if policy.inputs.values().any(|g| *g == f) { "" } else { " (no input)" })).collect();
    println!("PLAN {root}: tab fields {session:?}");
    let mut items = BTreeSet::new();
    for template in plan.templates.values() {
        let mut pending = vec![&template.root];
        while let Some(node) = pending.pop() {
            match node {
                TemplateNode::List { item, .. } => { items.insert(*item); }
                TemplateNode::Element { children, .. } | TemplateNode::Component { children, .. } | TemplateNode::Fragment { children } => pending.extend(children),
                _ => {}
            }
        }
    }
    let mut presses = Vec::new();
    let (mut entries, mut alone, mut reviewed, mut verbs) = (0, 0, 0, 0);
    for (&id, template) in &plan.templates {
        let mut found = Vec::new();
        walk(&template.root, &mut found, &mut 0);
        for (event, binding, index, tag) in found {
            if matches!(event.index_key(), b"input" | b"change" | b"cf-input" | b"cf-change") { entries += 1; continue; }
            if binding.prediction == Prediction::SessionLocal { alone += 1; continue; }
            let handler = match &binding.target {
                EventBindingTarget::Handler { handler } => Some(HandlerId(handler.0)),
                EventBindingTarget::VerbRef { reference: Binding::Verb { handler, .. } } => Some(HandlerId(handler.0)),
                EventBindingTarget::Reviewed { .. } => { reviewed += 1; continue; }
                _ => None,
            };
            if handler.is_none() { verbs += 1; }
            let mut press = One {
                name: format!("t{} #{index} <{tag} {event:?}> {}", id.0, handler.map(|h| handlers.get(&h.0).cloned().unwrap_or(format!("handler {}", h.0))).unwrap_or("verb".into())),
                row: items.contains(&id), view: template.view, sent: sent(plan, id, index, binding),
                read: binding.session_reads.iter().cloned().collect(), writes: vec![], surely: false,
            };
            if let Some(id) = handler {
                let def = &plan.handlers[&id];
                press.read.extend(session_reads(plan, def, &policy));
                queried(plan, &policy, def, &mut press.read);
                press.writes = session_writes(plan, def).into_iter().collect();
                // Without a use of what the space stores, the page knows the values.
                let of_space = |f: &FieldUse| plan.relations.get(&f.relation).is_none_or(|d| d.scope != Scope::PerSession);
                let reads = &def.effects.reads;
                let through_state = through(plan, def, &reads.through_parameters);
                press.surely = !reads.fields.iter().chain(&through_state).any(of_space)
                    && !reads.relations.iter().any(|r| plan.relations[r].scope != Scope::PerSession)
                    && reads.queries.is_empty()
                    && def.effects.sends.is_empty() && def.effects.effects.is_empty() && def.effects.creates_instances.is_empty();
            }
            presses.push(press);
        }
    }
    let rows = presses.iter().filter(|p| p.row).count();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut lines = Vec::new();
    for first in &presses {
        for next in &presses {
            let mut reasons = Vec::new();
            let shown = changing(plan, &policy, next.view, &next.sent, &first.writes);
            if !shown.is_empty() { reasons.push(("a", format!("{shown:?}"))); }
            let h: Vec<String> = next.read.iter().filter(|f| first.writes.contains(f)).map(&label).collect();
            if !h.is_empty() { reasons.push((if first.surely { "known" } else { "c" }, format!("{h:?}"))); }
            if reasons.is_empty() { continue; }
            let kinds: BTreeSet<&str> = reasons.iter().map(|r| r.0).collect();
            let times = if first.row && next.row && std::ptr::eq(first, next) { 2 } else { 1 };
            let waits = kinds.iter().any(|k| *k != "known");
            *counts.entry(if !waits { "known, no wait" } else { "waits" }).or_default() += times;
            if waits && kinds.iter().all(|k| *k == "d" || *k == "known") { *counts.entry("waits only by (d)").or_default() += times; }
            if waits { lines.push(format!("  {} THEN {}: {reasons:?}", first.name, next.name)); }
        }
    }
    println!("  presses {} (in rows {rows}, by a verb {verbs}); text entries {entries}, in the tab alone {alone}, reviewed {reviewed}; pairs {}; {counts:?}", presses.len(), presses.len() * presses.len() + rows);
    for line in lines { println!("{line}"); }
}

#[test]
fn pairs() {
    let root = std::path::PathBuf::from(std::env::var("PAIRS").unwrap());
    let mut dirs: Vec<_> = std::fs::read_dir(&root).unwrap().map(|d| d.unwrap().path()).filter(|d| d.join("main.tsx").exists()).collect();
    dirs.sort();
    for dir in dirs {
        println!("\n=== {}", dir.file_name().unwrap().to_string_lossy());
        let mut modules = compiler::collect_modules("main.tsx", |name| {
            Ok::<_, std::io::Error>(std::fs::read_to_string(dir.join(name)).ok())
        }).unwrap();
        let _ = compiler::collect_guest_files(&dir, "main.tsx", &mut modules, |_| true);
        let lock = std::fs::read(dir.join("main.lock")).ok().and_then(|b| serde_json::from_slice(&b).ok());
        let response = compiler::compile_in_process(&compiler::CompileRequest {
            entry: "main.tsx".into(), modules, lock, edits: Default::default(),
            lock_mode: compiler::LockMode::Init, limits: Default::default(),
        });
        let compiler::CompileResponse::Analyzed { executable: Some(compiled), .. } = &response else {
            println!("REFUSED {}", format!("{response:?}").chars().take(3000).collect::<String>());
            continue;
        };
        analyse(&compiled.root, &compiled.plan_bytes, &compiled.updated_lock);
        for link in &compiled.links { analyse(&link.root, &link.plan_bytes, &compiled.updated_lock); }
    }
}

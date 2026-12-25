//! Prints one line per control of each compiled pattern: whether its handler
//! is predicted, and what a prediction of the handler would have to hold.
//! Argument: a directory with `root.plan` files.
use commonfabric_core_ir::plan::*;
use std::{collections::BTreeSet, path::PathBuf};

fn events<'a>(node: &'a TemplateNode, out: &mut Vec<&'a EventBinding>) {
    match node {
        TemplateNode::Element { events: e, children, .. }
        | TemplateNode::Component { events: e, children, .. } => {
            out.extend(e.values());
            children.iter().for_each(|child| events(child, out));
        }
        TemplateNode::Guest { events: e, .. } => out.extend(e.values()),
        TemplateNode::Fragment { children } => {
            children.iter().for_each(|child| events(child, out));
        }
        _ => {}
    }
}

/// The class of a handler by the first condition that holds.
fn class(plan: &ExecutablePlan, id: HandlerId) -> &'static str {
    let handler = &plan.handlers[&id];
    let i = &plan.interface;
    let e = &handler.effects;
    if i.reviewed_writers.contains(&id)
        || i.trusted_actions.contains_key(&id)
        || i.event_floors.contains_key(&id)
        || i.member_requirements.contains_key(&id)
    {
        return "trusted";
    }
    if i.owner_handlers.contains(&id) {
        return "owner";
    }
    if !e.effects.is_empty() || !e.creates_instances.is_empty() {
        return "effect or new instance";
    }
    if e.sends.iter().any(|s| matches!(s, EventTarget::Member { .. })) {
        return "calls another instance";
    }
    if !e.sends.is_empty() {
        return "calls another handler";
    }
    if e.context.contains(&ContextValue::Random) {
        return "random";
    }
    // A query that only tests whether a row is present needs no whole list.
    let scans = e.reads.queries.iter().any(|q| {
        !plan.queries.get(q).is_some_and(QueryDef::reads_presence)
    });
    if scans {
        return if e.context.contains(&ContextValue::Time) { "whole list, time" } else { "whole list" };
    }
    if e.context.contains(&ContextValue::Time) {
        return "row or field, time";
    }
    let rows = !e.creates.is_empty()
        || !e.removes.is_empty()
        || !e.writes.is_empty()
        || !e.reads.fields.is_empty()
        || !e.reads.relations.is_empty()
        || !e.reads.queries.is_empty();
    if rows { "row" } else { "fields" }
}

fn main() {
    let root = std::env::args().nth(1).unwrap();
    let mut todo = vec![PathBuf::from(&root)];
    let mut files = BTreeSet::new();
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                todo.push(path);
            } else if path.extension().is_some_and(|e| e == "plan") {
                files.insert(path);
            }
        }
    }
    let mut seen = BTreeSet::new();
    for file in files {
        let bytes = std::fs::read(&file).unwrap();
        let (plan, hash) = decode_hashed_executable(&bytes).unwrap();
        // Several entries can embed one plan. It counts once.
        if !seen.insert(format!("{hash:?}")) {
            continue;
        }
        let name = file.strip_prefix(&root).unwrap().display().to_string();
        for (template, def) in &plan.templates {
            let mut found = vec![];
            events(&def.root, &mut found);
            for event in found {
                let (kind, class, principal) = match &event.target {
                    EventBindingTarget::Handler { handler } => (
                        "handler",
                        class(&plan, *handler),
                        plan.handlers[handler].effects.context.contains(&ContextValue::Principal),
                    ),
                    EventBindingTarget::Reviewed { handler, .. } => (
                        "reviewed",
                        "trusted",
                        plan.handlers[handler].effects.context.contains(&ContextValue::Principal),
                    ),
                    EventBindingTarget::VerbRef { reference: Binding::Verb { handler, .. } } => (
                        "own verb",
                        class(&plan, *handler),
                        plan.handlers[handler].effects.context.contains(&ContextValue::Principal),
                    ),
                    EventBindingTarget::VerbRef { .. } => ("passed in", "parent", false),
                    EventBindingTarget::FieldRef { .. } => ("field", "typed value", false),
                };
                let predicted = match event.prediction {
                    Prediction::ConfirmedOnly => "waits",
                    Prediction::Predict { .. } => "predicted",
                    Prediction::SessionLocal => "local",
                };
                println!("{name}\t{}\t{kind}\t{predicted}\t{class}\t{principal}", template.0);
            }
        }
    }
}

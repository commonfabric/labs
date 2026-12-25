//! Prints what a reader outside receives from each exported output of a plan:
//! one row or a row per item, the type of a row and the identity of its rows.
use commonfabric_core_ir::plan::*;

fn expand(plan: &ExecutablePlan, text: &str, depth: usize) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("TypeId(") {
        out.push_str(&rest[..at]);
        let end = at + rest[at..].find(')').unwrap();
        let id: usize = rest[at + 7..end].trim().parse().unwrap();
        if depth == 0 { out.push('…') } else { out.push_str(&expand(plan, &format!("{:?}", plan.types[id]), depth - 1)) }
        rest = &rest[end + 1..];
    }
    out + rest
}

fn main() {
    let root = std::env::args().nth(1).unwrap();
    let mut todo = vec![std::path::PathBuf::from(&root)];
    let mut files = vec![];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { todo.push(path) } else if path.file_name().is_some_and(|e| e == "root.plan") { files.push(path) }
        }
    }
    files.sort();
    for file in files {
        let (plan, _) = decode_hashed_executable(&std::fs::read(&file).unwrap()).unwrap();
        let name = file.parent().unwrap().strip_prefix(&root).unwrap().display().to_string();
        for (view, output) in &plan.interface.outputs {
            let Some(def) = plan.views.get(view) else { continue };
            let query = &plan.queries[&def.query];
            let last = query.nodes.last().unwrap();
            let one = matches!(last.operator, Operator::Apply { .. } | Operator::ApplyWithArguments { .. });
            let bytes = format!("{:?}", output.name.current);
            println!("{name}\t{bytes}\t{}\t{:?}\t{}\t{}", if one { "one" } else { "rows" }, query.identity,
                expand(&plan, &format!("{:?}", TypeId(query.output.row_type.0)), 5), expand(&plan, &format!("{:?}", output), 0));
        }
    }
}

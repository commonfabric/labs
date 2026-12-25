//! Prints one line per query of each plan: its output and its operators.
use commonfabric_core_ir::plan::*;

fn main() {
    let root = std::env::args().nth(1).unwrap();
    let mut files = vec![];
    let mut todo = vec![std::path::PathBuf::from(&root)];
    while let Some(dir) = todo.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() { todo.push(path) } else if path.extension().is_some_and(|e| e == "plan") { files.push(path) }
        }
    }
    files.sort();
    for file in files {
        let (plan, _) = decode_hashed_executable(&std::fs::read(&file).unwrap()).unwrap();
        let name = file.strip_prefix(&root).unwrap().display().to_string();
        for (id, query) in &plan.queries {
            let nodes: Vec<String> = query.nodes.iter().map(|n| {
                let text = format!("{:?}", n.operator);
                text[..text.find(|c: char| !c.is_alphanumeric()).unwrap_or(text.len())].to_owned()
            }).collect();
            let export = plan.interface.outputs.get(&ViewId(id.0)).map(|o| format!("{:?}", o.name));
            println!("{name} {} {} {}", id.0, export.unwrap_or_default().chars().take(60).collect::<String>(), nodes.join(">"));
        }
    }
}

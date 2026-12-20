//! Writes the server test's verified plans and interface rows for a browser session.

#[allow(dead_code)]
#[path = "../../core/tests/browser/fixture.rs"]
mod fixture;
#[path = "../../core/server/tests/support/member.rs"]
mod member;

use commonfabric_core_ir::plan::{encode_executable, executable_hash};
use serde_json::json;
use std::{fs, path::PathBuf};

fn main() {
    let dir = PathBuf::from(std::env::args_os().nth(1).unwrap());
    let plans = member::plans();
    if let Some(db) = std::env::args_os().nth(2) {
        let (provider, _) = member::install(std::path::Path::new(&db), &plans[1]);
        println!("{}", json!(provider.as_bytes()));
        return;
    }
    let [parent, child] = plans.each_ref().map(|p| executable_hash(p).unwrap());
    let paths = plans.each_ref().map(|p| {
        let path = dir.join(format!("{}.plan", p.header.lineage.0[0]));
        fs::write(&path, encode_executable(p).unwrap()).unwrap();
        path
    });
    let lineage = plans[0]
        .header
        .lineage
        .0
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let bootstrap = json!({"inputs":[[7,1,0]],"members":{"9":{"collection":vec![8;32],"order":0}}});
    fs::write(
        dir.join("demo.json"),
        json!({"plans":paths,"lineage":lineage,"bootstrap":bootstrap}).to_string(),
    )
    .unwrap();
    let config = json!({"static_dir":dir.join("public"),"data_dir":dir,"listen":"127.0.0.1:0"});
    fs::write(dir.join("server.json"), config.to_string()).unwrap();
    println!("{}", json!([parent.0, child.0]));
}

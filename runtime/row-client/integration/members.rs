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
    let [parent, child] = plans.each_ref().map(|p| executable_hash(p).unwrap());
    let paths = plans.each_ref().map(|p| {
        let path = dir.join(format!("{}.plan", p.header.lineage.0[0]));
        fs::write(&path, encode_executable(p).unwrap()).unwrap();
        path
    });
    let database = dir.join("space.db");
    let bootstrap = member::install(&database, child);
    let config = json!({"plans":paths,"space":"01".repeat(32),"database":database,"static_dir":dir.join("public"),"listen":"127.0.0.1:0","bootstrap":bootstrap});
    fs::write(dir.join("server.json"), config.to_string()).unwrap();
    println!("{}", json!([parent.0, child.0]));
}

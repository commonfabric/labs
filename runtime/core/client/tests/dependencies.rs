//! T-CONN-15 checks the resolved native client, including transitive edges.
use std::process::Command;

#[test]
fn client_has_no_execution_or_sqlite_dependencies() {
    let graph = Command::new(env!("CARGO"))
        .args([
            "tree",
            "--locked",
            "--offline",
            "-p",
            "commonfabric-core-client",
            "--prefix",
            "none",
        ])
        .output()
        .unwrap();
    assert!(
        graph.status.success(),
        "{}",
        String::from_utf8_lossy(&graph.stderr)
    );
    let tree = String::from_utf8(graph.stdout).unwrap();
    for line in tree.lines() {
        let name = line.split_whitespace().next().unwrap();
        assert!(
            !matches!(
                name,
                "commonfabric-core-server"
                    | "commonfabric-core-exec"
                    | "commonfabric-core-compiler"
                    | "libsqlite3-sys"
                    | "rusqlite"
            ),
            "{line}"
        );
    }
}

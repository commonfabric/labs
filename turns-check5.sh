# Runs in runtime/core.
failed=0
cargo test --locked -p commonfabric-core-server --test verify23_contracts t_search_5 --no-fail-fast || failed=1
python3 - <<'P'
p='server/tests/support/cross_space_verbs.rs'; s=open(p).read()
a='                let mut sites = db.prepare("SELECT idx FROM directory_text_sites").unwrap();\n'
assert s.count(a)==1
s=s.replace(a,'''                for (kind, sql) in [("table", "SELECT name FROM sqlite_schema WHERE type='table' AND (name LIKE '%text%' OR name LIKE '%search%')"), ("format", "SELECT idx || ' ' || ready FROM search_formats"), ("count", "SELECT count(*) || '' FROM search_rows")] {
                    match db.prepare(sql) {
                        Ok(mut q) => for row in q.query_map([], |r| r.get::<_, String>(0)).unwrap() { eprintln!("STORE {kind} {row:?}"); },
                        Err(error) => eprintln!("STORE {kind} {error}"),
                    }
                }
'''+a)
open(p,'w').write(s)
P
cargo test --locked -p commonfabric-core-server --test space_admin_wire a_called_verb_gets --no-fail-fast
exit $failed

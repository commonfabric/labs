failed=0
cargo clippy --locked -p commonfabric-core-exec -p commonfabric-core-server --all-targets -- -D warnings || failed=1
cargo test --locked -p commonfabric-core-server --lib cursor || failed=1
echo "WITH"
cargo test --locked -p commonfabric-core-server --test space_admin_wire referenced_rows -- --nocapture || failed=1
echo "CHECKED"
CF_CHECK_LOADS=1 cargo test --locked -p commonfabric-core-server --test space_admin_wire referenced_rows -- --nocapture || failed=1
git fetch -q --depth 1 origin 51848c40d93d730797947b3de42734aa2483899b
echo "WITHOUT THE CHANGE"
for f in exec/src/client/mod.rs exec/src/eval/indexed.rs server/src/directory/application/event.rs server/src/directory/application/mod.rs server/src/exec_core/cursor.rs server/src/exec_core/cursor/tests.rs server/src/exec_core/demand.rs server/src/directory/routing.rs server/tests/support/observations.rs; do git show 51848c40d93d730797947b3de42734aa2483899b:runtime/core/$f > $f; done
cargo test --locked -p commonfabric-core-server --test space_admin_wire referenced_rows -- --nocapture || failed=1
exit $failed

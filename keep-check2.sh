# Runs in runtime/core.
failed=0
cargo clippy --locked -p commonfabric-core-server --all-targets -- -D warnings || failed=1
cargo test --locked -p commonfabric-core-server --lib position || failed=1
cargo test --locked -p commonfabric-core-server --test space_admin_wire list_positions || failed=1
CF_CHECK_LOADS=1 cargo test --locked -p commonfabric-core-server --test space_admin_wire list_positions || failed=1
cargo test --locked -p commonfabric-core-server --lib --no-fail-fast || failed=1
cargo test --locked -p commonfabric-core-cf --test directory --no-fail-fast || failed=1
exit $failed

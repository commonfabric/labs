# Runs in runtime/core.
failed=0
cargo clippy --locked -p commonfabric-core-exec -p commonfabric-core-server --all-targets -- -D warnings || failed=1
cargo test --locked -p commonfabric-core-server --test space_admin_wire search_ || failed=1
CF_CHECK_LOADS=1 cargo test --locked -p commonfabric-core-server --test space_admin_wire search_ || failed=1
git fetch -q --depth 1 origin 6ef3f7fd09563eafdd89c64d3bfd8cf8d75ae053
git show 6ef3f7fd09563eafdd89c64d3bfd8cf8d75ae053:runtime/core/server/src/exec_core/projection.rs > server/src/exec_core/projection.rs
echo "WITHOUT THE CHANGE"
cargo test --locked -p commonfabric-core-server --test space_admin_wire search_pages && failed=1
exit $failed

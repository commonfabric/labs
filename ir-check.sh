# Runs in runtime/core.
failed=0
cargo clippy --locked -p commonfabric-core-ir --all-targets -- -D warnings || failed=1
cargo test --locked -p commonfabric-core-ir identity || failed=1
exit $failed

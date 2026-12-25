failed=0
cargo clippy --locked -p commonfabric-core-store -p commonfabric-core-server --all-targets -- -D warnings || failed=1
cargo test --locked -p commonfabric-core-store --all-features --no-fail-fast text || failed=1
cargo test --locked -p commonfabric-core-server --lib text --no-fail-fast || failed=1
exit $failed

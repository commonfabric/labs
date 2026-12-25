#!/usr/bin/env bash
# Usage: count.sh (in runtime/core). Prints how many open pages one press computes.
cargo test --locked -p commonfabric-core-server --test space_admin_wire -- \
  --exact --ignored --nocapture pages_with_instances::count_computed_pages

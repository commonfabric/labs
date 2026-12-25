#!/usr/bin/env bash
# Usage: count.sh (in runtime/core). Prints how many open pages one press
# computes, and what pages show of the instances of their space.
for name in count_computed_pages what_pages_show_of_their_instances; do
  cargo test --locked -p commonfabric-core-server --test space_admin_wire -- \
    --exact --ignored --nocapture "pages_of_others::$name"
done

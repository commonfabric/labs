# Performance program

Use [engineering priorities](ENGINEERING_PRIORITIES.md) to choose a user
action. State what starts the timer and which visible, authorized result
stops it. Record how often the action occurs and who experiences the delay.

Measure the [workload](BENCHMARKS.md) at a fixed revision, data size,
viewer and durability setting. Track cold and warm samples separately.
Compare the same action with the appropriate [target](../specs/compiled-row-runtime/01-targets-and-measurement.md)
on the [reference machine](compiled-row-reference-machine.md).

Separate compilation, server execution and commit, transport, client
processing and rendering. Check overlapping phases before adding times.
Use a focused experiment to identify the dominant cost and repeat the
end-to-end run after changing it. Verify visible values, refusals and
persistence alongside latency.

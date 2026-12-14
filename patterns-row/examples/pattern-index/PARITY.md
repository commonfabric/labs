# Pattern index test map

The four assertions in
[the original](../../../patterns/examples/pattern-index/pattern-index.test.tsx)
map to [address](pattern-index.test.tsx) and the
[executable JSX checks](../PART2-REPORT-examples-b.md#rendered-properties).
Steps 1 and 3 read the exported URL and name before and after an external edit.
Steps 2 and 4 read the rendered input value for each URL. The native case also
edits through the field, clears it, and verifies that a reader cannot replace
the shared URL.

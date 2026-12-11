---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the local implementation and qualification of three compiled handler capabilities."
---

# Sampling, reassigning locals and splitting UTF-16 text in compiled handlers

Quality sampling drew two numbers inside an authored handler. A conditional
variant consumed an extra draw only when it took that branch. An admitted
request needed its own seed before evaluation. Generating fresh entropy on
each attempt would change the sampled values after a crash. The host recorded
a seed against the store, event identity and request fingerprint in the
restore journal. After a forced exit between that commit and handler evaluation,
the resumed event used the recorded seed. A separate JavaScript calculation
agreed with native and Wasm for known seeds. Browser prediction stayed off for
seeded plans. This sampling API covered numerical draws. Mapping older identity
generators to it would require their individual identity contracts.

Delivery estimate exercised ordinary initialized scalar `let` bindings. Its
priority branch reassigned a fractional number. An immutable copy preserved
the first endpoint after the handler advanced the second. Each change consumed
a capture slot within the existing 32-slot bound. Branches selected the live
value lazily. Mutating arrays, arbitrary loop-carried state and mixing a local
update with a row write in the same conditional remained outside this slice.

Two additional compiler regressions appeared during review. A conditional row
write before a captured read needed to contribute its possible writes to the
following statements. A captured expression choosing between fractional values
needed to retain binary64 comparisons. A write-flow report also needed to
follow the input or capture supplying an array membership check. A report could
otherwise claim a static result for an event-dependent predicate. A separate
restore regression test checked that replacing a stored display preserved an
installed immutable-item policy.

UTF-16 labels split a string into JavaScript code units, trimmed and filtered
them, then rejoined them. A surrogate pair could separate and later become a
valid character again. The evaluator represented those intermediate units
locally. A row write still required scalar Unicode text. The independently
installed fixture kept the earlier Route labels revision and its executable
unchanged.

The three features first exceeded the 250,000-byte default Wasm guard at
250,272 gzip bytes in the primary checkout. Two further pinned Binaryen passes
reduced the same default module to 249,287 bytes. Search and extended text
weighed 102,009 and 171,797 gzip bytes when requested. On the paired prepared
Wasm workload, processing 128 ordinary labels increased from 88.8 to 116.7 µs
median. Processing 64 supplementary characters (128 code units) took 109.8 µs.
These measurements included concurrent host activity. Optimizing the ordinary
text path remained a follow-up.

The field-lock check compiled all 47 authored samples and demos under
`row-patterns`. The third new installation used a compiler fixture outside
that count. The separate unchanged-original census still accepted 0 of 477
modules. The three features advanced partial plan packages. None established
full compatibility with the original pattern language.

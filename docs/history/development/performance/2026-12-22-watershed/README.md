---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Watershed loopback measurements and audit of the cutover benchmarks."
---

# Watershed measurements, December 16–22, 2026

## December 22, published shell

Two runs of [the shell procedure](../../../../development/watershed-benchmarks.md)
used independent disposable databases and Chrome profiles on the 32-vCPU
Linux x86-64 Watershed host. Chrome 159.0.8154.107 ran headless at 1280 × 720
with Deno 2.9.9. Both used loopback, a running server and a signed-in writer.
There was no added latency. The shared host's one-minute load averages
before these runs were 0.06 and 0.33. There were no per-sample CPU controls.

| Milliseconds | First run | Repeat |
| --- | ---: | ---: |
| Topics signed-in reload | 149.9 | 134.3 |
| First discussion selection, one observation | 49.1 | 33.9 |
| Alternating discussion selection | 32.4 | 32.8 |
| FabriChat signed-in reload | 140.2 | 141.1 |
| Send to visible pending text | 15.6 | 15.5 |
| Send to matching timeline row in the DOM | 66.5 | 50.1 |
| First send to visible pending text, one observation | 15.3 | 15.7 |
| First send to timeline row, one observation | 66.2 | 66.5 |

Each series is the median of seven measurements unless marked as a single
observation. The [records](shell.jsonl) with `verifiedAfterReload` include
first actions separately. Every send showed the exact pending text.
**All 16 messages survived reload. All 16 saved rows were offscreen after
settlement.** Each row started at y = 3,597.125 in a 720 px viewport. A fast
preview did not establish visible delivery in the conversation. Times end
at an animation callback before paint.

The first two records in the file are earlier writer pilots without the
persistence and geometry checks. Their 16 failed hit tests alone could not
distinguish missing from offscreen messages. Their warm switch medians were
32.6 and 32.4 ms. The first pilot predates the address fingerprint field.
All runs used the same links, verified again after measurement.

The [published release](https://github.com/commonfabric/labs/actions/runs/50954944186)
was `44f1fd54e7`. The checksum matched the infra release and the embedded
manifest identifier matched the live site. Signed reads of both onboarding
links found everyone had writer access. A separate local owner installed
each app. Chrome used the regular key picker and Home profile flow on a
normal instance route. Neither app used a demo viewer.

| Team link | Installed source | Revision | Plan hash |
| --- | --- | ---: | --- |
| Topics | `ui.tsx` | 1 | `50748fb13590380524fa55824308e72bd5e6b25e523d46abe6cabd5abaf35b50` |
| FabriChat | `fabrichat/main.tsx` | 3 | `52fcaaa96605689198431679f3f5a52084a605b6ab63931bd152a00cedee2335` |

The Topics modules matched `patterns/apps/topics`. Compiling that exact
source and lock with the published binary produced a different plan and
stopped the pilot. Installing with `07c3924df8` reproduced the correct
plan. FabriChat's entry matched the parent of `b382f12e83`, before
[autoscroll](https://github.com/commonfabric/labs/pull/10763). The other
six modules matched the release. Both plan hashes matched again on the
current binary before Chrome opened.

The fixture had 4,774 short synthetic topics and two selected discussions
with one and twelve replies. Each switch checked a different hit-testable
heading and all reply texts. The chat started with 100 short messages and
the installed 30-message window. One writer sent all messages. The setup
excluded real content, dense links, mentions, files, concurrent writers,
network cost and fresh sign-in. The onboarding links had no Lunch Poll.
These results cannot predict latency for a long live thread or an LTE
client. No live board or chat data was copied or changed.

## December 19 and 20, demo client

[Demo aggregates](demo.jsonl) cover 15 release builds from December 16–20
with timestamps, commits, machine configuration, observed sample counts,
transfer sizes and resource figures. All used synthetic data. The last
two builds were `29a8ae7daa` and `69c97ce59e` (the tree of `07c3924df8`).
Their Chrome runs used the demo entry and a fixture identity.

| Diagnostic, median ms | Dec 19 | Dec 20 |
| --- | ---: | ---: |
| Topics 10,000, warm reopen | 41.2 | 41.3 |
| FabriChat 100, send acknowledgment | 67.8 | 68.8 |
| Lunch Poll 1,184 votes, read | 137.2 | 326.4 |
| Separate warm chat probe, Confirm to callback | 42.65 | 65.75 |

The first three rows used seven samples each. The last row used four after
excluding the first of five [warm probes](warm.jsonl). In a separate
[visibility check](visibility.jsonl), all five callbacks found the new row
at y = 5,651.5 in a 720 px viewport. All failed the hit test.

**The 41 ms result never measured a team discussion switch.** The benchmark
built `base/pattern-language/topics/main.tsx` and reopened the same card.
Its generated 10,000 topics had no replies or links. The team link opened
the two-pane `patterns/apps/topics/ui.tsx`. The chat scale test used a
50-message window and the 10,000-message case used a partitioned schema.

[Fixture controls](controls.jsonl) held the December 20 runtime constant.
The poll read took 162.0 ms with the earlier patterns and fixtures versus
327.4 ms with the newer ones. Both changed together. The single delivery
sample was for byte accounting only. [Paired chat samples](samples.jsonl)
accompany the [window reuse report](../2026-12-20-chat-window-reuse.md).
The [instrumented server probes](diag.jsonl) used three fresh copies per
scale. Nested dispatch and refresh timers overlap.

## Capacity and lower bounds

- [Load](load.jsonl) contains 24 seven-case sweeps. Group by `run`. For
  December 20, `load` overlapped migration work, `load-repeat` ran afterward
  with the same binaries, and `load-w64` used 64 directory workers. In the
  600-user, 60-space note case the December 19 commit p95 was 23.84 ms.
  December 20 gave 221.07 ms and then 21.68 ms. The overlap limits the
  comparison. The two counter cases measured login only.
- [Mail stores](mail.jsonl) group figures by run. On December 20 the
  40,000-header case ingested 489 rows/s and the 215,000-body case
  149 rows/s. The latter's median server window read after a write was
  2.188 ms.
- [Native floors](floors.jsonl) retain aggregates. [Harness floors](harness.jsonl)
  include verdicts where defined. On December 20 the harness reported 13
  passes and 16 ungraded measurements. The median step with 100 active
  sessions was 9.99 ms and p95 was 16.13 ms.

These files collate saved results. They omit host names, identity and
event addresses, process details and individual native floor samples.
An absent field means the record does not supply that measurement.
For related experiments see the [December 15 capacity sweep](../2026-12-15-watershed-load-test/README.md)
and [December 18 harness measurements](../2026-12-18-watershed-harness-floors.md).

## Live network observations, separate from host timings

On December 20 an authenticated Chrome profile on a Mac opened the team
board. The median of 21 warm switches was 833 ms. With 250 ms simulated
latency and 5/1 Mbps shaping it was 973 ms. On December 21 the paired
rollout of [first view](https://github.com/commonfabric/labs/pull/10726)
reduced median fresh navigation from 2,883 to 2,301 ms and signed-in reload
from 1,911 to 1,444 ms in five profiles per release. The
[scoped SQLite follow-up](https://github.com/commonfabric/labs/pull/10733)
gave 1,412 and 1,430 ms for signed-in reload before and after deployment,
with 622.2 and 624.1 ms for 21 normal selections. HTTPS round trip was
about 146 ms. One target gained three replies. These are summaries from
the rollout notes. The content-bearing live traces are excluded.

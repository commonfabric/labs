---
status: historical
created: 2026-12-18
archived: 2026-12-18
reason: "Gate H decision and H.0 measurements on idle Watershed at 8cd540389f."
---

# Gate H on Watershed

On December 18, 2026, Berni approved Option 1 for H.15. The median limit
for a step with 100 active sessions rose from 8 ms to 12 ms. The p95 limit
stayed at 20 ms. The measured 11.1722 ms median and 17.8903 ms p95 meet
both limits. This closes the last item on the harness kit's owed list.
M12.5 owns removal of the Deno harness and agent runner at the switch.

## What the run measured

The release build at `8cd540389f` ran `harness-kit -- floors --samples 300`
on idle `watershed`, a Linux `c4-highcpu-32` with NVMe storage. Of the 29
reported figures, 28 passed or served as baselines and supporting counts.
Every p95 passed. Only the 100-session median missed a target. The same
samples meet all applicable targets under the ruling.

At that load, the estimated contributions to a step were about 8.0 ms for
the two NVMe syncs sharing one SQLite WAL writer, 2.5 ms for 25.6 MiB over
loopback TCP and 0.67 ms for harness CPU. The ruling keeps
`PRAGMA synchronous = FULL` and both crash recovery barriers of AGENT-46.
The response must be durable before the read starts and the outcome must
be durable before the next model request.

## Original output

The target column and final message reflect the limits in the measured build.

```text
### Harness measurements on watershed.us-west1-a.c.commontools-core.internal (linux, reference host, release, quick=false)

Medians below 30 samples are exploratory. p95 requires 300 samples.

| Operation | n | Median or count | p95 | Floor (ms) | Target (median / p95 or limit) |
|---|---:|---:|---:|---|---|
| process | 300 | 0.5140 ms | 0.7639 | — | — |
| WAL row | 300 | 1.3498 ms | 1.7408 | — | — |
| JSON 256 KiB | 300 | 0.0904 ms | 0.1006 | — | — |
| JSON 1 MiB | 300 | 0.3775 ms | 0.3883 | — | — |
| Unix RTT | 300 | 0.0048 ms | 0.0183 | — | — |
| TCP RTT | 300 | 0.0333 ms | 0.0423 | — | — |
| describe | 300 | 0.7512 ms | 1.0230 | process 0.5140 | 10 / 25 ms |
| describe peak | 1 | 5.7148 MiB | — | — | ≤10.0 |
| run to gateway receipt | 300 | 8.3990 ms | 9.7461 | process 0.5140 | 10 / 25 ms |
| step no sync | 300 | 0.6696 ms | 0.9061 | JSON 256 KiB 0.0904 | 1 / 3 ms |
| step durable | 300 | 3.5728 ms | 4.5410 | WAL row 1.3498 | 5 / 12 ms |
| read step syncs | 1 | 2.0000 waits | — | — | 2 |
| JSON bodies on wire | 1 | 1.0000 per request | — | — | 1 |
| one-event follow | 1 | 1.0000 rows | — | — | 1 |
| SQLite writes over 100 steps | 1 | 2153760.0000 bytes | — | — | ≤10562488 |
| WAL writes | 1 | 1977632.0000 bytes | — | — | included |
| database writes | 1 | 176128.0000 bytes | — | — | included |
| event bodies over 100 steps | 1 | 2640622.0000 bytes | — | — | denominator |
| write amplification | 1 | 0.8156 × | — | — | ≤4 |
| context from replacement | 1 | 3.0000 events | — | — | 3 + retained prompts |
| retained prompts | 1 | 1.0000 events | — | — | 1 |
| outcome sync to gateway receipt per MiB | 300 | 0.9115 ms | 1.1142 | JSON 1 MiB 0.3775 | 2 / 5 ms |
| durable turn start to follower (1 KiB prompt) | 300 | 0.1337 ms | 0.1718 | Unix RTT 0.0048 | 0.2 / 1 ms |
| Unix socket follow 10,000 × 1 KiB | 300 | 43.5390 ms | 45.3937 | Unix RTT 0.0048 | 100 / 250 ms |
| serve empty | 1 | 13.8398 MiB | — | — | ≤20.0 |
| idle session delta | 1 | 8.5880 KiB | — | — | ≤64.0 |
| serve 1,000 stored / 10 in flight | 300 | 24.4164 ms | 29.4745 | process 0.5140 | 50 / 150 ms |
| step with 100 active sessions | 300 | 11.1722 ms | 17.8903 | WAL row 1.3498 | 8 / 20 ms |
| in-flight session delta | 1 | 622.9200 KiB | — | — | ≤4753.2 |
Harness measurements exceeded one or more targets.
```

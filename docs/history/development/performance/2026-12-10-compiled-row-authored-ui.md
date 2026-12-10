---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record of the first two source-authored built-in screens and the local timing probes."
---

# Authored Lunch Poll and Home screens

Lunch Poll and Home moved to authored JSX with verified descriptors delivered
in their first API response. Both executable plans matched their previous
compiled plans. A disposable pre-template Lunch Poll database reopened on the
same origin with the same actor, revision, own mark and ranking and rendered
from the authored descriptor. No production database was involved.

The Chromium smoke exercised three isolated joined profiles on Lunch Poll.
All three saw the mixed tally, recast and same-color removal. Rust Wasm still
predicted while an actual request was held, and a real server receipt conflict
rolled the prediction back. Keyed ranking changes preserved keyboard focus.
Home loaded saved profile name and bio after reload, preserved text in an
unsaved editor while another form added a room, and opened the actor's room.
An outsider could not open that private chat or receive its title and rows.
Both built-ins and an independently installed Checklist exercised the same
template renderer.

## Cold first screens

Each probe used a new Chromium profile on a disposable server. It confirmed
the authoritative layout followed exactly one API response, `/api/first`.
Authored first screens skipped the built-in template bundle. Each row is a
single local observation. The gzip column compresses the observed bodies
offline. This did not exercise production parking, an injected round trip,
a reference hardware budget, or Wasm startup.

| Workload | Template | Navigation to first authoritative layout (ms) | JavaScript body bytes | gzip estimate bytes |
| --- | --- | ---: | ---: | ---: |
| lunch_poll | Authored | 70.2 | 44,582 | 12,474 |
| fabrichat | Built-in | 34.5 | 49,945 | 14,037 |
| home | Authored | 37.3 | 44,582 | 12,474 |
| topics | Built-in | 35.1 | 49,945 | 14,037 |

## Shared vote over a 50 ms socket relay

The probe used ten joined voters and ten options with one writer and two
readers in three independent Chromium processes. It checked 915 turns, including
warmups and removals, with 2,745 displayed assertions. The table is generated
from 300 casts and 300 recasts. The release host requested SQLite WAL FULL and
fullfsync. Saved is the rendered receipt after reconciliation. Stable-media
durability, current-runtime matched controls, and product CFC are outside this
local diagnostic.

| Endpoint | Cast median / p95 ms | Recast median / p95 ms |
| --- | ---: | ---: |
| Local predicted feedback | 5.40 / 9.10 | 4.95 / 9.20 |
| Saved acknowledgement | 116.40 / 121.20 | 116.20 / 120.60 |
| Author to designated second viewer | 70.80 / 79.00 | 70.30 / 77.90 |
| Author to all three viewers | 71.10 / 79.00 | 70.30 / 78.00 |

[Browser probe commands](../../../../runtime/row-client/README.md) reproduce the
measurement. The full source migration still requires FabriChat's local
thread selection and nested message bindings and Topics' authorized maintained
search and detail services. Both keep their verified built-in screens while
those bindings are developed.

# Topics browser control

Use a disposable file-backed source Toolshed. Start it with space ACL
enforcement, strict CFC, and server execution enabled. Publish an unused
loopback memory port for the driver to bind as a 50 ms round-trip proxy.

```sh
topics_store=$(mktemp -d /tmp/m0-topics.XXXXXX)
env -u DB_PATH \
  MEMORY_DIR="file://$topics_store/" \
  MEMORY_PUBLIC_URL=http://127.0.0.1:17411 \
  MEMORY_ACL_MODE=enforce \
  EXPERIMENTAL_SERVER_EXECUTION=true \
  PORT_OFFSET=9410 ./scripts/start-local-dev.sh

API_URL=http://localhost:17410/ \
  CF_M0_MEMORY_DIR="$topics_store" \
  CF_M0_TOPICS_COUNT=100 \
  deno run -A patterns/integration/m0-topics.browser.ts

PORT_OFFSET=9410 ./scripts/stop-local-dev.sh
```

The scale can be 100, 1,000 or 10,000. Seeding invokes the real board's addTopic
verb for every topic, verifies each receipt and verifies the order, count and
activity of the published index. The owner and an admitted writer file from two
independent Chromium processes. A third browser signs in with a READ grant. An
ungranted principal must be refused on the same space. Each browser demonstrates
its memory WebSocket upgrade through the proxy.

The board load starts at a shell route request after login and ends when the
first page shows 50 distinct cards with the expected labels, numbers and
activity order. The board load uses Deno time around the shell route request and
receipt of the CDP render probe, so it includes driver overhead. Browser filing
captures the trusted Start gestures and ends when each browser shows both new
titles, distinct consecutive filing numbers, and the updated count. A
browser-side time records each observed DOM update. The driver cannot prove both
requests were simultaneously in flight without transport timestamps.

## Matched authorization is required

The public fixture is eligible only for exploratory timings. It records no
private-backlink comparison. The current Topics board declares
[indexed collections](../apps/topics/main.tsx#L744) without a per-row
read-clearance rule, and the
[actual backlink query](../apps/topics/topic.tsx#L572) asks for all mirrored
mention sources and their titles, with no read-clearance option at its
[call site](../apps/topics/topic.tsx#L2669). SQLite's
[read-time clearance contract](../../docs/specs/sqlite-builtin/06-cfc.md)
requires both explicit query opt-in and permission on the touched rule-bearing
tables. An outsider denied the entire board does not exercise a same-board
reader who can see the target and public links but cannot see one private
source. Any private-backlink result needs the same authorization in both arms
and must verify that this viewer observes neither the hidden backlink nor a
count that includes it.

The driver also lacks a verified production parked start and stable-media
confirmation. Larger public boards would exercise indexing and rendered window
stability only. They cannot validate private-backlink parity and are deferred
pending an authorized same-board fixture and the clearance contract.

## Verified public smoke

At 100 seeded topics, all three independent browsers rendered 50 distinct cards
matching the seeded index. The owner and writer filed two new topics through the
real Start control, and all three viewers saw the same titles and filing
numbers. The board's count advanced to 102. The driver emitted raw partial
samples with control eligibility disabled. The 1,000 and 10,000 public-only runs
remain unmeasured.

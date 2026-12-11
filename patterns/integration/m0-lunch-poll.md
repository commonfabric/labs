# Lunch Poll browser control

Run the [Lunch Poll browser driver](m0-lunch-poll.browser.ts) from a disposable
Labs worktree. It creates a fresh poll and ten voter identities, adds ten
options through the poll's handler, and keeps three independent Chromium
processes open for the measured cast and recast. The server runs in its own Deno
process. Each browser's worker must report a successful WebSocket upgrade to the
proxy before its observations are counted.

Use an unused set of ports for the shell (14533), Toolshed (17360), and proxy
(17361) in this example.

```sh
m0_store=$(mktemp -d /tmp/m0-lunch-poll.XXXXXX)
env -u DB_PATH \
  MEMORY_DIR="file://$m0_store/" \
  MEMORY_PUBLIC_URL=http://127.0.0.1:17361 \
  MEMORY_ACL_MODE=enforce \
  EXPERIMENTAL_SERVER_EXECUTION=true \
  PORT_OFFSET=9360 ./scripts/start-local-dev.sh

API_URL=http://localhost:17360/ \
  CF_M0_MEMORY_DIR="$m0_store" \
  CF_M0_LUNCH_SAMPLES=1 \
  deno run -A patterns/integration/m0-lunch-poll.browser.ts

PORT_OFFSET=9360 ./scripts/stop-local-dev.sh
```

The proxy accepts the shell navigation during untimed setup and the browsers'
Memory connections throughout the run. Gesture timing begins with all three
pages open. The deployment must publish the proxy as its Memory origin because
the development shell otherwise uses the direct Toolshed URL baked into its
build. The driver checks the server-execution setting and CFC posture at
`/api/meta` and the live serving loop at `/api/health/stats`. It probes the ACL
with a nonmember identity and checks the poll's SQLite file. It arms a browser
listener for the author's trusted click and records when each page's DOM
contains the expected winner, tally, and vote. The captured times bracket the
browser's DOM update. The driver does not measure compositor presentation.

The author and both remote viewers start authenticated with the seeded poll on
screen. One pair exercises the workflow and emits counts and raw samples. Counts
for cast and recast are independent. A median requires 30 samples of a kind and
a 95th percentile requires 300. Each sample contains one gesture. The driver
covers one history size and does not have a verified stable-media confirmation
at the author.

Set `CF_M0_PARITY_SCREENSHOT` to an output PNG path to capture the author's 1024
× 768 baseline after the seeded votes are visible and before timing.

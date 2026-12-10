# FabriChat first-screen experiment

Run the [room browser driver](m0-fabrichat-room.browser.ts) from a disposable
Labs worktree. It uses the existing room fixture's twelve real members and seeds
the requested 30 or 120 messages through the workload's handlers. It opens a
fresh Chromium profile, signs the starter into their own profile space, and then
measures in-app navigation to the room. The observer checks the exact message
order and each row's author badge, requires the latest message and enabled
composer on screen, and checks a real send afterward.

Use free ports for the shell, Toolshed, and delayed memory proxy.

```sh
room_store=$(mktemp -d /tmp/m0-fabrichat.XXXXXX)
env -u DB_PATH \
  MEMORY_DIR="file://$room_store/" \
  MEMORY_PUBLIC_URL=http://127.0.0.1:17661 \
  MEMORY_ACL_MODE=enforce \
  EXPERIMENTAL_SERVER_EXECUTION=true \
  PORT_OFFSET=9660 ./scripts/start-local-dev.sh

API_URL=http://localhost:17660/ \
  CF_M0_MEMORY_DIR="$room_store" \
  CF_M0_TOOLSHED_PID="$(lsof -nP -iTCP:17660 -sTCP:LISTEN -t)" \
  CF_WAIT_FOR_CONDITION_TIMEOUT_MS=45000 \
  deno run -A patterns/integration/m0-fabrichat-room.browser.ts 30

PORT_OFFSET=9660 ./scripts/stop-local-dev.sh
```

Use the argument `120` for the larger fixture. An existing fixture from the same
disposable Toolshed can be supplied with `CF_M0_ROOM_FIXTURE`. The post-sample
send changes that room, so create a fresh fixture for each run.

Before opening the browser, the driver checks the Toolshed PID, inspects its
SQLite file descriptors, and probes refusal of a nonmember. Chrome's runtime
worker must open its memory WebSocket through the published 50 ms proxy. The
driver reports why a run falls short of a target control, including open
database descriptors, the growing main-message window, and the fixture's
ordinary messages. Stable-media confirmation and a history sweep remain open. A
first-screen timeout records the real DOM state and emits no latency sample.

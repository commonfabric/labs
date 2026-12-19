# M0 browser controls

Run the target-condition report from the repository root.

```sh
deno run -A patterns/integration/controls/run.ts --samples=1
```

Omit `--samples` to request 300 observations. Memory v2's ordinary SQLite commit
runs with WAL and `synchronous=NORMAL`. The target report records a durability
failure and leaves the latency fields out for those rows.

The browser endpoints can also be exercised on an isolated Toolshed process that
serves a matching local shell build on the same origin. Configure
`MEMORY_ACL_MODE=enforce`, server execution, and a dedicated file-backed
`MEMORY_DIR`. Keep the Memory address same-origin so the browser's WebSockets
pass through its observer. Provide the listener PID and Memory directory to the
diagnostic runner.

```sh
CF_LOG_LEVEL=silent \
CF_CONTROL_DIAGNOSTIC_API=http://127.0.0.1:8000 \
CF_CONTROL_SERVER_PID=12345 \
CF_CONTROL_MEMORY_DIR=/path/to/isolated/memory \
CF_CONTROL_DIAGNOSTIC_TARGET=home-first-creation \
deno run -A patterns/integration/controls/run.ts --samples=1
```

Choose a diagnostic by its `target` in the JSON. Each viewer gets a separate
browser profile, browser process, and delayed connection. A shared-edit display
is read from the page after a paint opportunity. The burst observer pairs each
event-append request with its acknowledgment and requires a time interval shared
by all of them. Cold diagnostics check the actual database descriptors before
navigation. The diagnostic remains a failed target row when stable-media
durability or another required condition is unavailable. Its `exercises` field
lists the observations it verified. For a shared edit these include rendered
tallies and how many samples had exactly one acknowledged event append sent
after the gesture on the author's connection. Vote event IDs and pending event
appends remain unverified. For first-time Home creation the observations include
a Home SQLite file and a rendered profile-picker input after clicking the
Profile tab. The report identifies any observations where the file already
existed before navigation.

Run the in-process server controls with
`deno run -A runtime/runner/bench/server-controls/run.ts --samples=1`. The
[reference-machine procedure](../../../docs/development/compiled-row-reference-machine.md)
runs independently of the runtime.

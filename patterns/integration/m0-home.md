# Home browser observations

Run the [Home browser driver](m0-home.browser.ts) against a disposable local
Toolshed and development shell. The driver generates new synthetic identities.
Run each scenario separately so the two samples represent different operations.

```sh
m0_store=$(mktemp -d /tmp/m0-home.XXXXXX)
env -u DB_PATH \
  MEMORY_DIR="file://$m0_store/" \
  MEMORY_PUBLIC_URL=http://127.0.0.1:17361 \
  MEMORY_ACL_MODE=enforce \
  EXPERIMENTAL_SERVER_EXECUTION=true \
  PORT_OFFSET=9360 ./scripts/start-local-dev.sh

API_URL=http://localhost:17360/ CF_M0_MEMORY_DIR="$m0_store" \
  deno run --frozen -A patterns/integration/m0-home.browser.ts first-time

API_URL=http://localhost:17360/ CF_M0_MEMORY_DIR="$m0_store" \
  deno run --frozen -A patterns/integration/m0-home.browser.ts existing

PORT_OFFSET=9360 ./scripts/stop-local-dev.sh
```

Use unused ports for the shell, Toolshed, and Memory proxy. The driver verifies
active server execution and strict CFC metadata, independently checks the Home's
denial of an ungranted reader, and requires a SQLite file. It uses Chromium's
network events to verify its Memory socket crossed the 50 ms delay proxy.

## First-time Home

The new identity has no SQLite Home before navigation. The browser starts at
`/`, authenticates, and observes its Home create-space field once that field is
visible and enabled. The browser clocks from the navigation start. The raw
observation includes authentication, and the SQLite file and UI result do not
establish stable media. It is partial evidence for navigation to an onboarding
action.

## Existing Home

Setup creates a profile through the trusted Home UI and a managed space through
the same production runtime call the create-space control uses. It then closes
the seed browser. A fresh browser navigates to Home and observes the named
selectable space in the Spaces tab. The driver checks the named profile
afterward on the Profile tab. The running server is shared with setup, so the
existing Home opens without a production park. The screen observation includes
authentication and stops on Spaces, while the profile requires a separate tab.
This is partial evidence for the existing-Home endpoint.

The driver records one sample at a single history size and emits neither
percentiles nor a qualified control.

Set `CF_M0_PARITY_SCREENSHOT` to an output path prefix to capture the Spaces tab
and, for an existing Home, the Profile tab. Images are taken at 1024 × 768 after
the tab transition and outside the measured endpoint.

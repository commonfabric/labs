# Part 2 integration tracker

## Wave 83c

**Chrome passed 5 of 14 steps across five files.** Both checkbox suites passed.
Home accepted Enter and showed Grace Hopper. All nine click cases filled the
name, then failed at the first `CreateProfile` click. No test step or assertion
changed.

| File and first blocked line                            | Port | Passed | Failed | Steps in source order                                                                          |
| ------------------------------------------------------ | ---: | -----: | -----: | ---------------------------------------------------------------------------------------------- |
| [Checkbox](./cf-checkbox.test.ts)                      | 8390 |      4 |      0 | Load, initial status, toggle on and off, host enabled → disabled → enabled all passed.         |
| [Profile](./home-profile.test.ts#L151)                 | 8391 |      1 |      4 | Create by click, append, edit non-default and move default failed. Keyboard submission passed. |
| [Reload](./home-profile-reload-durability.test.ts#L76) | 8392 |      0 |      2 | Single and rapid creates both failed before reload.                                            |
| [Rehydration](./home-rehydration-churn.test.ts#L98)    | 8393 |      0 |      2 | Recommit measurement and post-reload creation both failed during initial creation.             |
| [Private inbox](./home-private-inbox.test.ts#L65)      | 8394 |      0 |      1 | Failed before the independent inbox and profile pointer reads.                                 |

The [shared waits](../../runtime/integration/utils.ts) use `viewSettled()` on
row and retain separate `rt.idle()` and `rt.allSynced()` calls on legacy. Every
failed probe saw “Create profile” but found no
`[data-ui-action="CreateProfile"]` during the 15 s wait.
[Home](../system/home/home.tsx#L588) uses
[ProfilePicker](../system/profile-picker/profile-picker.tsx#L211), whose
[creation field](../system/profile-create/profile-create.tsx#L860) carries the
action on `cf-submit-input`.
[Row Home](../../patterns-row/system/home/main.tsx#L503) creates local profiles
through a separate input and button. The prebuilt compiler reported
`invalid attribute data-ui-action` on `button`, `cf-button` and
`cf-submit-input`. The
[compiler](../../runtime/core/compiler/src/types/jsx.rs#L205) and
[verifier](../../runtime/core/verify/src/plan/sections.rs#L637) admit that
attribute only on `cf-pattern-install`. A trusted profile submit control needs
runtime support. Home is unchanged.

From the repository root, Deno 2.9.8 used Google Chrome with
`--use-mock-keychain --password-store=basic`. The harness reads the debug binary
and assets from the same target. All ten native tests passed.

```sh
export CF_ROW_TARGET=/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target
export CF_ROW_BIN="$CF_ROW_TARGET/debug/cf-row" ROW_ASSETS="$CF_ROW_TARGET/row-assets"
export CF_INTEGRATION_ENGINE=row CF_WAIT_FOR_CONDITION_TIMEOUT_MS=15000
unset CF_ROW_SERVER
"$CF_ROW_BIN" test patterns-row/examples/cf-checkbox-disabled/main.test.tsx patterns-row/system/home/*.test.tsx
CF_ROW_TEST_PORT=8390 deno test -A --frozen --no-check --shuffle=83 patterns/integration/cf-checkbox.test.ts
CF_ROW_TEST_PORT=8391 deno test -A --frozen --no-check --shuffle=83 patterns/integration/home-profile.test.ts
CF_ROW_TEST_PORT=8392 deno test -A --frozen --no-check --shuffle=83 patterns/integration/home-profile-reload-durability.test.ts
CF_ROW_TEST_PORT=8393 deno test -A --frozen --no-check --shuffle=83 patterns/integration/home-rehydration-churn.test.ts
CF_ROW_TEST_PORT=8394 deno test -A --frozen --no-check --shuffle=83 patterns/integration/home-private-inbox.test.ts
CF_ROW_TEST_PORT=8395 deno test -A --frozen --shuffle=83 runtime/integration/test/row-harness.test.ts
```

The separate row harness passed both steps. `deno fmt --check`, `deno lint`,
`deno task check`, `deno task check-no-waitfor`, `deno task check-host-boundary`
and `git diff --check` passed. After teardown, `lsof -nP -iTCP:8390-8396` found
no connections or listeners. No server PID or test Chrome process remained.

## Wave 78b · Row view settlement

**The checkbox now toggles in both directions. All ten Home cases pass the
Profile click.** One of six unchanged pattern files passes in full. Across seven
suites, two passed, four failed in their test bodies and one failed in setup.
Six steps passed and ten failed. The disabled checkbox step never ran.

| Chrome file                                                | Port | Earlier passes | Current passes | First remaining blocker                                        |
| ---------------------------------------------------------- | ---: | -------------: | -------------: | -------------------------------------------------------------- |
| [Checkbox](./cf-checkbox.test.ts)                          | 8293 |            2/3 |            3/3 | Separate disabled suite throws at line 158 before its one step |
| [Private inbox](./home-private-inbox.test.ts)              | 8294 |            0/1 |            0/1 | No trusted `CreateProfile` target at line 66                   |
| [Profile reload](./home-profile-reload-durability.test.ts) | 8295 |            0/2 |            0/2 | Both wait for `rt.idle()` at line 64                           |
| [Profile](./home-profile.test.ts)                          | 8296 |            0/5 |            0/5 | All five wait for `rt.idle()` at line 127                      |
| [Rehydration](./home-rehydration-churn.test.ts)            | 8297 |            0/2 |            0/2 | Both wait for `rt.allSynced()` at line 93                      |
| [Counter](./counter.test.ts)                               | 8298 |            3/3 |            3/3 | None. Initial value, live update and refresh passed            |

Earlier counts come from Wave 73b for Checkbox, 74a for Counter and 76c for
Home. Checkbox counts include only the bound control suite in both runs. The
other suite explicitly throws `Row fixture missing for cf-checkbox-disabled.tsx`
on the row engine.

Each Home failure followed a 15,000 ms wait with Profile content in the DOM. The
row shell exposes `commonfabric.viewSettled()`. It has no legacy
`commonfabric.rt`. The reload cases cover single and rapid creates. The five
Profile cases cover creation, appending, editing, changing the default and
keyboard submission. The rehydration cases cover recommits and a post-reload
create. These waits precede the operations those cases set out to check. In the
inbox case the local Create profile button lacks the trusted
`data-ui-action="CreateProfile"` that the helper requires. No profile durability
or private inbox assertion passed.

All five shell steps passed on port 8292. The packaged Home test held back a
real event receipt across two animation frames and observed settlement only
after release, a worker tick and the Profile summary in the DOM. The linked
device reload and all three entry cases passed.

The run used `deno task row-assets` with prebuilt browser Wasm, build
`3c2cee1ebe6a27997428232da4514acc33526186dd367f92141c870044f9e83b`. Each pattern
file used a fresh loopback deployment serving that directory,
`CF_INTEGRATION_ENGINE=row`, `CF_ROW_SERVER` set to its HTTP origin,
`CF_WAIT_FOR_CONDITION_TIMEOUT_MS=15000` and
`deno test -A --frozen --no-check --shuffle=78`. The shell command used
`CF_ROW_LISTEN=127.0.0.1:8292` and `CF_ROW_TEST_PORT=8292` with type checking
enabled. Temporary build adapters selected the shared binaries, libraries and
Wasm. Only disposable test helpers linked against those libraries.

## Wave 76c Home

**Chrome can switch Home tabs. All ten browser cases stop before the first
click.** The seven Home files include four Chrome files and three that create
legacy runtimes directly. The 16 cases on port 8290 in Wave 73b included six
FabriChat cases. This run covered only Home.

| Home file                                                   | Driver | Port | Steps passed | Result                         | First finding                                      |
| ----------------------------------------------------------- | ------ | ---: | -----------: | ------------------------------ | -------------------------------------------------- |
| [Private inbox](./home-private-inbox.test.ts)               | Chrome | 8286 |          0/1 | needs-step-or-assertion-change | Profile click at line 64                           |
| [Profile reload](./home-profile-reload-durability.test.ts)  | Chrome | 8287 |          0/2 | needs-step-or-assertion-change | Profile click at line 99                           |
| [Profile](./home-profile.test.ts)                           | Chrome | 8288 |          0/5 | needs-step-or-assertion-change | Profile clicks at lines 190, 209, 234, 278 and 304 |
| [Rehydration](./home-rehydration-churn.test.ts)             | Chrome | 8289 |          0/2 | needs-step-or-assertion-change | Profile click at line 117                          |
| [Interface schemas](./home-interface-schemas.test.ts)       | Legacy | 8280 |          1/1 | passes-unchanged               | Schema projections only                            |
| [Interface upgrade](./home-interface-upgrade.test.ts)       | Legacy | 8281 |          8/8 | passes-unchanged               | In-place upgrades only                             |
| [Shared space catalog](./home-shared-space-catalog.test.ts) | Legacy | 8282 |        57/57 | passes-unchanged               | Catalog operations only                            |

Each Chrome case reported
`Timed out waiting for cf-tab[value="profile"] to be clickable.` after 15,000
ms. Every last probe showed `visible: true` and `disabled: false`.
[`settleAndMarkTargets`](./cfc-browser-helpers.ts#L398-L401) returns false
before it searches for the control when `globalThis.commonfabric?.viewSettled`
is absent. The Wave 76c shell exposed no such method. None of the ten cases
reached a profile write or a later assertion.

An independent Chrome run clicked Profile, Favorites, Self, Agent runs, Chats,
Social spaces, Spaces and Profile again. Each click showed just the requested
panel and emitted one `cf-change`. The row harness passed both steps, including
the two-browser Profile check. All nine native Home tests and all five shell
steps passed. No integration steps or assertions changed.

The three legacy files ignore `CF_INTEGRATION_ENGINE` and never contact the
configured port. Their 66 passes contribute no row coverage. Counting these
separately, the inventory contains three unchanged legacy passes, one setup-only
row pass, 14 files needing changes, five failures and 123 unrun files.

### Repeating the Home run

Use a target with the prebuilt `debug/cf-row` and this checkout's published
`row-assets`. With separate targets, point `CF_ROW_SERVER` at a fresh
`cf-row serve` using the local assets for each Chrome file. The reported run
used separate targets and waited for each listening event before running Deno.

```sh
export CF_INTEGRATION_ENGINE=row CF_WAIT_FOR_CONDITION_TIMEOUT_MS=15000
export CF_ROW_TARGET="$PWD/runtime/core/target"
unset CF_ROW_SERVER
port=8280
for f in patterns/integration/home-{interface-schemas,interface-upgrade,shared-space-catalog}.test.ts; do
  CF_ROW_TEST_PORT=$port deno test -A --frozen --no-check --shuffle=76 "$f"
  port=$((port + 1))
done
port=8286
for f in patterns/integration/home-{private-inbox,profile-reload-durability,profile,rehydration-churn}.test.ts; do
  PIPE_CONSOLE=1 CF_ROW_TEST_PORT=$port deno test -A --frozen --no-check --shuffle=76 "$f"
  port=$((port + 1))
done
```

## Wave 74a

**One of four rerun pattern files passed in Chrome.** The four files contain
five suites and 33 steps. Wave 73b recorded five failed suites and 33 failed
steps. The rerun passed one suite and three steps. Four suites and 30 steps
failed. No rerun reported a sink violation or subscription refusal.

| Pattern file                                           | Steps passed | Steps failed | Last result                                                                                                           |
| ------------------------------------------------------ | -----------: | -----------: | --------------------------------------------------------------------------------------------------------------------- |
| [Counter](./counter.test.ts)                           |            3 |            0 | Chrome showed the initial 0th ordinal, the live 42nd and the 42nd after refresh.                                      |
| [Code editor](./cf-code-editor.test.ts)                |            0 |           28 | All 28 mounted. Both suites wait for CodeMirror's `_editorView`. The row control has a shadow textarea.               |
| [FabriChat](./fabrichat.test.ts)                       |            0 |            1 | Chrome rendered Conversations, Members and Send. The test timed out waiting for `globalThis.commonfabric?.rt.idle()`. |
| [Composer drafts](./fabrichat-composer-drafts.test.ts) |            0 |            1 | The same chat view rendered. The test could not fill `#wish-profile-name-input`.                                      |

The inventory combines these four results with the other 16 files attempted in
Wave 73b. Counter uses the row setup with its original test steps. No editor
cursor, profile, message or draft behavior passed in this rerun.

| Result                         | Original 145 | All top-level files |
| ------------------------------ | -----------: | ------------------: |
| passes-unchanged               |            0 |                   0 |
| passes-setup-only              |            1 |                   1 |
| needs-step-or-assertion-change |           14 |                  14 |
| fails                          |            5 |                   5 |
| not-run                        |          125 |                 126 |
| Total                          |          145 |                 146 |

### What changed in the rerun

- The renderer rejected whole constant styles on the mount at change 0. The
  style sink accepts the Counter's `font-variant-numeric:tabular-nums` and the
  editor's `background:#f5f5f5` with restricted value checks. A separate Chrome
  probe confirmed both styles, the default-only Counter's 0th ordinal and the
  editor's textarea. The sink tests still reject image sources and unsafe
  declarations.
- An explicit zero left the root value on the instance without the input columns
  used by the browser. The server resolves the value and writable slots from the
  saved lock and materializes the labeled space singleton before the first view.
  A rebind retires the engine. The shell reconnects after the requested restart
  delay, and the independent observer skips empty deltas when the same value is
  bound twice.
- The harness sets up Home on a Home visit. Eager setup registered a Home
  without a `profile` export. An optional wish can resolve to absence for a
  fresh user, while a registered Home with an unavailable export still causes
  refusal. Both fresh chat views asked the user to set a display name. The
  sidebar reported “Personal directory not installed” and the shell showed that
  recording the device delegation was pending.

### Wave 74a reproduction

Run in zsh from the worktree root. These runs used the local debug build based
on `0d554acecf`, Deno 2.9.8 and Google Chrome 159.0.8154.58 on macOS with
`--use-mock-keychain --password-store=basic`. The harness stops each server by
PID and waits for exit. The shell fixtures allocate their own ephemeral loopback
ports. Run each batch independently.

```sh
export CF_ROW_TARGET="$PWD/runtime/core/target"
unset CF_ROW_SERVER
(cd runtime/core && cargo build --locked -p commonfabric-core-cf-row)
deno task row-assets
export CF_INTEGRATION_ENGINE=row CF_WAIT_FOR_CONDITION_TIMEOUT_MS=10000 PIPE_CONSOLE=1
CF_ROW_TEST_PORT=8267 deno test -A --frozen --no-check --shuffle=74 patterns/integration/{counter,fabrichat,fabrichat-composer-drafts}.test.ts
CF_ROW_TEST_PORT=8268 CF_WAIT_FOR_CONDITION_TIMEOUT_MS=3000 deno test -A --frozen --no-check --shuffle=74 patterns/integration/cf-code-editor.test.ts
CF_ROW_TEST_PORT=8269 deno test -A --frozen --shuffle=74 runtime/shell/test/{row-shell-browser,row-entry,row-assets}.test.ts
CF_ROW_TEST_PORT=8270 deno test -A --frozen --shuffle=74 runtime/integration/test/row-{harness,scalar}.test.ts runtime/row-client/{src/render/css,test/sinks}.test.ts
```

The first batch passed one suite and failed two in 41s. The editor batch failed
two suites in 1m36s. Outside the inventory, the three shell suites passed all
five steps in 1m37s. The four harness, scalar and sink suites passed all 38
steps in 11s. The browser Wasm matched the worktree baseline byte for byte at
1,145,028 bytes raw and 409,843 bytes compressed with gzip (0 B change). The
size check still warns at 250,000 compressed bytes.

### Standalone style probe

```sh
CF_ROW_TEST_PORT=8271 deno eval --frozen 'import { Identity } from "@commonfabric/identity";
import { Browser } from "./runtime/integration/browser.ts";
import { acquireRowServer, createRowSpace, gotoRow, installRowPattern } from "./runtime/integration/row-harness.ts";
await using cleanup = new AsyncDisposableStack();
cleanup.defer(await acquireRowServer());
const browser = await Browser.launch({headless: true});
cleanup.defer(() => browser.close());
const page = await browser.newPage();
const identity = await Identity.generate({implementation: "noble"});
for (const name of ["counter", "cf-code-editor-cell"]) {
  const spaceDid = await createRowSpace(identity);
  const pieceId = await installRowPattern(identity, spaceDid, "examples/" + name + "/main.tsx");
  await gotoRow(page, {spaceDid, pieceId}, identity);
  console.log(name, await page.evaluate(() => ({
    font: document.querySelector("#counter-result")?.previousElementSibling?.getAttribute("style"),
    ordinal: document.querySelector("#counter-result")?.textContent,
    editor: !!document.querySelector("cf-code-editor")?.shadowRoot?.querySelector("textarea"),
    bg: document.querySelector("#content-display")?.getAttribute("style"),
    error: document.querySelector("body > p")?.textContent
  })));
}'
```

## Wave 73b baseline

**20 of 146 files attempted in Chrome. No whole file passed.** Two cases in
[cf-checkbox](./cf-checkbox.test.ts) passed on both runs. The third case could
not click the control and the separate disabled-control fixture has no row
entry. The independent harness tests passed twice.

| Result                         | Original 145 | All top-level files |
| ------------------------------ | -----------: | ------------------: |
| passes-unchanged               |            0 |                   0 |
| passes-setup-only              |            0 |                   0 |
| needs-step-or-assertion-change |           11 |                  11 |
| fails                          |            9 |                   9 |
| not-run                        |          125 |                 126 |
| Total                          |          145 |                 146 |

The unit is a tracked file matching `patterns/integration/*.test.ts`.
`delay-proxy.test.ts` accounts for the extra file relative to `3c7fddc644^`. The
nested `controls/transport.test.ts` and `reload/default-app-notebook.test.ts`
are outside the glob. A file with several suites counts once. The
**needs-step-or-assertion-change** group reached the intended view and stopped
at a legacy browser contract. A product change could also satisfy that contract.
**Fails** covers installation, projection, render errors and fixture setup
failures, including before a test body starts. A successful sign-in or CLI
operation alone earns no pass.

### What Chrome reached

- **Lunch Poll** committed the root and both writers saw “Where should we eat?”
  and “Join poll”. [The active-space check](./cfc-browser-helpers.ts) waits for
  `globalThis.app`, `x-app-view` and the active pattern's cell. The row page has
  no such legacy runtime. The test stopped before voting.
- **Shared Note** committed `setTitle` with “Team plan” and `setContent` with
  the file's normalized Markdown. Both viewers reached “Shared note” in both
  cases. The same active-space check stopped both before editor content,
  presence, anchors or the independent result-cell observer.
- **Checkbox** loaded both visible `cf-checkbox` elements and found “⚠ Feature
  is disabled” in `#feature-status`. The unchanged click helper requires
  `globalThis.commonfabric.viewSettled` before marking a target. Its probe
  showed two visible, enabled checkboxes. It timed out before the first click. A
  second suite needs
  [the separate disabled fixture](./fixtures/cf-checkbox-disabled.tsx). Setup
  reports that missing fixture explicitly. The demo cannot stand in for its
  `#probe-checkbox` and `#toggle-disabled`.
- **Home** rendered “My Spaces” after key-file sign-in. All 16 cases in seven
  files timed out on `cf-tab[value="profile"]`.
  [The row Home](../../patterns-row/system/home/main.tsx) had a Profile button.
  The harness check clicked it successfully. No downstream Home or room
  assertion ran in these files.
- **Topics create** instantiated two boards in one space. The visible board
  showed “Topics” and “0 filed”.
  [The view check](./topics-navigation-helpers.ts) waits for
  `globalThis.app?.serialize()`. No write or timing sample ran.

### Where setup or rendering failed

| Target                                         | First observed failure                                                                                                                                                                                                                                                                                      |
| ---------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| FabriChat and composer drafts                  | Both root installations committed. Chrome reported `Pattern subscription refused`. The server logged `phase=projection step=read_view` and `error=Refused`. No profile or message action ran.                                                                                                               |
| Counter                                        | The explicit initial zero supports the direct result writer. All three navigations reported `Pattern subscription refused` with `phase=delivery step=first_views` and `error=InvalidInput`. A separate default-only probe rendered the initial ordinal and reported a sink violation.                       |
| Code editor                                    | All 28 cases reached “Code Editor Cursor Test” and “Content:”. The shell also reported `kind=sink-violation` at `changeIndex=0`. The mount check rejected this state before the CodeMirror readiness check.                                                                                                 |
| Topics measurement                             | Chrome mounted a fresh Topics root. The existing deployment posture request to `/api/meta` returned HTTP 404. No worker telemetry sample ran.                                                                                                                                                               |
| Topics navigation, demo, paging and retraction | Saving and instantiating succeeded. The public `file` verb rejected setup with `{"status":"rejected","class":"not-found","detail":null}` (selected fields). Navigation seeds before the cold browser load. The other three first mounted the empty board in Chrome. No seeded board or child assertion ran. |

[The adapter](../../runtime/integration/row-harness.ts) uses the saved lock's
numeric input ID for Counter. `bind` needs an existing binding to replace. The
editor uses `setContent`. Both use `cf-row read` and an independent
`cf-row follow` process for committed values. The CLI tests below exercise those
paths even when Chrome cannot complete the mount. The adapter treats a shell
error alongside a partially rendered view as a failure.

The fixture support ends at the observed boundaries. Row topics and messages do
not supply legacy child pieces, cell observers, worker telemetry or stream
sidecars. The demo and retraction setups explicitly report their missing
observers if filing succeeds. Timing a legacy authoring runtime would also
require its idle and demand APIs. No browser globals, selectors, cells or test
results are synthesized. All 56 existing `it(...)` calls across the 11 edited
pattern suites match the base byte for byte.

### Reproduction

The test checkout starts at `fc32b89aa3`. Runs use macOS Google Chrome
159.0.8154.58, Deno 2.9.8 and the shared debug binary directly. The launcher
passes `--use-mock-keychain --password-store=basic`. Although the shared shell
sources predate the asset manifest, the browser Wasm inputs under `exec` and
`verify` were newer. The build command below ran once in the shared checkout.
The shared binary changed during testing. Check the hashes before comparing with
the final batches.

```sh
export CF_ROW_TARGET=/Users/berni/labs-worktrees/compiled-row-v2/runtime/core/target
(cd "$CF_ROW_TARGET/../../.." && deno task row-assets)
shasum -a 256 "$CF_ROW_TARGET/debug/cf-row" "$CF_ROW_TARGET/row-assets/build-manifest.json"
```

| Artifact            | SHA-256                                                            |
| ------------------- | ------------------------------------------------------------------ |
| cf-row              | `1371dcd2b9f404d1732f9ee0e8ad44480d12cb2ea089dac2aae05de2c6260715` |
| build-manifest.json | `7b6a23c846427615fc27a7dd131d4fc9e8e2ce48ece4d4d1b17f00bd9383b906` |

Run from the test checkout in zsh with the target exported above. The 10-second
setting bounds the existing wait helper's failure diagnostics. The harness owns
each loopback server, terminates the child by PID, awaits exit and removes the
temporary deployment. With no engine selector the suites keep their legacy
setup.

```sh
export CF_INTEGRATION_ENGINE=row CF_WAIT_FOR_CONDITION_TIMEOUT_MS=10000
unset CF_ROW_SERVER
PIPE_CONSOLE=1 CF_ROW_TEST_PORT=8290 deno test -A --frozen --no-check --shuffle=73 patterns/integration/{home-private-inbox,home-profile,home-profile-reload-durability,home-rehydration-churn,fabrichat-deleted-room,fabrichat-join,fabrichat-refused-room}.test.ts
PIPE_CONSOLE=1 CF_ROW_TEST_PORT=8291 deno test -A --frozen --no-check --shuffle=73 patterns/integration/{lunch-poll-vote,fabrichat,counter,cf-checkbox,cf-code-editor,fabrichat-composer-drafts}.test.ts
PIPE_CONSOLE=1 CF_ROW_TEST_PORT=8292 deno test -A --frozen --no-check --shuffle=73 patterns/integration/{shared-note,topics-browser-measurement,topics-navigation,topic-create-onscreen,topic-board-demo,topic-board-paging,topic-retraction-controls}.test.ts
```

| Port | Files | Deno result                                           | Elapsed |
| ---- | ----: | ----------------------------------------------------- | ------: |
| 8290 |     7 | 0 passed, 7 failed (16 failed steps)                  |   3m35s |
| 8291 |     6 | 0 passed (2 passed steps), 8 failed (35 failed steps) |   1m29s |
| 8292 |     7 | 0 passed, 7 failed (3 failed steps)                   |   1m15s |

Deno counts suites. Checkbox and Code Editor each register two. The two passing
steps on 8291 took 2s for loading and 886ms for initial disabled content. The
same six-file command with `CF_ROW_TEST_PORT=8288` took 1m13s, including 1s and
682ms for those two steps. Neither run produced a file for `passes-setup-only`
or `passes-unchanged`.

#### Checks outside the inventory

```sh
for port in 8293 8294; do
  CF_ROW_TEST_PORT=$port deno test -A --frozen --shuffle=73 runtime/integration/test/row-{harness,scalar}.test.ts
done
```

Both runs passed 2 suites and 4 steps, in 17s and 13s respectively.
[The shell check](../../runtime/integration/test/row-harness.test.ts) checks a
writer grant, installation, separate Homes, Profile and identity switching.
[The scalar check](../../runtime/integration/test/row-scalar.test.ts) verifies
independent reads and notifications after each direct write.

With `CF_INTEGRATION_ENGINE` unset,
`deno test -A --frozen runtime/integration/test/` passed 56 tests (173 steps) in
1m9s, with both opt-in suites ignored. This covers the integration package. The
legacy pattern browser suite remains unverified.

#### Standalone mounts

There is no dedicated top-level browser test for Form Demo, Multi-option
Selection or Text Swapper. The separate probe below uses the same Chrome and
server setup. Form Demo showed “People Directory” and “0 people”. Multi-option
Selection showed “Single selection demo” and “Selected: opt_1”. Text Swapper
showed “Hello”, “⇄ Swap” and “World” alongside a `sink-violation` at change 0.
These observations cover initial rendering only. Chat Note targets
`dev/experimental/chat-note.tsx` with `TEST_LLM`. It has no row entry and is
distinct from Shared Note and FabriChat.

```sh
CF_ROW_TEST_PORT=8295 deno eval --frozen 'import { Identity } from "@commonfabric/identity";
import { Browser } from "./runtime/integration/browser.ts";
import { acquireRowServer, createRowSpace, gotoRow, installRowPattern } from "./runtime/integration/row-harness.ts";
await using cleanup = new AsyncDisposableStack();
cleanup.defer(await acquireRowServer());
const browser = await Browser.launch({headless: true});
cleanup.defer(() => browser.close());
const page = await browser.newPage();
const identity = await Identity.generate({implementation: "noble"});
for (const name of ["counter", "form-demo", "multi-option-selection", "text-swapper"]) {
  console.log(name);
  const spaceDid = await createRowSpace(identity);
  const pieceId = await installRowPattern(identity, spaceDid, "examples/" + name + "/main.tsx");
  try {
    await gotoRow(page, {spaceDid, pieceId}, identity);
  } catch (error) {
    console.error(error.message);
  }
}'
```

## File inventory

The driver column distinguishes the 53 files constructing `ShellIntegration`
(Shell), four launching a browser directly (Browser), 54 using the legacy
multi-runtime harness (Multi), and 35 remaining runner, fixture and support
tests (Other). Multi tests depend on runner sessions, worker IPC or cell
operations that changing browser setup cannot replace. The pattern column
identifies what each test exercises. A matching name alone does not establish
equivalent behavior.

| File                                                                                                               | Pattern or subject                  | Driver  | Result                           | First finding or reason not run                                                                       |
| ------------------------------------------------------------------------------------------------------------------ | ----------------------------------- | ------- | -------------------------------- | ----------------------------------------------------------------------------------------------------- |
| [agent-book-inputs.test.ts](./agent-book-inputs.test.ts)                                                           | Book recommendations                | Other   | `not-run`                        | Agent queue fixture passes book cells by handle.                                                      |
| [agent-book-recommendations.test.ts](./agent-book-recommendations.test.ts)                                         | Book recommendations                | Other   | `not-run`                        | Legacy pattern test and agent runner.                                                                 |
| [all.test.ts](./all.test.ts)                                                                                       | Self-named pattern entries          | Other   | `not-run`                        | Walks the legacy source tree and compiles with PiecesController.                                      |
| [cell-flip-shaping.test.ts](./cell-flip-shaping.test.ts)                                                           | Shape input echo                    | Other   | `not-run`                        | Instrumented renderer writes and scheduler wake counts.                                               |
| [cellset-lww-lost-update.test.ts](./cellset-lww-lost-update.test.ts)                                               | LWW list                            | Multi   | `not-run`                        | Blind remove and concurrent push on the same cell.                                                    |
| [cellset-lww.test.ts](./cellset-lww.test.ts)                                                                       | Drafted chat                        | Multi   | `not-run`                        | Concurrent writes to a bound scalar cell.                                                             |
| [cf-checkbox.test.ts](./cf-checkbox.test.ts)                                                                       | Checkbox cell and disabled fixture  | Shell   | `needs-step-or-assertion-change` | All three bound steps pass. Disabled fixture missing in setup at L158.                                |
| [cf-code-editor-collaboration.test.ts](./cf-code-editor-collaboration.test.ts)                                     | Collaborative code editor           | Shell   | `not-run`                        | No port of the two-browser editor fixture or cell observer.                                           |
| [cf-code-editor.test.ts](./cf-code-editor.test.ts)                                                                 | Code editor cell                    | Shell   | `needs-step-or-assertion-change` | All 28 mounts succeeded. The control has no CodeMirror _editorView.                                   |
| [cf-iframe-bridge-multi-user.test.ts](./cf-iframe-bridge-multi-user.test.ts)                                       | Iframe bridge                       | Shell   | `not-run`                        | Guest bridge and per-user host cells.                                                                 |
| [cf-render-handler-child.test.ts](./cf-render-handler-child.test.ts)                                               | Handler child render                | Shell   | `not-run`                        | Child computation and mount under cf-render.                                                          |
| [cf-render.test.ts](./cf-render.test.ts)                                                                           | Nested counter and subpath          | Shell   | `not-run`                        | No corresponding cf-render fixtures.                                                                  |
| [cfc-authorized-save.test.ts](./cfc-authorized-save.test.ts)                                                       | Authorized save                     | Shell   | `not-run`                        | Legacy trusted surface and lookalike host control.                                                    |
| [cfc-authorship-chat.test.ts](./cfc-authorship-chat.test.ts)                                                       | Authorship chat                     | Shell   | `not-run`                        | Legacy avatar and author-label checks.                                                                |
| [cfc-browser-helpers.test.ts](./cfc-browser-helpers.test.ts)                                                       | Browser helpers                     | Browser | `not-run`                        | Synthetic controls and probe tests without a deployment.                                              |
| [cfc-custody-projector.test.ts](./cfc-custody-projector.test.ts)                                                   | Custody answer room                 | Other   | `not-run`                        | Memory v2 custody, projector and publication rules.                                                   |
| [cfc-group-chat-demo-multi-runtime.test.ts](./cfc-group-chat-demo-multi-runtime.test.ts)                           | CFC group chat                      | Multi   | `not-run`                        | PerSpace messages across runner sessions.                                                             |
| [cfc-group-chat-demo-two-browsers.test.ts](./cfc-group-chat-demo-two-browsers.test.ts)                             | CFC group chat                      | Shell   | `not-run`                        | Legacy profile isolation and v2 storage observations.                                                 |
| [cfc-group-chat-demo.test.ts](./cfc-group-chat-demo.test.ts)                                                       | CFC group chat                      | Shell   | `not-run`                        | No port of the demo and its trusted send surface.                                                     |
| [cfc-prepare.test.ts](./cfc-prepare.test.ts)                                                                       | CFC prepare                         | Shell   | `not-run`                        | Legacy bubble size ladder and worker profiler.                                                        |
| [cfc-render-policy-demo.test.ts](./cfc-render-policy-demo.test.ts)                                                 | CFC render policy                   | Shell   | `not-run`                        | Legacy display ceiling and trusted reveal.                                                            |
| [cfc-spec-gallery.test.ts](./cfc-spec-gallery.test.ts)                                                             | CFC gallery                         | Shell   | `not-run`                        | No port of the forward, command and safe-link gallery.                                                |
| [cfc-staged-publish.test.ts](./cfc-staged-publish.test.ts)                                                         | CFC staged publish                  | Shell   | `not-run`                        | No port of the trusted save, review and publish fixture.                                              |
| [chat-note.test.ts](./chat-note.test.ts)                                                                           | Chat Note                           | Shell   | `not-run`                        | Separate LLM chat fixture without a row entry.                                                        |
| [chatbot.test.ts](./chatbot.test.ts)                                                                               | Chatbot                             | Shell   | `not-run`                        | Legacy system chatbot and LLM configuration.                                                          |
| [collection-naming-concurrency.test.ts](./collection-naming-concurrency.test.ts)                                   | Collection naming                   | Other   | `not-run`                        | Concurrent legacy named member creation.                                                              |
| [collection-naming-member-name.test.ts](./collection-naming-member-name.test.ts)                                   | Collection naming board             | Other   | `not-run`                        | Reads stored member names in another runner session.                                                  |
| [convergence-storm.test.ts](./convergence-storm.test.ts)                                                           | Convergence chat and storm fixtures | Multi   | `not-run`                        | Runner session fan-out and observer convergence.                                                      |
| [counter.test.ts](./counter.test.ts)                                                                               | Counter                             | Shell   | `passes-setup-only`              | All three steps passed with a bound zero, live rebind and refresh.                                    |
| [data-file-multi-runtime.test.ts](./data-file-multi-runtime.test.ts)                                               | Data file                           | Multi   | `not-run`                        | Legacy program bundle and attached file access.                                                       |
| [default-app.test.ts](./default-app.test.ts)                                                                       | Default app and Notebook            | Shell   | `not-run`                        | No rebuilt default app or Notebook. Uses pattern source routes and optional worker profiling.         |
| [delay-proxy.test.ts](./delay-proxy.test.ts)                                                                       | Delay proxy and space access        | Multi   | `not-run`                        | Transport timing control for runner workers.                                                          |
| [drafted-chat-chained-event-gate-multi-runtime.test.ts](./drafted-chat-chained-event-gate-multi-runtime.test.ts)   | Drafted chat                        | Multi   | `not-run`                        | Memory v2 sender event ordering.                                                                      |
| [drafted-chat-scopes-multi-runtime.test.ts](./drafted-chat-scopes-multi-runtime.test.ts)                           | Drafted chat                        | Multi   | `not-run`                        | Draft isolation across legacy scopes.                                                                 |
| [drag-drop-demo.test.ts](./drag-drop-demo.test.ts)                                                                 | Drag and drop                       | Shell   | `not-run`                        | No port of the dragged item cell fixture.                                                             |
| [drag-reorder-list.test.ts](./drag-reorder-list.test.ts)                                                           | Drag reorder list                   | Shell   | `not-run`                        | No port of the reordered drag source fixture.                                                         |
| [fabrichat-add-offer-multi-runtime.test.ts](./fabrichat-add-offer-multi-runtime.test.ts)                           | FabriChat offers                    | Multi   | `not-run`                        | Room addition by address and offer delivery.                                                          |
| [fabrichat-composer-drafts.test.ts](./fabrichat-composer-drafts.test.ts)                                           | FabriChat room                      | Shell   | `needs-step-or-assertion-change` | Chat mounted. The profile name input was absent.                                                      |
| [fabrichat-container-index.test.ts](./fabrichat-container-index.test.ts)                                           | FabriChat container                 | Other   | `not-run`                        | Manager and room cells track declared conversations.                                                  |
| [fabrichat-created-room-multi-runtime.test.ts](./fabrichat-created-room-multi-runtime.test.ts)                     | FabriChat room creation             | Multi   | `not-run`                        | Manager creates a child room under server execution.                                                  |
| [fabrichat-deleted-room.test.ts](./fabrichat-deleted-room.test.ts)                                                 | Home → FabriChat                    | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L75 (1 case).                                                                 |
| [fabrichat-file-store-multi-runtime.test.ts](./fabrichat-file-store-multi-runtime.test.ts)                         | FabriChat file store                | Multi   | `not-run`                        | Room follows a linked store.                                                                          |
| [fabrichat-flat-manager-send.test.ts](./fabrichat-flat-manager-send.test.ts)                                       | FabriChat manager                   | Other   | `not-run`                        | Legacy flat and labeled manager writes.                                                               |
| [fabrichat-held-tab-release.test.ts](./fabrichat-held-tab-release.test.ts)                                         | FabriChat room                      | Shell   | `not-run`                        | Memory v2 release and held-tab resumption.                                                            |
| [fabrichat-join.test.ts](./fabrichat-join.test.ts)                                                                 | Home → FabriChat                    | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L438 (4 cases).                                                               |
| [fabrichat-labeled-catalog-multi-runtime.test.ts](./fabrichat-labeled-catalog-multi-runtime.test.ts)               | FabriChat catalog                   | Multi   | `not-run`                        | Labeled catalog and room offers.                                                                      |
| [fabrichat-labeled-inbox-multi-runtime.test.ts](./fabrichat-labeled-inbox-multi-runtime.test.ts)                   | FabriChat inbox                     | Multi   | `not-run`                        | Labeled pointer to private inbox.                                                                     |
| [fabrichat-labeled-manager-multi-runtime.test.ts](./fabrichat-labeled-manager-multi-runtime.test.ts)               | FabriChat manager                   | Multi   | `not-run`                        | Labeled manager sends and member additions.                                                           |
| [fabrichat-labeled-own-profile-multi-runtime.test.ts](./fabrichat-labeled-own-profile-multi-runtime.test.ts)       | FabriChat profile                   | Multi   | `not-run`                        | Group creation with a labeled profile.                                                                |
| [fabrichat-manager-profile-wish-multi-runtime.test.ts](./fabrichat-manager-profile-wish-multi-runtime.test.ts)     | FabriChat manager                   | Multi   | `not-run`                        | Profile wish and memory v2.                                                                           |
| [fabrichat-manager-quiet-multi-runtime.test.ts](./fabrichat-manager-quiet-multi-runtime.test.ts)                   | FabriChat manager                   | Multi   | `not-run`                        | Counts v2 commits after synchronization.                                                              |
| [fabrichat-manager-sessions-multi-runtime.test.ts](./fabrichat-manager-sessions-multi-runtime.test.ts)             | FabriChat manager                   | Multi   | `not-run`                        | Counts session-scoped documents.                                                                      |
| [fabrichat-manager.test.ts](./fabrichat-manager.test.ts)                                                           | FabriChat manager                   | Other   | `not-run`                        | Legacy manager schemas and room creation fixtures.                                                    |
| [fabrichat-offer-no-stream-multi-runtime.test.ts](./fabrichat-offer-no-stream-multi-runtime.test.ts)               | FabriChat offers                    | Multi   | `not-run`                        | Inbox lacking the offer stream.                                                                       |
| [fabrichat-placed-room.test.ts](./fabrichat-placed-room.test.ts)                                                   | FabriChat placement                 | Other   | `not-run`                        | Legacy placement, room and private catalog fixtures.                                                  |
| [fabrichat-placement-deleted.test.ts](./fabrichat-placement-deleted.test.ts)                                       | FabriChat placement                 | Other   | `not-run`                        | Memory v2 deleted-space state.                                                                        |
| [fabrichat-refused-room.test.ts](./fabrichat-refused-room.test.ts)                                                 | Home → FabriChat                    | Shell   | `needs-step-or-assertion-change` | Profile tab mismatch at L74 (1 case).                                                                 |
| [fabrichat-repeated-creates-multi-runtime.test.ts](./fabrichat-repeated-creates-multi-runtime.test.ts)             | FabriChat manager                   | Multi   | `not-run`                        | Repeated group creation through manager streams.                                                      |
| [fabrichat-room-fixture.test.ts](./fabrichat-room-fixture.test.ts)                                                 | FabriChat fixture                   | Other   | `not-run`                        | Unit checks for message headings, authors and thread roots.                                           |
| [fabrichat-room-list-adoption.test.ts](./fabrichat-room-list-adoption.test.ts)                                     | FabriChat room list                 | Multi   | `not-run`                        | Adoption from catalog rather than membership.                                                         |
| [fabrichat-room-list-derived.test.ts](./fabrichat-room-list-derived.test.ts)                                       | FabriChat room list                 | Multi   | `not-run`                        | Derived manager list across sessions.                                                                 |
| [fabrichat-room-list-kept-rooms.test.ts](./fabrichat-room-list-kept-rooms.test.ts)                                 | FabriChat room list                 | Multi   | `not-run`                        | Memory v2 retained room state.                                                                        |
| [fabrichat-room-list-offered.test.ts](./fabrichat-room-list-offered.test.ts)                                       | FabriChat room list                 | Multi   | `not-run`                        | Adoption via an offer and roster.                                                                     |
| [fabrichat-room-members-multi-runtime.test.ts](./fabrichat-room-members-multi-runtime.test.ts)                     | FabriChat members                   | Multi   | `not-run`                        | Profile and roster visibility across sessions.                                                        |
| [fabrichat-room-profile-wish-multi-runtime.test.ts](./fabrichat-room-profile-wish-multi-runtime.test.ts)           | FabriChat room                      | Multi   | `not-run`                        | Room profile wish resolution.                                                                         |
| [fabrichat-room-sessions-multi-runtime.test.ts](./fabrichat-room-sessions-multi-runtime.test.ts)                   | FabriChat room                      | Multi   | `not-run`                        | Room state in session-scoped documents.                                                               |
| [fabrichat-rooms-unservable-entry-multi-runtime.test.ts](./fabrichat-rooms-unservable-entry-multi-runtime.test.ts) | FabriChat catalog                   | Multi   | `not-run`                        | Manager handling of an unservable catalog entry.                                                      |
| [fabrichat-row-first-act.test.ts](./fabrichat-row-first-act.test.ts)                                               | FabriChat room                      | Shell   | `not-run`                        | First reaction and reply use seeded legacy room rows and v2 state.                                    |
| [fabrichat-spaces-multi-runtime.test.ts](./fabrichat-spaces-multi-runtime.test.ts)                                 | FabriChat spaces                    | Multi   | `not-run`                        | Room access by member and stranger.                                                                   |
| [fabrichat-stamped-catalog-multi-runtime.test.ts](./fabrichat-stamped-catalog-multi-runtime.test.ts)               | FabriChat catalog                   | Multi   | `not-run`                        | Stamped catalog entries on group creation.                                                            |
| [fabrichat-stamped-records-multi-runtime.test.ts](./fabrichat-stamped-records-multi-runtime.test.ts)               | FabriChat records                   | Multi   | `not-run`                        | Stamped group and notification records.                                                               |
| [fabrichat-stamped-title-offers-multi-runtime.test.ts](./fabrichat-stamped-title-offers-multi-runtime.test.ts)     | FabriChat offers                    | Multi   | `not-run`                        | Stamped title in a group offer.                                                                       |
| [fabrichat-update-rehearsal.test.ts](./fabrichat-update-rehearsal.test.ts)                                         | Home and FabriChat                  | Other   | `not-run`                        | Rehearses legacy source updates against stored v2 data.                                               |
| [fabrichat.test.ts](./fabrichat.test.ts)                                                                           | FabriChat room                      | Shell   | `needs-step-or-assertion-change` | Chat mounted. The legacy runtime idle check timed out.                                                |
| [fabrifile-store-profile-wish-multi-runtime.test.ts](./fabrifile-store-profile-wish-multi-runtime.test.ts)         | FabriFile store                     | Multi   | `not-run`                        | Profile wish in a linked file store.                                                                  |
| [fabrifile-store.test.ts](./fabrifile-store.test.ts)                                                               | FabriFile store                     | Other   | `not-run`                        | Legacy store operations. No standalone row entry.                                                     |
| [fetch-json.test.ts](./fetch-json.test.ts)                                                                         | Fetch JSON                          | Shell   | `not-run`                        | No port of the HTTP example.                                                                          |
| [home-interface-schemas.test.ts](./home-interface-schemas.test.ts)                                                 | Home                                | Other   | `passes-unchanged`               | Legacy runtime only, 1/1 schema step. No row coverage.                                                |
| [home-interface-upgrade.test.ts](./home-interface-upgrade.test.ts)                                                 | Home                                | Other   | `passes-unchanged`               | Legacy runtime only, 8/8 upgrade steps. No row coverage.                                              |
| [home-private-inbox.test.ts](./home-private-inbox.test.ts)                                                         | Home                                | Shell   | `needs-step-or-assertion-change` | Profile click passes. No trusted CreateProfile target at L66.                                         |
| [home-profile-reload-durability.test.ts](./home-profile-reload-durability.test.ts)                                 | Home                                | Shell   | `needs-step-or-assertion-change` | Profile click passes. Both cases wait for rt.idle() at L64.                                           |
| [home-profile.test.ts](./home-profile.test.ts)                                                                     | Home                                | Shell   | `needs-step-or-assertion-change` | Profile clicks pass. All five cases wait for rt.idle() at L127.                                       |
| [home-rehydration-churn.test.ts](./home-rehydration-churn.test.ts)                                                 | Home                                | Shell   | `needs-step-or-assertion-change` | Profile click passes. Both cases wait for rt.allSynced() at L93.                                      |
| [home-shared-space-catalog.test.ts](./home-shared-space-catalog.test.ts)                                           | Home catalog                        | Other   | `passes-unchanged`               | Legacy runtime only, 57/57 catalog steps. No row coverage.                                            |
| [iframe-donut-menu.test.ts](./iframe-donut-menu.test.ts)                                                           | Donut menu                          | Shell   | `not-run`                        | Iframe guest driver and legacy guest UI.                                                              |
| [iframe-firebreak-commons.test.ts](./iframe-firebreak-commons.test.ts)                                             | Firebreak Commons                   | Shell   | `not-run`                        | Iframe guest actions and local selection.                                                             |
| [iframe-verb-list.test.ts](./iframe-verb-list.test.ts)                                                             | Verb list                           | Shell   | `not-run`                        | Iframe guest-to-host verb bridge.                                                                     |
| [instantiate-pattern.test.ts](./instantiate-pattern.test.ts)                                                       | Instantiate pattern                 | Shell   | `not-run`                        | The parent instantiate-pattern example has no row entry.                                              |
| [list-scoped-element-multi-runtime.test.ts](./list-scoped-element-multi-runtime.test.ts)                           | List scoped element                 | Multi   | `not-run`                        | Instantiates cells in each scope.                                                                     |
| [llm.test.ts](./llm.test.ts)                                                                                       | LLM example                         | Shell   | `not-run`                        | No rebuilt example. Uses configured model access.                                                     |
| [loom-chat-room-multi-runtime.test.ts](./loom-chat-room-multi-runtime.test.ts)                                     | Loom chat room                      | Multi   | `not-run`                        | Concurrent room creation and binding.                                                                 |
| [loom-meeting-multi-runtime.test.ts](./loom-meeting-multi-runtime.test.ts)                                         | Loom meeting                        | Multi   | `not-run`                        | Portable identity on a legacy binding.                                                                |
| [loom-overlay-multi-runtime.test.ts](./loom-overlay-multi-runtime.test.ts)                                         | Loom overlay                        | Multi   | `not-run`                        | Durable per-user hide across sessions.                                                                |
| [lunch-poll-diagnose.test.ts](./lunch-poll-diagnose.test.ts)                                                       | Lunch Poll diagnostics              | Other   | `not-run`                        | Legacy benchmark arguments, runtime case and cell links.                                              |
| [lunch-poll-keyed-votes.test.ts](./lunch-poll-keyed-votes.test.ts)                                                 | Lunch Poll                          | Multi   | `not-run`                        | Reads keyed vote entities across runner sessions.                                                     |
| [lunch-poll-vote.test.ts](./lunch-poll-vote.test.ts)                                                               | Lunch Poll                          | Shell   | `needs-step-or-assertion-change` | Two mounts. Active-space probe times out before voting.                                               |
| [multi-runtime-fidelity.test.ts](./multi-runtime-fidelity.test.ts)                                                 | Fabric value echo                   | Multi   | `not-run`                        | Command transport and legacy Fabric values.                                                           |
| [multi-runtime-harness-pattern-environment.test.ts](./multi-runtime-harness-pattern-environment.test.ts)           | Share intake                        | Multi   | `not-run`                        | Runner pattern environment ownership.                                                                 |
| [multi-runtime-harness.test.ts](./multi-runtime-harness.test.ts)                                                   | Space access fixture                | Multi   | `not-run`                        | Session and worker lifecycle of the harness itself.                                                   |
| [nested-counter.test.ts](./nested-counter.test.ts)                                                                 | Nested counter                      | Shell   | `not-run`                        | No row entry for nested counter and direct cell operations.                                           |
| [note-append-link.test.ts](./note-append-link.test.ts)                                                             | Note                                | Other   | `not-run`                        | Legacy note appendLink and document ID. Shared Note is a separate pattern.                            |
| [owner-private-inbox-multi-runtime.test.ts](./owner-private-inbox-multi-runtime.test.ts)                           | Owner private inbox                 | Multi   | `not-run`                        | Delivery from sender handlers.                                                                        |
| [parking-coordinator-admin-view.test.ts](./parking-coordinator-admin-view.test.ts)                                 | Parking coordinator                 | Shell   | `not-run`                        | No row entry for this factory example.                                                                |
| [private-inbox-labeled-pointer-multi-runtime.test.ts](./private-inbox-labeled-pointer-multi-runtime.test.ts)       | Private inbox                       | Multi   | `not-run`                        | Labeled inbox pointer replacement.                                                                    |
| [private-inbox-multi-runtime.test.ts](./private-inbox-multi-runtime.test.ts)                                       | Private inbox                       | Multi   | `not-run`                        | Inbox child space and legacy access list.                                                             |
| [profile-before-home.test.ts](./profile-before-home.test.ts)                                                       | Profile create surface              | Shell   | `not-run`                        | Requires the wish fixture before Home exists.                                                         |
| [profile-create-surface-multi-runtime.test.ts](./profile-create-surface-multi-runtime.test.ts)                     | Profile create surface              | Multi   | `not-run`                        | Legacy system profile pattern and session.                                                            |
| [profile-embed.test.ts](./profile-embed.test.ts)                                                                   | Profile embed                       | Shell   | `not-run`                        | No equivalent exported profile streams.                                                               |
| [profile-suggestion-multi-runtime.test.ts](./profile-suggestion-multi-runtime.test.ts)                             | Profile suggestion                  | Multi   | `not-run`                        | Legacy profile creation and wish resolution.                                                          |
| [reactive-vote-rows-browser.test.ts](./reactive-vote-rows-browser.test.ts)                                         | Reactive vote rows                  | Browser | `not-run`                        | Custom browser login, cell probes and replica controls.                                               |
| [reactive-vote-rows-reconnect.test.ts](./reactive-vote-rows-reconnect.test.ts)                                     | Reactive vote rows                  | Multi   | `not-run`                        | Reconnect and replica catch-up fixtures.                                                              |
| [reactive-vote-rows.test.ts](./reactive-vote-rows.test.ts)                                                         | Reactive vote rows                  | Multi   | `not-run`                        | Memory v2 replica and nested row filter.                                                              |
| [recommend-a-book-agent.test.ts](./recommend-a-book-agent.test.ts)                                                 | Recommend a Book                    | Multi   | `not-run`                        | Visitor agent fixture.                                                                                |
| [recommend-a-book-privacy.test.ts](./recommend-a-book-privacy.test.ts)                                             | Recommend a Book                    | Multi   | `not-run`                        | Visitor library and reviewed book submission.                                                         |
| [recommend-a-book.test.ts](./recommend-a-book.test.ts)                                                             | Recommend a Book                    | Other   | `not-run`                        | Legacy library seeding and invitation publication.                                                    |
| [share-intake-multi-runtime.test.ts](./share-intake-multi-runtime.test.ts)                                         | Share intake                        | Multi   | `not-run`                        | Space registration and cross-space offers.                                                            |
| [share-space-reclassify-two-browsers.test.ts](./share-space-reclassify-two-browsers.test.ts)                       | Share owner and live fixtures       | Shell   | `not-run`                        | Legacy source and reader reclassification over memory v2.                                             |
| [shared-note.test.ts](./shared-note.test.ts)                                                                       | Shared Note                         | Shell   | `needs-step-or-assertion-change` | Markdown seeded. Both viewers mount. Both cases stop at the active-space probe.                       |
| [shared-profile.test.ts](./shared-profile.test.ts)                                                                 | Shared profile demo                 | Shell   | `not-run`                        | Legacy per-user Home profile wish. No demo port.                                                      |
| [social-space-people-panel.test.ts](./social-space-people-panel.test.ts)                                           | Social space and FabriChat          | Shell   | `not-run`                        | Requires legacy room, ACLManager and profile inbox cells.                                             |
| [space-access-multi-runtime.test.ts](./space-access-multi-runtime.test.ts)                                         | Space access                        | Multi   | `not-run`                        | Legacy room membership and denial of reads.                                                           |
| [space-history.test.ts](./space-history.test.ts)                                                                   | Counter and shell history           | Shell   | `not-run`                        | Test bodies compile, create and revise a legacy counter via the runner and inspect history sequences. |
| [sqlite-db-owner-multi-runtime.test.ts](./sqlite-db-owner-multi-runtime.test.ts)                                   | SQLite owner                        | Multi   | `not-run`                        | Handle ownership across clients.                                                                      |
| [sqlite-read-clearance-multi-runtime.test.ts](./sqlite-read-clearance-multi-runtime.test.ts)                       | SQLite clearance                    | Multi   | `not-run`                        | Reader-specific admissible rows.                                                                      |
| [storage-network-gate.test.ts](./storage-network-gate.test.ts)                                                     | Storage network gate                | Other   | `not-run`                        | HTTP forwarding and storage transport control.                                                        |
| [sx2-effect-channel.test.ts](./sx2-effect-channel.test.ts)                                                         | SX2 navigation                      | Other   | `not-run`                        | Memory v2 optimistic effect, acknowledgment and retirement.                                           |
| [sx2-events.test.ts](./sx2-events.test.ts)                                                                         | SX2 counter                         | Other   | `not-run`                        | Memory v2 event submission and coalescing.                                                            |
| [sx2-scale.test.ts](./sx2-scale.test.ts)                                                                           | SX2 counter                         | Other   | `not-run`                        | Memory v2 serving budget under effect fan-out.                                                        |
| [sx2-serving-loop.test.ts](./sx2-serving-loop.test.ts)                                                             | SX2 counter                         | Other   | `not-run`                        | Memory v2 amplification and propagation.                                                              |
| [sx2-speculation.test.ts](./sx2-speculation.test.ts)                                                               | SX2 counter                         | Other   | `not-run`                        | Memory v2 speculation overlay and watermark retirement.                                               |
| [time-capability-full.test.ts](./time-capability-full.test.ts)                                                     | Clock capability                    | Other   | `not-run`                        | Legacy full pattern-set gate.                                                                         |
| [time-capability-intrinsics.test.ts](./time-capability-intrinsics.test.ts)                                         | Clock intrinsics                    | Other   | `not-run`                        | Legacy gated Date and Math in lifts.                                                                  |
| [time-capability.test.ts](./time-capability.test.ts)                                                               | Clock capability                    | Other   | `not-run`                        | Handler, lift and clock wish fixtures.                                                                |
| [topic-author-migration.test.ts](./topic-author-migration.test.ts)                                                 | Topics                              | Other   | `not-run`                        | Legacy topic version and author migration.                                                            |
| [topic-board-child-contract.test.ts](./topic-board-child-contract.test.ts)                                         | Topics board                        | Other   | `not-run`                        | Child topic cells, index rows and inbound edges.                                                      |
| [topic-board-demo.test.ts](./topic-board-demo.test.ts)                                                             | Topics board                        | Shell   | `fails`                          | Empty board mounts. Filing the seed returns not-found before backlinks.                               |
| [topic-board-fixture.test.ts](./topic-board-fixture.test.ts)                                                       | Topics fixtures                     | Other   | `not-run`                        | Unit checks for generated titles and cross-references.                                                |
| [topic-board-paging.test.ts](./topic-board-paging.test.ts)                                                         | Topics board                        | Shell   | `fails`                          | Empty board mounts. Filing 55 titles returns not-found before the activity check.                     |
| [topic-board-seed.test.ts](./topic-board-seed.test.ts)                                                             | Topics board                        | Other   | `not-run`                        | Legacy seed persistence through PiecesController.                                                     |
| [topic-board-session.test.ts](./topic-board-session.test.ts)                                                       | Topics board                        | Other   | `not-run`                        | BoardSession and runner result subscriptions.                                                         |
| [topic-create-onscreen.test.ts](./topic-create-onscreen.test.ts)                                                   | Topics board                        | Shell   | `needs-step-or-assertion-change` | Both instances committed. The visible board lacks the app.serialize view probe.                       |
| [topic-retraction-controls.test.ts](./topic-retraction-controls.test.ts)                                           | Topics board                        | Shell   | `fails`                          | Empty board mounts. Filing one topic returns not-found before comments or links.                      |
| [topics-browser-measurement.test.ts](./topics-browser-measurement.test.ts)                                         | Topics telemetry                    | Shell   | `fails`                          | Topics mounts. Deployment posture request to /api/meta returns HTTP 404.                              |
| [topics-navigation-helpers.test.ts](./topics-navigation-helpers.test.ts)                                           | Topics navigation                   | Browser | `not-run`                        | Synthetic links and cf-navigate events.                                                               |
| [topics-navigation.test.ts](./topics-navigation.test.ts)                                                           | Topics board                        | Shell   | `fails`                          | Filing both navigation titles returns not-found before cold navigation.                               |
| [waitForBoardCards.test.ts](./waitForBoardCards.test.ts)                                                           | Topics paging helper                | Browser | `not-run`                        | Synthetic card pages and view settlement.                                                             |

## Wave 84b

Chrome passed **11 of 14 steps** across five unchanged files. All nine Home
cases that click `CreateProfile` reached the result of the click. The four Home
files passed 7 of 10 steps. Checkbox passed all four.

| Suite                                                         | Port | Passed | Failed | Steps in source order                                                                                                                                        |
| ------------------------------------------------------------- | ---: | -----: | -----: | ------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| [Profile](./home-profile.test.ts#L250)                        | 8395 |      4 |      1 | Click create passed. Append passed. Edit non-default failed after setting Ada as default. Moving the default from Katherine to Dorothy passed. Enter passed. |
| [Reload durability](./home-profile-reload-durability.test.ts) | 8396 |      2 |      0 | A single create survived reload. The latest of several rapid creates survived reload.                                                                        |
| [Rehydration churn](./home-rehydration-churn.test.ts#L154)    | 8397 |      1 |      1 | Recommit measurement failed its pre-reload activity check. Creating after reload and reading the result after another reload passed.                         |
| [Private inbox](./home-private-inbox.test.ts#L69)             | 8398 |      0 |      1 | Ada appeared in Home. Opening the independent controller failed before either inbox pointer was read.                                                        |
| [Checkbox](./cf-checkbox.test.ts)                             | 8399 |      4 |      0 | Load, initial disabled content, toggle on and off, and the host enabled → disabled → enabled sequence all passed.                                            |

[Row Home](../../patterns-row/system/home/main.tsx) marks its create button with
`data-ui-action="CreateProfile"`. The first run passed three Profile steps. Both
default-related steps reached a missing `SetDefaultProfile`. The picker now
lists profiles in creation order and sets the default only on explicit
selection. The action name identifies a control. It grants no authority to
write. The owner check remains in the
[handlers](../../patterns-row/system/home/model.ts).

Three failures remain.

- [Edit non-default](./home-profile.test.ts#L348) reported
  `No profile link for "Alan Turing" found`. Home displays local names. The test
  looks for a `cf-cell-link` with a nested `cf-chip` and then opens the profile
  piece to edit it. It never reached that page.
- [Churn](./home-rehydration-churn.test.ts#L154) reported unavailable worker
  scheduler, runner and storage metrics and `actionRuns=0` after Ada appeared.
  The test requires a positive count before measuring reload. This run gives no
  evidence about the number of recommits.
- [Private inbox](./home-private-inbox.test.ts#L69) failed in
  `PiecesController.initialize()` with
  `Could not connect to "http://127.0.0.1:8398/"`. The shell had already mounted
  and created the profile on that server. Inbox creation and profile linkage
  remain unverified.

### Reproduction

From this worktree at base `f1dd100729`, Deno 2.9.8 launched Google Chrome
through an `ASTRAL_BIN_PATH` wrapper that passed `--use-mock-keychain` and
`--password-store=basic`. The debug binary SHA-256 was
`0c022b32c70c25e54d21c445f63e2110bd7b323715f34590e31a80f83811927d`. The local
asset manifest was
`a32fdc61ee97d0a436434ee0ff59048c229c606de9e4118cad1e229a386d772e`.

```sh
(cd runtime/core && cargo build -p commonfabric-core-cf-row)
deno task row-assets
export CF_ROW_TARGET="$PWD/runtime/core/target"
export CF_ROW_BIN="$CF_ROW_TARGET/debug/cf-row" ROW_ASSETS="$CF_ROW_TARGET/row-assets"
export CF_INTEGRATION_ENGINE=row CF_WAIT_FOR_CONDITION_TIMEOUT_MS=15000
unset CF_ROW_SERVER
CF_ROW_TEST_PORT=8395 deno test -A --frozen --no-check --shuffle=83 patterns/integration/home-profile.test.ts
CF_ROW_TEST_PORT=8396 deno test -A --frozen --no-check --shuffle=83 patterns/integration/home-profile-reload-durability.test.ts
CF_ROW_TEST_PORT=8397 deno test -A --frozen --no-check --shuffle=83 patterns/integration/home-rehydration-churn.test.ts
CF_ROW_TEST_PORT=8398 deno test -A --frozen --no-check --shuffle=83 patterns/integration/home-private-inbox.test.ts
CF_ROW_TEST_PORT=8399 deno test -A --frozen --no-check --shuffle=83 patterns/integration/cf-checkbox.test.ts
```

After teardown, `lsof -nP -iTCP:8395-8399` returned no entries. The test server
and Chrome process IDs had exited.

### Native patterns

At seed 0, `cf-row test` passed **224 of 224 cases**. The 76 `.test.tsx` files
passed 196 and the four `.test.ts` files passed 28. These totals include all
nine Home cases and both
[Dice Roller cases](../../patterns-row/product/primitives/dice-roller/main.test.tsx).
The die uses `Number.isFinite` and event draws. Tests cover the original ten
checks, including the rendered caption via the roll button's accessible name,
plus fallback and fractional sizes.

The four new components compile with typed properties. Reduced probes found
further requirements outside that registration. No probe counts as a port.

| Pattern          | Remaining requirement                                                                                                                                                                                                     |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Bills This Month | The empty-state assertion reads the rendered `.message`. The native test compiler expects an instance export. Formatting an amount also reports `unsupported method toFixed on Number`.                                   |
| Bookmarks        | The test counts rendered preview cards and checks their `.url` properties. A control property is not an instance export.                                                                                                  |
| Shopping List    | Filling the message input and pressing it reported `no activation binding`. The [native controls](../../runtime/core/workloads/src/pattern_test/controls.rs) activate click or submit. Tea must arrive through `cf-send`. |
| Reward Spinner   | The test reads alternating rendered payout classes. Reading `.className` on a control reports `expected an instance export`.                                                                                              |
| Codenames Helper | Binding an image change with nested image records in the event detail reports `InvalidEventBinding`. A scalar change event does not exercise photo uploads.                                                               |

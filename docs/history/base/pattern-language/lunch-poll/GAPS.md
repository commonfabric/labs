---
status: historical
created: 2026-12-20
archived: 2026-12-25
reason: "Record of an early port; the pattern in patterns/ and its tests replaced it."
---

# Lunch Poll fidelity on the runtime

[Desktop](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/lunch-poll/desktop.png) and [mobile](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/lunch-poll/mobile.png) show the same host watching two
people split their votes on Noodles. Chrome captured the poll section at 850 px
and 390 px viewport widths. The development identity picker sits outside it.

## Wave 26 comparison

| Feature            | Before Wave 26 (`ed50ec6a0b`)                                                           | After Wave 26                                                                                                                                                                                             |
| ------------------ | --------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Entry              | `LunchBallot` kept the root first in view ID order.                                     | [LunchPoll](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/lunch-poll/main.tsx) uses the explicit `[UI]` view. The manifest selects `1102071832` even though list 3 has the lower ID `529618958`.                                                                   |
| Vote distribution  | Twenty text blocks rounded shares to steps of five percentage points.                   | Each option gets a stacked CSS bar with fractional widths and a 240 ms ease-out transition. Only the labels round. Empty options show a neutral track.                                                    |
| Cards and controls | Chrome used Times and Arial. Selected and unselected buttons had separate JSX branches. | Avenir Next leads the system font stack. Cards use shadows, border shorthands, wrapping and 44 px vote targets with pointer cursors. A single button per color updates its label, pressed state and fill. |
| Layout and artwork | Fixed rows and emoji accents.                                                           | CSS variables set the paper and ink colors. `calc()` sizes the content between gutters. A static SVG bowl marks the heading.                                                                              |
| Composition        | The Rust browser build packaged one plan.                                               | Four source modules produce two native plans. Each roster row mounts a linked [IdentityCard](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/lunch-poll/identity-card.tsx) with a viewer-specific highlight.                                                         |
| Formatting         | Remainder arithmetic, array joins and manual zero padding.                              | [Presentation helpers](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/lunch-poll/presentation.ts) use `Math.round`, `Math.floor`, `toString` and `padStart`. The styled entry compiles within the default D16 budget.                                               |
| Chrome             | Two viewers exercised the ballot, hosting and history.                                  | [The smoke test](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/lunch-poll/smoke.ts) also checks linked identities, computed styles, SVG, actual width transitions, painted proportions and mobile fit.                                                             |

## Native build and live checks

The Rust CLI and its `--check-lock` replay produced the same plan bytes as
`build-browser.ts`. A separate native check called `compile_in_process`,
compared the bytes, decoded each browser executable and checked its hash with
`verify_plan` for the child and `verify_plan_with_imports` for the root. The D18
counts come from each executable's `flows` decisions. Runtime decisions still
depend on the session and the event.

| Plan           |  Bytes | Allowed | Decided at runtime | Refused |
| -------------- | -----: | ------: | -----------------: | ------: |
| `LunchPoll`    | 67,942 |       6 |                 32 |       0 |
| `IdentityCard` |  1,523 |       0 |                  1 |       0 |

Two isolated Chrome contexts used distinct development principals. The first
join established the host. The host added options by Enter and by button. A
guest could see the ballot and joined before voting. The bar went from empty to
all green, split green/yellow, split green/red, then all green when the second
viewer cleared their mark. A veto moved Noodles below unrated Sushi. The new
host reset the ballot, deleted one visit, cleared history and removed a rated
option. Reset preserved both meal snapshots. Neither page reported a console
error, page error or unexpected socket closure.

A separate three-viewer run measured two thirds green and one third yellow on
all three pages. Chrome serialized the widths as `66.6667%` and `33.3333%` and
displayed 67% and 33%. The two-viewer smoke test exercises 0%, 50% and 100%. The
date and share helpers also matched JavaScript reference values for UTC days 0
through 49,999 and all vote counts through 200.

## Remaining gaps

- **Dynamic CSS has a narrower vocabulary than static CSS.** The native
  [style check](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/runtime/core/exec/src/cfc/sinks.rs) accepts percentage
  widths but rejects a dynamic declaration containing `transition`, `cursor` or
  the `border` shorthand. The bar puts the dynamic percentage on a
  `display:contents` wrapper. Its flex item inherits that width and declares the
  transition in a static style. Chrome fires a real `transitionrun`.
- **An SVG takes no inline style.** The
  [browser geometry writer](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/runtime/client/src/render/svg.ts) rejects
  `style` on the SVG itself. The icon uses literal geometry and paint, with
  layout on its HTML wrapper.
- **Identity and artwork depend on the host.** The
  [linked home demo](https://github.com/commonfabric/labs/blob/e588b854da296abc45cdb14a04e92af3c2687687/base/pattern-language/profile/README.md) lets each principal set a display
  name. The standalone demo binds a profile per principal. Avatar resolution is
  absent. Vote chips group initials by color. Initials use a DID suffix or two
  string units. Restaurant art uses keyword emoji or an HTTP(S) thumbnail
  supplied through `saveImage`. Generation, private preview and durable Keep
  actions are absent.
- **Dates and statistics have limits.** The ballot filters votes by UTC day on
  evaluation. There is no scheduled midnight refresh or local business date.
  Backdating a visit snapshots the current ballot. The handler checks date shape
  only. Native lowering reports PLAN-61 for `flatMap` and `reduce`, so the visit
  statistics count matching marks across snapshots by string length. The
  200-visit retention boundary and simultaneous edits remain untested.

## Reproduce

Run from a disposable checkout because the browser build writes Cargo artifacts
under `runtime/core/target`. Use a fresh output directory for each server run.
The demo bootstrap provides the two profiles required for joining.

```sh
P=base/pattern-language/lunch-poll
out=$(mktemp -d)
deno check --frozen "$P"/*.ts*
deno fmt --check "$P"
deno lint "$P"
(cd runtime/core && cargo build --offline --locked --bin commonfabric-compiler)
compiler=runtime/core/target/debug/commonfabric-compiler
"$compiler" --compile "$P/main.tsx" --out-dir "$out/cli"
"$compiler" --compile "$P/main.tsx" --check-lock "$out/cli/root.lock" --out-dir "$out/replay"
deno run -A runtime/client/scripts/build-browser.ts "$P/main.tsx" "$out/site" \
  --bootstrap runtime/client/demo/lunch-poll.json --cache-assets
cmp "$out/replay/root.plan" "$out/site/instance.plan"
cmp "$out/replay/link-0.plan" "$out/site/plans/"*.plan
deno run -A runtime/client/demo/serve.ts --cache-assets --dev-principals 2 "$out/site/server.json"
```

In a second terminal, use the printed loopback origin. An optional second
argument names an existing directory for the two screenshots.

```sh
deno run -A base/pattern-language/lunch-poll/smoke.ts http://127.0.0.1:8090
```

Stop the demo and remove the temporary output directory after the run.

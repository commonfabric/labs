# Write a compiled pattern

A bakery needs a shared count. A writer records a batch, a reader sees the
new total and an ordinary reader cannot add a batch. Start with that scenario
and a new directory under `patterns/examples/`. Choose the [category](../../../patterns/README.md)
for the finished pattern before importing other patterns.

## Write the entry

Put this in `main.tsx`. Keep small types with the entry. For types shared by
several modules, move them into `schemas.ts` and import them with `import type`.

```tsx
// Shown as a compiled pattern.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

type State = { count: PerSpace<Default<number, 0>> };

const add = handler<void, State>((_, state) => {
  state.count = state.count + 1;
});

export default pattern((state: PatternState<State>) => ({
  count: state.count,
  add: add(state),
  [TITLE]: "Batches",
  [UI]: (
    <cf-theme>
      <p>Ready: {state.count}</p>
      <button type="button" onClick={add(state)}>Add batch</button>
    </cf-theme>
  ),
}));
```

The pattern body describes views. Read fields directly and derive lists with
operations such as `.filter()` and `.map()`. Make changes inside synchronous
handlers. Binding `add(state)` supplies the state. Returning that binding as
`add` also exposes a verb to clients. Omit the named export for a control
that should be reachable only through the UI.

## Choose the lifetime and the readers

| Scope | Use it for |
|---|---|
| `PerSpace<T>` | A count shared by the space. This is the default scope. |
| `PerUser<T>` | A saved preference that follows the principal across sessions. |
| `PerSession<T>` | A local draft or selection for this session. |
| `Presence<T>` | A transient publication such as a cursor. Read live entries with `present(field)` and clear your own by assigning `undefined`. |

The [live status example](../../../patterns/examples/presence-status/main.tsx)
shows one entry per session, including separate tabs of the same principal.
In `cf test`, publishing renews the session's one-hour presence lease.
Use `wait({ hours: 1 })` to expire idle entries.

Scope decides which state is selected. A confidentiality label limits who can
read a value and follows it into derived results. For a private draft use
`PerUser<Confidential<Default<string, "">, Private>>` where `Private` is
`readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal }]`.
Protect the collection itself if even the existence of an entry is private.
A label on a field alone can leave the count visible.

For an audience supplied as a principal or roster input named `participants`,
use `Confidential<string, readonly [UserRole<"participants">]>`.
Each listed principal can satisfy that clause. Use `AnyOf` for alternatives
across several inputs. In a composed instance a committed change to the
bound `participants: Principal[]` field changes the audience on the next
snapshot. Restrict who can edit that field. A list inside an unrelated row
cannot supply this binding. To manage access to a whole room, use a separate
space and change its membership.
Test removal from the audience as well as admission. A view filter alone
cannot enforce confidentiality.

By default, `handler` requires writer access. Writers and owners can run it,
and readers are automatically blocked. Use `RequiresOwner<Event>` only for
owner-only actions that must also exclude writers.
`myRole()` can guide the view. For a write requiring review, wrap the
protected field in `TrustedActionWrite<T, typeof commit>`, bind the named
handler to the reviewed control and configure the deployment's
[reviewed action](../../development/cf.md#reviewed-pattern-actions).
A direct call lacks the required gesture evidence.

## Show a destination

- An `a` with `href={row}` or an instance reference asks the host to show
  that target. An outside link takes a string with scheme `http`, `https`,
  `mailto` or `tel`. A string containing a Fabric address cannot stand in
  for a reference. An absent or withheld destination leaves the children
  visible. Use a constant or an unchanged URL entered by the person. The kernel
  withholds URLs composed from query values.
- To show a newly created row, end the handler with `return open(row)`.
  The result is `Opened<T>`. Only a confirmed gesture in the originating
  mounted view requests navigation. Other callers receive the reference.
  Return a string or `undefined` as `[TITLE]` next to `[UI]`. An embedding
  application receives titles and navigation requests and controls its page.
- Wrap controls in `cf-theme` for a shared theme. A `cf-map` accepts a
  `center` with `lat` and `lng`, a numeric `zoom` and `markers` with
  `position`. Bind `oncf-marker-click` to a handler taking `{ index: number }`.
- For a sandboxed view, declare a component with
  `guest<Contract>({ document: "./index.html", script: "./guest.js" })`.
  Define the contract's inputs and verbs, pass inputs as props and bind
  each verb to its corresponding event prop, such as `onIncrement`. Keep
  state changes in the pattern and draw links outside the frame.

## Test the two access levels

Put this in `main.test.tsx`. Declare the owner first. The writer activates
the rendered button and the reader tries the exported verb. The last step
checks that the refused attempt leaves the count alone.

```tsx
// Shown at module scope.
import { button, test } from "@commonfabric/pattern-language/test";
import Batches from "./main.tsx";

export const shares = test("shares a count", (t) => {
  const owner = t.owner("Lee");
  const writer = t.writer("Sam");
  const reader = t.reader("Kim");
  const app = Batches({});
  return [
    owner.sees(app.count, 0),
    writer.presses(button("Add batch")),
    reader.sees(app.count, 1),
    reader.sends(app.add, undefined).refused("policy"),
    reader.sees(app.count, 1),
  ];
});
```

Run `cf test .` in the directory. Directory discovery selects `.test.tsx` and
`.test.ts`. If you name a file `test.tsx`, run `cf test test.tsx` explicitly.
[Pattern tests](../../development/pattern-tests.md) run locally. From the
repository root run `deno task check-row-patterns` to verify entries and
locks. Check browser behavior separately, including reload and a second viewer.

## Install and upgrade

Use [cf](../../development/cf.md) from the checkout. Start a local development
deployment with `bin/cf dev` at the repository root. For a separate deployment
run `cf init DIR --creator-key FILE` once and `cf serve DIR` with embedded
assets or `--assets` pointing to a built asset directory. Select the matching
`CF_SERVER` and `CF_KEY_FILE`. From the pattern directory, with `jq` installed,
run the following against a deployment where the key may create spaces.

```sh
space=$(cf create | jq -er .address)
cf check "$space" main.tsx --first
lineage=$(cf save "$space" main.tsx --lock root.lock | jq -er .lineage)
app=$(cf instantiate "$space" "$lineage" | jq -er .instance)
cf read "$app/count"
```

Keep `root.lock` with the entry. An upgrade changes every instance of that
lineage in the space. Preview it with `cf check "$space" main.tsx --lock root.lock --update-lock`.
Use the sections and names in the diagnostic. Pass `--rename SECTION:OLD=NEW`
to preserve an ID or `--retire SECTION:NAME` to reserve it permanently.
Repeat the same flags with `cf save` after reviewing the changes. Only a
successful save updates the lock. See [Spaces and source](../../development/cf.md#spaces-and-source)
for revision guards and examples.

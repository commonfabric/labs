<!-- @reviewed 2025-12-10 docs-rationalization -->

# Testing Shadow DOM Components

For shell integration tests, set `CF_INTEGRATION_ENGINE=row` before starting
Deno. Pass the owner identity to `createTestSpace` and the visiting identity
to `ShellIntegration.goto`. The space and shell must use the same origin.

## The Problem

When testing web components that use Shadow DOM, traditional selectors can't
reach into shadow roots. This is especially challenging when components are
nested multiple levels deep, each with their own shadow DOM.

## Preferred Solution: Accessibility Locators

Prefer semantic locators against the browser's flattened accessibility tree.
Where a `cf-*` component exposes those semantics depends on its interaction
shape:

| Component shape | Semantic anchor | Benefit | Trade-off |
| --- | --- | --- | --- |
| One logical control, such as `cf-button` or `cf-input` | Custom-element host | Visible even to shadow-blind DOM readers; one role and one set of bounds | Requires forwarding keyboard, focus, state, and accessible-name behavior that a native control would otherwise provide |
| Multiple independent actions, such as an interactive removable `cf-chip`, `cf-tags`, or a clickable `cf-tile` with nested details | Native controls inside the shadow root | Correct native keyboard and focus behavior; each action has its own role and name | Simple DOM walkers that do not consume the flattened tree cannot see the inner actions |
| Informational collections, such as message-history beads | Native structural roles with no artificial tab stops | Preserves reading structure without claiming that information-only items are buttons | Readable in the accessibility tree and may appear in filtered snapshots, but intentionally remain outside the keyboard tab order |

Use host-anchored semantics for a single logical control. Use named native
shadow controls when the component is composite and needs more than one action.
Use structural semantics for non-interactive information. Do not add a button
role or tab stop solely to make an item appear in an interactive snapshot.

Our supported automation surfaces, including agent-browser and Playwright role
locators, consume the flattened accessibility tree and can find named shadow
controls. A shadow-blind DOM walker is not a complete representation of a
composite web component; use a flattened-tree tool or the pierce fallback below.

### The Pattern

1. **Give controls stable accessible names**

   Use visible text for buttons, or use `aria-label`, an associated label, or a
   placeholder for inputs. This applies whether the semantic control is the
   custom-element host or a native element in its shadow root.

   ```typescript
   // Shown as JSX element children.
   <cf-button>Submit</cf-button>
   <cf-input aria-label="Email" type="email" />
   ```

2. **Find controls by role and accessible name**

   ```bash
   # agent-browser
   agent-browser find role button click --name "Submit"
   agent-browser snapshot -i          # → textbox "Email" [ref=e3]
   agent-browser type @e3 "user@example.com"
   ```

   ```typescript
   // Shown inside a pattern body.
   // Browser test APIs with ARIA support should use the same role/name shape.
   const submit = page.getByRole("button", { name: "Submit" });
   const email = page.getByRole("textbox", { name: "Email" });
   ```

3. **Use ShellIntegration for setup**
   ```typescript
   // Shown inside a pattern body.
   const shell = new ShellIntegration();
   shell.bindLifecycle(); // Sets up beforeAll/afterAll hooks

   // Open an installed instance in the space returned by createTestSpace.
   await shell.goto({
     frontendUrl: FRONTEND_URL,
     view: { spaceDid: space, pieceId },
     identity,
   });

   // Wait for state event-drivenly — never sleep, never poll. waitForCondition
   // installs a waiter inside the page that resolves the instant the DOM
   // reflects the condition, instead of re-checking from the test process on a
   // fixed interval.
   await waitForCondition(page, (probe: ProbeApi) =>
     probe.collect("cf-input[role='textbox']").length > 0);
   ```

   `ShellIntegration.goto` links the visiting identity through the shell
   dialog. A test creating its own space supplies an owner to
   `createTestSpace`. Use a separate visitor to exercise a grant.

   Every such page is also opened at a fixed viewport, `SHELL_VIEWPORT` in
   `runtime/integration/shell-utils.ts`, wide enough for the shell's desktop
   header layout. The header switches layouts on the viewport width, and a
   browser left to its own default picks a width that varies by platform, so
   without the pin which layout a suite drives would be a property of the
   machine running it. A test that means to drive the narrow layout sets a
   viewport of its own with `page.setViewportSize()`.

   Pinning the width settles which layout is rendered; it does not settle
   whether a control in it is there to be clicked. A wait that asks only whether
   an element exists is satisfied by one laid out at no size, and the failure
   then surfaces one step later as a click that cannot land. Ask
   `probe.isRendered` in the wait, as
   [`waiting-in-tests.md`](waiting-in-tests.md) requires of a wait that
   precedes a click.

## Why This Works

- **Host roles** give single-control `cf-*` components one stable semantic
  anchor
- **Native shadow controls** preserve distinct actions in composite components
  and appear in the flattened accessibility tree
- **Structural roles** expose information without creating false actions or
  excessive tab stops
- **Accessible names** let agents find the intended control by user-facing text
- **Shadow DOM remains intact** for style isolation in either interaction shape

## Fallback: Data Attributes + Pierce Strategy

For older components without semantics, or tools that cannot consume the
flattened accessibility tree, use unique data attributes on the actual HTML
elements combined with Astral's pierce strategy.

```typescript
// Shown inside a pattern body.
const input = await page.$("[data-cf-input]", {
  strategy: "pierce",
});

const button = await page.$("[data-cf-button]", {
  strategy: "pierce",
});
```

## `fill()` Does Not Work on cf-\* Hosts

Playwright's `fill()` requires a native `<input>` or `<textarea>`. Since
`cf-input` and `cf-textarea` are custom elements, use
`pressSequentially()` on the locator instead. The custom element host is the
semantic tab stop and forwards focus to the inner native input automatically:

```typescript
// Shown inside a pattern body.
const input = page.getByRole("textbox", { name: "Email" });
await input.pressSequentially("user@example.com");
```

For `agent-browser`, use `type @ref` (not bare `type` after `click`):

```bash
agent-browser snapshot -i            # → textbox "Email" [ref=e3]
agent-browser type @e3 "user@example.com"
```

## What Doesn't Work

❌ **Don't** rely on unlabeled controls:

```html
<cf-input></cf-input>
```

❌ **Don't** try to navigate shadow paths manually:

```typescript
// This is fragile and breaks easily
const path = ["x-root", "#shadow-root", "cf-input", "#shadow-root", "input"];
```

For a browser test that exercises the shell, see
`runtime/shell/test/row-shell-browser.test.ts`.

## Waiting Until the UI Is Interactive

Wait for the control you intend to use. A DOM match can exist before it
has a layout box. Check `probe.isRendered` before a click and await the
visible result after it. To test persistence, reload and wait for that
result again. [Waiting in tests](waiting-in-tests.md) covers selecting a
condition that a stale view cannot satisfy.

## Best Practices

1. **Use roles first**: `button`, `textbox`, `checkbox`, etc.
2. **Give controls accessible names**: visible text, labels, `aria-label`, or
   placeholders
3. **Always wait for components to load**: Shadow DOM components may render
   asynchronously
4. **Use pierce strategy as fallback**: It remains useful for components that
   have not been updated with host semantics

## Running the Tests Locally

Run `deno task integration shell row-shell-browser` for a focused reload
test. The integration task builds the assets and binaries. For a direct
harness run, set the environment before importing the test modules.

## Environment Variables

| Variable | Meaning |
| --- | --- |
| `CF_INTEGRATION_ENGINE=row` | Required for test spaces and row navigation |
| `CF_TEST_PORT` | Dedicated loopback port, default 8270 |
| `CF_SERVER` | Existing test server on 127.0.0.1 with an explicit port. The harness leaves it running. |
| `HEADLESS` | Defaults to `1`. Set `0` to show the browser. |
| `PIPE_CONSOLE` | Set to `1` to forward browser output. |

[The environment module](../../runtime/integration/env.ts) rejects ports
8090, 8000 and 5173 for the test deployment. It sets the frontend and API
to the same origin.

## Debugging Tips

If semantic locators are not finding your element:

1. **Check the host role**: `cf-button` should have `role="button"`;
   `cf-input` should have `role="textbox"`
2. **Check the accessible name**: ensure visible text, `aria-label`, a label, or
   placeholder matches the locator
3. **Ensure components are loaded**: wait for the host element before querying
4. **Fallback to pierce selectors**: use `[data-cf-input]` or
   `[data-cf-button]` with `strategy: "pierce"` for older components

## Related documentation

- [TESTING.md](TESTING.md) — running the suites and the general unit and
  integration test structure.
- [COVERAGE.md](COVERAGE.md) — how CI measures coverage. A member's measured set
  counts the V8 coverage of the member's Deno-only half, its `deno-test` task,
  so its browser tests never feed it.

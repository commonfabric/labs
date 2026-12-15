---
name: pattern-test-to-integration
description: Exercise the interactions in a compiled pattern test through the browser and the native server.
---

# From a pattern test to browser coverage

Run the source test with `bin/cf test` followed by its path. List each
participant, action, visible change and refusal that the browser must cover. Use
`patterns-legacy/` only to read a porting reference.

Read `docs/development/TESTING.md` and `docs/development/waiting-in-tests.md`.
For controls over a compiled plan, follow
`runtime/row-client/integration/rust-compiled.browser.test.ts`. For a workflow
in the shipped shell, follow `runtime/shell/test/row-shell-live.test.ts`. Keep
the test beside the corresponding browser suite. Use its native server fixture,
isolated storage and browser launcher.

Use the controls a person sees. Await the relevant rendered change or
acknowledgment before moving to the next action. Use separate browser sessions
for separate participants and verify delivery on the receiving side. Reload to
check durable state. For an invitation, enter through `/join` and verify the
destination after accepting.

Run the focused test with `deno test -A --frozen` followed by its path. Report
the source test and browser observations separately, including any steps the
browser did not cover.

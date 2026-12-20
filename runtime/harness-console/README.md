# Harness console

Run
[`cf-harness serve --console`](../core/harness/cf-harness/README.md#the-console)
and open the loopback URL it prints. Connect with a socket entry secret. Expand
**Session key** to see the key generated for a new session. Keep the key private
and enter it at sign-in to resume following the session.

The session list, timeline, approvals and prompt history use the control
WebSocket. The display ceiling defaults to public. A user DID adds that user's
`user` and `displayable_to_user` atoms to the ceiling sent with `events.follow`.
The harness filters the events before sending them. The audience field selects a
view, and the entry secret and session keys govern access. Disconnect to change
the view.

A message starts a turn or adds context to the turn in flight. The page sends
text as context. The approvals view lists the calls waiting for a person or
provider and the decisions the harness reports. Resolve an approval with the
provider that issued it. The control protocol has no approval method.

## Building and testing

From this directory, run `deno task build` after changing the page modules or
the [record schemas](../core/harness/records/schemas/). It generates
`generated/protocol.ts` and bundles `src/page.ts` as `generated/console.js`.
Commit both. Cargo embeds the bundle, HTML and CSS when it builds
`harness-binary`, so serving the console needs only the binary.

`deno task test` checks both generated files and the page import graph, builds
the binary, and drives the served pages in Chrome against a local model fixture
and tool provider (T-RUN-10).

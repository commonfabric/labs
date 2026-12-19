# Browser controls

The shell calls `registerRowComponents` from `@commonfabric/ui` after checking
the first screen. The [registry](src/v2/row-components.ts) connects each custom
element name to its implementation. Controls receive projected values and emit
events. The row client owns subscriptions and writes.

Run `deno task test` here to exercise the controls and browser registration.

# Controls integrated with a host

The shell registers elements through `runtime/ui/src/v2/row-components.ts`.
Check the bindings in `runtime/client/src/render/sinks.ts` and the handle
interfaces in `base/ui-handles/`. Pattern code owns the application state.

## Third-party controls

Create the editor or chart when its container exists. Apply incoming property
changes without emitting a user edit. Translate a real user gesture into the
declared event once. On disconnection release listeners, resources and
subscriptions. Cover a disconnect followed by a fresh mount.

## Theme and interaction

Use `runtime/ui/src/v2/components/theme-context.ts` for ambient theme data.
Check a theme change after mount and a second mount with different settings. In
`runtime/ui/src/v2/row-components.browser.test.ts`, exercise keyboard focus, an
update from the host and the event the host receives.

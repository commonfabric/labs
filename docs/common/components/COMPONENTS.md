# UI components for compiled views

Start with the [registered controls](../../../runtime/ui/src/v2/row-components.ts).
The [JSX declarations](../../../base/pattern-language/src/dom.d.ts) describe
the properties an author can supply. Check the [client sinks](../../../runtime/client/src/render/sinks.ts)
before adding a new property. A component's public API can include properties
the client cannot populate from a template.

- Use a native button with a bound handler for an action. Give the button a
  visible name. [The counter](../../../patterns/examples/counter/main.tsx)
  shows the binding.
- For inputs, check both the value the viewer sees and the event the control
  sends. [The form example](../../../patterns/examples/form-demo/main.tsx)
  demonstrates editable fields.
- A property that a component only draws, such as the `name` of a `cf-avatar`
  or the `label` of a `cf-chip`, takes what the viewer may read. A property
  that loads, opens or sends its value, such as the `text` of a
  `cf-copy-button`, takes public data only, and the compiler refuses a
  `Confidential` value for it. If a value turns out to be private at run
  time, that property stays empty if the component's presence is public.
  The page can still show the same text in a paragraph to a viewer who may
  read it. If a private condition or list decides whether that button
  appears, the server refuses to release the whole page.
  [`viewer_property`](../../../runtime/core/verify/src/plan/viewer.rs) decides.
- `<cf-tones notes="440" />` plays a tone when the listener presses Play.
  Separate frequencies in hertz with spaces. The control plays up to 16 tones
  from 20 through 4,000 Hz, each for a fifth of a second. It disables Play for
  an invalid list or a string longer than 128 characters. Muting sounds stops
  playback and silences the page's other tone controls. The browser remembers
  that choice for this person and pattern instance when storage is available.
- Use [theme tokens](../patterns/style.md) to inherit host settings.
- For a separate document, declare a [guest contract](../../../patterns/examples/guest-counter/contract.ts)
  and bind its events in the [entry](../../../patterns/examples/guest-counter/main.tsx).

[UI testing](../../development/UI_TESTING.md) explains how to address a
control through its accessible name across shadow roots.

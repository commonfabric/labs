# Pattern Styling and Theme Guide

This is the current agent-facing guide for styling Common Fabric patterns with
`cf-*` components.

Use this page when you are in a UI polish or UI design pass and need to make a
pattern feel intentional, distinctive, and coherent rather than merely
functional.

A pattern inherits the theme of the host it runs in: the host, or a `cf-theme`
around the pattern, puts one look in effect, and every `cf-*` component inside
draws it. A pattern may tint that theme with a nested `cf-theme` carrying only
what it changes, such as `{ accentColor }`, and inherits the rest. It never
declares a full theme, and never writes out a color or a font anywhere but in
that tint.

## Host styling for compiled views

An embedding application can pass `theme` to `mountAddress` from
`@commonfabric/lib-shell`. Use `mount.setTheme(theme)` to replace the
defaults on a running mount, or `mount.setTheme()` to clear them. Each
mount keeps its own theme across fresh subscriptions.

The `HostTheme` type accepts semantic `colors`, typography, `density`
(`compact`, `comfortable` or `spacious`), and `colorScheme` (`light`,
`dark` or `auto`). Its optional `tokens` dictionary overrides individual
published `--cf-theme-*` properties. For example, set
`tokens: { "--cf-theme-color-primary": "#365acc" }`. Use self-contained
values without resource URLs. An enclosing stylesheet can also supply the
theme. Dispatch `theme-preference-changed` on the document after changing it.

Native controls inherit those properties. Sandboxed compiled guests get
the resolved properties and the base sheet, with `data-color-scheme` and
`data-density` on the guest root. The guest SDK exposes the same properties,
`colorScheme` and `density` through `connection.theme`.

## Why This System Works This Way

Common Fabric UI is designed for composition across opaque subtrees.

- Theme and public component affordances are the styling boundary.
- Restyle embedded UI by wrapping it in `cf-theme`, not by reaching into its
  internals.
- Start with component defaults, then use theme tokens, then use documented
  component-specific overrides for local refinement.
- If a needed visual treatment cannot be expressed that way, treat it as a
  design-system gap to address explicitly, or as an `iframe` / artifact case
  where you take full control yourself.

This is intentionally more opinionated than general-purpose CSS. The goal is
safe, composable UI that still gives agents enough room to form a strong visual
point of view.

## Start Here

Check [UI controls](../components/COMPONENTS.md) and
[the component package](../../../runtime/ui/README.md) for the available
properties and events.

## Design Brief Before Coding

Before writing JSX, decide these things explicitly:

1. **Purpose**: What is the user trying to do here?
2. **Tone**: What visual direction fits the task? Choose something concrete:
   editorial, soft, luxurious, utilitarian, playful, raw, retro-futurist,
   etc.
3. **Memorable hook**: What is the one thing someone should remember about this
   interface?
4. **Constraint strategy**: How will you get there with `cf-*` components and
   public styling hooks over the host's theme? What the pattern changes in that
   theme is a tint: a nested `cf-theme` naming only what differs, never a full
   theme of its own.

Do not settle into a generic default app shell. Commit to a direction and make
the UI clearly about that direction.

## Smallest Button Retheme

If the task is just "make this button look different", wrap the button in a
small `cf-theme` and set semantic tokens. Do not reach into the button's shadow
DOM.

```tsx
const buttonTheme = {
  borderRadius: "999px",
  colors: {
    primary: "#121826",
    primaryForeground: "#ffffff",
  },
};

<cf-theme theme={buttonTheme}>
  <cf-button color="primary" variant="solid" size="lg">
    Save changes
  </cf-button>
</cf-theme>;
```

This changes the filled primary button's background, text color, hover family,
and radius for that subtree. Use the same pattern around a larger section when
several controls should share the treatment.

A theme can read state, as in `theme={{ accentColor: state.accent }}`, and every
entry it leaves out comes from the theme around it. Give a color for both
schemes as `{ light: "#121826", dark: "#dfe5f2" }`. `cf-theme` ignores an entry
that could load a resource, such as one with `url()`, and a `density`,
`colorScheme` or `animationSpeed` that it does not know.

## Theme Variables in Inline Styles

A native element takes the theme's values through `var(--cf-theme-*)` in its
inline `style`:

```tsx
<p style="color: var(--cf-theme-color-text-muted); border-radius: var(--cf-theme-border-radius)">
  Nothing here yet
</p>;
```

Each value comes from the nearest `cf-theme`, so it follows the light or dark
scheme.

Use only the names `cf-theme` publishes. The
[theme system reference](../../../skills/lit-component/references/theme-system.md#using-theme-css-variables)
lists them. A `var()` with any other name must refer to a custom property set in
the same inline `style` or in the inline `style` of an element around it, such as
`--accent: var(--cf-theme-color-primary)`. That includes component variables
such as `--cf-colors-*` and `--cf-spacing-*`: a value that only a component's
stylesheet gives them is not available to an inline style.

A custom property set around the element has two more limits. Its value must be
a literal or use only theme variables. It must also be set in the same view: a
row of a list, a branch of a conditional view and a child view can each be
checked before they join the view around them. Use the theme variable itself
there, or set the property again inside.

The checks that keep a style from loading a resource or leaving its view set
these limits:

- Write `var(--name)` without a fallback. The host puts a theme around every
  pattern, so each published variable has a value.
- `background`, `position`, `z-index`, `cursor`, `transition`, `transform` and
  `transform-origin` take no variable. A value that the pattern computes, such
  as `rotate(${s.turns * 45}deg)`, is fine. For a themed fill use
  `background-color`.
- A value given to `cf-theme` must be self-contained. An entry that holds a
  function that loads a resource, such as `url(...)`, a `;` or an escape is
  ignored. The enclosing theme supplies that entry, or the default theme where
  there is none.

### Turn, move and scale

`transform` takes up to eight of `translate`, `translateX`, `translateY`,
`scale`, `scaleX`, `scaleY` and `rotate`, fixed or computed. A length is written
as in `left`, and an angle in `deg`, `turn` or `rad`. `transform-origin` takes
one or two keywords, lengths or percentages. Of two, write the horizontal one
first, as in `left 20px`. Two keywords can have either order.

```tsx
<div style="transform:rotate(45deg);transition:transform 0.6s">handle</div>;
```

Let an angle grow past `360deg` to go on turning in the same direction. For a
person who prefers reduced motion, the new position appears at once. A shape
takes the attribute `transform` in the notation of
[drawings](compiled.md#vector-graphics).

### Refused declarations

Where a refused declaration is reported depends on its cause:

- The compiler reports a declaration that no style can hold, such as
  `float: left` or one that breaks one of the first two limits, where constants
  decide it: written out in the `style`, held in a constant outside the pattern,
  or returned by a helper. It names the declaration and the place of the `style`
  value.
- `cf test` reports such a declaration when a stored or entered value decides
  it, or a condition decides one part of it, as in
  `` `float: ${s.wide ? "none" : "left"}` ``. It renders the view of each
  instance that the test created, after the last step, and names the
  declaration. On a page, the element goes on without its whole `style`.
- The browser console reports a variable that is not available, under "Pattern
  rendering issues", with the refused `declaration`. For a computed style it
  names the property and leaves out the value. A `style` applies as a whole, so
  one unavailable variable removes every declaration in the attribute.

## Theme-First Workflow

See [form controls](../../../patterns/examples/form-demo/main.tsx)
and [display controls](../../../patterns/examples/display-controls/main.tsx)
for compiled views.

## Avoid

- generic, unopinionated default shells
- scattered hard-coded colors without a shared theme object
- guessed shadow-internal selectors
- styling every element manually instead of using the theme and component
  variables
- copying production pattern data flow just to borrow a visual look

## Working Rule

If the UI needs to look polished, the first question should usually be:

> What is the theme and what is the visual point of view?

Not:

> Which random inline styles should I add to make this less plain?

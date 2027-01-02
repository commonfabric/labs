# Building patterns

Start with [Write a compiled pattern](patterns/compiled.md). It takes an empty
directory through a tested entry, a running instance and a lineage upgrade.
Patterns in `patterns/` import `@commonfabric/pattern-language`. A pattern
describes views over typed rows and binds handlers to the events that can
change them. A client subscribes to a projection for its viewer.

- [Learn by example](../../patterns/examples/learn/README.md) has forty small
  patterns in reading order, more of them for practice, and a list of
  [compiler messages](../../patterns/examples/learn/REFUSALS.md) with what to
  write instead.
- [Authoring types](../../base/pattern-language/README.md) covers state, roles,
  references and effects.
- [Pattern tests](../development/pattern-tests.md) covers actors, rendered
  controls, refusals and reproducible failures.
- [Using cf](../development/cf.md) covers serving, checking, saving and
  inspecting a deployment.
- [Updating patterns and updating the runtime](concepts/updating-patterns-and-the-runtime.md)
  says how installed patterns get new source, how they get a new runtime, and
  when a publisher is asked to change something.
- [Pattern layout](../../patterns/README.md) covers entries, categories and
  native verification.

## Designing a view

- [Glossary](concepts/glossary.md) defines scope, instance and projection.
- [UI controls](components/COMPONENTS.md) and [themes](patterns/style.md)
  cover rendering and interaction.
- [Guest frames](../specs/iframe-static-assets.md) describes the boundary
  between an embedded application and a pattern.
- [Review a pattern](ai/pattern-critique-guide.md) covers behavior, visibility
  and compatibility. [Debugging](../development/debugging/README.md) traces
  failures from compilation through delivery.

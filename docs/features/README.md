# Features and subsystems

Use the [authoring guide](../common/README.md) to build patterns and the
[development guide](../development/README.md) to run and test the system.
For a change to a subsystem, start with its implementation and contract.

- [State scopes](../specs/scoped-cell-instances.md), [storage and commit](../specs/compiled-row-runtime/06-store-and-commit.md)
  and [queries and views](../specs/compiled-row-runtime/07-queries-views-and-rules.md)
  cover data flow.
- [Pattern and runtime updates](../common/concepts/updating-patterns-and-the-runtime.md)
  says who is responsible for each and what happens to installed patterns.
- [Identifiers](did-identifiers.md), [membership](../specs/compiled-row-runtime/21-spaces-and-membership.md)
  and [invitations](../specs/compiled-row-runtime/23-sharing-and-invitations.md)
  cover who can act.
- [UI controls](../common/components/COMPONENTS.md), [the shell](../../runtime/shell/)
  and [the filesystem](../../runtime/fuse/README.md) expose projections.
- [Model requests](llm-provider-boundary.md) and [gateway provenance](gateway-request-provenance.md)
  describe the service boundary.
- [Logger internals](logger-internals.md) covers TypeScript logging.

Add a link here for each new feature document. Use lowercase names with
hyphens.

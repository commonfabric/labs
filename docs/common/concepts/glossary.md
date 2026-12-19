# Pattern glossary

## Pattern and instance

A pattern is source that compiles to a verified plan. An instance runs a
specific plan against its own state. A lineage identifies the pattern across
[releases](../../development/cf.md#releases-and-following).

## Space

A space orders events and stores labeled rows. A principal acts through an
authenticated session. A member's roles govern the operations available to
that member.

## Social space

A space with more than one participant. Test a second principal to check
what another member can see and change.

## Scope and policy

Space, user and session [scopes](../../specs/scoped-cell-instances.md) select
where a field lives. Labels constrain how its value can flow.

## View and projection

A view describes a result. A projection delivers the rows selected for
a particular viewer. A subscription keeps that result current.

## Handler and verb

A handler describes a state change. A pattern can bind a handler to a control
or expose it as a named operation. See [read and call](../../development/cf.md#read-and-call).

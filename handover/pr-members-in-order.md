## Summary

`members()` gives a pattern the members of a space in a stable order. A change of a role moves no row.

This follows #11411, which did the same for the space's own `members` view, and closes the open problem that READ-21 named.

## What a person noticed

A pattern reads all members at once. But the view that it makes from them can be read in pages, for example by an agent or by `cf read --count`. The rows were in the order of their last change. If a role changed between two pages, a row moved, and the reader could miss a member without an error.

The visible order changes in one place of this repository: a Loom showed its members in the order of their last change. It now shows owners first, then writers, readers and senders. In each group come those who have joined, by name, and then those who have not.

A pattern outside this repository that shows `members()` without sorting shows another order than before.

## Which layer decides what

The runtime gives the stable order, in the one place where the list for a pattern is made (`MemberSnapshot::new`). It is the order of the identities, with `everyone` last. How members are shown is up to the pattern. **Refusals added or removed:** none. Labels do not change.

LANG-129, the documentation for authors and the description of `members()` in the editor now say that the order is stable, that it means nothing to a person, and that a pattern sorts members before it shows them.

## Not covered

Somebody who is added while the list is being read is missing from it if their place is before the one that the reader has reached. That is so in every list that is read in pages (READ-21).

## Tests

- `members_keep_their_places_when_a_role_changes` (Rust) gives the list before and after a change of a role and expects the same order.
- `the roster has owners first and then sorts by name` (Loom) has five members, one of whom has not joined. It fails without the sorting in Loom.
- @TESTS@

## Updating a server and going back

Nothing is stored and no message changes. An open page with an older browser core shows the order that it computes itself, until it is loaded again.

## Size

@SIZE@

🤖 Generated with [Claude Code](https://claude.com/claude-code)

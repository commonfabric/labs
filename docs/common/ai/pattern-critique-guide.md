# Reviewing a compiled pattern

Start with a user action and its visible result. Trace the action from
[the entry](../patterns/compiled.md) to the handler, affected rows and
subscribed views. Check each observation with the identity that makes it.

- Can an ordinary reader invoke the same verb directly? Test the refusal
  and verify the stored value stays unchanged.
- Does a second session see only the intended changes? Exercise empty,
  reordered and filtered results. Counts and membership can reveal data.
- Can a member read only some rows of a shared list? An ordinary list refuses
  the page to that member. If the pattern uses
  [`listWithSkip`](../patterns/compiled.md#show-each-reader-the-rows-they-may-read),
  open the page as that member. Check that the list leaves out the other rows
  and that no count or total on the page reads them.
- Does a reload preserve durable fields and clear session state? Check
  the lineage lock and how an existing instance takes the update.
- Can a keyboard user reach the action, identify it and tell whether it
  succeeded? Check focus and accessible names on the rendered control.

Use [actor scenarios](../../development/pattern-tests.md) for decisions
and a browser for actual interaction. Report the shortest reproducer,
affected viewer, observed result and expected behavior.

## Severity

Critical findings include unauthorized disclosure and data loss. Major
findings block a user workflow. Minor findings have a local workaround.
Use info for observations that do not require a correction.

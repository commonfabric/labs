---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Follow-up measurement of the two export layouts in the local Topic 4786 acceptance run."
---

# Tracker provider layout correction

The [first report](live-instance-composition.md) misidentified the GitHub
store's `pullRequests` export as keyed. The saved direct read of the owner's 102
PRs had **one update with an array of 102 records**. The tracker read the right
values and order, but that comparison only established the array case for PRs.
The real Topics board's `activity` did return keyed rows.

## One tracker, two providers

The follow-up used the same runtime revisions as the first report, with
`3bec83c9bf` for repeated child applications and `c9b7b0efb7` for compiler work.
The tracker started at Labs `b290b44e4c` and the store at CFS `6af6f8b572`. Both
providers used the same account, private row declarations, publish handler and
record fields. The tracker used `pullRequests` throughout.

1. Save the store as written. Save another copy with the initializer for
   `pullRequestItems` inlined at its return property and the sort removed from
   `pullRequests`, leaving the direct map over stored rows. This variant
   preserves publication order. Supply the same two synthetic records to both
   stores in descending update time to match the sorted provider.
2. Run `bin/cf read "$store/pullRequests" --named` on each. Count only `update`
   edits. The original returned one array. The variant returned two distinct
   rows with one record each. The ordered records matched after flattening the
   update values and sorting JSON object keys.
3. Instantiate the tracker bound to the two-row provider and the Topics board.
   Rebind the GitHub input to the original store, then back. The same comparison
   of the tracker's `pullRequests` values matched on all three reads.
4. In a separate run with distinct PR titles, keep PR Pipeline open in Chrome.
   Bind the same tracker instance to the two-row provider and then back to the
   original. Both new titles appeared without a reload.

## Browser scope

The updated tracker with its optional inputs empty loaded 39 steps in Chrome.
With live inputs it passed the native tests but the browser subscription was
refused. A smaller example reproduced the refusal when a provider read preceded
the public component properties in the view. Moving that read to the displayed
text rendered successfully.

For the bound browser checks, the scratch tracker read the providers at the
panel inputs, kept the availability checks, used native headings and fixed
action labels in those panels, and labeled the header PR count as snapshot-only.
The live count stayed in PR Pipeline. No access checks changed. Publishing a PR
and filing a topic from the CLI updated the respective open panels. Opening and
closing an editor, visiting all four tabs and reloading also worked. These
results apply to the adapted view.

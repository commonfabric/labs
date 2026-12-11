---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the public demo's move to an external catalog, the populated Lunch upgrade and the first row-bound child action."
---

# External catalogs and two installed patterns

Four source-authored TSX screens ran from a separate startup catalog. The
operator supplied the catalog to a pinned release executable so concurrent
builds could not silently replace the running demo's seed configuration.
Independent Chromium runs opened a custom single-pattern host, and opened an
empty host, waited for operator installation, refreshed and used the pattern.
Both persisted a write across reload. The empty host needed an explicit refresh
affordance because its first navigation had no pattern to choose.

The first live catalog retained the active Lunch plan. The fork added an
explicit predecessor and a compatibility check so an existing space could open
the old plan until an operator upgraded it. A toggle cannot implement an
idempotent clear after a stale screen or retry. The new event deleted only the
acting voter's mark on the chosen option. The migration was rehearsed on a copy
with its restore journal before stopping the interactive writer. A fresh
backup of both files preceded the real upgrade. Per-table content digests of
four sessions, 26 rows and 16 receipts matched before and after the migration,
which reported zero rewritten rows. The active Lunch plan digest became
`90083d2854ac5faac23d1493e54ed72ce5675ac5307af363e9b9cbb477dbbad0`.

The sixth pattern, Owned items, installed over the private operator socket while
the host remained up. The compiler mapped each kept row to an Item component.
The component's completion verb was bound to the row at that site. Two rows
retained their DOM identities after reordering. A real Chromium test on the
same executable and a disposable database checked completion, reload and
refusal of a foreign or substituted binding. The running demo received the
pattern and its descriptor. Its item list was left for the user to populate.

The sample declared the executable handler in its parent module. Importing a
child with its own handler, mounting it from multiple parents, and retaining
nested state across disappearance were still open. Checklist remained a
separate example of a parent verb that explicitly receives a row key.

The fork's HTML tracker was served on each request so new evidence and gaps
could be recorded without taking down the user's server.

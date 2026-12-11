---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the local snapshot import, its presentation checks and the differences from original Topics."
---

# Loading a public Topics capture into the parity board

The December 9 capture held 4,222 Topics, numbered 1 through 4,222.
The interactive demo already held three numbered Topics and two references.
We chose a second local database and port so neither source had to give up
its identifiers. The original file and the first demo stayed intact. The import
tool accepted only explicitly public topics. It kept names as attribution and
left action authority with local sessions. The importer and its tests contain
no source discussion or snapshot data.

All 4,222 titles and bodies and every visible comment body were compared with
the original by number. Five of 13,161 comments and 21 of 3,861 links were
already removed. They stayed outside the visible archive. The import resolved
all 2,075 internal mentions. The local report stored the input digest,
the capture time and counts. Card summaries were looked up for admitted rows;
full discussion and links were fetched by topic when the reader opened it.
A new native host reopened the populated board and rebuilt its full-text index.
Chromium rendered the top 50, searched for a distinct term on an old topic,
opened its card and matched the discussion against a source comment.

This is a public copy. Archive timestamps and names are captured metadata.
New comments, source author authority, editing and retraction of imported
records, and the original activity-based ordering were unimplemented.
Membership-sensitive or mixed-class boards require a different migration.
The board lives on a loopback listener; the team board and its grants were
never part of this local migration.

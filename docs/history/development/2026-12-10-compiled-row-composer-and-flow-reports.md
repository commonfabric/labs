---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record atomic message attachments, a populated upgrade rehearsal and the compiler's flow report."
---

# Sending files with a message and checking authored flows

The original FabriChat composer let a member choose files before sending.
The compiled host had only supported attaching a file to an existing message.
The new composer held selections in the browser until Send. The server
admitted the current member, message or reply, file metadata and bytes in one
transaction. That let a member send a photo with an empty text field and
retry a lost response without duplicating the message or files. A request
could contain eight files and eight MiB in total, up to two MiB per file.
The room limits were 256 files and 32 MiB. The HTTP tests exercised concurrent
sends, rollback, byte limits and revocation during upload.

A private copy of the populated store rehearsed the upgrade from the fifth
FabriChat descriptor to the sixth. It preserved the bytes of all 4,277 visible
storage rows, the 4,222-topic archive, 17 carried poll marks, credentials,
receipts and the two operator-installed patterns. Existing file preservation
was exercised separately on a fixture with attachments. The populated
store contained no uploaded files at rehearsal time. The browser comparison
used the same port before and after restart because the session cookie name
includes the port.

The compiler produced source locations for authored flow obligations. A known
confidential lookup flowing to a declared public destination could be
reported as refused. A flow that depended on the current input or destination
needed runtime judgment. The reports used the portable checker and did not
grant authority to run a plan with new policy declarations. Original shared
membership and external file references remained outside the composer proof.

The milestone chart also corrected the status of M2.5 after checking the
dictionary and policy records and their grant and revocation evidence across
SQLite reopen and crash recovery.

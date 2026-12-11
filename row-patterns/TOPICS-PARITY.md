# Topics original test audit

The compiled board files public synthetic topics and gives each a durable
number. The public board exposes a latest-activity window, indexed text search,
author-owned references, public web links and local comments with author-owned
editing and retraction. Handlers that read time use host admission time in
milliseconds. Equal activity times are ordered by descending topic number.
Imported authors and comments remain archive data. New comments carry the
admitted local principal and have no original profile binding. Protected
references, legacy author migration and original command surfaces remain open.

The upgraded board records admitted activity, comment counts and revisions in a
companion relation written by the compiled handlers. The public window reads the
clock at each item key. The stopped upgrade compares all retained ranks with the
authored relation and preserves the original archive bytes. Fresh boards start
on this artifact. Snapshot imports stage the retained predecessor, import its
archive, then adopt the current compiled handlers.
[Authored Topics activity](playable/topics.tsx) ·
[Upgrade and browser checks](../runtime/core/server/tests/topics_clock_upgrade.py).
The selected-item declaration binds issuer ownership and the activity
projection. The generic item route uses those declarations for the edit
affordance and activity fields. The event still checks ownership on the server.
Repair Cards exercises the same item detail with different relation and field
names. The archive declaration marks captured parent records immutable. The host
checks attempted writes to the declared relation and rejects the entire event
when a target is captured, including an otherwise unchanged write. Stopped
adoption keeps the same executable digest and existing receipts. Retained older
display locks keep their compatibility guard. Current Topics declares the
Web-link input fields and accepted kinds in source. The common admission check
validates the HTTP(S) URL and trimmed byte bounds before the compiled handler
writes the link or clock. The original snapshot importer and old Web-link
storage remain compatibility paths.

The comments relation is issuer-owned. The writer session and the compiled
topic-existence guard admit an append. Editing and retracting additionally
require the originating local issuer and exact topic. Edits retain the original
author and creation time. Retraction preserves the last body and advances
activity while hiding the row and decrementing the visible count. The stopped
upgrade adds an empty revision relation and rewrites no existing rows. The
authenticated public detail endpoint shows visible comments. The original and
revision relations are absent from the published window bindings.

The original uses a reference to a stored comment, an agent signature and its
space grant. It rejects editing or retracting an already retracted comment and
provides no comment restore handler. Local author ownership is narrower than the
original space authority. The original capture stays read-only. Archived
activity falls back to creation time when the captured activity is missing or
zero.

| Original pattern or browser file                                                                                                                            | Checked overlap                                                                                                                                                                    | Outstanding original contract                                                                                                                                                                  |
| ----------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [activity-scalars](../patterns/apps/topics/activity-scalars.test.tsx)                                                                                       | Filing, archived activity, and new comments update the indexed top 50 and counts.                                                                                                  | Original activity tie-breaking and reference-form link mutation.                                                                                                                               |
| [author-migration](../patterns/apps/topics/author-migration.test.tsx), [multi-user migration](../patterns/apps/topics/author-migration-multi-user.test.tsx) | None.                                                                                                                                                                              | Preserve existing/partial author metadata, migrate legacy creator/comment fields lazily, replay only absent data, keep references editable, and allow both users' new appends after migration. |
| [backlinks-error](../patterns/apps/topics/backlinks-error.test.tsx)                                                                                         | None.                                                                                                                                                                              | Boardless fallback and reported inverse-query failure; the public local reference projection has no protected backlink query.                                                                  |
| [card-paging](../patterns/apps/topics/card-paging.test.tsx)                                                                                                 | HTTP and Chromium verify pages of 50 across 125 topics, reset, same-actor tabs, and separate viewer limits.                                                                        | Original link tie-breaking, card sub-pattern watches, and production per-user identity.                                                                                                        |
| [collection-budget](../patterns/apps/topics/collection-budget.test.tsx)                                                                                     | Native indexed-window work stays bounded at its checked sizes.                                                                                                                     | Original linked hub and spoke objects, expanded collection read budgets, and their equal-bound experiment.                                                                                     |
| [listing](../patterns/apps/topics/listing.test.tsx)                                                                                                         | Fresh empty board, projected filing title/number, and distinct positive numbers.                                                                                                   | Three linked list representations, local index addresses and universe endpoint, no topic-content expansion, and original untitled placeholder.                                                 |
| [multi-user](../patterns/apps/topics/multi-user.test.tsx)                                                                                                   | Two actors file; independent HTTP concurrency test verifies distinct consecutive numbers and consistent mapping, browser sees both entries.                                        | Live profile authorship and original shared board linkage.                                                                                                                                     |
| [naming](../patterns/apps/topics/naming.test.tsx)                                                                                                           | Consecutive public filings preserve their numbers after subsequent filings and restart.                                                                                            | Standalone/keyless topic behavior, named declaration output, board counter seeding, legacy index/no-expansion and permanent link-address maps.                                                 |
| [render-shape](../patterns/apps/topics/render-shape.test.tsx)                                                                                               | Rendered board title and number.                                                                                                                                                   | Original editor mentionable list and edited state/marker.                                                                                                                                      |
| [state-version](../patterns/apps/topics/state-version.test.tsx)                                                                                             | Local operator plan-upgrade and restart tests exercise a different migration mechanism.                                                                                            | Original lazy authored-state version validation, incomplete migration retention, and upgrade-before-handler behavior.                                                                          |
| [topic](../patterns/apps/topics/topic.test.tsx)                                                                                                             | Edits update local prose links and inverse mentions. [Host test](../runtime/core/server/tests/topics_mentions.py), [browser test](../runtime/row-client/test/topics-mentions.cjs). | Original reference map creation, repointing, and verb-addressed mention retraction.                                                                                                            |
| [topics-rejections](../patterns/apps/topics/topics-rejections.test.tsx)                                                                                     | HTTP/native refuse blank filing and invalid or foreign-author reference writes.                                                                                                    | Original reference-level copied and foreign comment and link checks, invalid stored number seeds, and unnumbered paths.                                                                        |
| [topics](../patterns/apps/topics/topics.test.tsx)                                                                                                           | Empty board, field-backed public title/body filing, number assignment, reference display and blank rejection.                                                                      | Original profile grants and author avatars, structured mention editing, and editor gesture integrity.                                                                                          |
| [view-identity](../patterns/apps/topics/view-identity.test.tsx)                                                                                             | None.                                                                                                                                                                              | Ordered comment stamps, separate view membership/count, admitted reader projection and link stamping through views.                                                                            |
| [browser measurement](../patterns/integration/topics-browser-measurement.test.ts)                                                                           | Native and browser smoke measure/use a synthetic public board.                                                                                                                     | Matched original instrumentation with real profile/authority and private backlink endpoint.                                                                                                    |
| [navigation helpers](../patterns/integration/topics-navigation-helpers.test.ts), [navigation](../patterns/integration/topics-navigation.test.ts)            | Browser follows an older public referenced item and returns to board.                                                                                                              | Original address mappings, navigation bridge, inaccessible backlink placeholders and legacy route reconciliation.                                                                              |

## Adding and retracting web links

The Links panel follows the original Kind, URL, optional Label, Add and Retract
flow. **Web**, **PR**, **Topic** and **Agent session** are available. The host
accepts absolute HTTP and HTTPS URLs up to 2,048 bytes and labels up to 160
bytes. Missing label text displays the URL. The browser rechecks stored URLs
when making links live and opens each accepted link in a separate tab.

An admitted writer can add a link to any topic on the public board, including a
captured topic. The link is a new local fact with the admitted actor and
timestamp. Its issuer can retract it by its stable row ID. A retraction keeps
the source row with a removal timestamp and removes the visible link. Both
changes advance topic activity in the same commit. Captured links retain their
original attribution and text. Read-only viewers can follow safe links.

The keyed detail feed includes the newest 50 local links. The SQLite index seeks
by topic and reads at most 51 entries to detect overflow. The first board
response does not load local links. The
[acceptance check](../runtime/core/server/tests/topics_links.py) verifies
archived content, two writers, a read-only viewer, replay and live browser
convergence without a peer detail refetch. A copied 4,222-topic archive used 317
SQLite VM steps before and after adding 64 links to another topic.

The stopped Topics V5-to-V6 cutover adds the empty issuer relation and its index
without rewriting data. Use the normal
`commonfabric-row-server --upgrade-workload DATABASE topics` command while the
workspace database is stopped. Older revisions retain their existing predecessor
chain. The original uses structured profile or agent attribution, allows an open
set of link kinds, and permits authorized link retraction by reference or newest
matching URL. Local retraction is narrower and uses a local row key. Legacy
grant mapping, retraction by URL and paging earlier local links remain open. The
original pattern explicitly excludes statuses, labels and assignees.

## Editing local topics

The original [detail editor](../patterns/apps/topics/topic.tsx) saves the title
and body from separate session drafts. It also saves the body's structured
mention map with the prose. The local detail gives the filing actor separate
**Rename** and **Edit body** controls, each with Save and Cancel. It holds the
typed draft until Save, retains the original creator and topic number, and keeps
explicit references addressed to the same topic keys. A title change updates
reference labels. A body edit preserves whitespace.

Only the admitted local writer who filed the topic can edit it. The original
authorization uses an active profile and the piece's space grant. Imported
topics have no mapping from archival authorship to local sessions. Their title
and body stay read-only even if their stored issuer matches a session. Real
changes update full-text search and the indexed activity window in the same
commit. The local form edits plain text and does not provide the original
Markdown editor or coupled mention-map rewrite.

The [edit rehearsal](../runtime/core/server/tests/topics_edit.py) covers an
explicit upgrade, refusal, search, link preservation and receipt replay across
restart. The same rehearsal ran against SQLite backup copies of the 4,222-topic
public archive and its restore journal, with archive rows unchanged.

## Title controls and filing drafts

The detail Rename form uses the original registered `cf-input`. The browser
loads the component when the writer opens Rename. The board, the numbered detail
route with Rename closed, and the reader view make no request for the input
module. The field keeps its accessible name and uses the latest authorized title
when it initializes. Once a draft is entered, live detail updates keep it until
Save or Cancel.

The board's native filing fields keep their drafts during same-tab navigation
between the board and a topic. Successful filing clears them. The original
filing title uses `cf-input` and per-session storage. The compiled filing form
and its board-specific search use native inputs, and filing drafts are scoped to
the current tab's mounted board. The original board has no corresponding
board-level search field.

The [Chromium acceptance](../runtime/row-client/test/topics-title.cjs) holds the
component download open across a live title update and exercises rename, Cancel,
Enter, reader convergence, and filing draft restoration. Source lock revision 8
changes presentation only. A database with a persisted Topics cutover uses the
stopped `--upgrade-workload DATABASE topics` command to adopt that presentation.
The rehearsal retained the executable digest and every captured row, local row,
and receipt.

## Prose mentions and backlinks

A local topic links to another topic in the current public board with
`[label][#42]`. The destination is keyed by its canonical number and the label
stays as the author's wording. Bare numbers, unknown targets, and opaque
reference-map keys render as text. Editing or removing the reference updates the
reverse index in the same commit, and duplicate occurrences produce one
backlink. Explicit links remain separate facts. Detail responses show up to 50
prose targets and 50 backlink sources in canonical topic-number order. The body
links up to 100 occurrences, and list titles are abbreviated after 160
characters. Text and metadata beyond those display limits remain in storage.

The original editor offers `#` and `[[` completion, then stores a document-local
opaque key and separate reference map. The compiled board uses explicit numeric
spelling. Archived body text and captured metadata remain intact. The detail
screen joins the captured links and local index over topics this public board
can read. A cold permalink includes authorized detail in its initial response.
Its keyed feed attaches with a content stamp so it does not repeat the detail
when unchanged.

The [mention acceptance](../runtime/core/server/tests/topics_mentions.py) covers
imported topics beyond the first page, two writers, exact retry, index rebuild,
session revocation, and isolation between named boards.
[Chromium](../runtime/row-client/test/topics-mentions.cjs) exercises author
wording, canonical navigation, live backlink removal, and revocation. Original
opaque-key authoring, protected and cross-space references, automatic title
synchronization, and full Markdown editing remain open.

## Board and detail navigation

The [original board](../patterns/apps/topics/main.tsx) opens a topic piece with
`cf-cell-link`. [The original detail](../patterns/apps/topics/topic.tsx) uses
the same link component for topic references and backlinks. The compiled board
uses workspace-local numbered links. A link opens the topic by number on its own
screen, and reloading or opening the link in another tab reads that topic
through the normal session. Unknown or malformed numbers show an error and a
board link. The board and detail each occupy the full content area.

Back navigation in the same tab retains the active board search, bounded window
and last board scroll offset. The submitted query and scroll position are
in-memory and restart when the document reloads or opens in another tab.
Numbered links are relative to the current workspace. They do not resolve
original piece addresses, protected cross-space links or cell references.

The following files in [Topics tools](../patterns/apps/topics/tools/) exercise a
distinct original terminal/CLI system. A local HTTP filing or a Chromium screen
does not cover those tooling contracts.

| Tool files                                             | Unsupported contract or narrow overlap                                                                                                                                              |
| ------------------------------------------------------ | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| browse, browser, canvas, field, prose, screen, widgets | Terminal state, highlighting whole characters, viewport rectangles, wrapping, column layout, whole screen painting, key/hint and status widgets. No terminal adapter was exercised. |
| events, follow, live, sync, watch                      | Watch cursors, comment/event transport, persisted local mirror and follow sync. Local SSE tests cover only current public views and provide no original watcher contract.           |
| labels, mirror                                         | Render-part CFC fit, mirroring data with scoped labels and protected display.                                                                                                       |
| pattern-layout, topics, writes                         | Original CLI board/layout routing, number-to-piece lookup, result/call address and saved write/draft settlement.                                                                    |
| query, similar, text                                   | Original search/mirror result representation, embeddings and semantic similarity, and safe link/text formatting. The local FTS matcher proves indexed public text prefixes only.    |

Local evidence comes from
[HTTP acceptance](../runtime/core/server/tests/http_acceptance.py),
[native workload meaning checks](../runtime/core/workloads/meaning.ts), native
indexed-window tests, the
[Topics stopped-upgrade and restore rehearsal](../runtime/core/server/tests/topics_activity.py),
the
[Topics Chromium archive and comment test](../runtime/core/server/tests/topics_archive_browser.py),
and [browser smoke](../runtime/row-client/test/smoke.cjs).

## Authored presentation

Topics uses the shared template renderer for the board, selected item, thread,
references and link controls. Retained older displays can still load the named
browser adapter. The server's existing Topics discussion, archived mention and
backlink, and Web-link providers supply the authorized values used by the
template. Authored reference choices use the admitted board window. Archived
links page independently through the same item payload.

## Card paging

**Show more…** expands the activity-ordered window by 50. **Show fewer** resets
the window to 50. The SQL read asks for the selected number of indexed cards and
one extra row to decide whether to show another page. The board still uses
descending topic number to break activity ties. Search uses its own result
window.

The preference is durable for the authenticated local actor. Writer and reader
sessions can change their own limit, and two tabs of that actor see the same
window. It changes neither public board revision nor the other actors'
subscriptions. The
[paging rehearsal](../runtime/core/server/tests/topics_paging.py) checks 125
synthetic topics, restart, reset, and two independent Chromium actors. It does
not run the original per-user card instance lifecycle.

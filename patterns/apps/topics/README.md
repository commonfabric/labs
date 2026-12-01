# Topics

A multi-user tracker over **#topic** pieces — durable units of shared attention.
A topic is a title, a **living body document** (durable conclusions get folded
up into the body; the thread holds the deliberation), a flat chronological
comment thread, and typed links out to other core objects (PRs, agent sessions,
other topics — URLs in v0).

The board publishes an **index**: one row per topic carrying a reference to the
topic and the scalars a survey reads (`title`, `shortName`, `createdAt`,
`commentCount`, `lastActivityAt`, `authorKind`, `authorName`). The rows are read
out of the board's collection, so a survey reads no topic.

The board also **numbers its members**, densely from `1` and never reusing a
number, from a counter it holds; a topic is cited as `top/42`.

**A topic publishes the number it stores**, as `shortName`, and one property is
what every place a number shows reads: the topic's header, the board's cards,
the survey rows, and the entries of the mention universe a topic's editor
completes over. So a mention's pill shows the number and `#42` offers the topic
storing it. A topic nobody has numbered publishes none, and every one of those
surfaces reads nothing for it. A number renders as a badge beside its topic's
title rather than in place of it.

Topics reference each other. A reference is a **cell**, not a string: picking a
completion in the body editor stores the destination piece itself, and a link
whose URL names a piece resolves to that piece. Nothing scans prose for pasted
addresses, so a reference survives a rename, a move, and a redirect, and there
is no id to mint or keep in step.

Deliberately absent until reached for: statuses (not even open/closed), labels,
assignees, attachments, nesting. What a topic grows next is part of the
experiment.

This is the first wedge of Common Fabric's internal dogfooding program — the
team's own issue-tracker replacement, built on the platform it tracks. The
project's live design record is the "Build Topics v0" topic itself (bootstrap
lineage: Linear CT-1878, which this pattern exists to absorb).

## Design commitments

- **One principal, explicit actor.** Fabric authenticates every write with the
  identity key that made it. In the short-term agent model, that key belongs to
  the human user; an agent also supplies `agentName` in the same mutation event.
  Topics stores a structured `{ kind: "agent", name }` snapshot so the UI can
  say “Sol (agent)” without pretending the agent has a separate principal.
- **Profile-native browser authorship.** Human-facing controls use the current
  viewer's canonical `#profile` name/avatar and store a `{ kind: "person", … }`
  snapshot. There is no free-text “commenting as” field.
- **Wish-free agent handlers.** CLI streams do not depend on profile wishes.
  Every authored-content verb requires a non-blank `agentName`, and the
  signature is carried in the same event as the content, avoiding shared mutable
  attribution state. `mention` and `unmention` carry no authored content, so
  they take only the referenced piece; Fabric still retains the authenticated
  principal behind the edge. `recordName` carries none either: the number it
  stores is the board's allocation rather than something a caller authored.
- **Mergeable writes everywhere users collide**: comments, links, and topics are
  `push` appends; concurrent writers all land. The body and the title are single
  strings (whole-value conflict semantics), so both edit through an explicit
  Edit→Save flow rather than a live binding — and both saves stamp attribution
  and move the activity clock through the same core the headless verb uses, so a
  browser edit can never leave `bodyUpdatedBy` or `titleUpdatedBy` describing an
  earlier write.
- **Fabric owns history and concurrency.** Topics adds neither an activity-log
  duplicate nor an application-level revision/CAS protocol. If Fabric cannot
  preserve history or safely arbitrate concurrent body writes, this dogfood
  surface should expose the framework gap rather than conceal it mechanically.
- **Stored compatibility is explicit.** Durable records may lack a structured
  author snapshot, so stored author fields remain optional or defaulted. Every
  current authored-content verb writes structured attribution; the public result
  and mutation contracts contain no mutable "current author" state or
  display-name mirrors.
- **Topic state upgrades run in order.** Running a Topic runs an upgrade lift,
  even without a consumer reading its result. The input `topicStateVersion`
  defaults to zero; pending steps run in order, and each records its new version
  after its writes in the same transaction. Every durable mutation uses the same
  upgrade function before writing. Both board creation paths stamp the current
  version. A stored future or invalid version makes the lift inert and durable
  mutations reject; session editor controls remain available.
- **The first upgrade preserves legacy attribution.** It fills missing
  structured names from `createdByName` and comment `authorName`, retaining
  nonblank structured names, kinds, avatars, legacy fields, and comment
  identity. Partially populated author objects retain their other properties;
  absent or explicitly undefined authors receive new objects. Names without a
  known kind receive `kind: "legacy"`. Blank strings and the trimmed placeholder
  `"someone"` supply no attribution. Legacy inputs stay `unknown`; explicit
  reader schemas materialize strings and keep other values opaque and unchanged.
  Every source and destination is read through handles before the first write.
  In the lift, unresolved linked comments or names suspend the step until data
  arrives. Handlers can conflate absence with unresolved data; ambiguous reads
  leave the step incomplete without author writes or a version stamp. Content
  edits can still proceed on version-zero state when their own inputs are
  available. The lift completes genuine absence, while a standalone handler
  needs unambiguous inputs to complete migration. Once complete, later legacy
  writes are outside this pass.

  [State upgrade design](state-upgrades.md) describes the sequence, mutation
  boundary, schema bindings, tests, and rollback limits. Legacy writers must be
  retired before rollout. Source rollback preserves stored data; only code that
  implements the version guard can refuse writes to a newer state version.
- **Each topic stores the number the board calls it by, and the board counts.**
  The board holds one cell, `lastNumber`, the last number it gave out.
  `addTopic` reads it, adds one, writes it back and passes the number into the
  topic it is creating, in the same transaction as the create, so no reader
  observes a topic without its number. Two concurrent creates both read the
  counter, so the second to commit runs again against the first one's write and
  takes the next number; the browser composer allocates the same way. A topic
  publishes what it stores as `shortName`, and reads nothing of its board to
  hold its number, which is what keeps a topic's reads out of its siblings.

  The board keeps a second cell beside it, `topicCount`, which each create adds
  one to in that same transaction and the board publishes as it stands. The
  count is kept by the creates and not derived from the collection because a
  derived value is stored only when a client that runs the board reads it: where
  nothing runs the board between two commands, a reader of a derived count is
  given the count as of the last client that did.

  The board's collection mirrors that field into an indexed integer column,
  `number`, so a topic is found by its number with a query
  (`SELECT member_cf_link FROM topics WHERE number = :n`), and nothing on the
  board reads a map from numbers to topics. The column is declared over the
  `shortName` the topic stores, which stays a string: the header, the editor's
  `#42` completion and `recordName` read it as one, and a second, integer copy
  on the topic would be one more thing to keep equal to it. The column's integer
  affinity stores the decimal string as an integer.

  `naming` is what the board declares about those numbers, so a consumer reads
  the promise rather than assuming one.

  The board still keeps one map, `names: { "42": <topic> }`, for the one reader
  a query cannot serve: a slug bound to it is what makes `top/42` an address,
  and the runtime resolves such an address by reading the map at that key. Each
  create writes its own key and reads none, so the map takes no part in
  numbering and adds nothing two creates conflict on. The board declares the
  map's entries as opaque cells of a topic (`TopicNames`), at its input and
  where it publishes the map, where the shared `NamesMap` declares them
  `unknown`: an opaque cell is a reference its holder reads nothing through, and
  it says what the reference names.
- **The board's topics are an indexed collection.** The board holds no list of
  its topics. `addTopic` adds each topic to an
  [indexed collection](../../../docs/features/indexed-collections.md), which
  mirrors what a listing shows of a topic into a SQLite table named `topics`:
  its title, body, number, creation and activity instants, comment count, and
  who filed it. Every listing is a query over that table, so none of them reads
  a topic: the cards, most recently active first, fifty at first and fifty more
  each time a user presses "Show more…"; and the `topics`, `index` and
  `mentionable` outputs. A `count(*)` query over the table decides whether the
  board shows its empty state and whether there are more cards to show. The
  count the board publishes, and shows in its name, is not that query: it is the
  `topicCount` cell the creates keep, described above.

  Those three outputs are the rows of one query, as the query returns them: the
  statement selects each column under the name its readers use, with the
  fallbacks a row needs (`(untitled topic)` for a display name, the empty string
  for a number not mirrored yet), so nothing is derived from the rows and stored
  a second time. A row carries its topic as a reference, under `topic` and under
  `piece`, the name a mention universe row carries its member by.

  A topic holds the board's handle, so that it can ask which topics mention it,
  and the board publishes the handle as `board` so that a topic can be linked to
  it. Holding the handle does not let a topic, or anything else it is linked
  into, write the board: the collection names a guard that only the board's own
  ways of adding a topic may write, which are `addTopic` and the composer's
  submit.

  What the collection mirrors is state a verb stores, so it follows a topic that
  is not running. That is why a topic publishes `filedBy`, the author as the
  create stored it, beside `createdBy`, which a running topic derives from it: a
  row's `authorKind` and `authorName` are there for a topic that has never run.

  A topic `addTopic` has just created has no fields to mirror until it has been
  set up, which happens after the create's transaction. For that moment its row
  is there with its columns unset, and it sorts last in the listing, where its
  number will put it.
- **`mentionable` is rows read out of the collection.** Every topic on the board
  reads the mention universe, since each child's editor autocompletes over it,
  so whatever `mentionable` holds is multiplied by the board's own size. It
  holds one row per topic: the display name, the title and the number as copies,
  and the topic itself as a reference (`TopicMentionableRow`, which is
  `MentionableRow` of `../../product/collection-naming/mentionable.ts` with the
  reference declared an opaque cell of a topic). A row carries the empty number
  for a topic that has none. A query's result rows are stored as one document
  each, so loading a topic reads one row document for every topic on the board
  through this input: the cost of a topic's load grows with the board.

  The reference is what a picked completion stores, and it is deliberately
  outside the demand a topic declares over the universe: a property that demand
  does not select is invisible to the walks that warm and watch a topic's
  argument, which is what keeps a topic's resume from reaching a sibling through
  its mention universe. The editor reaches it through its own contract, at the
  moment a completion is picked.
- **A card's strings are derived once for the cards shown.** The card list is a
  mapped sub-pattern, and every helper call or conditional in a mapped body,
  such as `snippet(card.body)`, `topicAuthorLabel(card.createdBy)` or a ternary,
  compiles to a computed cell of its own, minted per card, persisted per user
  and watched by every reader. `cardRowsOf` formats the badge, title, snippet
  and caption of every row the card query returns in one computation, and the
  card keeps only the two conditionals it cannot precompute: the badge and the
  snippet line are present or absent.
- **A user is shown the cards a page at a time, and the page is the user's.**
  The card query's `LIMIT` is the user's own count, a `Writable.perUser` that
  starts at `CARD_PAGE` (50). Every card is an instance of the card list's
  mapped sub-pattern, and a browser rendering the list watches each one. Under
  server execution each watched instance is demand, so the server starts every
  card a viewer is shown. While the board holds more topics than the user is
  shown, a "Show more…" button adds another page, and while they are shown more
  than one page a "Show fewer" button returns them to the first.

  The count, the card query's result and each row it returns, the cards
  derived from those rows, and both buttons' checks are the user's: the query
  is asked with `scope: "user"`, and the rest reads the count or the rows. So a
  press grows the list in every session of that user's, open or opened later,
  and grows no other user's list or starts cards for them. The count persists
  until the user presses "Show fewer": until then each later page load of
  theirs, in every tab, shows every page they asked for, and each page beyond
  the first adds up to 50 card instances that the server starts and the browser
  watches on every one of those loads. There is no cap on the count.

  A page load is a new session, so a list stored per session would be queried,
  derived and committed again, cards and all, by every load, and under server
  execution a new session would find no stored instance of it to be served
  from, so its first card would wait for the board to start. Stored per user, a
  new session of a user who has loaded the board before is served what an
  earlier session stored; a user's first load still waits for the board to
  start.

  The user's count, query, cards and button checks are stored under
  `userCardCount`, `userCardQuery`, `userCards`, `userHasMoreCards` and
  `userHasExtraPages`. A board that has run per-session paging also holds that
  paging's documents in its store, each session's instances under names of
  their own, and nothing reads them.
- **An existing board moves to this pattern by being recreated.** Its space is
  exported from a snapshot with `scripts/topics-export.ts`, a board is deployed
  fresh from `main.tsx`, and `scripts/topics-recreate.ts` files every exported
  topic through the new board's `addTopic`, in number order, and then writes the
  export's content into it: title, body, comments, links, creation and activity
  times, authors, and its `mentioned` list and the body's `[Label][key]`
  mentions (`references`), pointed at the recreated topics. A mention that links
  a document which only links onward to a topic is exported with the topic it
  reaches (`redirects` in the export), and recreated as a mention of the topic
  recreated from that one. Such a link names its space, and the export follows
  it only into the space it knows the snapshot is of, so a snapshot whose file
  name is not that space's DID is exported with `--space <did>`. The export
  refuses a snapshot nothing names a space for, and the recreate refuses an
  export that records none. The export's numbers run densely from 1, so each
  topic keeps its number, and the board's counter ends at the highest of them,
  which the recreate confirms, so the next topic filed takes the number after
  it. Each recreated topic is a new piece, wired to the new board by its create,
  so none of the old topics' wiring has to be carried across, and the board's
  collection holds every topic from its create onward. The old board and topics
  are left as they were. The restore tooling (`scripts/topics-rehearsal-lib.ts`)
  relinks `board` on a topic that declares it and leaves it out on one that
  predates it, and retires `boardCrossrefs` and `boardCrossrefIndex` on a topic
  that no longer declares them.

  The board reads its topics from its collection and from nothing else, so a
  board updated in place to this pattern shows none of the topics it held as a
  list.

  Moving the topics in place does not work for all of them: a topic that
  `addTopic` linked straight to the old board's computed `crossrefIndex` refuses
  the new `topic.tsx` ("readonly capability cannot be exposed as an ordinary
  alias"), which was 17 of the team board's 3,281.
- **Authoring: cf-code-editor in the Edit→Save draft flow.** The editor binds
  the session-local `bodyDraft` (never live to the shared string — whole-value
  conflict semantics hold) with `@`-mention autocomplete over `mentionable`, and
  `$references` — the map where a picked completion stores its destination. The
  read view renders the body as markdown.
- **The mention map is staged with the prose, not written through it.** The
  editor writes an entry the instant a mention is inserted and drops one the
  instant its token leaves the document, neither waiting for Save. Both bindings
  therefore address session drafts: `bodyDraft` and `referencesDraft`, seeded
  together by Edit and published together by Save. Pointing `$references` at the
  durable map instead would make Cancel non-transactional in both directions — a
  discarded insertion would leave an edge no token names, and a discarded
  deletion would strip the destination out from under a token the durable body
  still carries. Each `destination` survives the two copies because it is
  declared `unknown`, which is what carries a reference across a whole-value
  read and write instead of expanding the piece behind it.
- **A reference is a cell, and the graph is two relation tables.** The
  collection mirrors what each topic points at into `topics_mentioned`, the
  pieces the `mention` verb stored, and `topics_mentions`, everything the topic
  derives from its prose, its links and that list. Both are indexed on the topic
  referred to, so "which topics mention this one" is a lookup.

  Each topic asks that question of the collection itself, by its own reference
  (`MENTIONED_BY_SQL` in `topic.tsx`), and publishes the answer as
  `referencedBy`: every topic that mentions it, once, never itself, in filing
  order, up to two hundred. A reader that wants more of the graph asks the same
  tables through the board's `board` handle. When the collection fails the
  question, the topic publishes the failure as `referencedByError` beside an
  empty `referencedBy`, and its page shows it under "Referenced by"; a topic
  wired to no board asks nothing and reports no failure.

  `topics_mentioned` follows a `mention` or `unmention` as soon as it commits.
  `topics_mentions` follows the topic's derivation, which runs when something
  reads the topic, so a reference made in the prose or by a link reaches the
  graph once the topic it was made on has been read. A read of `referencedBy`
  made in the instant after a `mention` can still return the earlier answer: the
  collection follows the commit, and the query follows the collection.
- **Agents reference through a verb.** `mention` and `unmention` take the piece
  itself. With prose no longer scanned there is otherwise no headless way to
  make a reference, and `kind: "topic"` links are ordinary links unless their
  URL resolves.
- **The collection is derived, and the board writes nothing into a topic.** The
  tables are a mirror the runtime maintains from the topics, so retracting a
  mention removes the edge and nothing else needs undoing.
- **A topic keeps two summaries of its own records.** `commentCount` and
  `lastActivityAt` are stored on the topic, because the board's collection
  mirrors them without running the topic, and a topic written to by an agent is
  often never run again. The topic's own verbs keep them, in the same write as
  the comment, link, body or title change they summarize, so no writer running
  this module has to run the topic afterwards for the board to be right. A
  writer still on an older topic module does not keep them, so they are reliable
  once every writer runs this one (`state-upgrades.md`, "Rollout and rollback").
  Keeping them costs concurrency on one topic: every such verb reads and writes
  the activity time, so two writes to the same topic at once conflict on it
  where two comment appends alone would merge, and the later one runs again
  against the committed state (the scheduler's stale-basis retry) rather than
  merging. A topic stored before they were kept gets them from the
  `activity-scalars` upgrade step (`state-upgrades.md`), which computes both
  from the topic's own records. That step runs once, so a value it computed from
  incomplete reads would stay wrong: only the lift completes it, reaching each
  array and each stamp through a key, which waits for an unresolved link rather
  than reading it as absent or as its default.
- Verified by `multi-user.test.tsx` (two isolated runtimes, one shared board).

## Headless / agent use

Agents are first-class participants. To survey Topics, read the projected board
`index` as described below. To discover a piece's readable fields and
operations, use `cf piece describe --cell <piece>`; `cf cell get` reads field
values. To choose an operation to call, use
`cf piece verbs --cell <piece> --json`, which carries the deployed pattern
reference and every verb's prose and schemas. Treat that pinned pattern as
authoritative for the contract. Once a verb is chosen, its own page is
`cf piece call --cell <piece> <verb> --help --json`. Discovery and per-verb help
run in separate cold CLI processes; choose the command relevant to the task. The
default verb listing is the contract surface; `--all` additionally shows UI
wrappers and deprecated verbs. Against a deployed board piece:

```bash
# The read options follow the `--` marker, which closes the verb's own
# section; before the verb the CLI exits 2. The projection names BOTH results,
# because one naming only `topic` drops `name` from the envelope.
cf piece call --cell <board> addTopic \
  '{"title":"...","body":"the initial living document","agentName":"Sol"}' \
  -- --schema '{"properties":{"topic":{"$link":true},"name":{"type":"string"}}}'
# -> { "result": { "name": "1", "topic": { "$link": "/of:fid1:..." } } }
cf cell get --cell <board> lastNumber --input
# -> 1
cf cell get --cell <board> topicCount
# -> 1
cf cell get --cell <board> names
# -> { "1": {} }
# An entry is a reference the map holds unread, which reads as `{}`. `@`
# selects the address it holds.
cf cell get --cell <board> names/1 --select @
# -> { "$link": "/of:fid1:..." }
cf cell get --cell <topic> shortName --input
# -> "1"
cf cell get --cell <board> index --step \
  --select topic@,title,shortName,lastActivityAt,commentCount
cf piece call --cell <topic> addComment \
  '{"body":"point-in-time progress update","agentName":"Sol"}'
cf piece call --cell <topic> setBody \
  '{"body":"latest state plus the topic narrative","agentName":"Sol"}'
cf piece call --cell <topic> setTitle \
  '{"title":"a sharper name for the same attention","agentName":"Sol"}'
cf piece call --cell <topic> addLink \
  '{"url":"https://github.com/org/repo/pull/123","kind":"pr","label":"PR #123","agentName":"Sol"}'
cf piece call --cell <topic> mention '{"topic":"/of:fid1:other-topic"}'
cf piece call --cell <topic> unmention '{"topic":"/of:fid1:other-topic"}'
# Store a number on a topic created without one. Idempotent, and refused where
# it disagrees with what the topic stores — so against this flow's topic 1,
# which the create already numbered, its own number is the one accepted.
cf piece call --cell <topic> recordName '{"name":"1"}'
# -> { "result": { "name": "1", "wrote": false } }   already stored
# `wrote: true` comes back only from a topic holding no number yet, such as one
# composed outside a board.
cf piece call --cell <topic> removeLink \
  '{"url":"https://github.com/org/repo/pull/123","agentName":"Sol"}'
```

`addLink` requires `url` and `agentName`; `kind` defaults to `"web"`, and a
blank or omitted `label` defaults to the URL. `setTitle` renames with
attribution: it stamps `titleUpdatedBy`/`titleUpdatedAt` and moves
`lastActivityAt`, so a renamed topic surfaces in the board's most-recent sort.
It lives on the topic's direct interface rather than the shared `TopicPiece`
projection: a holder's required demands are write-once, so a verb added to the
projection every board embeds would refuse those boards' updates. Address the
topic itself and the verb is there.

**A retraction stamps the record; nothing is deleted.** `removeComment` and
`removeLink` write `removedAt` and `removedBy` onto the stored record and leave
it where it is, and `editComment` revises a body while stamping `editedAt` and
leaving `author` and `sentAt` alone. A reader hides a retracted record,
`commentCount` stops counting it, and a retracted link stops resolving into
`mentions` — the reference goes with the link that made it.

`lastActivityAt` is the one reader that does not filter them, and that is the
reason the design stamps rather than deletes: it is the newest stamp across what
the arrays hold, so removing the newest comment outright would move a topic
_backwards_ in the board's most-recent ordering. A stamped record keeps its
`sentAt` in that max, and the retraction's own stamp moves the clock forward.
The verbs keep it the same way: each moves it to its own stamp only when that is
newer.

All three live on the topic's direct interface for the same reason `setTitle`
does. `removeComment` and `editComment` name their target by reference, which is
what the no-minted-id rule prepared for — a caller passes the stored element,
and the UI hands one over from the row it is rendering. `removeLink`
additionally accepts `url`, because a link record is not a piece and carries no
fid for a CLI caller to name; it retracts the most recently added link still
present with that URL, so retracting twice retracts two.

`mention` and `unmention` take a canonical piece reference in the inline JSON
event. The CLI recognizes the declared reference position and turns `/of:...`
into the live piece link; neither verb takes `agentName` or returns a value. Do
not use `-- --topic /of:...`: the schema-derived flag parses its declared object
before reference resolution and rejects a bare address.

**A full-board survey is one bounded read of `index`.** Each row holds a topic's
scalar summaries (`title`, `shortName`, `createdAt`, `commentCount`,
`lastActivityAt`, `authorKind`, `authorName`) and the topic as a reference. The
rows are copies the board's collection holds, so the read expands no topic's
body, thread, or verbs however it is projected.

```bash
cf cell get --cell <board> index --step
```

A row's `topic` is the topic it describes: `--select topic@,title` reads each
topic's address beside its title, and that address is the one to pass as
`--cell` for the topic's own reads and verbs. `topics` holds the same rows.
Targeted headless discovery combines an exact or range `--filter` with a concise
`--select`, then addresses one Topic directly for its body, comments, links, and
verbs:

```bash
cf cell get --cell <board> index --step \
  --select topic@,title,lastActivityAt,commentCount
cf cell get --cell <board> index --step \
  --filter '.lastActivityAt >= <epoch-milliseconds>' \
  --select topic@,title,lastActivityAt,commentCount,authorKind,authorName
cf cell get --cell <board> index --step \
  --filter '.shortName == "42"' --select topic@,title
cf cell get --cell <topic> comments --input \
  --filter '.author.name == "Sol"' \
  --select sentAt,author.kind,author.name,body
cf cell get --cell <topic> links --input \
  --filter '.kind == "pr"' --select kind,url,label,addedAt
```

Filtering happens before projection and preserves list order. The jq-inspired
predicate subset supports paths, JSON literals, comparisons, boolean operators,
and parentheses; it does not provide substring search, regexes, sorting, or an
arbitrary jq pipeline. These transforms execute as a session-scoped computed
pattern expression, so their CFC metadata behavior matches authored
filter/map/lift expressions.

Every agent-authored content mutation carries `agentName`; there is no preceding
“set current name” call. Fabric's operation history retains the authenticated
human principal, while the stored snapshot disambiguates which agent acted.
Reference-only `mention` and `unmention` calls are not content authorship and
carry no agent signature.

**Every content verb returns what it recorded** — `mention` and `unmention` sit
outside the claim: they record an edge, a reference with nothing resolved about
it, and return nothing. `addTopic` returns the topic it created — the piece
itself, reaching the caller as a link the CLI renders as an address, so the
caller addresses the new topic straight from the create instead of filing it and
then searching the board for it. The result is declared through the index's row
schema rather than the full topic: the declared schema bounds the default
readback, and every name a verb's result publishes is permanent, so the create
hands back the survey row plus the write-time facts only the pattern could
resolve (`createdAt`, `createdBy`). `name` rides beside it — the number the
create allocated, as passed into the topic — because reading the created topic's
`shortName` waits for that piece to materialize. `addComment` and `addLink`
return the appended record, `setBody` the persisted body plus the attribution it
wrote, `setTitle` the persisted title plus its attribution; each carries fields
the pattern resolved that a caller cannot compute for itself. Counts are
deliberately not returned: these appends are mergeable ops, so a length observed
inside one handling is not a fact about the resulting list — read `commentCount`
when you want the count.

A returned value reaches the caller through the handling's receipt. A result
carrying a piece (`addTopic`) travels the result-pattern projection path; the
plain records (`addComment`, `addLink`, `setBody`, `setTitle`) project into the
receipt under `plainResultReceipts`, which is on by default
(`docs/development/EXPERIMENTAL_OPTIONS.md`). Setting
`EXPERIMENTAL_PLAIN_RESULT_RECEIPTS=false` restores the discard, and those verbs
then still perform their write and simply report no result.

`addTopic` takes the body at create (optional): a topic born with a body appears
with it atomically — no reader observes a title-only halfway state, and no
follow-up `setBody` is needed to finish filing (the verb contract's atomic-unit
rule, `docs/plans/pattern-verb-contract.md`). Body-at-create is not a body
_update_: `bodyUpdatedBy`/`bodyUpdatedAt` stay unset.

Invalid mutations **throw** instead of silently returning (verb contract rule
4): an empty title, an empty comment body, a blank or non-http(s) link URL, a
blank `agentName` on an authored-content verb, an `addTopic` on a board whose
counter does not hold a count, and a `recordName` naming something outside the
number grammar or disagreeing with the number the topic already stores, all
surface as a failed call — a nonzero CLI exit — never as apparent success. The
UI composer wrappers keep their silent guards: an empty draft is a non-event in
a composer, not a headless mutation.

## From the command line

[`tools/`](tools/README.md) holds `deno task topics`, the team's command-line
client for the board: it keeps a local copy of the board's documents, searches
it, and runs the verbs above through `cf piece call`.

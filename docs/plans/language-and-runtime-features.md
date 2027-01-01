# Language and runtime features that patterns in general need

This plan finishes parts of the compiled row runtime that are specified and not
built, and adds a few small features. Importers, pipelines that react to stored
rows, and agents that use patterns all need them, and so do ordinary patterns.
Larger systems, such as a host for connectors or a queue for model work, are
planned separately once these exist. The research behind this plan is in the
[historical record](../history/plans/runtime-extensions/README.md).

Each step is one pull request or a few. A step that changes the language or a
contract changes its document under
[`docs/specs/compiled-row-runtime/`](../specs/compiled-row-runtime/README.md) in
the same pull request.

## Rules for every step

- Start by reproducing the gap on current `main` with a small test. Some of the
  findings below come from reading code. If a gap is already closed, record that
  here and stop.
- Fix the general case. Do not add a special case for one pattern.
- Use ordinary TypeScript. Where JavaScript has a standard spelling for the
  feature, use it.
- A refusal says what was refused, which limit applied, and what to write
  instead.
- Say what the work costs as data grows, with a count of work or a
  measurement.
- A change to what CFC decides goes through the
  [correspondence procedure](../development/cfc-spec-correspondence.md) first.

## Rules and time

1. [ ] **Record a rule whose query fails.** The operator's log names a rule of
   `once` or `agent` whose query failed, with the cause
   ([VIEW-95](../specs/compiled-row-runtime/07-queries-views-and-rules.md)). A
   commit that changes nothing the query reads usually does not evaluate it
   again. The server still does so after a restart, once a row has expired,
   while an event waits, and where a wish, a response or another instance can
   decide the events. A person who may not read the log learns of the failure
   only where [LABEL-34](../specs/compiled-row-runtime/08-labels-and-policy.md)
   allows, because whether a query reaches a limit can depend on rows that
   person may not read. Anything more waits for the ruling in step 10. A write
   to a collection still evaluates the rules over it for every row. Evaluate
   such a rule from the rows a commit changed instead of reading the whole
   collection.
   _Done when_ a test drives a rule past its limit and reads the record as the
   operator, an unrelated write loads no rows for the rule, and a write to one
   row reads only that row.
2. [x] **Run rules in `cf test`.** The test runner sends the events of `once`
   and starts the runs of `agent`, and `mock` answers a run
   ([LIFE-89](../specs/compiled-row-runtime/13-lifecycle-and-migration.md)).
   _Done when_ a test of a two-step pipeline passes without sending an internal
   event itself, and fails when the `once` call is removed.
3. [ ] **Wake at a time.** VIEW-71 lets a rule carry a schedule. The directory
   stores a due time and wakes the space, but no pattern can write a schedule,
   no rule sets the due time, and the wake fires nothing. An event of `once` can
   depend on `time` (LANG-47), but the end of a period does not send the event.
   Add one time per row, written
   `once(remind, { task }, { at: task.due })`, and a period, written
   `every({ hours: 1 }, check, {})`, of one minute at the least. The key that
   LANG-136 passes as the third argument of `once` moves into the same options.
   A wake works in a space with nothing in memory (STORE-60). It does not need
   the session of the person whose authority the run has, and neither does an
   event that waits for its allowance (VIEW-69). A wake that was missed while
   the server was down fires once. A firing by the clock is an event of the
   rule's principal (VIEW-63). The time and the event stay live, so a run sends
   what the data says at its time. It has the authority of the person who last
   changed the time or the event, checked again when it fires. A change behind a
   reference in the event is not a change of the event, so the documentation for
   authors says how to limit who can change such a field. A repeating run has
   the authority of the person who created the instance. Write these rules into
   the specification first.
   _Done when_ a reminder fires in a parked space and sends the data as it then
   is, a period repeats, a wake missed while the server was down fires once, the
   run has the authority of the last person who changed the time or the event, a
   person who lost access after that change causes no run, and a restart neither
   loses nor repeats one. _Needs_ steps 1 and 2.
4. [ ] **Settle time, stated by the author.** Let `once` and `agent` wait for
   further changes before they run, written `settle: { minutes: 5 }` in the
   options. That extends LANG-136, by which a later change under the same key
   sends nothing, and
   [EFFECT-62](../specs/compiled-row-runtime/10-effects-and-agents.md). The wait
   covers the call and its row, even when the key changes. Changes with
   different label classes are combined separately, so that a private change
   never delays a run that others can see. A run uses the last value of its
   label class, has the authority of the last person who changed it, and carries
   the label of the changes it combines (VIEW-68). A longest wait, ten times the
   settle time by default, keeps constant editing from postponing the run
   without end. Write these rules into the specification first.
   _Done when_ fifty changes within the settle time cause one run with the last
   value, constant editing still causes a run at the longest wait, and a private
   change does not move the time of a run over shared rows. _Needs_ step 3.

## Model calls and lookups

5. [x] **Model calls over rows.** `generateObject` and `generateText` can stand
   inside a `.map` over stored rows, with fields of the row in the prompt
   (EFFECT-28, LANG-150), and the response can be the event of `once`
   (EFFECT-19, LANG-136). One commit enqueues the requests of the rows that lack
   a response, up to the call site's rate, and the next interval sends more
   (EFFECT-29). A request and its response have the label of their row
   (LABEL-119).
   _Done when_ a pattern classifies a list of reviews and stores each response
   with no viewer present, and adding one review causes one call.
6. [ ] **Lookups that do not depend on how the key is written.** In a handler,
   `rows.find((r) => r.id === id)` uses an index however the value is written:
   as `e.id`, a destructured parameter, a field of a stored row, or a reference
   (LANG-126). A call that no index serves produces a notice. Looking a row up
   and then writing it is also how a handler avoids duplicates (LANG-38), so an
   import depends on this step. Two parts are left. Before a handler's lookup,
   the server still loads the list whole when its rows hold a reference, a record
   or an array, or when the same handler reads the list in another way. A view
   reads every row for the same calls, and for a `filter` on a stored reference.
   That costs about 300 units of fuel per row, so a browser reaches its limit of
   1,048,576 at about 3,500 rows.
   _Done when_ each spelling reads only the rows it returns at 20,000 rows, in a
   handler and in a view, and an expression that cannot use an index produces a
   notice.

## Search

7. [ ] **Search with a filter, a map, a union or withheld rows.** `searchText`
   reads an index for the filters and maps of [SEARCH-38 and
   SEARCH-39](../specs/compiled-row-runtime/15-search.md), where a filter
   compares with an input or the viewer. A comparison with the day or with a
   field of a row that the query looked up, a union (SEARCH-42), withheld rows,
   and `nearest` over a filter or a map turn the index off. A search without an
   index holds its input in an array, which the operation library bounds at
   4,096 elements. The store supports unions. The compiler and the evaluator do
   not use them.
   _Done when_ each form that these rules admit, and a `listWithSkip` source
   (SEARCH-13), returns at 100,000 rows the results that the reference evaluator
   defines. Other forms give the notice of SEARCH-40.
8. [ ] **Search across instances of different patterns.** VIEW-77, VIEW-78 and
   VIEW-85 define the relation that holds one row per instance. The engine
   library implements it. The server reads its rows for a page and never writes
   them, so only tests have collections with members. A row names the plan of
   its member, and an update of that member leaves the old plan there.
   _Done when_ all of these hold:
   - A served pattern searches a collection of instances of three patterns, and
     one instance's change updates only its own row.
   - An update of a member's pattern writes the member's row again in the same
     transaction, with the new plan and the values that it supplies (VIEW-77).
   - If the new plan no longer provides the interface, only that member is
     unavailable, with the reason `error` (VIEW-80). The page and the other
     members stay. This replaces the refusal `Incompatible member interface` in
     `load_members`, which refuses the whole page.

   Measure the cost at 10,000 instances. _Needs_ step 7.

## Patterns as tools

9. [ ] **Readable tools.** A verb named `addOrder` is offered to a model as
   `fabric_x_` and hexadecimal digits, and results are keyed by field number. A
   query returns its first 100 rows without saying that more follow, and a
   result over 64 KiB reaches the model without any of its fields. Offer the
   author's own name, which needs
   [TOOL-3](../specs/compiled-row-runtime/27-tool-providers.md) to accept
   capital letters, key fields by name, and let the model ask for the next page.
   A page stays correct when rows are added, removed or moved between two calls.
   The cursor of a read is a row without its order key today, although VIEW-2
   says that it carries the whole key.
   _Done when_ a scripted run reads a list of 500 rows in pages while rows
   change, and calls a camel-case verb.
10. [ ] **The cause of a fault, shown to the pattern's author.**
    [SERVER-37](../specs/compiled-row-runtime/11-server-host.md) withholds it,
    because it may depend on data the author may not read. This step first needs
    a ruling on who may see which part. The name of the failing function and
    limit may be a smaller thing to release than the values involved.
    _Done when_ an author who may read everything the run read gets the function
    and the limit, and any other author gets the uniform fault.

## Reading outside data

Steps 11, 12, 14, 15 and 16 are pure functions from a value to a value. Text and
bytes from outside keep the label they arrived with.

11. [x] **JSON.** `JSON.parse` and `JSON.stringify` convert between text and a
    declared type, on the server and in the browser
    ([LANG-141](../specs/compiled-row-runtime/02-pattern-language.md)). Parsing
    faults on the first value that does not match. `decode` checks one item at a
    time and gives its value, or the reason that it does not match
    ([LANG-142](../specs/compiled-row-runtime/02-pattern-language.md)).
12. [x] **Bytes.** The standard conversions of a `Uint8Array` to and from base64,
    hexadecimal and UTF-8 text, and `sha256`
    ([LANG-143](../specs/compiled-row-runtime/02-pattern-language.md)). A text
    holds 786,432 bytes as base64 and 524,288 as hexadecimal. A field stores
    bytes in its row, and `BlobRef` is the type for a large file.
13. [x] **A response with its status and headers.** An author's `fetch` gives
    the status, the text and the headers of the response, following the standard
    `Response` where it fits. The sink's binding lists the headers it may
    return, and a request chooses among them. `Set-Cookie` and authentication
    headers cannot be listed (EFFECT-75).
    _Done when_ a listed header arrives, and an unlisted one and `Set-Cookie` do
    not.
14. [x] **Dates and time zones.** A pattern has a part of the standard
    `Temporal`
    ([LANG-165 to LANG-168](../specs/compiled-row-runtime/02-pattern-language.md)),
    and `decode<Temporal.Instant>(text)` also reads the dates of mail. The time
    zone data is a snapshot in the operation library. Repeating events are out
    of scope: a library in the pattern language can expand them with this step.
    _Open_ a pattern cannot learn the viewer's time zone. VIEW-33 makes it a
    parameter of a query, but nothing supplies its value. It is a fact about the
    reader, so it needs the reader's label.
15. [x] **HTML to Markdown.** `htmlToMarkdown` converts the visible content of
    an HTML document or fragment
    ([LANG-144](../specs/compiled-row-runtime/02-pattern-language.md)). It drops
    scripts, styles and comments. It does not guess which part of a page is the
    main content. Tools differ in that, so it stays a choice of the author. Only
    a handler can call it.
16. [x] **Parse a mail message.** `parseMail` splits a MIME message into decoded
    headers, addresses, date, text, HTML and attachments, and handles character
    sets and nested parts
    ([LANG-148](../specs/compiled-row-runtime/02-pattern-language.md)). A
    malformed message gives the parts that could be read and a list of problems.
    Only a handler that runs on the server and leaves the tab’s `PerSession`
    state unchanged can call it.

Steps 15 and 16 are built in for now and are meant to move into WebAssembly
modules once patterns can use them. Keep each a function of its arguments, with
no option that exposes how it is implemented, so that a module can replace it
without a change to a pattern. Both read input from strangers. Bound the time
and memory each uses by the size of its input, bound nesting, and test with
generated malformed input. Measure what each adds to the browser build, and
leave it out there if it is large, as search is.

_Done when_, for each pure function, there are test vectors that give the same
result on every target
([T-CORE-11](../specs/compiled-row-runtime/04-core-execution.md)).

## Large responses

25. [ ] **A large response is a stored file.** A response reaches its handler
    as one event. A batch has to hold that event, so no response above about
    9 MiB can be delivered, and a value cannot hold a text above 1,048,576
    UTF-16 code units. EFFECT-50 stores a large response as a file and puts a reference
    in the response row. The HTTP connector lacks four things for it. It keeps
    the whole response in memory, and has to write it to the space's files while
    it arrives. It does not count those bytes against the limit for one file.
    Its response has no form with a `BlobRef` in place of the text. And a
    handler cannot read a stored file in parts, which an import needs for a
    large archive.
    _Done when_ a response of 50 MB arrives as a file that a view offers for
    download and a handler reads in parts, the server's memory does not grow
    with it, and a restart during the transfer leaves no bytes that nothing
    refers to. A response above the limit for one file is refused and leaves
    no bytes either. _Needs_ step 13.

## Cost of naming a collection

17. [ ] **Naming a collection must not change its cost.** The compiler follows
    some uses of a `const` that names a collection. In others, such as a sorted
    window with a `map` after `const open = s.items.filter(...)`, it turns the
    expression into one function over the whole collection. That reads no index,
    and it is refused when its result has more than 4,096 rows. A `map` becomes
    such a function beside any value that the pattern body calculates, even one
    that it does not read, unless its rows come from an index: after a filter
    for one value, or a search. A count, `some` or `every` keeps its query
    there, unless the list is sorted, sliced or reversed: an installed plan has
    no order for such a count, and an upgrade refuses a new order for an output
    that another instance reads (XSPACE-37).
    The function also changes what a reader receives: one array value in place
    of a row per item, which PLAN-102 forbids. The shell, the CLI, the harness
    worker and Loom read that array, so they have to accept rows first. The
    shape of an output then follows from its type alone.
    `runtime/core/compiler/tests/lowering/lists.rs` holds the table of forms.
    _Done when_ each form in the table gives the same plan with and without the
    name, and beside a value that it does not read. _Needs_ steps 1 and 7, which
    change the same files.

## Null

18. [ ] **Null.** LANG-96, LANG-97 and DATA-7 allow a value of type `T | null`
    in a function, a record, an event, an output and a stored field. Most JSON
    from services holds nulls, such as `"closed_at": null`. Filters, joins,
    grouping and distinct values compare as LANG-98 states, and an index serves
    a lookup by such a field in a handler (LANG-126). Three parts are left. The
    keys of the query operators that group rows and remove duplicates do not
    carry `null` yet (CORE-91), so a pattern does this in a function. The filter
    of a view does not use an index for a field that can be `null` or absent,
    which goes with step 17. A text above 512 bytes in a field that can be `null`
    is also stored in its row and in each index, and not once as STORE-76 says.
    _Done when_ a list of issues with an absent, a null and a dated `closed_at`
    decodes, is stored, and is filtered, joined, grouped and made distinct by
    `closed_at` with the three kept apart.

## Failed values

19. [x] **A failed value stays local.** When a derived value of a view throws,
    the whole view becomes unavailable. VIEW-79 and VIEW-80 say that only that
    value and the values computed from it do, with the reason `error`, and that
    an expression can guard it (VIEW-81). A reason is delivered as VIEW-83 says.
    Also, an expression that gives a string in one case and a number in the
    other, as `n > 100 ? "big" : n`, shows an empty text for the number.
    [#10844](https://github.com/commonfabric/labs/pull/10844) fixes this second
    part.
    _Done when_ a page shows every value that does not depend on the failed one,
    a guard shows its own text for the failed value and the value itself
    otherwise, and the same holds for a list whose filter or order throws, which
    stays distinct from an empty list.

## Events of a shared list

20. [x] **Events of a shared list are independent.** Send the `once` event of
    each row of a shared list whatever the results of the other rows are. This
    holds for a callback that reads its own row and single values, and for one
    that also reads a list in a way that is the same for every row
    ([VIEW-110](../specs/compiled-row-runtime/07-queries-views-and-rules.md)), as in
    `s.reviews.map((r) => once(classify, { text: r.text, topics: s.topics.map((t) => t.name).join() }))`.
    What does not depend on the row is computed once, before the rows. An event
    has the label of its row and of that part, and a failure of that part stops
    all events, because all of them depend on it. VIEW-110 lists the rules that
    take all rows together: after a sort, a `slice` or a `flatMap`, and where a
    callback reads the index, the array, another instance, or a list in a way
    that depends on the row.
    _Done when_ each row's event is sent on a first run, after a change of a
    single value, and on a retry, also for a callback that reads another list.
    _Needs_ steps 1 and 2.

## Lists that show what a reader may see

21. [x] **Let a list leave out withheld rows, and document it.** A stored
    collection of type `AllowListingSkip<T>` lets a list leave out the rows that
    a reader may not see, and `listWithSkip(rows)` asks for that (LABEL-40,
    LABEL-91). Without them, one row that a reader may not see can make the
    whole list unavailable to that reader (LABEL-39).
    _Done when_ a compiled list omits those rows on the server and in `cf test`,
    and the documentation for authors says when to use them, why counts
    and totals still need every row, and what the label of each row and of the
    whole list is, with an example that is compiled in continuous integration
    and tested with two members who see different rows. The skills for writing
    patterns point to it.

## Asking a model again

22. [x] **A key for model calls.** A model call replays its stored answer while
    the request and its label class are the same (EFFECT-24, EFFECT-25). An
    author can limit how long an answer stays fresh (EFFECT-27). To ask again on
    demand, as a "Try again" button does, `generateText` and `generateObject`
    accept an optional `key` (EFFECT-86), as in `generateText({ prompt:
    review.text, key: { of: review, attempt: review.attempt } })`, with the
    types of key that `once` takes (LANG-136). A change of the prompt or of the
    key asks again. This
    differs from `once` and `agent`, where a change under the same key sends
    nothing. The key is not sent to the model, and its label joins the request's
    label.
    _Done when_ the same prompt and key replay the stored answer, a changed key
    causes one call, the key does not reach the model service, and in a list
    only the row whose key changed asks again. _Needs_ step 5.

## Statements

23. [x] **Loops in handlers and functions.** A handler, and a function at module
    scope, can repeat with `while`, `do ... while`, a counted
    `for (let i = 0; i < n; i++)` and `for (;;)`. They leave a loop with `break`
    or `return`, and start its next pass with `continue` (LANG-35). What runs
    after a jump depends on the values that decided it (PLAN-76).
    _Done when_ each form gives the result that JavaScript gives, a loop with no
    end refuses its event without changes and makes the query of a view fail
    with `Limit`, a write that everyone may read is refused after a jump that a
    private value decided, and an output of a pattern depends on such a value
    only if it uses the result of the loop.
26. [x] **`switch` on any value, and a `return` in it.** A `switch` can test the
    tag of a tagged union, a literal union, a string, a number or a boolean,
    cases can share statements, and a `return` can stand in a `switch` anywhere
    in a function (LANG-35, LANG-72). A `for` loop can update two variables. A
    function needs a `return` only where its end can be reached and its result
    cannot be `undefined`.
    _Done when_ each form gives the result that JavaScript gives, a missing case
    of a type with a known list of values is an error unless a `default` covers
    it, and a write in or after a `switch` depends on the values that decided it.

## Creating an instance with its first rows

24. [x] **First rows of a new instance.** A handler that creates an instance can
    write out a list for one of its collections, as in `Bakery({ name, reviews:
    [{ text }] })`. These are the first rows of the new instance, and they belong
    to it (DATA-32). Passing the handler's own collection by name lets the new
    instance read it (LANG-59).
    _Done when_ the rows, the instance and the event are one commit, a refused
    event leaves none of them behind, the rows have the labels and the owner
    that a `push` in the same handler gives, a private value refuses the
    creation, and the server, `cf test` and both executors agree. A list that is
    not supported gets an error with its line that says what to write instead.
    An address in a first row does not open as an outside link, which is stricter
    than `push`.

## Order

Steps 1, 2, 5, 7, 9, 11 to 15, 18, 19, 21, 23, 24 and 26 can start at once. Step
3 follows 1 and 2, step 4 follows 3, step 6 follows 5, step 8 follows 7, step 16
follows 12, step 17 follows 1 and 7, step 20 follows 1 and 2, step 22 follows 5,
and step 25 follows 13. Step 10 waits for a ruling. Pull requests #10798 to
#10804 carry out the plan for [live
composition](https://github.com/commonfabric/labs/pull/10794) and change the
compiler's lowering. Check them before editing the same files.

Continuous integration enforces a size limit for the browser module, 1,048,576
gzip bytes (`runtime/core/wasm-size-ceiling.txt`). The owner authorized this
temporary headroom for the planned runtime and performance work before a later
shrink, and CORE-17 does not allow a single change to raise the ceiling on its
own.
Steps 3, 11, 18 and 19 add code that the browser needs, and steps 12 and 14 may.
Every step keeps code that only the server runs out of the browser build,
measures what it adds, and states the size before and after in its pull
request.

## After the cutover

These wait for the [compiled-row cutover](compiled-row-cutover.md) to finish.

- **Daily limits.** Count model calls per day for each pattern instance and for
  each space, separately for each label class (VIEW-69), so that reaching a
  limit does not show one person that another was active. Show the operator a
  total. A single hard total for a space discloses activity, so it is optional
  and off by default. Let an author set a daily limit on `once` and `agent` in
  the same way, where a run over the limit is held and shown.
- **Requests in sub-patterns.** Let a sub-pattern that is used as an element of
  a view make a request of its own. Until then the author makes it in the outer
  pattern and passes the answer in.
- **The label of a row that copies a private field.** For
  `s.tasks.map((t) => ({ v: t.text }))`, the evaluator gives the row the label
  of `text`, and the reference interpreter labels only the field `v`. The
  evaluator is the stricter one. The two have to agree (T-CORE-4).
- **Lists in a mounted pattern.** Let a pattern that is used as an element of a
  view leave out withheld rows of a collection that it receives. Test it on the
  server and in a browser.
- **A reader learns late that a space is back.** An export that needs an
  instance on a third server waits. If the space moves to the server that is
  read, the reader learns of it only with its next request or with a commit in a
  space that it reads, because `source_ready` stops waiting for a space that the
  gate reports elsewhere. Until then every export of that read waits, also one
  that does not need the instance.
- **A reader loses a value for a moment.** A commit in a deeper space wakes the
  stream while its writer still holds that space. The stream then replaces a
  value that a reader on another server already has by `Waiting`. A local
  subscription keeps its previous delivery in this case (`defer` in
  `subscription.rs`), and a stream should too. No client opens such a stream
  yet.
- **A lasting record of omitted rows.** The server prints how many rows a list
  left out, except on a page that it loads without those rows, such as a page
  that waits for a generated answer. An input hold can also end because
  the viewer loses access to a field that the view never uses. Record the
  skips for the whole collection even if the visible window stays the same
  (REPLICA-10). LABEL-84 requires a durable record written with the read and
  readable only by the audience the policy names. The count must stay out of
  ordinary process logs (LABEL-41).
- **Held events after a failed retry.** The server tries an event that the rate
  limit held again after the interval (VIEW-69). If the whole trigger query
  fails in that retry, an event that runs as a person stays held and is never
  sent, also when the query succeeds later. So does an event of `once` that was
  held for a change in another space, where that space is removed before the
  retry. The pattern shows the call as pending. The operator sees "Rule did not
  run for a writer" in the log, and the store's `issue_sources` table keeps a
  row that no entry of `deferred_issue_scans` lists. An event held for a change
  in another space is refused when a retry does not find it, also when only its
  row failed (VIEW-110). Release the event in both cases, as VIEW-110 does for
  one row of a list, change VIEW-110 for the second case, and count the events
  that stay held.
- **Tool calls of a dialog.** An answer to a request reaches an author's code
  only through a view or a rule, so what it causes runs as the creator of the
  instance, or as a person with `PerUser` (VIEW-90). A tool of `llmDialog` that
  is a verb gets an event, and one that is a view is read. Both have to follow
  the same rule once the server runs dialogs. Today only tests run them.

## Not in this plan

- Expanding repeating events, which a library can do after step 14.
- An operation that creates or replaces a row under a chosen key. LANG-37 rules
  it out, and step 6 makes the lookup that replaces it cheap.
- A connector host, OAuth, webhooks, WebAssembly modules, a work queue, and
  running a program as a tool call.

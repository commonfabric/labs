# Language and runtime features that patterns in general need

This plan finishes parts of the compiled row runtime that are specified and not
built, and adds a few small features. Importers, pipelines that react to stored
rows, and agents that use patterns all need them, and so do ordinary patterns.
Larger systems, such as a host for connectors or a queue for model work, are
planned separately once these exist.

Each step is one pull request or a few. A step that changes the language or a
contract changes its document under
[`docs/specs/compiled-row-runtime/`](../specs/compiled-row-runtime/README.md) in
the same pull request.

## Rules for every step

- Start by reproducing the gap on current `main` with a small test. Some of the
  findings below come from reading code or from an earlier build. If a gap is
  already closed, record that here and stop.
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

1. [ ] **Report a rule whose query fails.** When the query behind `once` or
   `agent` runs out of fuel or exceeds a limit, the server skips it and records
   nothing, so the rule stops without a trace. Record the failure with the name
   of the limit, where the person who installed the pattern can see it
   ([VIEW-69 and VIEW-94](../specs/compiled-row-runtime/07-queries-views-and-rules.md)).
   Then evaluate such a rule from the rows a commit changed instead of reading
   the whole collection.
   _Done when_ a test drives a rule past its limit and reads the report, and an
   unrelated write loads no rows for the rule.
2. [ ] **Run rules in `cf test`.** The test runner sends no `once` event and
   starts no `agent` run, so a test sends those events by hand and does not
   check the rule. Fire both, and let `mock` answer an `agent` request.
   _Done when_ a test of a two-step pipeline passes without sending an internal
   event itself, and fails when the `once` call is removed.
3. [ ] **Wake at a time.** VIEW-71 lets a rule carry a schedule, and the plan
   format and the directory have a place for it. There is no way to write one,
   and nothing stores or fires it. Add one time per row, and a period. A wake
   works in a space with nothing in memory (STORE-60). A wake that was missed
   while the server was down fires once.
   _Done when_ a reminder fires in a parked space, and a restart neither loses
   nor repeats it. _Needs_ steps 1 and 2.
4. [ ] **Settle time and a limit, stated by the author.** `once` and `agent`
   take a time to wait for further changes
   ([EFFECT-26](../specs/compiled-row-runtime/10-effects-and-agents.md)) and a
   limit on runs per day (VIEW-69). A run over the limit is held and visible.
   _Done when_ fifty changes within the settle time cause one run with the last
   value. _Needs_ step 3.

## Model calls and lookups

5. [ ] **Model calls over rows.** Accept `generateObject` and `generateText`
   inside `.map`, with fields of stored rows in the prompt, and accept the
   answer as the event of `once`. EFFECT-28 defines the first,
   [LANG-65](../specs/compiled-row-runtime/02-pattern-language.md) the second,
   and EFFECT-19 names a rule as a consumer, which gives the third. One commit
   enqueues the requests of all rows that lack an answer. The answer keeps the
   label of the rows it was made from.
   _Done when_ a pattern classifies a list of reviews and stores each answer
   with no viewer present, and adding one review causes one call.
6. [ ] **Lookups that do not depend on how the key is written.** In a handler,
   `rows.find((r) => r.id === id)` uses an index, and the same call with
   `e.id`, a destructured parameter, a field of a stored row, or a reference
   reads every row. LANG-126 promises a lookup for each. Looking a row up and
   then writing it is also how a handler avoids duplicates (LANG-38), so an
   import depends on this step.
   _Done when_ each spelling reads only the rows it returns at 20,000 rows, and
   an expression that cannot use an index produces a notice.

## Search

7. [ ] **Search with a filter, a map, a union or withheld rows.** Each turns the
   index off today, and a search without an index is refused past 4,096 rows.
   The store supports the parts and unions that [SEARCH-38, SEARCH-39 and
   SEARCH-42](../specs/compiled-row-runtime/15-search.md) need. The compiler and
   the evaluator do not use them.
   _Done when_ each form answers at 100,000 rows, with the same results as
   evaluation without an index on a small collection.
8. [ ] **Search across instances of different patterns.** VIEW-77, VIEW-78 and
   VIEW-85 define the relation that holds one row per instance. The engine
   library implements it, and the server does not use it.
   _Done when_ a served pattern searches a collection of instances of three
   patterns, and one instance's change updates only its own row. Measure the
   cost at 10,000 instances. _Needs_ step 7.

## Patterns as tools

9. [ ] **Readable tools.** A verb named `addOrder` is offered to a model as
   `fabric_x_` and hexadecimal digits, results are keyed by field number, and a
   long result is cut. Offer a readable name that is unique within the target,
   key fields by name, and let the model ask for the next page
   ([tool providers](../specs/compiled-row-runtime/27-tool-providers.md)).
   _Done when_ a scripted run reads a list of 500 rows in pages and calls a
   camel-case verb.
10. [ ] **The cause of a fault, shown to the pattern's author.**
    [SERVER-37](../specs/compiled-row-runtime/11-server-host.md) withholds it,
    because it may depend on data the author may not read. This step first needs
    a ruling on who may see which part. The name of the failing function and
    limit may be a smaller thing to release than the values involved.

## Reading outside data

These are pure functions from a value to a value. Text and bytes from outside
keep the label they arrived with.

11. [ ] **Read a JSON list item by item.** `JSON.parse` into a declared type
    faults on the first value that does not match, so one malformed item refuses
    a whole page. Add a form that returns the items that match, and the position
    and reason of each that does not.
12. [ ] **Bytes.** Accept `Uint8Array` as a value, with the standard
    conversions to and from base64 and hexadecimal, conversion to and from UTF-8
    text, and SHA-256. State the size limit.
13. [ ] **Response headers.** A `fetch` response keeps six headers and drops the
    rest, among them `Link` and `Retry-After`. Let the request name the headers
    it wants. Never return one that carries a credential, such as `Set-Cookie`.
14. [ ] **Dates and time zones.** Parse the common written forms, convert
    between an instant and a local date in a named zone, and compute with local
    days. Consider a subset of the standard `Temporal`. The time zone data is
    pinned, so that every host computes the same result. Repeating events are
    out of scope: a library in the pattern language can expand them with this
    step.
15. [ ] **HTML to Markdown.** One built-in function converts the visible content
    of an HTML document or fragment. It drops scripts, styles and comments. It
    does not guess which part of a page is the main content. Tools differ in
    that, so it stays a choice of the author.
16. [ ] **Parse a mail message.** One built-in function splits a MIME message
    into decoded headers, addresses, date, text, HTML and attachments, and
    handles character sets and nested parts. A malformed message gives the parts
    that could be read and a list of problems. _Needs_ step 12.

Steps 15 and 16 are built in for now and are meant to move into WebAssembly
modules once patterns can use them. Keep each a function of its arguments, with
no option that exposes how it is implemented, so that a module can replace it
without a change to a pattern. Both read input from strangers. Bound the time
and memory each uses by the size of its input, bound nesting, and test with
generated malformed input. Measure what each adds to the browser build, and
leave it out there if it is large, as search is.

_Done when_ each has test vectors that give the same result on every target
([T-CORE-11](../specs/compiled-row-runtime/04-core-execution.md)).

## Found while building

17. [ ] **Naming a collection must not change its cost.** An ordinary `const` in
    the pattern body, such as `const open = s.items.filter(...)`, turns a list
    `map`, a `once`, or a sorted window with a `map` into one function over the
    whole collection. It then reads no index and is refused past 4,096 rows. The
    same expression written in place has neither limit.
    _Done when_ both spellings give the same plan. _Needs_ step 1 and the open
    pull requests named below.

## Order

Steps 1, 2, 5, 9, 11, 12 and 13 can start at once. Step 6 follows step 5,
because both change the same part of the compiler. Steps 7 and 8, and step 14,
can start at any time. Open pull requests for [live
composition](https://github.com/commonfabric/labs/pull/10794) change the
compiler's lowering, so steps 1, 5, 6 and 7 check them before editing the same
files.

## Not in this plan

- Expanding repeating events, which a library can do after step 14.
- An operation that creates or replaces a row under a chosen key. LANG-37 rules
  it out, and step 6 makes the lookup that replaces it cheap.
- A connector host, OAuth, webhooks, WebAssembly modules, a work queue, and
  running a program as a tool call.

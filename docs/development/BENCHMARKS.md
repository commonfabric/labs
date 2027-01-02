# Benchmarks

How the repository's `deno bench` files run in CI, where their results are
charted, and the constraints a bench file must satisfy for that tracking to
work.

## First verify the pattern users open

For Watershed, use the [published shell procedure](watershed-benchmarks.md)
to verify the onboarding links, installed plans, access and binary on the
host. Keep the [recorded measurements](../history/development/performance/2026-12-22-watershed/README.md)
separate by client, data and network.

Before timing a user interaction, follow the user-facing link to its installed
instance. Identify the deployed revision, pattern entry point and plan hash.
Trace the benchmark build to the same source and compare the installed plan
with the build manifest. A fresh instance can have a different lock and plan
hash. Account for that difference before attributing results to the deployment.
If the source or workload cannot be verified, label the measurement as a
synthetic workload and keep it out of user-facing comparisons.

For Watershed Topics, check [the board address](../../tasks/topics/board.ts)
and [the application](../../patterns/apps/topics/ui.tsx) against the
[benchmark fixture](../../runtime/client/scripts/bench-fixtures.ts). Use a
disposable board with a representative distribution of replies, links and
mentions. Check the selected heading and rendered replies when switching from
one open discussion to another. Record network latency separately. The Rust
Topics workload in CI measures engine operations. The
[fidelity board](../../base/pattern-language/topics/main.tsx) exercises a
separate layout, schema and set of controls. Keep its results separate from
the team board's timings.

For a full page load, start at navigation and end after a rendering frame
with a visible, hit-testable discussion in the sidebar. Record when the
key prompt appears, when the file input changes, when the initial snapshot
arrives and when the worker and WebAssembly finish loading. Measure a
fresh browser with automatic sign-in separately from a signed-in reload.
Report server startup and cache state. Count physical WebSockets, logical
session proofs and server description requests separately. Count only
serial exchanges when estimating the effect of network latency. For a
direct link with `first-view`, verify the address in the engine open message
and count client requests before the first pattern snapshot. Separate the
reader and writer counters in `CF_WORK_LOG`. SQLite result rows include
metadata queries, so use `hydration_rows` for collection hydration. Check
the first selection after startup for work moved off the opening path.

The generated Topics boards follow the shape of the team's board, measured on
2026-12-21: the spread of replies, links and mentions per topic, the lengths of
titles, bodies and replies, and how often words repeat. Their text is invented.
[The generator](../../runtime/client/bench/bench-generated-topics.ts) holds the
tables. Averages alone hide the cost of long discussions and of filing. When
you replace a table, rename `generatedShape` so that the new timings are not
compared with timings of the earlier shape. A snapshot may give each reply a
`sentAt` number. Replies are then submitted in that order, which decides what
heads the Activity list. `--topics-sizes 4800` generates a board of about the
team board's size, and `--generated-only` leaves out the snapshot board.

Run a local demo client and wire smoke test with
`deno task bench-row-demos --suite topics --quick --no-record`. For a
comparison, pass the same public export with `--topics-snapshot FILE` and
record the dataset counts. Use `--with-rtt` to include a 50 ms browser run.
`--mbps 15` limits the download rate of the page's socket, so that the size of a
message costs time. Keep loopback, simulated latency and measurements on the deployed
site separate.

## Limits on the work of an action

`deno task work-limits` fails when a main action in Topics, FabriChat, Lunch
Poll or Home does more work than its limit in
[`work-limits.json`](../../runtime/client/bench/work-limits.json). CI runs it
on each pull request that changes the server, the compiler, one of those apps
or the check's own files.

[The script](../../runtime/client/scripts/work-limits.ts) compiles each app
from the checkout, fills it with generated data at two sizes and restarts the
server. Two people then open the app, and the first of them performs each action
once. In Home, one person opens the app twice. The larger poll has 11 members,
of whom two open it. For each action the script counts:

- `rowsRead`, `rowsDecoded` and `steps` (SQLite virtual machine instructions in
  read statements), from the server's `CF_WORK_LOG`. Each is the sum over the
  connection that reads for pages and the connection that writes.
- `transactions` and `syncs`, from the same log. Only the connection that writes
  counts them.
- `messages` and `bytes`: the request, and every message that either open page
  receives because of it.

Rows and steps can exceed their limit by 10%, and bytes by 2%. Transactions and
messages cannot exceed theirs. Syncs can exceed theirs by one for each
transaction in the limit, because SQLite adds a sync to a transaction that
restarts the write-ahead log, and the time of a background checkpoint decides
when that happens
([STORE-26](../specs/compiled-row-runtime/06-store-and-commit.md#the-sequencer)).
So the check does not see a change that adds one sync inside a transaction. A
change that splits a transaction in two fails, because transactions have an exact
limit.

The 10% keeps very small increases from failing a pull request, and it hides
them. An action can grow by up to 10% in total before the check fails, however
many changes add to it, because the limit moves only when someone records it
again. Each new recording allows another 10%. The change that passes the 10%
fails, even when earlier changes caused most of the growth.

The counts do not depend on the speed of the machine, so a debug build gives
the same result as a release build.

When a change needs more work, run `deno task work-limits --update`, commit the
new limits and state the increase in the pull request. When a change needs less
work, the check passes and lists the lower counts. Update the limits then too,
so that the gain is kept. `--app topics` measures one app.

The check does not see these changes:

- Work in the server's memory. The server loads most lists of these apps into
  memory when the first person opens the app, and later filters and sorts them
  there. After that, the database counts come mainly from search, writes and
  the server's own records. A slower filter in an app changes no count unless
  it also changes what is sent.
- The number of requests that the page makes. The check does not open a browser
  and sends one request for each action.
- Work that the server does outside a request, and signing in.
- Time.

## Report the measured boundary

Record the revision, resolved runtime posture, machine and tool versions, fixture
size, and demanded outputs with the result. Report the observed sample count from
benchmark JSON; a requested iteration count is not necessarily the number of
samples the harness collects. Keep warmup and diagnostic invocations distinct
from the samples included in the reported timing statistic.

Name each timer's actual start and end. An explicit timer around an awaited
operation includes call setup and promise resumption that an internal timer may
exclude. Nested phase timers are not an additive decomposition of wall-clock
time. Collect read accounting separately with instrumentation disabled for timing;
stable read counts alone establish neither stable latency nor a speedup.

Use repeated interleaved arms and matched fresh fixtures for comparative latency
claims. For retention claims, warm the runtime and take repeated post-GC samples
that separate surviving state from setup garbage; one cold-runtime heap delta
cannot establish retained memory cost.

## The pipeline

The Benchmarks workflow (`.github/workflows/benchmarks.yml`) runs every four
hours and on manual dispatch. One job takes every timing on one machine, because
the report names one processor and carries one machine calibration. It keeps its
results for 90 days.

- The job runs `deno bench --json` over selected benchmarks in
  `base/collections`, `base/js-values` and `dashboard` on `ubuntu-32-core`. Its
  `bench-results` artifact contains JSON stdout and a copy of stderr.
  The key tile tracks cache hits and deep equality of dense object arrays.
- The job runs the
  [Topics workload](../../runtime/core/workloads/topics/README.md) in release
  mode, and `tasks/add-topics-engine-benchmarks.ts` adds 20 of its timings to the
  same report. They are charted at `/bench` and served by `/bench/runs.json` and
  `/bench/steps.json` under `match=topics%20engine`. Use these charts to see
  movements over weeks. A single run can differ much from the one before it with
  no code change, so they are not a check. The `compiled-row-bench-results`
  artifact contains `topics-figures.jsonl`, which has every timing with its
  rows, pages and syncs. Each run starts with metadata followed by the workload's
  measurements.
- The job times the information-flow check of one commit with the `labels`
  workload of the `gate-a` program, and `tasks/add-label-check-benchmarks.ts`
  adds its three timings to the same report. They are charted at `/bench` and
  served by `/bench/runs.json` and `/bench/steps.json` under
  `match=information-flow%20check`. See
  [How the information-flow check grows](#how-the-information-flow-check-grows).
- The job times compiling, checking and installing a small pattern (Bookmarks)
  and a large one (FabriChat) with `deno task bench-patterns`, and
  `tasks/add-pattern-benchmarks.ts` adds the six timings to the same report. They
  are charted at `/bench` and served by `/bench/runs.json` and
  `/bench/steps.json` under `match=bench-patterns`. "Compile" runs
  `commonfabric-compiler --compile` on local files. "Check" runs `cf check`
  against a local server. "Install" runs `cf save` and then `cf instantiate` in a
  new space. Each time includes the start of the programs, as an author waits for
  it. The server compiles the pattern again for a check and for a save. The
  sources are those of the measured commit, so a timing also rises when the
  pattern grows.
- The job then times the Topics page in Chrome, on a generated board of 4,800
  topics at a 28 ms round trip and 15 Mbit/s, and
  `tasks/add-topics-benchmarks.ts` adds 14 of its timings to the same
  report. They are charted at `/bench` and served by `/bench/runs.json` and
  `/bench/steps.json` under `match=topics%20page`. These times are mostly
  simulated network wait, so read them without the machine calibration. The
  times "in the web page" come from the web shell, as used by one person who has
  already signed in there. Read these for what a person waits for. "Server just
  started" is the first opening of the board on a new server, so it includes the
  server's first read of the board. "Second visit" opens it again in the same
  session. "Unused for 33 seconds" opens it after nobody has used the board for
  that long. If the server unloaded the board in that time, this includes
  loading it again. "Save a comment without a page" is what a program waits for,
  such as the Topics command line: a new connection, the signed comment and the
  server's receipt, with no simulated network. The other times come from the
  test page, which is the demo client. Both pages ask the server for the drawing
  of the first screen. In the test page, "server just started" is the first
  visit to a new server and also includes the first read of the board. "Server
  already running" is a second person's visit, and is the one to compare with a
  deployed server. The times of a save in a page run from the click to the
  comment on that page. In the test page, one or two other people have the same
  topic open, as the name of the time says. No time of a save includes the first
  save on a new server, which also prepares the board for writing. The time with
  two other people also leaves out the first save after the third person
  arrives. The benchmark starts the server anew for each sample. A page goes on
  loading in the background after it has drawn what a person waits for. A time
  in a page ends when that is drawn. The bytes in the benchmark's own record are
  counted until the page's socket has been quiet for a second.

- The job then opens pattern pages in the web shell and presses their controls
  with `deno task bench-pages`, and `tasks/add-page-benchmarks.ts` adds the times
  to the same report under `match=bench-pages`. The next section describes the
  task.

- The job then times FabriChat, Lunch Poll and Home in the web shell with
  `deno task bench-apps`, and `tasks/add-app-benchmarks.ts` adds the times to the
  same report under `match=bench-apps`. "Opening FabriChat, Lunch Poll and Home"
  below describes the task.

- The job then times a new person's first visit with `deno task
  bench-first-visit`, and `tasks/add-first-visit-benchmarks.ts` adds the times to
  the same report under `match=bench-first-visit`. "A person's first visit" below
  describes the task.

- The job times several people writing at once with `deno task bench-writers`, and
  `tasks/add-writer-benchmarks.ts` adds the six times to the same report under
  `match=several%20writers`. "Several people writing at once" below describes the
  task.

- The job times an edit that many people watch with `deno task bench-watchers`,
  and `tasks/add-watcher-benchmarks.ts` adds the four times to the same report
  under `match=many%20watchers`. "An edit that many people watch" below describes
  the task.

The dashboard reads only `bench-results`. The job saves its Rust dependencies in
a build cache for later runs.

## Opening and pressing pattern pages

`deno task bench-pages` shows whether a pattern opens and reacts as fast as a
person expects. It installs each pattern in `runtime/client/bench/pages.json`
from its source on a new local server, signs in through the web shell in Chrome,
opens the page several times and presses the listed controls. The network has no
delay. A `!` in its table marks an opening that takes longer than 300 ms, and a
press whose first change takes longer than 50 ms.

The list holds small pages that measure one thing each, some of the shipped apps,
and the larger patterns in `patterns/showcase/`. Those have big pictures, many
rows and longer code, so they show costs that a small page hides.
Some of them, such as `bar-42`, `cuttings`, `laundry-room` and `shadow-line`,
also show something that follows from the current date, so their bytes can differ
a little between days.

To add a page, add it to the list. `calls` names the exported verbs that fill it
with data before its first opening. A call can repeat (`times`, with `$n` for
its number), run once for each row of an exported list (`rows`, with `$row` for
the row), or be made by each visitor (`"by": "visitors"`). `sources` makes an
instance of a second entry in each of `spaces` new spaces, fills it with `calls`
of its own, and a call of the page with `"rows": "$sources"` gives the page each
address as `$row`. The page `many-spaces` lists 20 counters this way. `setup`
holds steps on the page itself, after its first opening. `presses` holds one
round, which must lead back to where it began. A round can fill in fields. That
is not timed.

- "Shown" is the drawing with nine tenths of the finished page's text. For a
  press, it is the drawing of the first change. A mark that a control is waiting,
  such as `aria-busy`, does not count as a change.
- "Finished" is the drawing of the last change. A press can show one style at
  once and the rest with the server's answer, so compare both.
- "Answer" is the server's first message after the press.
- The line "first" is the first opening after the server started. The browser
  keeps the plans of that opening, and the other openings do not receive them
  again.

`"visitors": 10` repeats the rounds while ten other people have the page open.
Each has a key made for the run and may write to the space. They connect without
a browser, but the server treats the connections as those of browsers and
computes the page for each of them. A visitor holds only the subscription to the
page, not the shell's own ones, and costs the server about as much as an open
tab. The table lists these presses again, with the number of visitors.
"Visitors" is the time from the click until the last visitor received the
change. Compare "server" and "rows" with those of the same press without
visitors: they show what a change costs the server for each open page. The page
`long-list` shows 20 of 2,000 rows. Its press "Count for me" changes only a
number of the person who presses. The server skips the other visitors' pages
when only that person's rows change. Compare this with "Mark 1.3", which
changes a shared row and refreshes each visitor's window.

"Server", "rows" and "read steps" come from the server's `CF_WORK_LOG`.
Read steps count SQLite virtual machine instructions in read statements on
both the reader and writer connections. An index seek that finds no rows
still takes steps. The line of an event covers the time and the store reads
from the start of the request until the
server has computed and queued the change for every subscriber of that space,
not only for the person who pressed. It leaves out the wait for the space's
turn, the sending over the network, the work in other spaces, and calls to
outside services that the event starts. The line of an opening covers the time
that the server takes to open and read other spaces, but not the rows that it
reads there. So the line "first" of `many-spaces` shows the cost of opening 20
spaces in its times only, and `--check`, which compares counts, does not notice
when that cost grows. For a press that changes a source, "server" and "rows" are
those of the source's space. Only "shown" and "finished" include the change of
the page's own view. Rows count only what is read from the store, so a page that
is computed again from rows in memory adds to the time and not to the rows.

`--output` also writes counts that are the same on a slow or busy machine: the
bytes on the socket, rows read, SQLite read steps, transactions and syncs,
and whether the page showed the effect of a press before the answer. Only the
bytes of an opening differ between runs, by about 0.1%, in the message with the
page's first view.
`runtime/client/bench/pages.work.json` holds the accepted counts. `--check` fails
when bytes, rows or recorded `readSteps` grow by more than 10%, when a page or
press needs another transaction or sync, or when a press that did not wait for
the server now does.
For each press, `rows` is the median over all rounds. When `firstRows` is
present, the same 10% limit also applies separately to the row count from
the first round alone. Later presses can reuse rows in memory.
After an intended change, or after a gain, write the new counts with `--accept`
and commit the file. A page without accepted counts also fails the check, which
prints the page's counts.

`--pages FILE` times patterns outside the repository. The accepted counts are
then in `FILE` with `.work.json` in place of `.json`.

## Opening FabriChat, Lunch Poll and Home

`deno task bench-apps` times what people wait for in three shipped apps. It
installs them from this checkout on a new local server, fills them with
generated data, and opens them in Chrome through the web shell. The connection is
that of the Topics page: a 28 ms round trip and 15 Mbit/s.

| App | Data | The timed change |
| --- | --- | --- |
| FabriChat | One room with 1,000 messages from two people | A person sends a message |
| Lunch Poll | 10 voters, 14 restaurants and 140 votes | A person changes a vote |
| Home | 30 space labels | The owner adds a label |

Each app has four times:

- **Open**: from the navigation until the newest data is drawn, on a device that is
  signed in and has not opened the app before. The server is running and has the
  space in memory. Signing in opens Home, so for Home this is a later visit.
- **Reload**: the same, when the page is loaded again on that device.
- **Your own change**: from the click or key press until the page of the person who
  made the change draws it in its final place. FabriChat shows a preview of a
  message earlier, which is not timed.
- **Another person's change**: from the same click until a second page draws it.
  Only its owner can open a Home, so there the second page is another device of the
  owner.

The first round is discarded. The change of a round is taken back before the next
one, except in FabriChat, where the measured messages stay.

The generated messages are invented. Their lengths are not measured from a real
room. When you change the data or a size, change `dataName` in
`runtime/client/scripts/bench-apps.ts` too, so that the new times are not compared
with the earlier ones. `--quick` checks in a short time that the benchmark works.

## A person's first visit

`deno task bench-first-visit` times what a new person waits for. Each visit starts
with an empty browser: no stored identity and no cached files. The visits share one
new local server, and the first visit is discarded, so the server has already
started and has made a Home and a room before. The connection has a 28 ms round
trip and 15 Mbit/s, which also limits the download of the site's files.

| Step | From | Until the page draws |
| --- | --- | --- |
| Open | The navigation to the site | The button "Create New Identity" |
| Home | The click on "Create identity & sign in" | The tabs of the new Home |
| Profile | The click that asks for a profile, and the one that confirms it | What each click leads to: the question, and the field for the name |
| Name | The click on "Save name" | The name in the list of profiles |
| Room | The clicks that prepare and ask for a FabriChat room, and the one that confirms it in a version that asks | What each click leads to, the last being the link to the room |
| Enter | The navigation to the room | The field for a message |

A step with several clicks has the sum of its waits. The time that a person needs
to read and to type is left out. The person clicks "Create New Identity" only when
the rest of the site's files have arrived, because saving the recovery phrase takes
longer than that download.

The page offers a new person no list of rooms. Between "Name" and "Room", the
benchmark installs FabriChat's list of rooms for the person with `cf`, and that is
not timed. The new room uses the pattern of a room that the server already has and
that everyone can open.

"Home" is near the target "First-time Home creation" in
[Targets and measurement](../specs/compiled-row-runtime/01-targets-and-measurement.md),
but it starts at the click and not at the navigation, and it runs on another
machine and connection. Do not compare the two directly.

When a step does something else, change `visitData` in
`runtime/client/scripts/bench-first-visit.ts`, so that the new times are not
compared with the earlier ones.

## Several people writing at once

Waiting in line appears only when several people write. `deno task bench-writers`
times that in the installed apps, on a copy of the server that
`deno task bench-apps` fills.

| Writes | The writers | Times |
| --- | --- | --- |
| 100 votes at once | Ten people vote on ten places in Lunch Poll. | From the first vote, until the last receipt (**saved**) and until another person's page shows all the votes (**seen**). |
| Eight messages at once | Four people send two messages each in a FabriChat room with 1,000 messages. FabriChat accepts a message only from its page, so each person has two pages open. | From the first click, until each page shows its own message (**sent**) and until another person's page shows all eight (**seen**). |
| Steady edits | People change the titles of 20 shared notes at a fixed rate. Each note is open for ten people. | From each edit, until its editor has the receipt (**saved**) and until each other person has received the change (**seen**). |

The pages run in the web shell on the simulated connection of `bench-apps`. The
voters and the editors of notes have no browser and no simulated delay. Their
writes are signed before the clock starts. They connect as a web page does, open
the app's page, and name the page's own handler, as a press on the page does. The
server then sends the change at once. It holds the change of a program's call, which
names an exported verb, until its next delivery, up to 16 ms later.

Each kind of write runs on a server of its own. In the nightly comparison, both
versions therefore start each kind together, and neither times its edits while the
other one still handles votes.

A whole burst is one sample, and the first burst of each kind is discarded. The
server can answer a call with "busy" during a burst. The writer then sends the call
again after the delay that the server asks for, as a web page does, and the delay is
part of the time. The task fails when a write is lost, or when a note's readers do
not receive one change for each edit. The largest load that a server can hold is a
different question, which [`load.py`](../../runtime/core/workloads/load.py)
answers.

When you change the data or a size, change `dataName` in
`runtime/client/scripts/bench-writers.ts` too.

## An edit that many people watch

The server sends each change of a page to everybody who has it open, so one edit
costs more in a busy space. `deno task bench-watchers` shows how much more. One
person changes the title of a Shared Note that 10 or 60 other people have open.
The next edit starts after everybody has received the one before, so no edit
waits in line.

- **Saved**: from the edit until its author has the receipt.
- **Seen**: from the edit until the last of the other people has the change.

There is no browser and no simulated delay. The author and the others connect as
web pages do, and the edit names the page's own handler, as a press does. The
edit is signed before the clock starts. The time that a page needs to draw the
change is not included.

A server lets 64 web pages have one space open at the same time, and refuses the
next one with `not-found`. The person who edits has one of them. `--counts` sets
other numbers of watchers.

On some machines a server is a fifth faster or slower than the next one for as
long as it runs. The nightly comparison therefore starts three servers for each
version in each round and averages their middle times.

When you change the data, change `dataName` in
`runtime/client/scripts/bench-watchers.ts` too.

## How the work of a press grows

`deno task bench-pages` counts at one size of the data. The server test
[`work_of_a_press.rs`](../../runtime/core/server/tests/support/work_of_a_press.rs)
shows whether a press does more work because the page lists more or because more
people have it open. It starts the real server, opens a page on a socket, sends
the same press at two sizes, and divides the difference between the counts by the
number of added items. A press that does not depend on the size has a growth of 0.
The counts are the same on a busy machine, so the comparison is exact. It needs at
least four processors: with fewer, the server computes the pages of several people
in more groups, which changes `writer_rows_read`.

| Page | Presses | Grows with |
| --- | --- | --- |
| Lists cards and shows only their titles, which the page holds itself. Each card is an instance with rows of its own. | Adds 1 to a number of the page (`hit`), adds a plain row (`note`), makes a card (`add`) | The cards, 10 and 100 |
| Lists the same cards and shows a number that each card holds | The three above, and one that adds 1 to the number of one card (`like`) | The cards, 10 and 100 |
| Lists plain rows | Adds 1 to a number of the page (`hit`), adds a row (`add`) | The rows, 10 and 100 |
| Shows a draft beside a list of rows | Types a second character in the draft (`type`) | The rows, 10 and 100 |
| Lists ten plain rows | Adds 1 to a number of the page (`hit`) | The other people who have the page open, 1 and 4 |

The first page shows the work that a press does for cards which its handler does
not read. The second adds the work of showing the page again. `hit` on the page of
plain rows shows that the measurement itself adds nothing.

The counts come from the line that `CF_WORK_LOG` holds for the press:

- `projections`: how often `project_with()` collected the rows of an instance. It
  also grows when those rows were in memory and nothing was read. It does not
  grow with the people who have the page open. The two counts of rows do.
- `rows_read`: the rows that the server read to compute pages.
- `writer_rows_read`, `transactions` and `syncs`: the work of saving the change.
  `writer_rows_read` also grows with the people who have the page open.

For `type`, the server's projection observer also counts `rows_loaded` during
the press, including rows already in memory. The test checks that opening the
page loads the list and that the refresh uses a directory projection.

The test needs no browser. It is part of the server's tests, so it runs on `main`
and in `deno task test-gap`. A pull request runs it only if it changes the test,
or if the test is among those that its lanes choose.

```bash
cd runtime/core
cargo test --locked --workspace --test space_admin_wire work_of_a_press
```

[`work_of_a_press.json`](../../runtime/core/server/tests/support/work_of_a_press.json)
holds the accepted growth. The test fails when a number is higher. When a number
is lower, the test passes and prints that the accepted number can be lowered.
CI does not show what a passing test prints, so run the test locally after a
change that should lower a number. Both messages name the press with its old and
new number. After an intended change, run the test with `CF_ACCEPT_WORK=1`, which
writes the new numbers, and commit the file. A press whose growth is not 0 needs a
`reason` in the file, which says why it grows or what will repair it. A change
that repairs a press lowers its numbers in the same pull request.

## How the information-flow check grows

Every write is checked: may the person read what the handler read, and may the
result be stored where the handler puts it? The answer depends on the labels of
the rows. The `labels` workload of `gate-a`
([source](../../runtime/core/workloads/document_control/harness/labels.rs))
shows how the time of this check grows with the number of different labels.

The workload is a test application, not a shipped one. It is an inbox of 1,000
offers. Only the owner may read an offer, and each offer has evidence of who
sent it. The offers come from 10, 100 or 1,000 senders, so they have as many
different labels. The owner's event counts the open offers and stores the number
for the owner alone. The number of rows is the same at each size, so a
difference between the sizes comes from the labels.

A timing includes the server's work with labels for one event. It opens the
labels of the space, gives each row its label, runs the handler, and checks the
value that the handler writes. The server can open the labels more than once for an
event. The workload does so once. The label records are already in memory, as on
a server that has handled an earlier event of the space. The timing leaves out
reading the rows from the store and writing the result to the disk.

[A run of the workflow](https://github.com/commonfabric/labs/actions/runs/52429945123)
on 2026-12-29 had these lowest times of 300 samples. It measured commit
`b1859d9c88`, in a release build with Rust 1.100.1, on `ubuntu-32-core` with an
Intel Xeon Platinum 8573C:

| Different labels | Lowest time |
| ---------------- | ----------- |
| 10               | 7.9 ms      |
| 100              | 8.3 ms      |
| 1,000            | 11.7 ms     |

The time grows in proportion to the number of labels, by about 4 µs for each
label. Most of the time at each size does not depend on the number of labels.

To run it:

```bash
cd runtime/core
cargo run --release --locked -p commonfabric-core-workloads --example gate-a -- labels
```

## The nightly comparison of the Topics page

The Topics page timing workflow (`.github/workflows/topics-timing.yml`) times
`main` against a baseline commit every night, both on one machine, and writes a
table to the run's summary. `deno task bench-topics-guard` runs the same
comparison locally. It builds both versions, discards one run of each and times
each version twice. It compares each version's lowest time and lowest byte count.
The summary names the machine's processor, because CI machines differ in speed.
Compare the times of two nights only when both name the same processor and the
same number of logical processors.

`runtime/client/bench/topics-timing-baseline.json` names the baseline commit and
the limits: one for time, and a smaller one for the bytes an action moves over
the socket, which hardly vary between runs. Opening and reloading the board have
a wider byte limit, because more than half of their bytes are the compiled app,
which grows with its features. A search has the wider limit too, because it
moves only about 25 kB, and a small addition to each message is a large share of
that. The task repeats a comparison in which an action exceeds either limit, and
fails when the same action exceeds the same limit again. With `--report-only` it
only prints the comparison. A run that is cut off before the repeat ends does
not succeed, but it leaves no finding, even when the first comparison exceeded a
limit.

It then searches for the cause. It builds and times versions between the
baseline and `main`, starting at the last version that passed, and halves the
range each time. The search ends at one commit, or when a version cannot be
timed, or when no time is left for another version, which takes about 25 minutes
on the CI machine. A single commit must be confirmed: the task builds and times
it and the version before it once more. The commit must be slow again, the
version before it must be fast again, and the commit must add at least half of
the slowdown. If the new timings disagree, for example because several small
slowdowns add up, all commits since the baseline remain. If they cannot be taken,
the commit remains, and the finding says that it is not confirmed. A search that
stops earlier leaves the range that it had reached. The run's log gives both
timings. `--finding FILE` receives the slow actions with the commits that
remain.

`--search-minutes` limits the search, and is 190 by default. The two versions that
confirm a commit have time of their own after it, so a search that uses all of
its time can still be confirmed. The time limit of the workflow must cover the
comparison, its repeat, the search and the two versions.

After a gain lands on `main`, move the baseline to that commit, so that a later
slowdown is measured from the faster version. Move it too when the generated
board changes, because the task refuses to compare different boards.

## The nightly comparison of the Topics web page

The page above is the test page, a small client of the benchmark's own. The Topics
web page timing workflow (`.github/workflows/topics-web-timing.yml`) does the same
for the page of the web shell, which is what a person waits for. It times opening
the board on a server that just started, on a second visit and after nobody used
the board for 33 seconds, and opening the largest Topic. Saves are left out of both
comparisons, because their times vary too much between runs.
`deno task bench-topics-guard --web-page` runs it locally. Both comparisons have the
same baseline commit and limits file.

One version takes about 37 minutes, because `bench-row-demos --shell` times the web
page after the test page, whose values this comparison leaves out. The workflow
therefore gives the search 120 minutes, enough for three versions, so that
the two that confirm a commit still fit into the workflow's time limit. A slowdown
of both pages is searched for in the other workflow, which has time for more
versions.

## The nightly comparison of the server

The Server timing workflow (`.github/workflows/server-timing.yml`) does the same
for the server's operations, and `deno task bench-server-guard` runs it locally.
Both checks share `runtime/client/scripts/bench-guard.ts`, so the repeat, the
search for the cause and `--finding` work alike. These parts differ:

- It compares the Topics engine timings that the dashboard charts, and
  operations of the `gate-a` program. Operations that take about a microsecond,
  the one that applies a single handler, and adding a favorite to a Home are left
  out, because copies of one program differ too much in them.
- Each version's programs are built once. Both versions run each program at the
  same moment, four times, so that a change of the machine's speed reaches both.
  The check compares the middle of the four ratios. Between copies of one program
  on the CI machine's type, most timings differed by less than 3%. Computing the
  activity list of 10,000 topics differed by 7.6%, because each run of it took
  either about 21.5 or about 23.3 ms. When one copy started 10 seconds late, the
  largest difference was 3.8%.
- It needs a machine with many cores. On four cores the two versions slow each
  other, and an operation can seem more than 10% slower because the other version
  was doing something else at that moment.
- A search runs each older version beside `main`. One more version takes at most
  about 40 minutes.
- `runtime/client/bench/server-timing-baseline.json` names the baseline commit
  and the limits. Computing the activity list of 10,000 topics and the join of
  2,000 topics, comments and mentions have wider limits, because single runs of
  unchanged code can differ by more than 15% in them. Their smaller sizes have
  the general limit.

The baseline commit runs its own copy of the benchmark. After a change to what an
operation does, move the baseline to a commit that contains the change. A
comparison stops when a version lacks an operation.

## The nightly comparison of compiling patterns

The Pattern timing workflow (`.github/workflows/pattern-timing.yml`) compares
compiling, checking and installing a small and a large pattern, the steps that
`deno task bench-patterns` times. `deno task bench-patterns-guard` runs it
locally. It orders the runs, repeats a failure and searches for the cause as the
comparison of the server does. `runtime/client/bench/pattern-timing-baseline.json`
names its baseline commit and its limit. Its workflow passes `--report-only`, so
a slowdown does not fail it.

Both versions use the patterns of the baseline, so a pattern that grows does not
count as a slower compiler. The `bench-patterns.ts` of this checkout times both.

A change to the pattern language can make `main` refuse the baseline's patterns.
The check finds this out before it times anything. It then takes the oldest later
commit whose patterns `main` can compile, check and install, and uses that commit
as the baseline for the run. The summary gives the compiler's message and the
commit that was used. A slowdown from before that commit no longer shows, so read
the last runs that used the old baseline, and then move the baseline in the file.

When `main` can use the patterns of no commit, nothing is compared. The run then
fails, also with `--report-only`, so that missing timings are noticed. A
replaced baseline does not fail a run.

## The nightly comparison of the apps and a first visit

The Apps timing workflow (`.github/workflows/apps-timing.yml`) compares the times
of `deno task bench-apps`, `deno task bench-first-visit`, `deno task bench-writers`
and `deno task bench-watchers`, and the bytes that each step moves. These are the
bytes of the sockets, and for opening the site in an empty browser those of its
files. A page goes on loading in the background after it has drawn what a person
waits for. The time of a step ends when that is drawn, and its bytes are counted
until the page's socket has been quiet for a second. For the steady load and an edit
that many people watch, the bytes of saving an edit are those of the call and its
answers. The bytes of seeing it are, for the steady load, those of the message that
brings the change to another person, and for the watched edit those of the messages
to all who watch. `deno task bench-apps-guard` runs the comparison locally. It orders
the runs, repeats a failure and searches for the cause as the comparison of the
server does.
`runtime/client/bench/apps-timing-baseline.json` names its baseline commit and its
limits. Its workflow passes `--report-only`, so a slowdown does not fail it.

The `bench-apps.ts`, `bench-first-visit.ts`, `bench-writers.ts` and
`bench-watchers.ts` of this checkout time both versions. Each version runs its own
`cf`, web shell and patterns, so an app that does more work also counts as slower.
The baseline can therefore be older than the benchmark, as long as its pages have
the same controls.

## When the nightly comparison comments on a pull request

A nightly comparison that fails because of a slowdown lists the slow actions in
its run's summary, with the commits that can be the cause. When the search ended
at one commit and confirmed it, the Pull Request Comments workflow also comments
on the pull request that merged as that commit. When several commits are left,
or the commit has no pull request, it comments nowhere.
`tasks/benchmark-comment.ts` writes both texts. A comparison that runs with
`--report-only` searches for no cause, so it gets neither text.

The comment names the version that the run compared with. For the patterns, that is
not the version in the file when the run had to replace it.

A pull request gets one comment for each benchmark. A later run that finds the
same cause edits the comment, and GitHub notifies nobody of an edit. The comment
stays when the slowdown is repaired.

When runs find the same cause on three nights in a row, the workflow posts one
reminder, so that GitHub notifies the author again. Later runs edit the reminder.
A night on which the run passes, or finds no single cause, starts the count again.
The count is per pull request and benchmark, so the slow actions can differ
between nights. A hidden line in the first comment holds it.

If your pull request got such a comment, do one of these:

- **Repair the slowdown** in a new pull request. `deno task bench-topics-guard`,
  with `--web-page` for the web page,
  `deno task bench-server-guard`, `deno task bench-patterns-guard` or
  `deno task bench-apps-guard` runs the same comparison locally. The nightly run
  passes again when the action is within its limit.
- **Accept the cost.** Move the accepted version forward to a commit that contains
  your change, in `topics-timing-baseline.json`, `server-timing-baseline.json`,
  `pattern-timing-baseline.json` or `apps-timing-baseline.json` in
  `runtime/client/bench/`. State the timings before and after in the pull request.
- **Say that it is not the cause**, in a reply. The search names the first version
  that is nearer to the slow one, and the limit is measured from the accepted version. Smaller
  slowdowns that merged earlier can therefore be part of the change.

## Constraints on bench files

**Stdout must stay pure JSON.** The workflow redirects all of stdout to
`results.json`. One stray line printed by any bench file corrupts the
artifact for every benchmark in the run, not just the offending file. A
validation step (`tasks/check-bench-report.ts`) fails the run when stdout
carried no report, a report that will not parse, or anything besides the
report, and when the report is missing what every tile needs of it: the
processor identity, a product measurement, the machine calibration, and each
of the key benchmarks. That last is a set rather than the whole report — a
product benchmark that stopped reporting passes it, and shows up as its own
series ending on the chart — and each of these shows up as a red run in the
Actions tab. What keeps a corrupt artifact off the charts is the dashboard
dropping one it cannot parse, rather than the run's color: a red run's
measurements are charted like any other run's. This applies to
module-scope code as well as bench bodies. Write diagnostics to stderr.
Use stable benchmark names so the dashboard can join runs.
Use `deno task bench-row-demos` for diagnostic fixtures. It loads the demo
client with a test identity. For the shipped shell, use the
[Watershed procedure](watershed-benchmarks.md).
See [the reference machine](compiled-row-reference-machine.md) and
[measurement targets](../specs/compiled-row-runtime/01-targets-and-measurement.md)
before comparing runs.

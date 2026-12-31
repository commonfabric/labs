# Benchmarks for the Rust runtime

This plan says which benchmarks to build, in which order, and how they run. The
switch to the Rust runtime removed 111 benchmark files. The
[catalog](../history/development/performance/2026-12-22-removed-benchmarks.md)
lists them and what exists today.

`deno task work-limits` fails a pull request that makes a main action in one of
four apps do more work. The pages of Topics, FabriChat, Lunch Poll and Home, a
person's first visit and some server operations are timed every night, and the
work of a list of pages is compared every four hours. A test compares how the
work of a press grows in small patterns. Other tests limit what single requests
read, and check that some views of the Topics app use an index.

## Goals

- A change that makes a shipped app do more work fails its pull request, or
  states the increase in the same change.
- A change that makes a page slower is found within a day.
- Anyone can see how each timing moved over the last weeks.
- The timings predict what people experience with the installed apps.

[Targets and measurement](../specs/compiled-row-runtime/01-targets-and-measurement.md)
holds the speed targets and the rules for taking a figure. This plan does not
change them.

## How benchmarks run

There are four ways to run a benchmark. Each answers a different question.

| | Question | Where | When | Result |
| --- | --- | --- | --- | --- |
| Work limits | Does this change make an app do more work? | GitHub-hosted machine | Every pull request that changes the runtime or a measured app | Fails the pull request |
| Nightly comparison | Is `main` slower than the accepted version? | GitHub-hosted machine | Every night | Fails the nightly run |
| Charts | How did each timing move? | GitHub-hosted machine | Every four hours | Charts on the dashboard's `/bench` page |
| Target runs | Do we meet the targets? | The Watershed machine or the reference machine | On request, and before a claim about a target | A record under `docs/history/` |

### Work limits

A timing on a GitHub-hosted machine cannot judge one pull request. The same
operation differed by 79% (middle value) between twelve scheduled runs. The
amount of work did not vary: rows read, rows decoded, database steps and syncs
were equal in all twelve runs for all 52 operations.

So a pull request is judged by work and not by time:

1. A test starts the real server with a shipped app and a fixed, generated data
   set.
2. It performs each measured action once and records the rows read, rows
   decoded, database steps, transactions, syncs, messages and bytes on the
   socket.
3. It compares each number with a limit in a file in the repository. A number
   above its limit fails the test, and the failure names the action, the old
   number and the new one.
4. A change that needs more work raises the limit in the same pull request, so a
   reviewer sees it. A change that needs less work lowers it.

Transactions and messages have exact limits. Rows and steps can exceed theirs by
10%, so that very small increases do not fail a pull request. Bytes have a margin
of 2%, because identifiers and compression change them slightly. Syncs can exceed
their limit by one for each transaction, because SQLite sometimes adds one when
it restarts the write-ahead log. The browser's
WebAssembly module also has its limit in a file
(`runtime/core/wasm-size-ceiling.txt`), but a change does not raise that one to
make itself pass. The owner sets it for planned work together (CORE-17).

Work limits do not see a change that does the same work more slowly. The nightly
comparison does.

A limit at one size does not show whether the work grows with the data. This is
a common cause of a slow press: it does work for each card, row or person
that it has nothing to do with. The check therefore also compares two sizes, and
the accepted number is the work for each added item. A press that has nothing to
do with the items has the number 0.

What exists:

- `deno task work-limits` compares the main actions of the four apps with their
  limits at two sizes, on each pull request that changes the server, the compiler
  or one of those apps. See
  [Limits on the work of an action](../development/BENCHMARKS.md#limits-on-the-work-of-an-action).
- `deno task bench-pages --check` compares bytes, rows, SQLite read steps,
  transactions and syncs of the pages in its list, at one size, on `main`
  every four hours.
- The server test `work_of_a_press` compares how rows, projections, transactions
  and syncs grow with the cards of a page and with the people who have it open.
  It uses small patterns written for it. See
  [How the work of a press grows](../development/BENCHMARKS.md#how-the-work-of-a-press-grows).

What is left:

- That `work_of_a_press` runs on every pull request that changes the server.
- The queries that a request evaluates over rows in memory. The server does not
  count them.
- The drawing in the browser: how many elements a press draws again.
- More actions: opening a page, search, removing a row, and a press on a page that
  shows instances of other spaces.

Counting processor instructions could also judge a pull request, because the
counts stayed within 0.5% on different machines. It is left out at first. Almost
every change moves the count a little, and the nightly comparison already finds
slowdowns of this kind.

### Nightly comparison

One machine runs two versions in turns: current `main`, and an accepted version
that a file in the repository names. The run fails when an action is slower than
the accepted version by more than its limit. After a real gain, a pull request
moves the accepted version forward and states the timings before and after, so
the gain is kept. Several small slowdowns add up against the accepted version
until the run fails.

This is the check chosen for the Topics page, and the item
`topics-bench-real-shape` is building it. This plan extends the same check to
other apps and to the server.

Comparing on one machine removes most of the variation. In a trial on two
GitHub-hosted machines, two copies of one build differed by 0.5% (middle value),
and by at most 6% for operations longer than a microsecond. Separate runs
differed by 79%. The server timings therefore start with a limit of 10%, and
operations near a microsecond are left out. Page timings vary more. Their limits
come from the first nightly runs, which report and do not fail.

Six runs of the server timings took 13 minutes.

The published `cf` program contains the server and the web page. The nightly job
downloads the published programs for both versions and does not build them.
GitHub keeps a published program for 90 days, so the job builds an accepted
version that is older than that.
Benchmarks that are programs of their own are built once a night for both
versions, with a build cache.

### Charts

The dashboard already charts every timing in the `bench-results` report and
keeps 45 days. GitHub keeps each report for 90 days. The scheduled job writes the
page and server timings into that report. Charts need no change to the
dashboard. No new tile is planned.

The old report had 1,098 product timings, which is too many to follow one by one.
The new report adds only timings that an item in this plan names.

Longer history is kept in git: each move of the accepted version records its
timings.

### When a check fails

- **Work limit:** the author sees a failed check on the pull request.
- **Nightly comparison:** CI finds the cause and comments on the pull request that
  caused it. The comparison is a workflow of its own, so a failed run also turns the
  dashboard's `ci` tile red.

After a failed comparison, the workflow does these steps:

1. It repeats the comparison once for the actions that failed. If they pass, the
   run passes and its summary says that it was repeated.
2. It finds the cause. It builds and times versions from between the last
   passing night and tonight, and halves the range each time, until one commit
   is left. A page timing runs a server, a compiler, a browser module and a
   loader for its data, all built from the version that it times. Only `cf` is
   published, and not for every commit. When it cannot narrow the range further,
   for example because the time for the search has run out, the run's summary
   says why and gives the range that remains. When one commit is left, it times
   that commit and the version before it once more. The commit is confirmed when
   the version before it is fast, the commit is slow, and it adds at least half
   of the slowdown. This check has time of its own, which the search cannot use.
   When the new timings disagree, the whole range remains. When they cannot be
   taken, the commit remains and is marked as not confirmed.
3. It comments on the pull request that merged as that commit. The comment names
   the action, the timings before and after, the limit and the run, and says
   what the author can do. When more than one commit is left, or the one commit
   is not confirmed, it comments nowhere, because it can blame an innocent
   author. The run's summary holds the finding in both cases.

A slowdown that lasts for several nights has one comment, which later runs edit.
When runs find the same cause on three nights in a row, that pull request also
gets one reminder. A night that passes, or finds no single cause, starts the
count again. A pull request that slows several actions of one benchmark also has
one comment.

The job that comments does not run the measured programs. It reads their results as
data. It needs no stored key and no access to the private network: the token that
GitHub issues for the run may write to pull requests and nothing else.

An author might not notice a comment on a pull request that has merged. The comment
is the first step, and the red `ci` tile stays until the slowdown is repaired or
accepted.

## What to build

The order puts first what people use most and what nothing measures today.

| | Benchmark | Why it is here | Who uses it | Cost |
| ---: | --- | --- | --- | --- |
| 1 | **Work limits for Topics, FabriChat, Lunch Poll and Home.** Actions: open, the main write, and search where the app has it, at two data sizes. | It catches a slowdown before the merge, which no timing in CI can do. Two sizes show when work grows with the data. | Authors of every runtime or app change | Built: `deno task work-limits`, described in [Benchmarks](../development/BENCHMARKS.md#limits-on-the-work-of-an-action). |
| 2 | **Nightly page timings for FabriChat, Lunch Poll and Home**, beside Topics. Actions: open, reload, the main write as seen by the author and by a second person. | These are the delays people feel. In a run of `bench-row-demos` on a busy laptop on December 15, a chat with 10,000 messages took 741 ms to show the author's own message ([record](../../runtime/core/workloads/demo-timings.jsonl)). The target is one frame. | Everyone; the speed work on these apps | Medium: it reuses the Topics check. About one machine for under an hour a night. |
| 3 | **Nightly server timings.** The Topics engine timings that CI already takes, and single operations from `gate-a`. | They show which part became slower when a page did. CI charts some of the first set today, but no check reads it. | Runtime developers | Small: the programs exist. |
| 4 | **Several people at once.** Ten people cast 100 votes, four people send eight messages, and one fixed steady load on a server. | Waiting in line appears only with several writers. In the same December 15 run, a burst of 100 votes took 5.2 s to reach a second person's page. | Runtime developers; whoever plans server capacity | Built: `deno task bench-writers`, described in [Benchmarks](../development/BENCHMARKS.md#several-people-writing-at-once). The nightly comparison reports its slowdowns and does not fail. |
| 5 | **A person's first visit.** Create a Home, a profile and a first room, from an empty browser. | It is every new person's first impression. The old report had it at 11.4 s for the Home alone. | The onboarding work | Built: `deno task bench-first-visit`, described in [Benchmarks](../development/BENCHMARKS.md#a-persons-first-visit). |
| 6 | **Compile, check and install a pattern.** One small and one large pattern. | Pattern authors and agents wait for this many times a day. Nothing times it. | Pattern authors, agents | Small: it runs `cf` commands. |
| 7 | **Information-flow checks as labels grow.** A commit with 10, 100 and 1,000 different labels. | The check runs on every write. The charts show its time at the three sizes. The nightly server comparison includes them. | Runtime and security developers | Built: the `labels` workload of `gate-a`, described in [Benchmarks](../development/BENCHMARKS.md#how-the-information-flow-check-grows). |
| 8 | **Many watchers of one space.** 10 or 60 people watch while one writes. 100 and 500 are not measured, because a server lets 64 web pages have one space open at the same time. | One busy room was the lowest limit found in the December 15 load test. | Runtime developers; capacity planning | Built: `deno task bench-watchers`, described in [Benchmarks](../development/BENCHMARKS.md#an-edit-that-many-people-watch). |

Build these only when a page timing points to them: the time for an event to
cross from the page to the worker, the time to show a long list, and the file
system mount.

Do not rebuild the 57 files whose subject no longer exists. Keep the mail store
and the lower-bound programs as they are, run on request.

### Rules for each benchmark

- It runs the shipped app that people have installed, and it names the app's
  version. A test application is named as such.
- Its data comes from a generator in the repository, with the shape of real use.
- It simulates the network of the live site where it times a page. The Topics
  check uses a round trip of 28 ms and 15 Mbit/s.
- Before it can fail anything, it must detect a known slowdown and must pass on
  two copies of the same version.
- Its name does not change, because the dashboard joins runs by name.

## Order of work

Each step is one item. Steps on one line can be built at the same time.

1. Let CI comment on the pull request that caused a slowdown. A comment on one of
   our own pull requests proves it.
2. Nightly server timings (3). Compile and install timings (6). The work limits
   (1) of this step are built.
3. Nightly page timings (2), after the Topics check lands. Information-flow
   growth (7) of this step is built.
4. A person's first visit (5), several people at once (4) and many watchers (8) of
   this step are built.

The Topics page stays with `topics-bench-real-shape`.

# Bring the runtime in line with its layers

[Runtime layers](../../development/runtime-layers.md) says which part of the
runtime decides what. The plans in this folder bring the code and the
specifications in line with it. They come from reading the code. Nothing in them
has been measured or run unless a plan says so.

| Plan | What a person notices |
| --- | --- |
| [1. Reasons](01-reasons.md) | "You were signed out" in place of "not allowed by the space's policy". One value that cannot be shown leaves the rest of the page |
| [2. The label of a space, and one label for each write](02-space-label-and-writes.md) | They add an item with a private price to a shared list. Whoever joins or leaves a space gains or loses what it copied elsewhere |
| [3. Arguments and the press](03-arguments-and-press.md) | Private text appears in every component. One press on "Post" publishes what it showed |
| [4. Passing on](04-passing-on.md) | A pinned or quoted message still says who wrote it |
| [5. One event path](05-one-event-path.md) | A button works the same alone, embedded, called, for an agent and in `cf test` |
| [6. Services](06-services.md) | A model call works in every space, and one person's limit stops nobody else |
| [7. Approvals](07-approvals.md) | "Your agent asks", for an act that nobody told it to do, with the control of the pattern that the act belongs to |
| [8. Agents](08-agents.md) | "Invite Ben to Family", said to their agent, is done. The agent can use the page that they are looking at |
| [9. Other spaces and servers](09-other-spaces.md) | One press orders at the bakery and notes it in their own list |
| [10. Membership](10-membership.md) | Any pattern can show "Invite Ben to Family" |
| [11. Settings and source](11-settings-and-source.md) | A pattern behaves the same on every server |
| [12. Embedding](12-embedding.md) | Another pattern's page appears in theirs, wherever it is stored |
| [13. Authors](13-authors.md) | `cf test` tells the author what a second person does not see |
| [14. What leaves the page](14-what-leaves-the-page.md) | Links open, and opening a page tells no other site anything |
| [15. Specification and clean-up](15-specification-and-cleanup.md) | Pages take less work on the server |
| [16. Groups](16-groups.md) | Ben joins Family and can open every space that is open to Family |

## How to use these plans

- A change is one pull request. "3.4" is change 4 of plan 3. Some changes have
  two parts, such as 2.3a and 2.3b.
- Before you start, read the guide, the whole plan, and the row of your change
  below. Sizes are estimates. Many line numbers are older than the last merge of
  `main`, so find each function by its name. Check the facts that a plan marks
  as unverified first.
- Search the open pull requests for the number of your change first, because
  several people work on these plans. Put the number into the title of yours:
  "6.1: ...".
- A fix for a case that a plan covers goes into the change that covers it, and
  not beside it. If the case is missing, add it to the plan.
- `main` reaches the servers of the team within half an hour. A change that
  needs another one lands after it, also if its own tests pass.
- When a change lands, remove it from its plan and from the order below. When a
  plan is empty, archive it as [the documentation guide](../../README.md) says.
- A plan begins with what the owner has decided, and with what it assumes where
  nobody has decided yet. If a decision turns out differently, the plan says
  what changes.

## The first pull requests

In this order: 6.1, 1.5, 4.6, 11.4, 5.1, 12.1, 6.7. Then 12.2,
12.3, 2.1, 3.1 and 3.2. None of them waits for a specification: code that
carries out a ruling lands with a marker ([plan
15](15-specification-and-cleanup.md)).

These give people the most:

| Change | A person notices | Needs first |
| --- | --- | --- |
| 6.1 | `generateText`, `generateObject` and `fetch` work on a server | nothing; then `commonfabric/infra` adds `services` |
| 1.5 | The shopping list opens, and one private price reads "Not shown to you" | nothing |
| 4.6 | Bookmarks open in a private space | nothing |
| 5.1 | Unfolding and filtering work in a list that they may only read | nothing |
| 12.1 | A trusted button in a sub-pattern works. Today it is refused | nothing |
| 12.3 | Parts from other spaces appear, and one that cannot be opened says why | 12.1, 12.2 |
| 6.7 | `agent()` works in every space | 6.1 |
| 9.3a | A long list gets done after the tab was closed | labs#11154, labs#11168 |
| 3.4 | "Post" publishes a private draft with one press | 2.1, 3.2, 12.1; specs#157, specs#158 |
| 2.5 with 3.5 | A private price in a shared list. Private text in menus, forms and charts | 2.3a, 2.5b, 3.1, 3.4, 4.1, 4.2 |
| 8.9 | "Invite Ben to Family", said to an agent, is done. So is "add my note to the shared list" | 3.1, 3.2, 8.2, 10.2 |
| 10.3 | "Invite" and "Remove" are one press, in any pattern | labs#11033, 3.1, 5.4a, 10.1, 10.2 |
| 11.4 | One incomplete entry no longer hides the chat | nothing |

## The order

Changes of one step can run at the same time, except where a line under the
table says otherwise. The column "Specification" names the pull request in
`commonfabric/specs` that states the rule. A is specs#173. B to G are not
written yet. [Plan 15](15-specification-and-cleanup.md) says what each has to
state. Code may land before it merges, with a marker. "(in part)" means that
only a part of the change needs it.

### Step 0: nobody notices these, and they make the rest easier

| Change | What | Needs | Specification | Until a later change |
| --- | --- | --- | --- | --- |
| open PRs | Land [labs#11075](https://github.com/commonfabric/labs/pull/11075), [labs#11033](https://github.com/commonfabric/labs/pull/11033) | review | specs#166 for the first | After labs#11075, an agent with the default profile opens nothing in a private space until its profile names the person |
| 8.5 | A press gives a command: land [labs#11150](https://github.com/commonfabric/labs/pull/11150) | review | specs#169 |  |
| 9.1 | Fifth place and list of failures |  |  |  |
| 9.10 | Delete the unused old protocol |  |  | Check [fact 4](#check-these-when-building) first |
| 15.1 + 11.1 | Text and markers out of date |  |  |  |
| 15.7 | Review rules |  |  |  |
| 5.11 trial | Can `Live` open the store of a test? One day, no merge |  |  | Until 5.11, every change to a write or a role is also made in `workloads/src/pattern_test/execution.rs` |
| 15.2 | The first specs pull requests: specs#172, specs#161, #157, #158, A, #166, B, F |  |  |  |

### Step 1: these need nothing that is missing

| Change | What | Needs | Specification | Until a later change |
| --- | --- | --- | --- | --- |
| 6.1 | Services by name, no grant |  | specs#166 (in part) | All viewers of a call share `maxRequests` until 6.2a. Keep `sinks` readable |
| 1.5 | A withheld field withholds itself |  | specs#161 (in part) | An argument of a click loses its limits until 3.5, as today |
| 4.6 | A typed text keeps its mark through checks, loops and helpers |  | specs#172 (in part) | Topics opens its links with 4.3 |
| 3.1 | Carry provenance |  |  | Pages loaded before it reload |
| 4.1 | `Observed`, `computed`, `passed_on` |  |  |  |
| 2.1 | The atom `Space` |  |  |  |
| 2.5a | The store takes a copy of any size |  |  |  |
| 7.5 | A dialog's approval is evidence |  |  |  |
| 11.2 | Remove what no deployment sets |  |  |  |
| 11.3 | Agents are named as the writer |  |  |  |
| 11.4 | `skip` decides |  | E, only if CFC §8.17.2 does not cover a row without a certificate |  |
| 11.5a | Links and senders without a switch |  |  | Nothing changes on the team's servers, which set both keys |
| 11.6a | No endorsed plans, no reviewed actions |  | specs#158 | `Supplied::proposals` stays until 7.3 |
| 11.11 | A restored value keeps its author |  | D |  |
| 12.2 | The server delivers addresses of parts |  |  | Only sessions with the feature `parts` |
| 13.1 | A stored value has the readers of its place |  | A | Rows stored before keep their labels |
| 12.7a | A sub-pattern that fails loses only its place |  |  |  |
| 13.9 | An export may have fewer readers than its space |  |  | Whoever may not read it loses the whole page until 1.5 |
| 4.7 | One's own words can be edited |  |  | After 13.1, because both edit `state.rs` |
| 14.5 | A link to a page on another server can be pressed |  |  |  |
| 15.8 | Remove the second engine for rules |  |  | Check first that only one test uses it |
| 10.1 | Draw a person, a role, a space | [labs#11033](https://github.com/commonfabric/labs/pull/11033) |  |  |
| 16.1, 16.2 | A label lets nobody into a space; servers read group entries |  | G |  |
| 8.1 | The read limit moves into the clearance | [labs#11075](https://github.com/commonfabric/labs/pull/11075) |  |  |

One after the other, because they edit the same file: `views.rs` and `links.rs`:
1.5, then 12.2. `event.rs`: 6.1, then 11.3. `state.rs`:
1.5, then 4.6, then 13.1.

### Step 2

| Change | What | Needs | Specification | Until a later change |
| --- | --- | --- | --- | --- |
| 5.1 | A role belongs to a write |  |  | A reader's act sends no request until 6.2a. The test of labs#11113 stays green |
| 12.1 | A press names where the control was drawn |  |  |  |
| 1.2 | A page says why it did not open |  |  |  |
| 9.3a | Work that waits in its own space needs no open page | [labs#11154](https://github.com/commonfabric/labs/pull/11154), [labs#11168](https://github.com/commonfabric/labs/pull/11168) |  | A call into another space still ends with the session of an agent until 9.3b |
| 9.12 | Rules that read another instance of their space | [labs#11112](https://github.com/commonfabric/labs/pull/11112) |  |  |
| 1.7 | An undo looks up the version that each row uses | [labs#11040](https://github.com/commonfabric/labs/pull/11040) |  | Built. Rows whose label names the people of an input still refuse an undo, and an event on a branch cannot create an instance |
| 1.1b | The log states `role`, `session` and `unsupported` | a release that reads them, on every deployment |  | An event that is sent again gets `policy` in their place |
| 1.3 | Only the kernel says `label` |  |  | Watch the count of faults in the log |
| 6.2a | The label decides; requests count per person | 6.1 | specs#166 | Removes the field `sinks`, after `commonfabric/infra` has added `services` for every host |
| 6.7 | The agent queue is the outbox | 6.1 |  | Look for stored requests in deployed `HarnessRequests` first |
| 2.2 | Data of a space carries the clause | 2.1, [labs#11075](https://github.com/commonfabric/labs/pull/11075) |  | An agent that read two private spaces cannot add to a shared list until 8.9, or until 2.5 if the list hides rows, as after [labs#11075](https://github.com/commonfabric/labs/pull/11075). Open pages reload |
| 2.5b | A replaced value does not limit the other writes | 13.1 | A | A handler that writes a private `Text` again and a shared field stays refused |
| 3.2 | The kernel's release | 2.1 | specs#157, specs#158 | No caller |
| 4.2 | Values of other instances keep their author | 4.1 | specs#50 (in part) |  |
| 8.2 | Pages for every session | 8.1, 11.3 |  | Its first part alone first: a server with the second part needs the `cf` and the harness of the first |
| 10.2 | One check for an act | 3.1 | B | An agent cannot invite until 8.9, as today. It can leave a space. Pages reload |
| 13.2 | One text for each refusal |  |  | Its first text lands with 3.4, because it names `ReleasedByAction`. The check for a wished collection goes only after 1.6 |
| 11.5b, 11.5c | `commonfabric/infra` removes both keys, then the fields go | 11.5a on every host | | 11.5a is the oldest build to go back to |
| 11.7 | One function decides who reads source | [labs#11075](https://github.com/commonfabric/labs/pull/11075) |  |  |
| 7.1 | Home takes questions | 11.3 |  |  |
| 5.2 | Compare the two implementations | [labs#10959](https://github.com/commonfabric/labs/pull/10959) |  |  |
| 12.7b, 12.7c, 12.7d | A sub-pattern writes a passed field; keeps state of its own; also in computed lists | 12.7a, branch `claude/child-session-state-66b773` |  | A trusted control inside such a part waits for 12.1 |
| 15.3 | Requirements that contradict the guide | 15.1 |  |  |
| 8.11 | Each part of a tool's result has its own label | [labs#11075](https://github.com/commonfabric/labs/pull/11075) |  | Tools that state no parts have one label, as today |
| 8.6 | No setting names who may give a command | 8.5 | specs#169 | Fields that it removes stop a harness from starting, with their names |
| 1.10 | A component says that a value is withheld | 1.5 |  | Until it lands, an input whose value is withheld looks empty, and typing replaces the value |
| 7.7 | A name beside a text comes from the label | 7.1 |  |  |

One after the other, because they edit the same file: `event.rs`: 5.1, 1.3 and
8.2. `protocol/src/interaction.rs`: 12.1, 8.2, 10.2.

### Step 3

| Change | What | Needs | Specification | Until a later change |
| --- | --- | --- | --- | --- |
| 3.4 | Declare and use the release | 3.2, 12.1; tests in another space: 2.2 | specs#157, specs#158 | Convert every composer here: after 3.5 an unconverted one stores posts that others cannot read |
| 12.3 | The page opens parts | 12.1, 12.2 |  | Another server reads "not supported yet" until 12.6 |
| 1.4 | A refused write says why | 1.3 |  |  |
| 1.6 | A withheld list withholds its place | 1.5 | E | Open pages reload (new feature name) |
| 1.11 | Files and the shell say what happened | 1.2 |  |  |
| 2.3a | Membership of any space on one server | 2.2 |  |  |
| 3.11 | A cursor reaches whoever may read it | 3.1, 2.2 |  |  |
| 5.12 | A reader can upload to their own draft | 5.1 |  | Decide the limit for each person first |
| 8.12 | An agent finds what its person has | 8.2 |  |  |
| 5.3 | Events that depend on earlier events | 5.2 |  |  |
| 5.4a | Calls, on the server | 5.3, [labs#10985](https://github.com/commonfabric/labs/pull/10985) |  |  |
| 6.2b | The role follows from where the answer is written | 6.2a, 5.1 | specs#166 |  |
| 6.5 | The harness states services | 6.2a | specs#166 | Whoever runs a harness changes its configuration |
| 8.3 | Evidence decides, not the session | 10.2 | B | `cf space delete` asks "Type yes" for an empty space too |
| 10.5 | `sender` ends | 2.1, 2.2, 5.1, 13.1, 11.5a | B | A space that admits senders stops receiving from strangers until its pattern is updated, and then receives from everybody |
| 8.9 | An agent states what it releases or whom it invites | 3.1, 3.2, 8.2, 8.6, 10.2 | F | From here on, an agent that read something private needs a reason to create, rename or remove something that people see who may not read what it read. A text that a connected agent read can talk it into a release. Each one is recorded with its reason. In a run of `agent()`, one command covers every act of the run until 8.10. A released argument can go wherever the handler sends it, as typed text can |
| 14.3 | The address is shown | 2.1, 2.2, 3.2 | specs#172 | A private value in a Markdown link leaves unseen until this change. Open pages reload |

One after the other, because they edit the same file: `event.rs`: 5.3, 5.4a,
3.4, then 8.9. `views.rs`: 1.6, then 14.3.

### Step 4

| Change | What | Needs | Specification | Until a later change |
| --- | --- | --- | --- | --- |
| 2.4 | Values leave with the clause | 2.3a | A | Open pages reload. Until 3.6, a copy of a private note that a call made closes when its person leaves the space that it came from. Until 3.8, a stored value that a handler passes to another space reads "Not shown to you" there for whoever is not in both |
| 2.5 | A write keeps the label of its value | 2.3a, 2.5a, 2.5b, 1.5, 4.1 | A | **Deploy on the same day as 3.5.** Alone, a click passes a private value of a shared row on without its limit |
| 3.5 | Use provenance; remove rules 1 and 2 | 3.1, 3.4, 4.1, 4.2, 2.5 | A, specs#158 | Alone, one private argument refuses the whole event. Run `bin/cf test patterns/` before and after and compare the labels of written rows |
| 5.4b | Calls and values of the tab | 5.4a, branch `claude/child-session-state-66b773` |  | A tab open before reloads |
| 5.5 | Collaborative text in the directory | 5.2 |  |  |
| 5.6 | Cost of the directory's path | 5.4a, 5.5 |  |  |
| 9.2 | Several calls, calls with writes | 5.4a; signed acts: 10.2 |  | Deliver waiting rows before 9.3b |
| 10.3 | Handlers call the space | 10.1, 10.2, 5.4a; 9.2 for another space | B |  |
| 1.9 | An input, a role and a row opened by its address withhold only themselves | 1.5, 1.6 |  |  |
| 12.4 | Home uses a reference | 12.3 |  |  |
| 13.3 | One word leaves rows out | 13.1, 1.6 | A, E |  |
| 13.8 | The compiler says what it can see | 13.2, 1.5, 1.6 |  | Read the notes of all patterns before it lands |
| 7.2 | The harness asks | 7.1, 3.4, 2.2, 13.1 | specs#158 | Delegations that name `propose` need `ask` and `withdraw` |
| 8.7 | One gate in the harness | [labs#11075](https://github.com/commonfabric/labs/pull/11075), 6.5 | specs#166 | Its last test changes with 2.5, with 8.9 and again with 6.6 |
| 11.8 | Revisions have a label | 11.7, 2.1, 3.1, 8.1, 8.2 | D | A shared space refuses a narrower save with `label` until 11.9 |
| 14.4 | A private map draws no background | 14.3 | specs#172 | No pattern in the repository uses `cf-map` |

One after the other, because they edit the same file: `event.rs`: 5.6, 10.3,
3.5. `calls.rs`: 9.2, 10.3, 2.4, 3.5. `state.rs`: 1.4 before 2.5.

### Step 5

| Change | What | Needs | Specification | Until a later change |
| --- | --- | --- | --- | --- |
| 13.10 | A missing value has no limit of its own | 1.5, 13.1, 2.5 and the conditional expression under "Later" in plan 2 | A | A field stored before with its default shows others "Not shown to you" |
| 4.3 | A person's own copy keeps its author | 4.1, 3.5, 2.5 | specs#50 | A pattern that copies another person's text into a field for one's own words is refused: Lunch Poll, Topics, Lobby, FabriChat declare such fields. Run their tests first |
| 3.6 | Remove the page analysis | 3.5 | specs#158 |  |
| 3.7 | Guest frames | 3.5 |  | In Safari a hostile guest can still look up a host name, until 3.9 |
| 6.6 | The caller limits the result | 6.5, [labs#11075](https://github.com/commonfabric/labs/pull/11075), 2.2, 3.5 | specs#166 | Removes the rule of labs#11075. Whoever runs a harness changes `profiles.json` |
| 5.7 | Remove the queue's implementation | 5.2 to 5.6 with 5.4b, within 10% |  | Before it, every integration test of a page with the setting of 5.2 |
| 9.3b | Calls that no open page makes | 9.2, 9.3a |  |  |
| 9.4 | References and vectors as arguments | 9.2 |  |  |
| 2.6 | An author can name the readers of another space | 2.4, 2.5 |  |  |
| 13.11 | A handler leaves rows out too | 13.3 | E | Decide first which label the handler's writes have |
| 11.9 | Drafts and "Update for Family" | 11.8, 3.4, 8.9 | D | An agent that states no limit needs a press or a statement in a shared space from here on |
| 13.5 | `cf test` looks as a second person | 13.2, 1.5, 1.6, 5.1 | E | Read the notes of all patterns before it lands |
| 13.7 | The documents | 13.1, 13.3, 13.8 | A |  |
| 12.5 | Remove the evaluation of parts in a page | 12.4, measurements |  | Not beside 5.9. Older sessions get `update-required` |

One after the other, because they edit the same file: `calls.rs`: 3.6, 9.3b,
9.4.

### Step 6

| Change | What | Needs | Specification | Until a later change |
| --- | --- | --- | --- | --- |
| 3.8 | A release through a call | 3.4, 3.6, 5.4a | specs#158 |  |
| 9.5 | Files | 9.2, 3.8 | specs#158 |  |
| 5.8 | One function for the inputs | 5.7, [labs#11056](https://github.com/commonfabric/labs/pull/11056) |  |  |
| 5.9 | Parts of pages, files and branches | 5.8 |  | Not beside 12.5 |
| 7.3 | Remove the proposals pattern | 7.2 | specs#158 | Drop the proposals in existing Homes; none ever ran |
| 7.4 | Remove the rest of the recognition | 7.3, 6.7 | specs#158 |  |
| 11.6b | Remove `Surface` and the endorsements | 7.3 | specs#158 |  |
| 8.4 | A browser that belongs to an agent | 8.2, 3.5, [labs#10917](https://github.com/commonfabric/labs/pull/10917) |  |  |
| 8.8 | Standing instructions | 8.6, 8.7, 7.2 | specs#169 |  |
| 8.10 | `agent()` checks that the words ask for the act | 8.6, 8.7, 8.9, 7.2 | F | Measure how often it asks without need |
| 3.9 | No lookup of a host name in WebKit | 3.7 |  | Try to get around it from a guest before it lands |
| 11.10 | Adding people, publishing, following | 11.9, 10.2 | D, B | An invitation that would show a narrower revision is refused unless the control names it. [Plan 11](11-settings-and-source.md#proposal-no-check-at-an-invitation) proposes to drop this |
| 10.4 | The sidebar shows Home | 10.3, 9.2, 12.1, 12.3 | B | Deploy it when no Home records an unfinished join or leave |
| 15.6 | The repeated check becomes a test | 1.5, measurement |  | Afterwards the server no longer catches a mistake in choosing rows |
| 4.4, 4.5 | One read; close the old way | 4.2, 4.3 | specs#50 | No refusal and no leak depends on them |

### Step 7: other servers, and what follows the rest

| Change | What | Needs | Specification | Until a later change |
| --- | --- | --- | --- | --- |
| 9.6 + 2.3b | The statement and the decision; membership on another server | 2.1, 2.2, 2.3a, 2.4; the router changes first | C | All servers need it before a client does. Pages reload |
| 9.7 | Calls to another server | 9.2, 9.6 | C |  |
| 9.8 | Complete reads | 9.6, 1.6, 5.7, 5.8, [labs#11186](https://github.com/commonfabric/labs/pull/11186) | C |  |
| 9.9 | Rules that read another server | 9.8, [labs#11112](https://github.com/commonfabric/labs/pull/11112) | C |  |
| 9.11 | A handler creates a space | 9.2, 10.3 | B |  |
| 12.6 | Parts on another server | 12.3, 9.6 | C | `connect-src` opens. Check that no route relies on a cookie |
| 7.6 | Default roots are data | all of plan 7 |  |  |
| 16.3 to 16.9 | Groups. [Plan 16](16-groups.md) says what each needs. 16.3 can start after 2.3a, and 16.4 after 2.4 and 10.3 | 2.3a, 2.4, 10.3, then 2.5 and 9.6 | G | Until 16.5, somebody who gets in through a group can only read |

### Later

| Change | Needed when |
| --- | --- |
| 1.8 A branch with a version that the server cannot read | A new server no longer reads a stored plan |
| 3.10 A sudden change does not take over a press | Before patterns of people outside of the team are pressed, or somebody confirms a value that changed under the pointer |
| 5.10 The front page is an instance | No older server has to open a space any more. It rewrites the record of every Home |
| 5.11 `cf test` uses the server | The trial of step 0 succeeds, and `cf test patterns/` takes at most 20% longer |
| 6.3 An answer survives an update | A person reports a summary that an update lost |
| Plan 2: a conditional expression under a private condition | A real pattern meets the refusal |
| Plan 6: `ServiceHandling<"contracted">` | A person wants "only services that store nothing" |
| Plan 8: words that the server can check | Somebody other than the team connects an agent, or a text talks one into a release |
| Plan 8: the person decides what is enough | A person wants to be asked more or less often |
| Plan 9: a list of uses | A person asks what happened with their sign-in |
| Plan 9: servers that do not know each other | A person follows a link to such a server |
| Plan 12: first parts sent with the page | The measurement of 12.3 shows the second round trip |
| 10.6 An answer to an offer | Somebody who sent an offer wants to hear that it was declined. After 3.8 |
| 13.4 A total over the rows that each person can read | CFC §8.17.1 is ruled |
| Plan 13: an atom for a role in an instance | A new baker has to read old reviews |
| Plan 14: the map background as a service | A pattern in use shows a map that not everyone may read |
| 15.4 Citations of module 08 | It never blocks code |

If there is too little time, 4.4, 4.5, 7.6, 8.8 and 15.6 can wait longest. No
refusal and no leak depends on them.

## Open questions

The owner has decided the large questions, and each plan names the decision that
it follows. Nobody has decided these. The plans assume the first answer.

| Question | Assumed | Otherwise | Plan |
| --- | --- | --- | --- |
| A field names an action, and an agent has a command for it | The command is enough, unless the author asks for a press by name | Such a field always needs a press | 8 |
| What the server believes about a connected agent | Its statement of the person's words or of a reason | Only words that the person's own program signed | 8 |
| How `agent()` knows that the words ask for the act | A second, small model call compares them, and Home asks if it is unclear | Any command of the run covers every act of the run | 8 |
| A person's own agent runs in the mode `observe` and sends out what only somebody else may release | The harness records it, and it goes out | This case is refused in that mode too | 8 |
| How long a server may act for a person who signed in there | 30 days after they last opened a page. Then rules that read another server stop until they sign in | No end at the server that holds their Home, until they end it there. A rule then also reaches a space that is new to it | 9 |
| The order of an own write and a call to another space | The own write commits first. A refusal over there does not take it back | They wait for each other | 9 |
| Something is computed from a certified text of a stored row | The result is not certified, because the existence of the row has no certificate | Existence adds readers only, and the result stays certified if all its values are | 4 |
| Somebody is invited to a space with a pattern whose source they may not read | The ruling of 2026-12-22: the invitation is refused unless the same press releases the source | Proposed: they get in, and see "Not shown to you" in the place of that pattern. Ask before 11.8 | 11 |
| Deleting a row that has a field for a trusted action (`TrustedActionWrite`) | It needs the press that the field declares, as today, and the compiler says so (13.2) | Deleting is an ordinary write | 13 |
| The browser session of an agent (`runtime/agent-browsing/`) has rules of its own for labels and consent, from a design that the owner accepted on 2026-12-21, before the guide | They stay until 8.7 and 8.8 have landed | They go with 8.7, and the kernel and standing instructions decide | 8 |
| A link shows in a private page which of many it is | Following it may tell the site | The page asks first | 14 |

## Check these when building

The plans rely on these, and nobody has verified them:

1. 5.1: that each write of a called verb passes the loop with `needed_role` in
   `receive_call` too. Otherwise a reader writes shared rows through a call.
2. 2.2: how labs#11075 decides that everything in a conversation fits the target
   space, and whether that test can ask the kernel's function. Also each use of
   `LabelDictionary::public()`: one that still means "the space" opens a value
   to everyone when it leaves.
3. Plan 2: what the update gate does today when an update removes the space from
   the declared label of a field. No change builds the rule that the plan
   states.
4. 9.10: that nothing drops the mark `cf:direct-event` of a value from another
   server. Reading the code finds no way from `cf-peer/1` to `exec/src/remote/`,
   and its codec (`protocol/src/payload/evidence.rs`) keeps the mark. Test it
   with two servers.
5. 12.1: whether an event for a handler of a sub-pattern passes the comparison
   of plans in `event.rs`.
6. 6.1, 6.5, 6.6 and 8.6: which entries the servers of the team have under
   `sinks`, and that a harness there still starts.
7. 10.5: which deployed spaces have an entry `everyone: sender` or a named
   sender. Their patterns have to declare the verb `"anyone"` first, or they
   stop receiving. Afterwards they receive from everybody.
8. 3.5: provenance adds about 40 bytes for each clause of each argument. It has
   to stay below the limit of an event.
9. 4.2: `same_visibility` and other comparisons of whole labels fail when one
   side gains an author.

---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "How the Rust harness offered verbs and views as tools on 2026-12-22, and what code as a tool call needed."
---

# The agent harness, tools and CFC, and tool calls written as code

Research on 2026-12-22. Paths are in the labs worktree (HEAD c0eef4fdc2) unless
they start with `cfs:`, which is the CFS `row-runtime` worktree (HEAD
3171f5f593). "Spec" means a clause; "code" means I read the file. Measurements
are marked.

## Conclusion

1. **The Rust harness is finished against its own spec, and CFS uses little of
   it.** CFS's request worker offers two tools, `fabric_describe` and
   `fabric_read`. No pattern verb is offered to a model as a tool of its own in
   CFS today. Models reach them, if at all, through CFS commands.
2. **The harness labels a whole conversation. The engine labels each value.**
   After one confidential read, everything the model writes in that session is
   confidential. Sub-runs and result schemas do not lower it. For Fabric writes
   the floor is coarser still: the session's ceiling, whatever was read.
3. **This is the main reason to let models write programs.** A program run by
   the engine keeps values apart. The model sees the values its ceiling admits
   and holds references to the others.
4. **No new dialect is needed.** I ran a separate small pattern that takes
   another instance by reference, joins two of its lists and asks a model for
   drafts. It compiled and ran with an existing `cf` binary in 40 to 50 ms,
   process start included. The missing parts are a way to run a plan without
   installing it, results returned as references, and list reads through an
   instance reference.
5. **CFC in the engine already decides reading, release, integrity and
   confirmation.** It does not decide whether an act follows from the person's
   words, what a standing want authorizes, which reads support a citation, or
   how much may be spent. CFS's stances, authority records, read receipts and
   admission are about those four, so they move but do not disappear.
6. **A waiting harness run is not asleep.** It keeps memory, one of eight worker
   places and a lease that is renewed by durable events. Long waits should be
   rows and rules, with a new run when the answer arrives.

## 1. State of the build

`docs/plans/compiled-row-runtime/harness-lane.md` has been archived to
`docs/history/plans/compiled-row-runtime/harness-lane.md`. Packages H.0 to H.16
are on main. Most of its check boxes were never ticked, but Gate H is recorded
as passed
(`docs/history/development/performance/2026-12-18-watershed-harness-floors.md`),
and `runtime/core/harness/kit/owed.json` is an empty list: every harness clause
has a scenario or a stated other check.

| Still open | Source |
|---|---|
| Rulings on agent write floors and integrity a reader requires: LABEL-92 to 95, 97, 100 to 102, IDENT-26, specs#131 | `conformance-statement.md`, `kit/src/coverage.rs:670` |
| CFC obligations with no harness clause: labeled dynamic tool discovery (§18.3.2), minting safe structured output from a checked result (§18.2.4.1) | `docs/specs/agent-harness/04-cfc-spec-correspondence.md` |
| A turn that ends instead of waiting | Spec 26, open questions |
| `agent()` compiles and has server tests, but I found no shipped pattern that calls it | grep of `patterns/` |

What CFS starts today:

| Path | Start | Tools |
|---|---|---|
| Request worker, `cfs:src/lib/agent_worker.py:194-222` | `cf-harness serve --stdio --requests` | Fabric provider: `fabric_describe`, `fabric_read` |
| Local jobs, `cfs:src/lib/local_jobs_service.py`, `harness_control.py:2349-2460` | `cf-harness serve` on a socket, four jobs at once, 300 s each | `run_command`, `run_read_command`, `list_commands` through CFS's own tool endpoint, declared a mediator; optional offline sandbox |
| One-shot batch, `cfs:src/lib/harness_batch.py:2693` | A private harness home per run | Sandbox, and the tools of its profile |
| Chat, `cfs:src/lib/cf_harness_chat_stdio.py` | Stdio | I read only its header and policy comments |

So the tools that do CFS's work are Python commands behind one generic
`run_command`, and the harness sees a command id and a JSON object. Each command
has to declare what it reads, so that its answer can be labeled.

## 2. Instances as tools today

The Fabric provider (`runtime/core/harness/fabric/src/`) opens one engine
session under an `acts-for` delegation, for one target instance.

| Question | Answer |
|---|---|
| Which tools exist | `fabric_describe`, `fabric_read`, `fabric_call`; one tool per exported verb of the target; save, instantiate, bind, name, remove and list when the role allows (`catalog.rs`) |
| Descriptions | The author's text, wrapped as quoted data. The export name if there is none. Labeled with the instance's existence label |
| Names | A name must match `[a-z][a-z0-9_]*`. Others become `fabric_x_<hex>`, which includes every camelCase verb, such as `addOrder` |
| Schemas | Generated from the plan's types. A reference is a handle string |
| Results | Rows as `{row: handle, fields: {...}}`, **keyed by numeric field id**, not by name (`views.rs`) |
| Handles | Minted only for things a provider lists, never from text (AGENT-35). Kept across turns. Accepted only where the schema has a reference |
| Errors | Mapped to a class (`invalid`, `authority`, `not-found`, `plan-changed`), with fixed text (TOOL-18) |
| Size | 64 KiB of view by default (`loop/src/config.rs:104`). A larger result is cut. I found no paging for the model |
| Confirmation | A verb that needs a person becomes a row in the person's `proposals`. The run waits, and the person's own event performs the act (`proposals.rs`) |

**A pattern as a function.** Not possible. A tool is "something an instance
already exports" (spec 10, "Tools"). The nearest route is save, instantiate,
call, remove, which needs the owner role (LIFE-59) and leaves a lineage and its
history.

**Search.** An agent cannot search instances or verbs. It can describe a handle
it holds, and `fabric_instances` lists only the instances this delegate made.
The knowledge provider searches documents and an external pattern index. A wish
names one export and never searches (DATA-92). The tool list is fixed when the
session opens (TOOL-4).

**Cost.** A target verb takes about two round trips, resolve and send, and
`fabric_call` adds a describe. Recorded on the reference host: 3.57 ms median,
4.54 ms p95 for one durable harness step. The harness's target for a Fabric verb
is 0.3 ms median and 1 ms p95 of its own time (HTEST-2); I found no measurement
of it. All of this is small beside a model request. The real cost of a call is
one model turn plus the result's tokens.

## 3. Labels in the harness

| Step | What happens |
|---|---|
| Prompt | Each part has a label. The conversation's label starts as their join |
| Tool result | A mediator's label is accepted. Other providers get the label of their origin, or a configured default joined with their own (TOOL-8) |
| Above the ceiling | The model sees a fixed text, a class and a handle to the held value. Nothing is added to the conversation's label (AGENT-26, 27) |
| Within the ceiling | The model sees it. Its label joins the conversation's label, for all later turns (AGENT-28) |
| Tool argument | Text the model writes carries the whole conversation's label. A handle's value keeps its own label (AGENT-35 to 38) |
| Destination | The two are joined and compared with what the endpoint, site, gateway or network admits (AGENT-56) |
| Fabric write | The engine puts the **session's stated read bound** on every argument (IDENT-26, `server/src/session/chain.rs:559`) |

Yes: after one confidential read, everything after it is confidential. The
Fabric floor applies even before that read. An agent whose ceiling is Ada cannot
write one public word into a field that a social space reads.

What is offered against this:

| Means | Lowers the label? |
|---|---|
| Handles | Yes, for values above the ceiling. But the Fabric session's read bound equals the ceiling, so the server never sends such a value. By inference from the code, held values come from sandbox, browser and external tools, not from Fabric |
| Sub-runs | No. A child's ceiling fits inside its parent's, and its return carries its whole conversation label (`loop/src/child.rs`). A child isolates context, tools and injected text |
| Extraction under a schema | No. A checked result keeps its label and gains no integrity |
| Browser text entry by handle | Yes. The model types a held value it has not seen |
| `agent()` with no ceiling | The answer is bound by what the run read, not by the ceiling (`cf-harness/src/worker.rs`, `output_bound`). Still one label per run |

**Direct command and context.** A prompt part is a direct command only with
evidence from trusted code: who typed it, on which configured surface, and the
digest of the text (AGENT-50, RUN-26). In a request made by a pattern, a part
qualifies only if it still carries the requester's authorship unchanged
(LABEL-108). Everything else is context. A call that changes something needs a
turn that holds a direct command (AGENT-30). Whether the change follows from
that command is a separate judgment, which AGENT-30 leaves outside the gate.

An agent's writes carry the person's integrity, and no policy of a pattern can
see that an agent made them (IDENT-13, 16). The compensation is that such a
session has no gesture evidence and cannot take a reviewed action (IDENT-15). A
dialog run by the engine differs: its writes carry the model's integrity, so a
field that requires a person's authorship refuses them (EFFECT-44). For a claims
pipeline the second rule is the useful one.

## 4. Tool calls as code

### What exists

The sandbox runs `bash` and file tools under `runsc` with no network, a
constrained one or a general one. Its code reaches only the mounts and network
the profile grants. It receives text, not handles, and no credential enters it
(TOOL-11). I found no Fabric mount. It returns one label for each call. A script
there can shorten the context, but it cannot keep two rows' labels apart.

### What the engine already gives a small program

| Property | Where |
|---|---|
| Compile from bytes, in a child process with no files or network, 30 a minute for each person by default | PLAN-90, SERVER-51, `server/src/compile.rs:60` |
| Verified, declared reads, writes and sinks before anything runs | CORE-28 to 51 |
| References only from arguments. No clock, entropy or ambient access | CORE-13, CORE-39 |
| A label for each value, and a branch label that only grows | LABEL-29, 30 |
| Bounded work | CORE-49, CORE-69 |
| A read evaluated once that stores nothing | VIEW-10 |
| Compile and compare without installing | LIFE-67, `cf check` |

**Measured by me.** I used an existing `cf` binary (built 2026-12-21, commit
unknown), with throwaway tests and `cf test`, which compiles, verifies and runs
in process. Wall time included process start, under heavy load from other work.
The program below with its fixture: 40 to 50 ms over five runs. Three shipped
patterns with their tests: 50 to 110 ms. Compiling on each call is therefore
cheap compared with a model turn.

I also found these limits:

- `generateObject` inside `.map()` is refused at compile time ("declare demand
  at the top level of the pattern"). `agent()` inside `.map()` is accepted.
- A list exported as rows cannot be read through an `InstanceRef`. It compiled
  and then failed with `Mismatched instance`.
  `patterns/apps/m1-tracker/types.ts:60` records the same limit. A list exported
  as one computed array works. That makes the whole list one value, and by
  inference it has one label.
- With a required instance input my program failed with `InvalidInput`. The
  optional form that `m1-tracker` uses worked. I did not find the cause.
- Four forms failed before one ran, three of them with no explanation beyond
  those two messages. A model would need better ones.

### What is missing

| Kind of program | Engine today | Missing |
|---|---|---|
| **A.** Read and compute, one pass | One-shot reads of installed plans | An entry that compiles, verifies, binds references and evaluates without an install |
| **B.** One change, in one space | A handler is one atomic event | The same entry for one handler, admitted as an event of the session |
| **C.** Waits for a model, a person, a timer or another space | A rule with a stored response. Runs are never suspended (CORE-66, EFFECT-18) | A temporary instance with an owner, an expiry and removal at the end |

Every kind also needs results as references. The session needs two bounds in
place of one: what its programs may read, and what may be shown to the model. An
output within the second is returned. Any other stays on the server, and the
model gets a handle and a label class. If that handle is later passed to a verb,
the engine uses the stored value with its own label, and IDENT-26 applies only
to arguments the model wrote. Faults, row counts and fuel can reveal withheld
values, so they need the rules of LABEL-33 and LABEL-41 here too.

Kind C should use the same language, because that makes it the form of a
standing want. The model writes the condition once, and the engine evaluates it
when rows change. No model runs until it holds.

### The example

*"Find the invoices from last month that nobody has paid, draft a reminder to
each sender, and show me the drafts."*

Assume an instance `books` with `invoices` and `payments`, and an instance
`mail` with a verb `addDraft`. `[ada]` is a clause only Ada satisfies. In case 1
everything is `[ada]` and so is the ceiling. In case 2 payments are `[ada]
[bank]`, where `[bank]` is an example of a clause that the main model's ceiling
does not admit.

**As tool calls today**

```text
fabric_describe {instance: h1}                  -> verbs and views of books
fabric_read     {target: h1, query: invoices}   -> every invoice, in the context
fabric_read     {target: h1, query: payments}   -> every payment, in the context
fabric_describe {instance: h2}                  -> verbs of mail
fabric_call     {instance: h2, verb: addDraft, args: {...}}   once per invoice
```

That is about five or six model turns. The model does the join itself, over text
that may have been cut at 64 KiB. In case 2 the payments read cannot be served
and the task stops.

**As a program.** This body compiled and ran. The test checked the count of
unpaid invoices, not the drafts, because I used no model.

```tsx
import { generateObject, type InstanceRef, pattern, type PatternState } from "@commonfabric/pattern-language";
import type { Invoice, Payment } from "./books.tsx";

interface Input {
  books?: InstanceRef<{ invoices: Invoice[]; payments: Payment[]; revision: number }>;
}
export default pattern((s: PatternState<Input>) => {
  const books = s.books;
  const unpaid = books === undefined ? [] : books.invoices.filter((i) =>
    i.issued >= "2026-11-01" && i.issued < "2026-12-01" &&
    !books.payments.some((p) => p.invoice === i.number)
  );
  const written = generateObject<{ drafts: { number: string; subject: string; body: string }[] }>({
    system: "Write one short, polite payment reminder per invoice.",
    prompt: unpaid.length === 0 ? undefined : "Write the reminders.",
    context: unpaid.map((i) => ({ number: i.number, sender: i.sender, amount: i.amount })),
  });
  return { count: unpaid.length, pending: written.pending, drafts: written.result?.drafts };
});
```

The model would submit it with a tool. **`fabric_run`, `bind`, `show` and `held`
are invented:**

```text
fabric_run {program: "...", bind: {books: h1}, show: ["count"]}
  case 1 -> {count: 3, drafts: {held: h7}}
  case 2 -> {count: {held: h6}, drafts: {held: h7}}
```

Because it waits for a model, this is kind C. Without the `generateObject` call
it would be kind A.

| Value | Label, case 1 | Label, case 2 | Model sees, tool calls | Model sees, program |
|---|---|---|---|---|
| Ada's words | `[ada]` | `[ada]` | all | all |
| `invoices` | `[ada]` | `[ada]` | every row | the type only |
| `payments` | `[ada]` | `[ada] [bank]` | every row; case 2: nothing | the type only |
| `unpaid`, `count` | `[ada]` | `[ada] [bank]`, because payments decide membership | its own calculation | the count; case 2: a handle |
| Request to the drafting model | `[ada]` | `[ada] [bank]`. Refused unless **that** model's sink admits both (EFFECT-9) | none | nothing |
| `drafts` | `[ada]`, with the sink's integrity (EFFECT-40) | `[ada] [bank]` | text it wrote | a handle |
| Saved draft | `[ada]` | `[ada] [bank]` | floor: the session's ceiling | the value's own label |

Ada sees the drafts because the client shows `h7` under her own clearance. The
model does not need to. To save them, she presses a button or the program calls
`mail.addDraft`, which is an ordinary admitted event.

Two more points:

- **The order gives better evidence than the gate does.** Here the program was
  written before the model read anything but Ada's words and the types. What it
  does and to whom cannot then have been chosen by text in an invoice. Only the
  content can. CFS wants this property for "command intents"
  (`cfs:docs/development/proposals/outward-acts-under-cfc.md` §1.3). Recording
  "written from direct-command parts only" as evidence is **invented** and needs
  a CFC ruling.
- **Others have tried this.** CaMeL separates control flow from data flow and
  checks capabilities at tool calls. It reports 77% of AgentDojo tasks solved
  with its guarantees, against 84% for an undefended system
  ([abstract](https://arxiv.org/abs/2503.18813)). A [vendor
  example](https://www.anthropic.com/engineering/code-execution-with-mcp)
  reports 150,000 tokens falling to 2,000 when tools are called from code. That
  is one illustration, not a benchmark, and I saw it only in a search summary.

Limits: the model cannot judge text it has not seen ("is this really an
invoice?"), so such steps become a model request inside the program. It needs
readable types before it writes. Programs across spaces need a rule for foreign
rows that are not available. I did not check that case.

## 5. What CFC in the engine decides

| Question | Decided by the engine? | CFS machinery it can replace |
|---|---|---|
| Who may read a value | Yes, for each row and field at delivery (LABEL-72, IDENT-14) | Read scope per job in `runner_job_grants.py`, once sources are labeled rows |
| What may be released to whom | Yes: field floors at commit, sink ceilings in the outbox (LABEL-21, 71; EFFECT-2, 9) | The "would these readers be surprised" judgment for a shared loom. A write that does not fit is refused or not served |
| Integrity a write needs | Yes (LABEL-45 to 48) | "Only this door may write" checks |
| Whether a person confirmed | Yes: a signed gesture bound to one event and the shown values (LABEL-103) | One-shot grants in `loom_consent.py`, confirm tokens, the act socket |
| What an act's evidence is | Partly: gesture, authorship, writer, and the delegate in the event record. No link to the words behind it | `wants_ledger/authority.py` stays, but should write a record that a policy reads |
| Provenance of a value | Partly: integrity atoms and the batch log. Not which rows produced it | `moments/evidence.py` and `moments/admission.py` stay |
| Budget | Work: fuel, rule budget, hop limit, steps. Money: a cost limit for each harness run and a charge limit for each `llmDialog`. Nothing across runs for a person | `moments/budget.py` stays, or becomes rows |
| Does the act follow from the command | No | Stance and authority |
| What a standing want permits | No. A delegation bounds spaces, role, verbs and reads (IDENT-6), not recipients, counts or conditions | Stances (`carry`, `scaffold`) |
| Hold an act and offer it | Mechanism only: `proposals` in the person's Home | `moments/proposals.py` can become this |
| What the model was shown | In the harness log, by output and label. `ToolOutcome` has no field for source and revision, so CFS keeps `reads` itself (`harness_control.py`, `record_command_reply`) | Read receipts stay until that field exists |

`evidence.py`, `admission.py`, `authority.py`, `loom_consent.py` and
`runner_job_grants.py` are 3,015 lines together (`wc -l`). I read their headers
and not their bodies. From those, only the last two mostly repeat CFC.

If claims are rows that cite their sources by reference, the engine can hold
"this claim rests on these rows" as data, and a rule can mark a claim for
rechecking when a cited row changes. Whether a cited passage supports the claim
is still a judgment.

## 6. Waiting and scale

A run can wait for days. `pending` keeps it `awaiting` (TOOL-12), `pending_ms`
can be unset, and it resumes from its log after a restart (AGENT-47). Three
things make this a poor way to sleep:

- `elapsed_ms` counts the wait (AGENT-10), so it must be set to days. The
  `acts-for` delegation must last as long.
- A waiting run is in flight. Recorded cost: 623 KiB in memory, against 8.59 KiB
  for an idle session.
- In the request worker it holds one of eight places (`worker.rs:1342`) and
  renews a lease at half its length, by a durable event. That is about 5,760
  commits a day at the default 30 s, or 576 at the 300 s maximum (my
  arithmetic). A second harness that takes over starts again from the prompt
  (RUN-27).

One connection takes 32 requests at a time. I found no global limit on runs, but
did not read `service.rs` for one. The recorded latency is 11.17 ms median and
17.89 ms p95 for a step with 100 active sessions.

A dialog held as rows costs no memory while it waits (EFFECT-38). `llmDialog`
compiles, with tools that are the instance's own verbs only
(`base/pattern-language/src/authoring.ts`, `DialogTool`). For waits of hours or
more, use a row that states what is awaited, a rule that matches it, and a new
run or a kind C program when it does.

## Gap table

| Need | Closest existing piece | Missing | Smallest change |
|---|---|---|---|
| Run a program without installing it | `save` with `check` (LIFE-67), one-shot read (VIEW-10), `cf test` | An entry that joins them, open to more than owners | A server message: compile, verify, bind references, evaluate once, keep nothing. Start with kind A |
| Return a reference, not a value | Held values in the loop, `agent()` inputs | A second bound on the engine session, and values held by the server | State `reads` and `show` at open. Keep held outputs until the session ends |
| A label for each argument of an agent's write | IDENT-26 floor | Exempting arguments passed by reference | Apply the floor only to literals. Needs the pending ruling |
| Read another instance's rows | `InstanceRef`, one-row exports | Lists of rows in `accepts_slot` (`verify/src/plan/imports.rs:439`) | Accept a keyed view as a collection. Thin search patterns need this too |
| Readable tools | `catalog.rs`, `views.rs` | camelCase names, field names, paging | Write `addOrder` as `add_order`, key fields by name, add a window argument. Independent of all else |
| Find instances and verbs | `fabric_instances`, wishes | Search over exports by text and type | A pattern that lists instances with their descriptions, read as an ordinary view |
| A program that waits | Save, instantiate, remove | A temporary instance and a scope that permits only that | An instance kind with owner and expiry, whose plan is dropped with it |
| Evidence that an act follows from the words | Direct-command evidence for each turn | A link from act to words | Record that a program was written before any other read. Needs a CFC ruling |
| Standing permission | Delegation scope, grants used once (LABEL-77) | Recipient, count, condition, expiry | Grant rows that a policy looks up, written by a trusted step from the want's words |
| Citations checked against reads | Harness log, `reads` kept by CFS | Source and revision in the harness's outcome | A `reads` list on `ToolOutcome`, copied to the log |
| Long waits | `awaiting`, `llmDialog` | Ending a turn while a call is pending | Settle the open question in spec 26, then free the worker's place |
| A lower label after extraction | Schema check on results | A CFC rule that says when it is safe | None now. Prefer per-value labels in programs |
| CFS verbs as tools | Fabric provider | CFS grants only describe and read | Add `fabric_call` to the worker's profile, after readable names |

**Order I suggest:** readable tools and CFS verbs first, since they need no
design. Then list reads through references. Then kind A programs with held
results. Kinds B and C after the IDENT-26 ruling.

## Not checked

The chat path's profile. Whether a program can read rows across spaces.
`service.rs` for a limit on runs. The full sandbox driver. What the server sends
a bounded session for one field above its bound (I read the clauses, not a
trace). Drafts from a real model.

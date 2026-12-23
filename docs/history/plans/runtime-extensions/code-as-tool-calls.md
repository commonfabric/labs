---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "Options for programs as tool calls as of 2026-12-22."
---

# A model can write a small pattern in place of a chain of tool calls

The engine already compiles, verifies and runs such a program in about 50
milliseconds, and labels every value on the way. Three things are missing:
running it without installing it, returning results the model holds but cannot
read, and separate limits for what a program may read and what the model may
see.

## When code helps

| Finding | Source |
| --- | --- |
| Code gained 18.8 points on chains of twelve or more calls and nothing on short ones | [Bitter Lesson of Tool Calling](https://arxiv.org/abs/2608.06370), 2026 |
| Leaving return types out of the tool descriptions cost two of three agents 22.7 and 39.5 points | [Beyond Plain MCP](https://arxiv.org/abs/2611.19123), 2026 |
| A top model solved 58% of tasks in an unfamiliar language and 88% in Python | [2026 study](https://arxiv.org/abs/2605.15607) |
| Separating the plan from untrusted data solved 77% of tasks, against 84% without protection | [CaMeL](https://arxiv.org/abs/2503.18813), 2025 |
| About three quarters of a brief's tool calls read the person's own data. A brief takes a median of 6 turns and 448,000 input tokens. | Counted on one production instance |

So code should be used for chains, joins and repeated work, in TypeScript and
not in a new language. Single actions stay ordinary tool calls.

## One request, both ways

_"Find the invoices from last month that nobody has paid, draft a reminder to
each sender, and show me the drafts."_

### As tool calls today

```text
fabric_describe {instance: books}                 verbs and views of books
fabric_read     {target: books, query: invoices}  every invoice enters the context
fabric_read     {target: books, query: payments}  every payment enters the context
fabric_describe {instance: mail}                  verbs of mail
fabric_call     {instance: mail, verb: addDraft}  once for each invoice
```

This takes five or six turns. The model does the join itself, over text that may
have been cut at 64 KiB.

### As a program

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

This program compiled and ran in 40 to 50 ms, process start included. The test
checked the count and used no real model, so the drafts are untested. A model
request also runs only while its value has a consumer, such as a viewer or a
rule (EFFECT-19), so the call that runs a program has to count as one. The tool
that submits it does not exist yet:

```text
// NEW: fabric_run
fabric_run {program: "...", bind: {books: h1}, show: ["count"]}
  returns  {count: 3, drafts: {held: h7}}
```

The model learns the count. It holds the drafts as `h7`, can pass them on, and
never reads them. The person sees them, because the person's client may.

| Value | Model sees with tool calls | Model sees with a program |
| --- | --- | --- |
| Invoices | Every row | The type |
| Payments | Every row, or nothing at all if they are too private, and then the task stops | The type. The task still completes. |
| Count of unpaid invoices | Its own calculation | The count, or a handle if payments are too private |
| Drafts | Text it wrote | A handle |
| Label on a saved draft | The limit of the whole session | The draft's own label |

## Which language should the model write?

### Option A: the pattern language, unchanged

Advantages:

- Works with today's compiler and verifier
- A useful program can be kept as a pattern without rewriting it

Limits:

- Imports, input type and wrapper are half of a short program
- Four forms failed before the program above ran, three of them with a message
  that did not explain why
- The default quota is 30 compiles a minute for each person, which is low if
  each tool call is one

### Option B: the same language, body only

```ts
// NEW: the server adds imports, the wrapper and the types of what was bound.
const unpaid = books.invoices.filter((i) =>
  i.issued >= "2026-11-01" && i.issued < "2026-12-01" &&
  !books.payments.some((p) => p.invoice === i.number));
return { count: unpaid.length, unpaid };
```

Advantages:

- Short, and still ordinary TypeScript
- The three permitted shapes can be stated in the tool description

Limits:

- A second entry form to document and test
- Errors must point at the model's lines and not at the added ones

### Option C: a script in the harness sandbox

Advantages:

- Any language and library. The sandbox exists.

Limits:

- One label for the whole call, so nothing can be hidden from the model and
  still be used
- It receives text and not references

### Option D: a separate interpreter with its own tracking

This is what CaMeL built. Here it would repeat decisions that the engine already
makes, in a second place that would also have to be trusted.

**Recommendation: B, compiled by the same compiler as A.**

Keep C for work that needs files or libraries. Skip D.

## Three kinds of program

| Kind | Example | What is missing |
| --- | --- | --- |
| Read and compute | Search mail, join with the calendar, return a count and a handle | One server call that compiles and verifies the program, gives it the instances it names, runs it once and keeps nothing. Today it must first be installed in a space as a pattern. |
| One change in one space | Close every matter whose last claim was withdrawn | The same call for a single handler, recorded as an event of the session |
| Wait | Ask a model, a person or another space, then continue | A temporary instance with an owner and an expiry |

## The waiting kind is also the form of a standing want

```tsx
// "Tell me when the landlord replies about the heating." Illustrative, not compiled.
export default pattern((s: PatternState<Input>) => {
  const reply = s.mail?.messages.find((m) =>
    m.sender === s.landlord && m.sentAt > s.askedAt
  );
  once(s.tell, reply && { reply });
  return { waiting: reply === undefined };
});
```

The model writes the condition once. The engine evaluates it when mail arrives,
and no model runs until it holds. A waiting agent run costs about 623 KiB and
one of eight worker places, while a waiting row costs neither.

## Patterns as ordinary tools still need work

| Problem today | Change |
| --- | --- |
| A verb such as `addOrder` reaches the model as `fabric_x_` and a hexadecimal string | Show it as `add_order` |
| Results are keyed by field number | Key them by field name |
| A view over 64 KiB is cut, with no next page | A window argument |
| A list of rows cannot be read through an instance reference. A single computed array can, but it then carries one label. | Accept a keyed view as a collection. Thin search patterns need this too. |
| No way to find an instance or verb | The [Search](search.md) page's index can list verbs |
| The CFS worker offers only describe and read | Add calls to its profile, after the names are readable |

None of these needs a design decision, and each helps with or without programs.

## Rules a program needs

- **Errors must not quote values.** They give the position, the expected type
  and nearby names.
- **A branch on a hidden value raises the label of what follows.** The engine
  does this already. Row counts, faults and running time need the same care.
- **Hide only when needed.** Hiding every value by default made published
  systems much worse. If the model may read a value, show it.
- **Work in steps.** A program returns, the model looks at the permitted
  results, then writes the next one. A single fixed plan fails when the plan
  depends on the data.

## What needs a ruling

- **Two limits per session.** Today a session states one bound, and every
  argument it sends counts as if it carried that whole bound. Arguments passed
  by reference should keep their own label.
- **Written before reading.** A program written when the model had seen only the
  person's words and the types cannot have been steered by text in an invoice.
  That is stronger evidence than today's gate on direct commands. Using it as
  evidence is a new CFC rule.
- **Yes-or-no questions about a hidden value.** The model often needs one bit,
  such as "is this really an invoice?" Whether one bit may be released is a
  policy decision.

## Test before building

Run the same 30 tasks as tool calls and as programs. Compare completed tasks,
billed cost per completed task, and which values the model saw. Use at least two
models, because published gains differ widely between models.

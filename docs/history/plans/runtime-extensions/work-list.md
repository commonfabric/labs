---
status: historical
created: 2026-12-22
archived: 2026-12-22
reason: "First order of the steps; replaced by docs/plans/language-and-runtime-features.md."
superseded-by: docs/plans/language-and-runtime-features.md
---

# The work list as it stood

The CFS transition and the current intention engine work finish on their own
track. This list is what the language and runtime get meanwhile, from the bottom
up. The implementation plan is
[language-and-runtime-features.md](../../../plans/language-and-runtime-features.md),
which has grown since. The numbers here are its steps.

## Under way since 22 December

| Step | Work | Why it helps in general |
| --- | --- | --- |
| 1 | **Report a rule whose query fails**, then run it from [changed rows](broad-reactivity.md#how-far-the-runtime-gets-today) | Today a rule can stop without a trace |
| 2, 3, 4 | **Run rules in `cf test`**, then a [scheduled wake](broad-reactivity.md#a-scheduled-wake-is-needed-by-all-of-them), then settle time and a daily limit | Reminders, polls, daily work, one run after a burst of changes |
| 5, 6 | **[Model calls](broad-reactivity.md) over rows**, then lookups that are fast however the key is written | Any pattern that classifies a list. Any handler that finds a row by key, which every import does to avoid duplicates. |
| 9 | **Readable tools for agents**: verb names, field names, pages | Every agent that uses a pattern |
| 11, 12, 13 | **JSON lists item by item, bytes, response headers** | Every pattern that fetches |
| 15, 16 | **HTML to Markdown, and mail (MIME) parsing**. Built in for now, and written so that a wasm module can replace them later. | Mail and web pages |
| – | **Faster bulk writes**. Not a step of the plan, because the cause is still being measured. | Every large import |

## Next, when a session is free

| Step | Work | Why it helps in general | Waits for |
| --- | --- | --- | --- |
| 7 | **Search with filters, maps and unions** | Any list with a search box and a filter | A free session |
| 8 | **[Search across instances](search.md)** of different patterns | One search over a loom | Step 7 |
| 14 | **Dates and time zones** | Calendars, reminders, imports | A free session |
| 10 | **The cause of a fault, shown to the pattern's author** | Everyone who writes patterns, models included | A ruling on who may see which part |

## Taken off the list

- **Repeating events.** Too specific for the runtime. A library in the pattern
  language can expand them once dates exist.
- **A unique outside key with find-or-create.** This was listed by mistake. The
  specification already settles it: a handler looks the row up and then writes,
  which is safe because a space runs one handler at a time (LANG-37, LANG-38).
  What was missing is that the lookup is slow in most spellings, and step 6
  fixes that.

## Later: larger, and built on the above

| Work | Needs first |
| --- | --- |
| Rules over batches of changed rows, and the [work queue](broad-reactivity.md) | Steps 1 to 4 and the incremental work |
| Connector host: [sign-in](importers.md#who-registers-with-google-linear-and-the-others), webhooks, declarations | Steps 11 to 14, and labels for data from outside (LABEL-102) |
| [Programs as tool calls](code-as-tool-calls.md) | Step 9, lists of other instances (Topic 4786), and a ruling on two limits per session |
| [Grouping of connected records](claims-and-people.md) | The incremental work |
| [Modules for messengers](wasm-and-crypto.md) and the secret store | Connector host. The trial can run at any time. |

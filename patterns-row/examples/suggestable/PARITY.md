# Suggestion helpers test map

[The helper suite](../../../patterns/examples/suggestable/suggestion.test.ts)
maps to [six native cases](suggestion.test.tsx) in source order. The `detailed`
and `brief` cases check the exact strings with and without details. `noTopic`
starts with a previous request and checks that both an empty topic and an
omitted topic clear it. The `full`, `missing` and `empty` cases check the totals
for three amounts, a missing amount, and no items. The `access` case
additionally checks whitespace, credits and reader refusals.

The pattern exposes the two pure helpers through a prompt and a running budget.
Both use writer actions. The
[model and HTTP report](../PART2-REPORT-llm-fetch.md) tracks the six generators,
including why an empty prompt still consumes a model reply. The
[batch report](../PART2-REPORT-examples-b.md) covers the two candidate lists.

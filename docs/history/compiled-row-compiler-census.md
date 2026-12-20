---
status: historical
created: 2026-12-12
archived: 2026-12-12
reason: "M7.9 compiler census over the cfcheck file set at 71c34dc499."
---

# Compiled row compiler census

The compiled row compiler rejected all 477 modules in the repository's
`cfcheck` set. It emitted no plan for that set, so there was no plan to
verify or compare with JavaScript. This records compatibility with the
compiled row language. The repository's ordinary pattern type check uses
a different compiler.

I ran `deno run -A base/pattern-compiler/src/cli/census.ts --cfcheck` on
the sources at `71c34dc499eea4475090a9356033ea490c4e219e` with Deno 2.9.8
and Rust 1.93.0 on Apple silicon. The command uses
`collectAllPatternFiles` from `tasks/pattern-files.ts`. It selected
modules under `patterns`, `connectors/agents/debug-view`, and
`connectors/github/activity-view`. The directory inventory includes
directories with no selected files. The tables below the survey are the
command's Markdown output. Add `--json` for diagnostic locations.

Of the 477 modules, 214 had at least one imported file with errors, and
10 had errors only in imports. The 1,113 dependency entries count pairs
of an entry module and an imported file with errors. The same imported
file can affect several entries. Only its own row contributes its bodies
and local diagnostics to the totals. The compiler reported 15,000
local errors in all.

The checker reported 129 string keys and resolved 217 calls that encode
arrays as strings. It reported no event authority or passed-field write
diagnostics. No lowered plan was available to measure overrides, writes
through parameters, or stateful applications on derived collections.
These counts cannot establish how often the legacy runtime uses those
features.

## Survey workloads

The survey sources are outside the `cfcheck` set.
`deno run -A runtime/row-client/scripts/check-flows.ts` compiled them and
ran the Rust verifier on all nine plans, including child plans. The
columns after Plans count flow decisions.

| Workload | Plans | Allowed | Notice | Refused | Decided at runtime |
| --- | ---: | ---: | ---: | ---: | ---: |
| Lunch Poll | 1 | 3 | 0 | 0 | 31 |
| Topics | 2 | 0 | 0 | 0 | 55 |
| FabriChat | 3 | 5 | 0 | 0 | 18 |
| Home | 3 | 0 | 0 | 0 | 26 |

I also ran the census directly on the FabriChat and Home survey entries.
The plain probe compared two of FabriChat's three plans. The message
row required a reference the probe did not supply. None of Home's three
comparisons passed. The root produced numeric tab labels in the probe
where JavaScript produced names. The overview query reported a missing
value, and the shelf required an input binding the probe could not
supply. Both entries therefore failed the census acceptance test. That
test compares public query results and visible text on generated scalar
inputs and empty collections. It does not cover every state transition.

The flow run did not compare row reads with hand-written plans or
establish Gate A performance. In Chrome, FabriChat paged the parent
list from 30 to 31 rows for one viewer while the other stayed at 30.
The client rendered no child message articles. Home showed the
unavailable view to both development signers. Neither matched the owner
installed before startup. The browser fixture contained a private
favorite, item, and directory entry. Adding either a managed or shared
space caused the server to refuse the subscription before the first
image. Native execution accepted the owner's tab and favorite actions
and refused the visitor's write. Browser verification remained
incomplete for both workloads.

## Compiler results

Of 477 modules with 7438 executable bodies, 0 compiled, 0 passed verification, 0 passed plain evaluation, 0 were accepted and 477 were rejected.

### Diagnostics by rule

```text
LANG-70 9560
LANG-45 1996
dependency 1113
LANG-35 1054
LANG-56 560
LANG-69 377
PLAN-63 324
LANG-18 275
LANG-9 238
LANG-47 166
LANG-68 144
LANG-71 121
LANG-40 62
LANG-41 53
LANG-53 19
TS2307 16
PLAN-61 12
CORE-88 10
LANG-21 6
LANG-17 4
LANG-96 1
TS2322 1
TS2554 1
```

### Modules

Body counts come from the checker for each source file alone. The compiler checks relative dependencies when lowering an entry. Diagnostics count errors in the module itself. Dependency counts give the number of imported files reporting errors. The last column breaks down those errors separately so the rule totals count local diagnostics once. V and JS count plans that passed Rust verification and plain evaluation respectively. Acceptance requires both checks for every emitted plan.

Keys count string-typed key expressions reported by LANG-9 or LANG-53. Lists count calls resolved to Array.join, ReadonlyArray.join or JSON.stringify on arrays. These include display formatting. Authority counts handler sites reported by LANG-32. Passed counts bodies reported by LANG-16. Unsupported members come from PLAN-63.

Redirected counts distinct override inputs on fields without reference types. Through counts emitted handlers with writes through parameters. Derived counts applications with child handler state over a per-row query ending in an operator other than Scan. These plan counts are unavailable (n/a) when lowering emitted no plan. The figures describe compiler evidence. The checker cannot infer the purpose of arbitrary strings or detect runtime redirections from source alone.

```text
Module	Verdict	Bodies	Plans	V	JS	Keys	Lists	Authority	Redirected	Passed	Through	Derived	Unsupported members	Diagnostic/syntax counts	Imported diagnostics
connectors/agents/debug-view/logic.ts	rejected	10	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, ObjectConstructor.fromEntries=1	LANG-21/CallExpression=1, LANG-40/TryStatement=1, LANG-70/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=2, dependency=1	LANG-35/NewExpression=2, LANG-70/Identifier=1, PLAN-63/PropertyAccessExpression=4
connectors/agents/debug-view/main.tsx	rejected	148	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=5, Date.toISOString=1, ObjectConstructor.fromEntries=1	LANG-18/PropertyAccessExpression=8, LANG-35/NewExpression=27, LANG-40/TryStatement=1, LANG-45/CallExpression=86, LANG-47/NewExpression=1, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=12, LANG-56/Identifier=2, LANG-69/AnyKeyword=11, LANG-69/AsExpression=13, LANG-70/Identifier=57, LANG-70/PropertyAccessExpression=104, PLAN-63/PropertyAccessExpression=7, dependency=3	LANG-21/CallExpression=1, LANG-35/NewExpression=2, LANG-40/TryStatement=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=7
connectors/agents/debug-view/presentation.ts	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.getTime=2, String.localeCompare=2	LANG-35/NewExpression=2, LANG-70/Identifier=1, PLAN-63/PropertyAccessExpression=4	-
connectors/agents/debug-view/provenance.ts	rejected	14	0	0	0	0	3	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	LANG-70/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1	-
connectors/agents/debug-view/test/fixture.ts	rejected	44	0	0	0	1	1	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	LANG-35/NewExpression=7, LANG-69/AsExpression=5, LANG-70/Identifier=29, LANG-70/PropertyAccessExpression=1, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=1, dependency=5	LANG-18/PropertyAccessExpression=8, LANG-21/CallExpression=1, LANG-35/NewExpression=29, LANG-40/TryStatement=2, LANG-45/CallExpression=86, LANG-47/NewExpression=1, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=12, LANG-56/Identifier=2, LANG-69/AnyKeyword=11, LANG-69/AsExpression=16, LANG-70/Identifier=63, LANG-70/ParenthesizedExpression=3, LANG-70/PropertyAccessExpression=111, LANG-9/Identifier=6, PLAN-63/PropertyAccessExpression=19
connectors/github/activity-view/main.tsx	rejected	37	0	0	0	0	1	0	n/a	0	n/a	n/a	String.localeCompare=2	LANG-18/PropertyAccessExpression=3, LANG-35/NewExpression=1, LANG-45/CallExpression=17, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=2, dependency=1	LANG-35/NewExpression=1, PLAN-63/PropertyAccessExpression=2
patterns/apps/activity-log/main.tsx	rejected	16	0	0	0	0	2	0	n/a	0	n/a	n/a	Date.toISOString=1, Date.toLocaleString=1, Date.toLocaleTimeString=1	LANG-35/NewExpression=4, LANG-45/CallExpression=5, LANG-47/PropertyAccessExpression=2, LANG-56/Identifier=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=16, PLAN-63/PropertyAccessExpression=3	-
patterns/apps/agent/main.tsx	rejected	22	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toISOString=2, Date.toLocaleString=1	LANG-35/NewExpression=3, LANG-45/CallExpression=10, LANG-47/NewExpression=2, LANG-56/Identifier=2, LANG-70/Identifier=16, LANG-70/PropertyAccessExpression=38, PLAN-63/PropertyAccessExpression=3	-
patterns/apps/agent/schemas.tsx	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/apps/annotation-manager/main.tsx	rejected	19	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=4, LANG-56/CallExpression=4, LANG-69/AsExpression=1, LANG-69/NonNullExpression=3, LANG-70/Identifier=10, LANG-70/PropertyAccessExpression=6, LANG-9/AsExpression=1, LANG-9/BinaryExpression=2, dependency=2	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=4, LANG-45/CallExpression=16, LANG-53/JsxAttribute=1, LANG-56/CallExpression=8, LANG-69/AnyKeyword=5, LANG-69/AsExpression=2, LANG-70/Identifier=29, LANG-70/PropertyAccessExpression=45, PLAN-63/PropertyAccessExpression=4
patterns/apps/annotation/annotation.tsx	rejected	29	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=3, LANG-45/CallExpression=10, LANG-53/JsxAttribute=1, LANG-56/CallExpression=8, LANG-69/AnyKeyword=5, LANG-69/AsExpression=2, LANG-70/Identifier=24, LANG-70/PropertyAccessExpression=26, dependency=1	LANG-35/NewExpression=1, LANG-45/CallExpression=6, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=19, PLAN-63/PropertyAccessExpression=4
patterns/apps/assumption-surfacer/main.tsx	rejected	93	0	0	0	2	8	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=6	LANG-45/CallExpression=12, LANG-56/Identifier=2, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=22, LANG-9/ComputedPropertyName=1, LANG-9/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=6, dependency=1	LANG-69/AnyKeyword=1
patterns/apps/base/contact-types.tsx	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/apps/base/contacts.tsx	rejected	16	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=5, LANG-56/CallExpression=5, LANG-70/Identifier=14, LANG-70/PropertyAccessExpression=22, dependency=2	LANG-35/NewExpression=11, LANG-45/CallExpression=29, LANG-56/CallExpression=8, LANG-56/Identifier=2, LANG-70/Identifier=43, LANG-70/PropertyAccessExpression=147
patterns/apps/base/family-member.tsx	rejected	24	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-45/CallExpression=13, LANG-56/CallExpression=2, LANG-56/Identifier=1, LANG-70/Identifier=20, LANG-70/PropertyAccessExpression=49	-
patterns/apps/base/person.tsx	rejected	31	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=6, LANG-45/CallExpression=16, LANG-56/CallExpression=6, LANG-56/Identifier=1, LANG-70/Identifier=23, LANG-70/PropertyAccessExpression=98	-
patterns/apps/book-recommendations/main.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	ObjectConstructor.fromEntries=1	LANG-45/CallExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1, dependency=2	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=13, LANG-47/NewExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=12, PLAN-63/PropertyAccessExpression=2
patterns/apps/book-recommendations/seeded-live-demo.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-70/Identifier=2, dependency=3	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=14, LANG-47/NewExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=13, PLAN-63/PropertyAccessExpression=3
patterns/apps/book-recommendations/view.tsx	rejected	6	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=3, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1, dependency=1	LANG-45/CallExpression=10, LANG-47/NewExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=11, PLAN-63/PropertyAccessExpression=2
patterns/apps/bookmarks/main.tsx	rejected	10	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=1, LANG-45/CallExpression=3, LANG-56/CallExpression=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6	-
patterns/apps/budget-tracker/confidential.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=3, dependency=3	LANG-35/NewExpression=6, LANG-45/CallExpression=10, LANG-47/PropertyAccessExpression=2, LANG-70/Identifier=16, LANG-70/PropertyAccessExpression=39, LANG-9/Identifier=3, PLAN-63/PropertyAccessExpression=5
patterns/apps/budget-tracker/data-view.tsx	rejected	11	0	0	0	3	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=4	LANG-45/CallExpression=6, LANG-70/Identifier=1, LANG-9/Identifier=3, PLAN-63/PropertyAccessExpression=4, dependency=1	LANG-35/NewExpression=1, PLAN-63/PropertyAccessExpression=1
patterns/apps/budget-tracker/expense-form.tsx	rejected	19	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-45/CallExpression=4, LANG-47/PropertyAccessExpression=2, LANG-70/Identifier=15, LANG-70/PropertyAccessExpression=39, dependency=1	LANG-35/NewExpression=1, PLAN-63/PropertyAccessExpression=1
patterns/apps/budget-tracker/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=3, dependency=3	LANG-35/NewExpression=6, LANG-45/CallExpression=10, LANG-47/PropertyAccessExpression=2, LANG-70/Identifier=16, LANG-70/PropertyAccessExpression=39, LANG-9/Identifier=3, PLAN-63/PropertyAccessExpression=5
patterns/apps/budget-tracker/schemas.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toISOString=1	LANG-35/NewExpression=1, PLAN-63/PropertyAccessExpression=1	-
patterns/apps/calendar/event-detail.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=10	-
patterns/apps/calendar/main.tsx	rejected	22	0	0	0	0	2	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, Date.toISOString=1, Date.toLocaleDateString=1	LANG-35/NewExpression=5, LANG-45/CallExpression=6, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=15, LANG-71/Identifier=2, PLAN-63/PropertyAccessExpression=3, dependency=1	LANG-45/CallExpression=2, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=10
patterns/apps/cheeseboard/main.tsx	rejected	4	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=3	-
patterns/apps/codenames-helper/board.ts	rejected	46	0	0	0	0	5	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=2	LANG-18/PropertyAccessExpression=1, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=2	-
patterns/apps/codenames-helper/main.tsx	rejected	57	0	0	0	3	1	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=4, LANG-35/NewExpression=5, LANG-45/CallExpression=20, LANG-56/Identifier=7, LANG-69/AsExpression=1, LANG-70/Identifier=22, LANG-70/PropertyAccessExpression=65, LANG-9/BinaryExpression=1, LANG-9/ComputedPropertyName=2, LANG-9/Identifier=11, dependency=1	LANG-18/PropertyAccessExpression=1, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=2
patterns/apps/contacts/contact-detail.tsx	rejected	3	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=7	-
patterns/apps/contacts/main.tsx	rejected	20	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-45/CallExpression=6, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=3, LANG-70/Identifier=9, LANG-70/PropertyAccessExpression=18, dependency=1	LANG-45/CallExpression=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=7
patterns/apps/cozy-poll/main.tsx	rejected	62	0	0	0	0	2	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=17, LANG-47/PropertyAccessExpression=3, LANG-56/Identifier=2, LANG-70/Identifier=17, LANG-70/PropertyAccessExpression=55, LANG-9/PropertyAccessExpression=1	-
patterns/apps/cozy-poll/view-text.ts	rejected	15	0	0	0	0	1	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, ReadonlySet.has=1	LANG-70/Identifier=1, LANG-71/Identifier=5, PLAN-63/PropertyAccessExpression=2, dependency=1	LANG-69/AsExpression=3, LANG-70/Identifier=5, LANG-70/ParenthesizedExpression=3, LANG-70/PropertyAccessExpression=4, LANG-9/Identifier=6, PLAN-63/PropertyAccessExpression=5
patterns/apps/deep-research/main.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=5, LANG-69/AnyKeyword=4, LANG-69/AsExpression=1, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=4, dependency=3	LANG-18/PropertyAccessExpression=6, LANG-35/NewExpression=1, LANG-40/TryStatement=2, LANG-45/CallExpression=13, LANG-69/AnyKeyword=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=32, LANG-70/PropertyAccessExpression=24, LANG-71/Identifier=18, PLAN-63/PropertyAccessExpression=4
patterns/apps/deep-research/research-result.ts	rejected	2	0	0	0	0	2	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=5	-
patterns/apps/file-share/main.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=3, LANG-45/CallExpression=4, LANG-56/CallExpression=1, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=8	-
patterns/apps/food-recipe/main.tsx	rejected	117	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=11, LANG-35/NewExpression=4, LANG-45/CallExpression=51, LANG-47/PropertyAccessExpression=6, LANG-56/Identifier=9, LANG-70/Identifier=35, LANG-70/PropertyAccessExpression=132, dependency=3	LANG-17/DeleteExpression=1, LANG-18/PropertyAccessExpression=4, LANG-21/CallExpression=1, LANG-35/NewExpression=2, LANG-45/CallExpression=24, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=2, LANG-69/AsExpression=6, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=13, LANG-9/AsExpression=2, LANG-9/Identifier=6, LANG-9/OmittedExpression=1, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=2
patterns/apps/food-recipe/prepared-food.tsx	rejected	18	0	0	0	0	3	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=2, LANG-45/CallExpression=8, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=27	-
patterns/apps/food-recipe/recipe-analyzer.tsx	rejected	25	0	0	0	0	4	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=15, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=5	-
patterns/apps/food-recipe/recipe-logic.ts	rejected	85	0	0	0	2	7	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, ObjectConstructor.fromEntries=1, RegExpMatchArray.0=1	LANG-17/DeleteExpression=1, LANG-18/PropertyAccessExpression=4, LANG-21/CallExpression=1, LANG-35/NewExpression=1, LANG-69/AsExpression=6, LANG-70/Identifier=1, LANG-9/AsExpression=2, LANG-9/Identifier=6, LANG-9/OmittedExpression=1, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=2	-
patterns/apps/food-recipe/schemas.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/apps/food-recipe/viewer.tsx	rejected	39	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=9, LANG-56/Identifier=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=8, dependency=1	LANG-17/DeleteExpression=1, LANG-18/PropertyAccessExpression=4, LANG-21/CallExpression=1, LANG-35/NewExpression=1, LANG-69/AsExpression=6, LANG-70/Identifier=1, LANG-9/AsExpression=2, LANG-9/Identifier=6, LANG-9/OmittedExpression=1, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=2
patterns/apps/habit-tracker/main.tsx	rejected	23	0	0	0	0	1	0	n/a	0	n/a	n/a	Date.toISOString=1, DateConstructor.parse=1	LANG-35/NewExpression=3, LANG-45/CallExpression=5, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=20, PLAN-63/PropertyAccessExpression=2	-
patterns/apps/habit-tracker/schemas.tsx	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/apps/image-analysis/content-parts.ts	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/apps/image-analysis/main.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=4, LANG-35/NewExpression=2, LANG-45/CallExpression=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=3	-
patterns/apps/lunch-poll/generated-art.tsx	rejected	12	0	0	0	0	0	0	n/a	0	n/a	n/a	StringConstructor.fromCharCode=1, Uint8Array.length=1	LANG-35/NewExpression=1, LANG-40/TryStatement=1, LANG-45/CallExpression=7, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=2, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=2	-
patterns/apps/lunch-poll/main.tsx	rejected	106	0	0	0	0	7	0	n/a	0	n/a	n/a	Date.getDate=2, Date.getDay=2, Date.getFullYear=1, Date.getMonth=2, Date.getTime=1, Date.toLocaleDateString=1	CORE-88/RegularExpressionLiteral=3, LANG-35/NewExpression=4, LANG-45/CallExpression=30, LANG-56/Identifier=1, LANG-70/Identifier=41, LANG-70/PropertyAccessExpression=66, LANG-71/Identifier=3, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=9, dependency=4	LANG-35/NewExpression=2, LANG-40/TryStatement=1, LANG-45/CallExpression=22, LANG-70/Identifier=23, LANG-70/PropertyAccessExpression=34, LANG-71/Identifier=5, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=2
patterns/apps/lunch-poll/participant-identity-card.tsx	rejected	22	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=11, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=22, dependency=4	CORE-88/RegularExpressionLiteral=3, LANG-35/NewExpression=5, LANG-40/TryStatement=1, LANG-45/CallExpression=41, LANG-56/Identifier=1, LANG-70/Identifier=53, LANG-70/PropertyAccessExpression=78, LANG-71/Identifier=8, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=11
patterns/apps/lunch-poll/poll-option-card.tsx	rejected	15	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=4, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=10, dependency=4	CORE-88/RegularExpressionLiteral=3, LANG-35/NewExpression=6, LANG-40/TryStatement=1, LANG-45/CallExpression=48, LANG-56/Identifier=1, LANG-70/Identifier=60, LANG-70/PropertyAccessExpression=90, LANG-71/Identifier=8, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=11
patterns/apps/lunch-poll/voter-index.ts	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=4, LANG-71/Identifier=5	-
patterns/apps/meal-orchestrator/main.tsx	rejected	144	0	0	0	0	4	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=8, LANG-35/NewExpression=5, LANG-45/CallExpression=55, LANG-47/PropertyAccessExpression=2, LANG-56/CallExpression=2, LANG-56/Identifier=8, LANG-70/Identifier=32, LANG-70/PropertyAccessExpression=89, LANG-9/BinaryExpression=1, dependency=6	LANG-17/DeleteExpression=1, LANG-18/PropertyAccessExpression=17, LANG-21/CallExpression=1, LANG-35/NewExpression=6, LANG-45/CallExpression=83, LANG-47/PropertyAccessExpression=7, LANG-56/Identifier=11, LANG-69/AsExpression=7, LANG-70/Identifier=51, LANG-70/PropertyAccessExpression=172, LANG-9/AsExpression=2, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=9, LANG-9/OmittedExpression=1, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3
patterns/apps/meal-orchestrator/meal-logic.ts	rejected	105	0	0	0	1	13	0	n/a	0	n/a	n/a	String.localeCompare=1	LANG-69/AsExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=3, PLAN-63/PropertyAccessExpression=1	-
patterns/apps/person-workbench/main.tsx	rejected	55	0	0	0	0	4	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=4, LANG-45/CallExpression=18, LANG-47/PropertyAccessExpression=3, LANG-56/CallExpression=4, LANG-56/Identifier=1, LANG-70/Identifier=35, LANG-70/PropertyAccessExpression=4, dependency=6	LANG-18/PropertyAccessExpression=14, LANG-35/NewExpression=10, LANG-40/TryStatement=1, LANG-45/CallExpression=28, LANG-47/NewExpression=1, LANG-47/PropertyAccessExpression=11, LANG-56/CallExpression=3, LANG-56/Identifier=8, LANG-68/AmpersandToken=1, LANG-68/BarToken=1, LANG-69/AsExpression=16, LANG-69/NonNullExpression=4, LANG-70/Identifier=87, LANG-70/PropertyAccessExpression=211, LANG-9/OmittedExpression=1, PLAN-63/PropertyAccessExpression=7, TS2307/StringLiteral=1, TS2554=1
patterns/apps/project-list/main.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=1, LANG-56/Identifier=3, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=10	-
patterns/apps/recommend-a-book/agents.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=4	-
patterns/apps/recommend-a-book/invitation.tsx	rejected	21	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=7, LANG-45/CallExpression=11, LANG-69/NonNullExpression=1, LANG-70/CallExpression=3, LANG-70/Identifier=10, LANG-70/PropertyAccessExpression=23, dependency=3	LANG-35/NewExpression=7, LANG-45/CallExpression=6, LANG-56/CallExpression=1, LANG-56/Identifier=6, LANG-70/Identifier=14, LANG-70/PropertyAccessExpression=26
patterns/apps/recommend-a-book/library/main.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-45/CallExpression=4, LANG-56/CallExpression=1, LANG-69/NonNullExpression=2, LANG-70/CallExpression=2, LANG-70/Identifier=12, LANG-70/PropertyAccessExpression=13, dependency=5	LANG-35/NewExpression=19, LANG-45/CallExpression=28, LANG-56/CallExpression=1, LANG-56/Identifier=6, LANG-69/NonNullExpression=1, LANG-70/CallExpression=6, LANG-70/Identifier=30, LANG-70/PropertyAccessExpression=66
patterns/apps/recommend-a-book/privacy.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/apps/recommend-a-book/shared-invitation.tsx	rejected	19	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-45/CallExpression=11, LANG-70/CallExpression=3, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=17, dependency=3	LANG-35/NewExpression=7, LANG-45/CallExpression=6, LANG-56/CallExpression=1, LANG-56/Identifier=6, LANG-70/Identifier=14, LANG-70/PropertyAccessExpression=26
patterns/apps/recommend-a-book/views.tsx	rejected	26	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=7, LANG-45/CallExpression=6, LANG-56/CallExpression=1, LANG-56/Identifier=6, LANG-70/Identifier=9, LANG-70/PropertyAccessExpression=26	-
patterns/apps/redactor/main.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=2, LANG-56/Identifier=1, LANG-69/AsExpression=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=11, LANG-9/CallExpression=1, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=1, dependency=2	CORE-88/RegularExpressionLiteral=4, LANG-45/CallExpression=5, LANG-69/NonNullExpression=1, LANG-70/Identifier=6, LANG-70/NewExpression=3, LANG-70/PropertyAccessExpression=2, LANG-9/Identifier=3, PLAN-63/ElementAccessExpression=3, PLAN-63/PropertyAccessExpression=2, TS2307/StringLiteral=1
patterns/apps/redactor/policy.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=5, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=2, TS2307/StringLiteral=1, dependency=1	CORE-88/RegularExpressionLiteral=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=1, LANG-70/NewExpression=3, LANG-9/Identifier=3, PLAN-63/ElementAccessExpression=3, PLAN-63/PropertyAccessExpression=2
patterns/apps/redactor/redaction.ts	rejected	63	0	0	0	3	5	0	n/a	0	n/a	n/a	RegExpExecArray.0=3, RegExpExecArray.index=1, StringConstructor.fromCharCode=1	CORE-88/RegularExpressionLiteral=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=1, LANG-70/NewExpression=3, LANG-9/Identifier=3, PLAN-63/ElementAccessExpression=3, PLAN-63/PropertyAccessExpression=2	-
patterns/apps/redactor/redactor.tsx	rejected	18	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=7, LANG-56/Identifier=3, LANG-70/Identifier=20, LANG-70/PropertyAccessExpression=20, LANG-9/PropertyAccessExpression=1, dependency=3	CORE-88/RegularExpressionLiteral=4, LANG-35/NewExpression=2, LANG-45/CallExpression=7, LANG-56/Identifier=1, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=12, LANG-70/NewExpression=3, LANG-70/PropertyAccessExpression=13, LANG-9/CallExpression=1, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=1, PLAN-63/ElementAccessExpression=3, PLAN-63/PropertyAccessExpression=2, TS2307/StringLiteral=1
patterns/apps/reward-spinner/main.tsx	rejected	48	0	0	0	0	4	0	n/a	0	n/a	n/a	Date.getDate=1, Date.getFullYear=1, Date.getHours=1, Date.getMinutes=1, Date.getMonth=1	LANG-35/NewExpression=3, LANG-45/CallExpression=12, LANG-47/PropertyAccessExpression=3, LANG-56/Identifier=3, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=29, LANG-9/OmittedExpression=7, PLAN-63/PropertyAccessExpression=5	-
patterns/apps/self-improving-classifier/classifier-logic.ts	rejected	44	0	0	0	1	5	0	n/a	0	n/a	n/a	Error.message=1	LANG-21/CallExpression=1, LANG-40/TryStatement=1, LANG-47/PropertyAccessExpression=4, LANG-69/AsExpression=1, LANG-70/NewExpression=1, LANG-70/PropertyAccessExpression=7, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1	-
patterns/apps/self-improving-classifier/classifier-test-fixture.ts	rejected	12	0	0	0	0	1	0	n/a	0	n/a	n/a	-	dependency=2	LANG-21/CallExpression=1, LANG-40/TryStatement=1, LANG-47/PropertyAccessExpression=4, LANG-69/AsExpression=4, LANG-70/Identifier=5, LANG-70/NewExpression=1, LANG-70/ParenthesizedExpression=3, LANG-70/PropertyAccessExpression=11, LANG-9/Identifier=8, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=6
patterns/apps/self-improving-classifier/main.tsx	rejected	110	0	0	0	5	1	0	n/a	0	n/a	n/a	Date.toLocaleString=1	LANG-17/DeleteExpression=1, LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=9, LANG-45/CallExpression=56, LANG-47/PropertyAccessExpression=5, LANG-56/CallExpression=11, LANG-56/Identifier=10, LANG-70/Identifier=104, LANG-70/PropertyAccessExpression=119, LANG-9/ComputedPropertyName=2, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1, dependency=1	LANG-21/CallExpression=1, LANG-40/TryStatement=1, LANG-47/PropertyAccessExpression=4, LANG-69/AsExpression=1, LANG-70/NewExpression=1, LANG-70/PropertyAccessExpression=7, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1
patterns/apps/shared-note/main.tsx	rejected	71	0	0	0	12	0	0	n/a	0	n/a	n/a	NumberConstructor.MAX_SAFE_INTEGER=1	LANG-35/NewExpression=15, LANG-45/CallExpression=21, LANG-47/PropertyAccessExpression=6, LANG-56/CallExpression=10, LANG-70/Identifier=68, LANG-70/PropertyAccessExpression=124, LANG-9/CallExpression=2, LANG-9/ComputedPropertyName=4, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=4, PLAN-63/PropertyAccessExpression=1, dependency=1	LANG-35/NewExpression=1, LANG-69/NonNullExpression=1, LANG-70/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1
patterns/apps/shared-note/participant-name.ts	rejected	3	0	0	0	0	1	0	n/a	0	n/a	n/a	Uint8Array.length=1	LANG-35/NewExpression=1, LANG-69/NonNullExpression=1, LANG-70/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1	-
patterns/apps/shared-note/test-profile.ts	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1, dependency=2	LANG-35/NewExpression=16, LANG-45/CallExpression=21, LANG-47/PropertyAccessExpression=6, LANG-56/CallExpression=10, LANG-69/NonNullExpression=1, LANG-70/Identifier=68, LANG-70/PropertyAccessExpression=125, LANG-9/CallExpression=2, LANG-9/ComputedPropertyName=4, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=4, PLAN-63/PropertyAccessExpression=2
patterns/apps/shopping-list/main.tsx	rejected	26	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=1, LANG-56/CallExpression=5, LANG-70/Identifier=25, LANG-70/PropertyAccessExpression=30, dependency=1	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=5, LANG-45/CallExpression=13, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=8, LANG-70/Identifier=32, LANG-70/PropertyAccessExpression=60, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=7, PLAN-63/PropertyAccessExpression=1
patterns/apps/smart-rubric/main.tsx	rejected	120	0	0	0	0	5	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=6, LANG-45/CallExpression=12, LANG-56/Identifier=7, LANG-69/NonNullExpression=1, LANG-70/Identifier=18, LANG-70/PropertyAccessExpression=79, LANG-9/Identifier=1	-
patterns/apps/star-chart/main.tsx	rejected	64	0	0	0	0	1	0	n/a	0	n/a	n/a	Date.getDate=3, Date.getDay=1, Date.getFullYear=1, Date.getMonth=2, Date.getTime=2, Date.setDate=1, ReadonlySet.has=1	LANG-35/NewExpression=3, LANG-45/CallExpression=14, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=6, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=21, PLAN-63/PropertyAccessExpression=11	-
patterns/apps/store-mapper/main.tsx	rejected	87	0	0	0	0	9	0	n/a	0	n/a	n/a	String.localeCompare=1	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=5, LANG-45/CallExpression=13, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=8, LANG-70/Identifier=32, LANG-70/PropertyAccessExpression=60, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=7, PLAN-63/PropertyAccessExpression=1	-
patterns/apps/story-weaver/main.tsx	rejected	66	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=10, LANG-45/CallExpression=21, LANG-56/Identifier=10, LANG-70/Identifier=26, LANG-70/PropertyAccessExpression=97, LANG-9/PropertyAccessExpression=2, dependency=1	LANG-68/BarToken=1, LANG-68/LessThanLessThanToken=1, LANG-70/Identifier=1, LANG-71/Identifier=3
patterns/apps/story-weaver/story-logic.ts	rejected	56	0	0	0	0	5	0	n/a	0	n/a	n/a	-	LANG-68/BarToken=1, LANG-68/LessThanLessThanToken=1, LANG-70/Identifier=1, LANG-71/Identifier=3	-
patterns/apps/topic-workbench/main.tsx	rejected	30	0	0	0	0	2	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=4, LANG-35/NewExpression=3, LANG-45/CallExpression=12, LANG-47/PropertyAccessExpression=3, LANG-56/CallExpression=5, LANG-56/Identifier=1, LANG-70/Identifier=34, LANG-70/NewExpression=1, LANG-70/PropertyAccessExpression=7, dependency=6	LANG-18/PropertyAccessExpression=14, LANG-35/NewExpression=10, LANG-40/TryStatement=1, LANG-45/CallExpression=28, LANG-47/NewExpression=1, LANG-47/PropertyAccessExpression=11, LANG-56/CallExpression=3, LANG-56/Identifier=8, LANG-68/AmpersandToken=1, LANG-68/BarToken=1, LANG-69/AsExpression=16, LANG-69/NonNullExpression=4, LANG-70/Identifier=87, LANG-70/PropertyAccessExpression=211, LANG-9/OmittedExpression=1, PLAN-63/PropertyAccessExpression=7, TS2307/StringLiteral=1, TS2554=1
patterns/apps/topics/main.tsx	rejected	16	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=5, LANG-47/PropertyAccessExpression=2, LANG-56/Identifier=3, LANG-70/Identifier=14, LANG-70/PropertyAccessExpression=21, dependency=4	LANG-18/PropertyAccessExpression=6, LANG-35/NewExpression=10, LANG-45/CallExpression=15, LANG-47/PropertyAccessExpression=10, LANG-56/CallExpression=3, LANG-56/Identifier=8, LANG-69/AsExpression=20, LANG-69/NonNullExpression=4, LANG-70/Identifier=90, LANG-70/PropertyAccessExpression=209, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=5, TS2307/StringLiteral=1, TS2554=1
patterns/apps/topics/topic.tsx	rejected	76	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.getDate=1, Date.getHours=1, Date.getMinutes=1, Date.getMonth=1, Error.message=1	LANG-18/PropertyAccessExpression=5, LANG-35/NewExpression=10, LANG-45/CallExpression=13, LANG-47/PropertyAccessExpression=10, LANG-56/CallExpression=3, LANG-56/Identifier=8, LANG-69/AsExpression=16, LANG-69/NonNullExpression=3, LANG-70/Identifier=80, LANG-70/PropertyAccessExpression=184, PLAN-63/PropertyAccessExpression=5, TS2307/StringLiteral=1, TS2554=1, dependency=2	LANG-69/NonNullExpression=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=9, LANG-9/OmittedExpression=1
patterns/apps/weekly-calendar/event.tsx	rejected	29	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toLocaleDateString=1	LANG-35/NewExpression=3, LANG-45/CallExpression=10, LANG-47/PropertyAccessExpression=2, LANG-56/CallExpression=3, LANG-70/Identifier=24, LANG-70/PropertyAccessExpression=33, PLAN-63/PropertyAccessExpression=1	-
patterns/apps/weekly-calendar/main.tsx	rejected	72	0	0	0	0	1	0	n/a	0	n/a	n/a	Date.getTime=2, Date.getUTCDate=1, Date.getUTCDay=1, Date.setUTCDate=1, Date.toISOString=1, Date.toLocaleDateString=2	LANG-35/NewExpression=20, LANG-45/CallExpression=22, LANG-56/CallExpression=5, LANG-56/ElementAccessExpression=3, LANG-56/Identifier=9, LANG-69/NonNullExpression=1, LANG-70/Identifier=41, LANG-70/PropertyAccessExpression=109, PLAN-63/PropertyAccessExpression=8, dependency=1	LANG-35/NewExpression=3, LANG-45/CallExpression=10, LANG-47/PropertyAccessExpression=2, LANG-56/CallExpression=3, LANG-70/Identifier=24, LANG-70/PropertyAccessExpression=33, PLAN-63/PropertyAccessExpression=1
patterns/apps/weekly-calendar/view-walk.ts	rejected	36	0	0	0	0	4	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, Date.getUTCDay=1	LANG-70/Identifier=1, PLAN-63/PropertyAccessExpression=2, dependency=3	LANG-35/NewExpression=23, LANG-45/CallExpression=32, LANG-47/PropertyAccessExpression=2, LANG-56/CallExpression=8, LANG-56/ElementAccessExpression=3, LANG-56/Identifier=9, LANG-69/AsExpression=3, LANG-69/NonNullExpression=1, LANG-70/Identifier=70, LANG-70/ParenthesizedExpression=3, LANG-70/PropertyAccessExpression=146, LANG-9/Identifier=6, PLAN-63/PropertyAccessExpression=14
patterns/apps/work-snapshot/main.tsx	rejected	29	0	0	0	0	2	0	n/a	0	n/a	n/a	Date.toISOString=1, ReadonlySet.has=1	LANG-35/NewExpression=1, LANG-45/CallExpression=4, LANG-47/PropertyAccessExpression=2, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=12, PLAN-63/PropertyAccessExpression=2, dependency=3	LANG-18/PropertyAccessExpression=5, LANG-35/NewExpression=10, LANG-45/CallExpression=13, LANG-47/PropertyAccessExpression=10, LANG-56/CallExpression=3, LANG-56/Identifier=8, LANG-69/AsExpression=16, LANG-69/NonNullExpression=4, LANG-70/Identifier=85, LANG-70/PropertyAccessExpression=193, LANG-9/OmittedExpression=1, PLAN-63/PropertyAccessExpression=5, TS2307/StringLiteral=1, TS2554=1
patterns/dev/catalog/catalog.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6, dependency=75	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=128, LANG-45/CallExpression=38, LANG-56/CallExpression=7, LANG-56/Identifier=17, LANG-69/AnyKeyword=11, LANG-69/AsExpression=1, LANG-69/NonNullExpression=6, LANG-70/ElementAccessExpression=1, LANG-70/Identifier=187, LANG-70/PropertyAccessExpression=82, LANG-9/CallExpression=1, LANG-9/Identifier=6, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=4
patterns/dev/catalog/stories/cf-alert-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=7, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-autocomplete-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-avatar-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-70/Identifier=2, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-badge-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-button-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=6, LANG-56/Identifier=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-calendar-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-card-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-chart-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-chat-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=2, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-checkbox-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-chip-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-code-editor-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=19, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-collapsible-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-copy-button-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-empty-state-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-field-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-grid-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-heading-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-hgroup-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-hover-card-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-hover-reveal-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-hscroll-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-hstack-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-input-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-kbd-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-label-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-list-item-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-loader-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-markdown-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-message-input-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-modal-story.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=6, LANG-56/Identifier=6, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=4, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-picker-story.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=2, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-profile-badge-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-progress-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-radio-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-render-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=4, dependency=1	LANG-70/Identifier=1
patterns/dev/catalog/stories/cf-select-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-separator-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-skeleton-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-slider-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-69/AnyKeyword=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-submit-input-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-svg-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-switch-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-tab-bar-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-tab-list-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-69/AnyKeyword=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-table-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-tabs-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-tags-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-text-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-textarea-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-toast-story.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-56/CallExpression=5, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=10	-
patterns/dev/catalog/stories/cf-toggle-group-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-toggle-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-45/CallExpression=1, LANG-69/AnyKeyword=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-toolbar-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/cf-vgroup-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-vscroll-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/cf-vstack-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/kitchen-sink-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=31, dependency=34	LANG-35/NewExpression=67, LANG-45/CallExpression=1, LANG-56/Identifier=7, LANG-70/Identifier=39, LANG-70/PropertyAccessExpression=7
patterns/dev/catalog/stories/note-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=2, dependency=3	LANG-35/NewExpression=5, LANG-45/CallExpression=29, LANG-56/CallExpression=2, LANG-56/Identifier=7, LANG-69/AnyKeyword=5, LANG-69/AsExpression=1, LANG-69/NonNullExpression=6, LANG-70/Identifier=53, LANG-70/PropertyAccessExpression=51, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3
patterns/dev/catalog/stories/style-tokens-story.tsx	rejected	10	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/theme-sampler-story.tsx	rejected	6	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1, LANG-9/CallExpression=1, dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/stories/vignette-finance-story.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/stories/vignette-mobile-app-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=2, dependency=1	LANG-35/NewExpression=3, LANG-45/CallExpression=1, LANG-56/Identifier=3, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=6, LANG-9/Identifier=1
patterns/dev/catalog/stories/vignette-recipe-story.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/ui/controls/controls.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/ui/controls/index.ts	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	dependency=4	LANG-70/Identifier=4
patterns/dev/catalog/ui/controls/select-control.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/ui/controls/switch-control.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/ui/controls/text-control.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/dev/catalog/ui/sidebar/sidebar.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=1, dependency=75	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=129, LANG-45/CallExpression=37, LANG-56/CallExpression=7, LANG-56/Identifier=18, LANG-69/AnyKeyword=11, LANG-69/AsExpression=1, LANG-69/NonNullExpression=6, LANG-70/ElementAccessExpression=1, LANG-70/Identifier=189, LANG-70/PropertyAccessExpression=87, LANG-9/CallExpression=1, LANG-9/Identifier=6, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=4
patterns/dev/catalog/ui/story-renderer.tsx	rejected	4	0	0	0	1	0	0	n/a	0	n/a	n/a	ObjectConstructor.hasOwn=1	LANG-45/CallExpression=1, LANG-69/AnyKeyword=1, LANG-70/ElementAccessExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=1, dependency=73	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=128, LANG-45/CallExpression=35, LANG-56/CallExpression=7, LANG-56/Identifier=17, LANG-69/AnyKeyword=10, LANG-69/AsExpression=1, LANG-69/NonNullExpression=6, LANG-70/Identifier=184, LANG-70/PropertyAccessExpression=80, LANG-9/CallExpression=1, LANG-9/Identifier=5, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3
patterns/dev/cell-link/cell-link.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=2, dependency=3	LANG-35/NewExpression=5, LANG-45/CallExpression=29, LANG-56/CallExpression=2, LANG-56/Identifier=7, LANG-69/AnyKeyword=5, LANG-69/AsExpression=1, LANG-69/NonNullExpression=6, LANG-70/Identifier=53, LANG-70/PropertyAccessExpression=51, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3
patterns/dev/collaborative-note/main.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=4, dependency=1	LANG-35/NewExpression=1, LANG-69/NonNullExpression=1, LANG-70/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1
patterns/dev/default-app-ben/default-app-ben.tsx	rejected	24	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-45/CallExpression=5, LANG-56/CallExpression=7, LANG-69/AnyKeyword=7, LANG-70/Identifier=48, LANG-70/PropertyAccessExpression=27, dependency=17	LANG-18/PropertyAccessExpression=6, LANG-35/NewExpression=40, LANG-40/TryStatement=2, LANG-45/CallExpression=153, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=19, LANG-56/Identifier=23, LANG-69/AnyKeyword=50, LANG-69/AsExpression=3, LANG-69/NonNullExpression=13, LANG-70/Identifier=332, LANG-70/PropertyAccessExpression=350, LANG-71/Identifier=18, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=26
patterns/dev/experimental/chat-note.tsx	rejected	24	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	LANG-35/NewExpression=7, LANG-45/CallExpression=5, LANG-56/CallExpression=4, LANG-56/Identifier=1, LANG-69/AnyKeyword=14, LANG-69/AsExpression=3, LANG-69/NonNullExpression=2, LANG-70/Identifier=32, LANG-70/PropertyAccessExpression=35, PLAN-63/PropertyAccessExpression=1	-
patterns/dev/experimental/folksonomy-aggregator.tsx	rejected	15	0	0	0	4	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=6, LANG-47/PropertyAccessExpression=1, LANG-53/JsxAttribute=2, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=3, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=3	-
patterns/dev/experimental/folksonomy-demo.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=5, dependency=1	LANG-35/NewExpression=1, LANG-45/CallExpression=3, LANG-47/PropertyAccessExpression=2, LANG-53/JsxAttribute=1, LANG-56/CallExpression=1, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=16, LANG-9/Identifier=1
patterns/dev/experimental/folksonomy-stress-test.tsx	rejected	12	0	0	0	0	0	0	n/a	0	n/a	n/a	Number.toLocaleString=1	LANG-35/NewExpression=9, LANG-45/CallExpression=5, LANG-47/PropertyAccessExpression=6, LANG-53/JsxAttribute=1, LANG-56/ElementAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=12, PLAN-63/PropertyAccessExpression=1, dependency=2	LANG-35/NewExpression=1, LANG-45/CallExpression=9, LANG-47/PropertyAccessExpression=3, LANG-53/JsxAttribute=3, LANG-56/CallExpression=1, LANG-70/Identifier=14, LANG-70/PropertyAccessExpression=19, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=3
patterns/dev/experimental/folksonomy-tags.tsx	rejected	15	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=3, LANG-47/PropertyAccessExpression=2, LANG-53/JsxAttribute=1, LANG-56/CallExpression=1, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=16, LANG-9/Identifier=1	-
patterns/dev/factory-outputs/lot-watch/main.tsx	rejected	146	0	0	0	0	2	0	n/a	0	n/a	n/a	Date.toLocaleDateString=2, Date.toLocaleTimeString=2	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=20, LANG-45/CallExpression=35, LANG-47/PropertyAccessExpression=3, LANG-70/Identifier=37, LANG-70/PropertyAccessExpression=173, PLAN-63/PropertyAccessExpression=4, dependency=3	LANG-18/PropertyAccessExpression=3, LANG-69/AnyKeyword=1, LANG-69/AsExpression=2, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=8, LANG-9/Identifier=1
patterns/dev/factory-outputs/lot-with-coordinator-demo/main.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=2, LANG-69/AsExpression=4, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=7, dependency=5	LANG-18/PropertyAccessExpression=10, LANG-35/NewExpression=74, LANG-45/CallExpression=83, LANG-47/PropertyAccessExpression=5, LANG-69/AnyKeyword=1, LANG-69/AsExpression=2, LANG-70/Identifier=94, LANG-70/PropertyAccessExpression=475, LANG-9/Identifier=2, PLAN-63/PropertyAccessExpression=15
patterns/dev/factory-outputs/parking-coordinator/main.tsx	rejected	214	0	0	0	0	2	0	n/a	0	n/a	n/a	Date.getDate=3, Date.getDay=1, Date.getFullYear=1, Date.getMonth=4, Date.getTime=1, Date.setDate=1	LANG-18/PropertyAccessExpression=5, LANG-35/NewExpression=54, LANG-45/CallExpression=48, LANG-47/PropertyAccessExpression=2, LANG-70/Identifier=52, LANG-70/PropertyAccessExpression=294, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=11, dependency=2	LANG-18/PropertyAccessExpression=3, LANG-69/AnyKeyword=1, LANG-69/AsExpression=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=2, LANG-9/Identifier=1
patterns/dev/factory-outputs/vehicles.ts	rejected	5	0	0	0	1	1	0	n/a	0	n/a	n/a	-	LANG-9/Identifier=1	-
patterns/dev/gideon-tests/array-length-repro.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=2	-
patterns/dev/gideon-tests/computed-array-repro.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=9	-
patterns/dev/gideon-tests/notebook-nest-bug/main.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=3, LANG-56/Identifier=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=15, LANG-70/PropertyAccessExpression=7, dependency=4	LANG-35/NewExpression=20, LANG-45/CallExpression=52, LANG-56/CallExpression=10, LANG-56/Identifier=20, LANG-69/AnyKeyword=7, LANG-69/AsExpression=1, LANG-69/NonNullExpression=7, LANG-70/Identifier=128, LANG-70/PropertyAccessExpression=210, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3
patterns/dev/gideon-tests/proxy-length-repro.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=5	-
patterns/dev/gideon-tests/test-30-fetchjson-dynamic-instantiation.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=7, LANG-53/JsxAttribute=2, LANG-70/Identifier=3	-
patterns/dev/gideon-tests/test-33-computed-projection-writability.tsx	rejected	10	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=6, LANG-47/PropertyAccessExpression=3, LANG-56/CallExpression=3, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=6	-
patterns/dev/gideon-tests/test-cell-equals-diagnostic.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	Function.name=1, Object.constructor=1, ObjectConstructor.getOwnPropertySymbols=1	LANG-47/PropertyAccessExpression=2, LANG-56/CallExpression=4, LANG-70/Identifier=10, LANG-70/PropertyAccessExpression=17, PLAN-63/PropertyAccessExpression=3	-
patterns/dev/gideon-tests/test-cell-equals.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toLocaleTimeString=1	LANG-45/CallExpression=4, LANG-47/NewExpression=1, LANG-56/CallExpression=3, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=14, PLAN-63/PropertyAccessExpression=1	-
patterns/dev/gideon-tests/test-checkbox-computed.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-70/Identifier=1	-
patterns/dev/gideon-tests/test-cross-piece-client.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/CallExpression=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=7	-
patterns/dev/gideon-tests/test-cross-piece-server.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toISOString=1	LANG-47/NewExpression=1, LANG-53/JsxAttribute=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=4, PLAN-63/PropertyAccessExpression=1	-
patterns/dev/gideon-tests/test-generateobject-error-handling.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=4	-
patterns/dev/gideon-tests/test-handler-capture-key-equals.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=8	-
patterns/dev/gideon-tests/test-idempotent-side-effects.tsx	rejected	6	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=4, LANG-56/CallExpression=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=17, LANG-9/ComputedPropertyName=1	-
patterns/dev/gideon-tests/test-llm-dumb-map-generateobject.tsx	rejected	13	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-47/PropertyAccessExpression=2, LANG-53/JsxAttribute=1, LANG-56/CallExpression=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=3	-
patterns/dev/gideon-tests/test-onclick-ifelse-simple-cell-working.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-56/CallExpression=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=2	-
patterns/dev/gideon-tests/test-onclick-toplevel-disabled-working.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-56/CallExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=5	-
patterns/dev/gideon-tests/test-pattern-composition-shared-cells.tsx	rejected	12	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=4, LANG-56/CallExpression=2, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=6	-
patterns/dev/gideon-tests/test-reactive.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=2	-
patterns/dev/gideon-tests/test-reactivity-jsx-automatic.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-53/JsxAttribute=1, LANG-56/CallExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=7	-
patterns/dev/gideon-tests/test-record-key-set-56.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-56/CallExpression=6, LANG-70/Identifier=12, LANG-70/PropertyAccessExpression=7	-
patterns/dev/loom-chat-room-fixture/main.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=1, dependency=19	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=123, LANG-35/NewExpression=59, LANG-40/ThrowStatement=13, LANG-40/TryStatement=7, LANG-45/CallExpression=142, LANG-47/PropertyAccessExpression=11, LANG-56/CallExpression=21, LANG-56/Identifier=25, LANG-56/PropertyAccessExpression=1, LANG-69/AnyKeyword=12, LANG-69/AsExpression=14, LANG-69/NonNullExpression=3, LANG-70/CallExpression=4, LANG-70/Identifier=499, LANG-70/PropertyAccessExpression=787, LANG-71/Identifier=1, LANG-9/AsExpression=1, LANG-9/BinaryExpression=8, LANG-9/CallExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=23, LANG-9/OmittedExpression=4, LANG-9/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=32
patterns/dev/loom-overlay-fixture/main.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=2, dependency=19	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=123, LANG-35/NewExpression=59, LANG-40/ThrowStatement=13, LANG-40/TryStatement=7, LANG-45/CallExpression=142, LANG-47/PropertyAccessExpression=11, LANG-56/CallExpression=21, LANG-56/Identifier=25, LANG-56/PropertyAccessExpression=1, LANG-69/AnyKeyword=12, LANG-69/AsExpression=14, LANG-69/NonNullExpression=3, LANG-70/CallExpression=4, LANG-70/Identifier=499, LANG-70/PropertyAccessExpression=787, LANG-71/Identifier=1, LANG-9/AsExpression=1, LANG-9/BinaryExpression=8, LANG-9/CallExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=23, LANG-9/OmittedExpression=4, LANG-9/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=32
patterns/dev/map-captured-object-spread/map-captured-object-spread.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/dev/nested-map-ifelse-test/nested-map-ifelse-test.tsx	rejected	17	0	0	0	0	3	0	n/a	0	n/a	n/a	Date.toISOString=1	LANG-45/CallExpression=4, LANG-47/NewExpression=1, LANG-56/CallExpression=2, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=11, PLAN-63/PropertyAccessExpression=1	-
patterns/dev/plain-array-callback-locals/main.tsx	rejected	6	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=6	-
patterns/dev/render-test/render-test.tsx	rejected	10	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-56/CallExpression=6, LANG-70/Identifier=13, LANG-70/PropertyAccessExpression=13	-
patterns/dev/scope-bug-computed-vnode-blank/main.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=7, LANG-56/Identifier=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=2	-
patterns/dev/scope-bug-ct1597-forward/MINIMAL-REPRO.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=1	-
patterns/dev/scope-bug-ct1597-reduce/main.tsx	rejected	35	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-47/PropertyAccessExpression=3, LANG-56/Identifier=3, LANG-70/Identifier=13, LANG-70/PropertyAccessExpression=37	-
patterns/dev/self-reference-test/self-reference-test.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=4	-
patterns/dev/test/autosave-test.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toISOString=1	LANG-47/NewExpression=1, LANG-56/CallExpression=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=1	-
patterns/dev/test/cfc-trusted-write/frozen.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=9, LANG-70/PropertyAccessExpression=6	-
patterns/dev/test/cfc-trusted-write/main.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=4	-
patterns/dev/test/cfc-trusted-write/other-writer.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=1, dependency=1	LANG-35/NewExpression=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=4
patterns/dev/test/data-model-test.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.getDate=1, Date.getFullYear=1, Date.getHours=1, Date.getMinutes=1, Date.getMonth=1, Date.getSeconds=1	LANG-40/TryStatement=1, LANG-45/CallExpression=1, LANG-47/NewExpression=1, LANG-56/Identifier=2, LANG-69/AnyKeyword=6, LANG-70/Identifier=7, LANG-70/NewExpression=1, LANG-70/PropertyAccessExpression=14, PLAN-63/PropertyAccessExpression=6	-
patterns/dev/test/inferred-result-scope/main.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=5, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=2	-
patterns/dev/test/input-self/subjects.tsx	rejected	17	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=15, LANG-70/PropertyAccessExpression=1, LANG-9/Identifier=11	-
patterns/dev/test/non-idempotent/accumulator.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=5	-
patterns/dev/test/non-idempotent/set-to-array.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=5	-
patterns/dev/test/non-idempotent/shuffle.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=1, LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=4	-
patterns/dev/test/non-idempotent/timestamp.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=1, LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=4	-
patterns/dev/test/share-space-declassify/policy.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=2, TS2307/StringLiteral=1	-
patterns/dev/test/share-space-declassify/share-live.tsx	rejected	9	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=5, LANG-56/Identifier=1, LANG-69/AsExpression=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=3, TS2307/StringLiteral=1, dependency=2	LANG-45/CallExpression=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=2, TS2307/StringLiteral=2
patterns/dev/test/share-space-declassify/share-owner.tsx	rejected	5	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=2, LANG-56/Identifier=2, LANG-69/AsExpression=1, LANG-70/CallExpression=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=8, LANG-9/ComputedPropertyName=1, dependency=3	LANG-35/NewExpression=1, LANG-45/CallExpression=6, LANG-56/Identifier=1, LANG-69/AsExpression=1, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=5, TS2307/StringLiteral=3
patterns/dev/test/share-space-declassify/share-policy.tsx	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=2, TS2307/StringLiteral=1	-
patterns/dev/test/share-space-declassify/share-readers.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=2, LANG-69/AsExpression=1, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=3, dependency=2	LANG-45/CallExpression=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=2, TS2307/StringLiteral=2
patterns/dev/test/share-space-declassify/share.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=2, LANG-69/AsExpression=1, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=2, dependency=1	LANG-45/CallExpression=1, LANG-70/Identifier=2, TS2307/StringLiteral=1
patterns/dev/test/share-space-declassify/sqlite-source.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-69/AsExpression=2, LANG-70/Identifier=13, LANG-70/PropertyAccessExpression=4, dependency=1	LANG-45/CallExpression=1, LANG-70/Identifier=2, TS2307/StringLiteral=1
patterns/dev/test/silent-computed-crash.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=1	-
patterns/dev/test/static-key-reads/subjects.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=5	-
patterns/dev/test/webhook-test.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-21/CallExpression=1, LANG-35/NewExpression=1, LANG-45/CallExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/dev/test/writer-policy/main.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=2, TS2307/StringLiteral=1	-
patterns/examples/arbitrary-wish-example/main.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-45/CallExpression=1, LANG-69/AsExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=3	-
patterns/examples/array-in-cell-with-remove-editable/main.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-53/JsxAttribute=1, LANG-56/CallExpression=1, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=6	-
patterns/examples/aside/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/examples/cf-chart-demo/main.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toISOString=1, Math.sin=1	LANG-35/NewExpression=1, LANG-45/CallExpression=3, LANG-70/Identifier=1, PLAN-63/PropertyAccessExpression=2	-
patterns/examples/cf-checkbox-cell/main.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=2	-
patterns/examples/cf-code-editor-cell/cf-code-editor-cell.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/examples/cf-picker/main.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=2, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=5, dependency=4	LANG-35/NewExpression=5, LANG-45/CallExpression=31, LANG-56/CallExpression=2, LANG-56/Identifier=8, LANG-69/AnyKeyword=5, LANG-69/AsExpression=1, LANG-69/NonNullExpression=6, LANG-70/Identifier=58, LANG-70/PropertyAccessExpression=56, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3
patterns/examples/cf-render-subpath/cf-render-subpath.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=1	-
patterns/examples/cf-render/main.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-56/CallExpression=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=4	-
patterns/examples/cf-tags/cf-tags.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=1	-
patterns/examples/cfc-agent-prompt-injection-demo/cfc-agent-prompt-injection-demo.tsx	rejected	26	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toISOString=1	LANG-35/NewExpression=6, LANG-45/CallExpression=5, LANG-47/NewExpression=1, LANG-69/AnyKeyword=11, LANG-69/AsExpression=1, LANG-70/Identifier=13, LANG-70/PropertyAccessExpression=19, PLAN-63/PropertyAccessExpression=1, dependency=5	LANG-21/CallExpression=1, LANG-40/TryStatement=1, LANG-45/CallExpression=2, LANG-69/AnyKeyword=5, LANG-69/AsExpression=2, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6, PLAN-63/PropertyAccessExpression=2, TS2307/StringLiteral=2
patterns/examples/cfc-authorized-save/cfc-authorized-save.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/PropertyAccessExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=1, dependency=17	LANG-45/CallExpression=17, LANG-56/Identifier=23, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=65
patterns/examples/cfc-authorship-chat/cfc-authorship-chat.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=6, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=39	-
patterns/examples/cfc-exchange-rules/blessed-computation.tsx	rejected	8	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=12, LANG-70/PropertyAccessExpression=3, TS2307/StringLiteral=1	-
patterns/examples/cfc-exchange-rules/blessed-object.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=10, LANG-70/PropertyAccessExpression=4, TS2307/StringLiteral=1	-
patterns/examples/cfc-exchange-rules/custody-answer-room.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	LANG-40/TryStatement=1, LANG-45/CallExpression=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=4, LANG-71/Identifier=3, PLAN-63/PropertyAccessExpression=1, TS2307/StringLiteral=1	-
patterns/examples/cfc-exchange-rules/custody-projector.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	LANG-40/TryStatement=1, LANG-45/CallExpression=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=2, LANG-71/Identifier=3, PLAN-63/PropertyAccessExpression=1, TS2307/StringLiteral=1	-
patterns/examples/cfc-exchange-rules/direct-release.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=2, TS2307/StringLiteral=1	-
patterns/examples/cfc-exchange-rules/imported-policy.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1, TS2307/StringLiteral=1, dependency=1	LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=2, TS2307/StringLiteral=1
patterns/examples/cfc-exchange-rules/witnessed-chain.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=16, LANG-70/PropertyAccessExpression=6, TS2307/StringLiteral=1	-
patterns/examples/cfc-group-chat-demo/logic.ts	rejected	15	0	0	0	0	0	0	n/a	0	n/a	n/a	Math.imul=2, String.localeCompare=3	LANG-47/PropertyAccessExpression=3, LANG-68/BarEqualsToken=1, LANG-68/BarToken=3, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-69/NonNullExpression=4, LANG-70/Identifier=3, LANG-71/Identifier=6, PLAN-63/PropertyAccessExpression=5	-
patterns/examples/cfc-group-chat-demo/main.tsx	rejected	20	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=11, LANG-56/Identifier=2, LANG-69/AnyKeyword=5, LANG-69/NonNullExpression=5, LANG-70/Identifier=12, LANG-70/PropertyAccessExpression=2, dependency=3	LANG-18/PropertyAccessExpression=16, LANG-45/CallExpression=15, LANG-47/PropertyAccessExpression=3, LANG-56/Identifier=5, LANG-68/BarEqualsToken=1, LANG-68/BarToken=3, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-69/AnyKeyword=7, LANG-69/AsExpression=4, LANG-69/NonNullExpression=4, LANG-70/Identifier=22, LANG-70/PropertyAccessExpression=31, LANG-71/Identifier=6, PLAN-63/PropertyAccessExpression=5
patterns/examples/cfc-group-chat-demo/trusted.tsx	rejected	59	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=13, LANG-45/CallExpression=15, LANG-56/Identifier=5, LANG-69/AnyKeyword=6, LANG-69/AsExpression=2, LANG-70/Identifier=18, LANG-70/PropertyAccessExpression=29, dependency=2	LANG-18/PropertyAccessExpression=3, LANG-47/PropertyAccessExpression=3, LANG-68/BarEqualsToken=1, LANG-68/BarToken=3, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-69/AnyKeyword=1, LANG-69/AsExpression=2, LANG-69/NonNullExpression=4, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=2, LANG-71/Identifier=6, PLAN-63/PropertyAccessExpression=5
patterns/examples/cfc-input-cell-demo/briefing.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=3	-
patterns/examples/cfc-input-cell-demo/seed.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/examples/cfc-render-policy-demo/cfc-render-policy-demo.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=5, LANG-56/Identifier=2, LANG-69/AsExpression=1, LANG-70/Identifier=9, LANG-70/PropertyAccessExpression=7	-
patterns/examples/cfc-row-label-mailbox/cfc-row-label-mailbox.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-56/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=17, LANG-70/PropertyAccessExpression=10	-
patterns/examples/cfc-row-label-records/cfc-row-label-records.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-56/Identifier=1, LANG-70/Identifier=9, LANG-70/PropertyAccessExpression=4	-
patterns/examples/cfc-spec-gallery/cfc-spec-gallery.tsx	rejected	26	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=20, LANG-45/CallExpression=13, LANG-56/Identifier=1, LANG-69/AsExpression=3, LANG-70/Identifier=29, LANG-70/PropertyAccessExpression=51, dependency=17	LANG-45/CallExpression=17, LANG-56/Identifier=23, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=65
patterns/examples/cfc-staged-publish/cfc-staged-publish.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=3, dependency=17	LANG-45/CallExpression=17, LANG-56/Identifier=23, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=65
patterns/examples/cfc-trusted-component-examples/cfc-trusted-component-examples.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=5, dependency=21	LANG-35/NewExpression=317, LANG-45/CallExpression=79, LANG-56/Identifier=64, LANG-69/AsExpression=44, LANG-70/Identifier=297, LANG-70/PropertyAccessExpression=79
patterns/examples/cfc-trusted-component-examples/confirmation-release-examples.tsx	rejected	13	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=16, LANG-45/CallExpression=5, LANG-56/Identifier=4, LANG-70/Identifier=18, LANG-70/PropertyAccessExpression=1, dependency=17	LANG-45/CallExpression=17, LANG-56/Identifier=23, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=65
patterns/examples/cfc-trusted-component-examples/disclaimer-examples.tsx	rejected	42	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=98, LANG-45/CallExpression=21, LANG-56/Identifier=3, LANG-69/AsExpression=1, LANG-70/Identifier=64, LANG-70/PropertyAccessExpression=11	-
patterns/examples/cfc-trusted-component-examples/process-examples.tsx	rejected	13	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=17, LANG-45/CallExpression=5, LANG-56/Identifier=4, LANG-70/Identifier=18, LANG-70/PropertyAccessExpression=1, dependency=17	LANG-45/CallExpression=17, LANG-56/Identifier=23, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=65
patterns/examples/cfc-trusted-component-examples/send-publish-examples.tsx	rejected	65	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=186, LANG-45/CallExpression=31, LANG-56/Identifier=30, LANG-69/AsExpression=43, LANG-70/Identifier=134, LANG-70/PropertyAccessExpression=1, dependency=17	LANG-45/CallExpression=17, LANG-56/Identifier=23, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=65
patterns/examples/cfc-trusted-surfaces/cfc-trusted-surfaces.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=1, dependency=17	LANG-45/CallExpression=17, LANG-56/Identifier=23, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=65
patterns/examples/clock/main.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.getDate=1, Date.getDay=1, Date.getFullYear=1, Date.getHours=1, Date.getMinutes=1, Date.getMonth=1, Date.getSeconds=1	LANG-35/NewExpression=2, LANG-45/CallExpression=3, LANG-70/Identifier=2, PLAN-63/PropertyAccessExpression=7	-
patterns/examples/compiler/compile-failure.ts	rejected	2	0	0	0	0	1	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/examples/compiler/main.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/CallExpression=1, LANG-69/AnyKeyword=1, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=3	-
patterns/examples/counter/main.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-56/Identifier=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=5	-
patterns/examples/do-list/main.tsx	rejected	48	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=2, LANG-45/CallExpression=16, LANG-56/CallExpression=1, LANG-69/AnyKeyword=11, LANG-70/Identifier=29, LANG-70/PropertyAccessExpression=41, dependency=5	LANG-18/PropertyAccessExpression=3, LANG-35/NewExpression=7, LANG-40/TryStatement=2, LANG-45/CallExpression=35, LANG-69/AnyKeyword=14, LANG-69/NonNullExpression=2, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=40, LANG-71/Identifier=18, PLAN-63/PropertyAccessExpression=9
patterns/examples/drag-drop-demo/main.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-56/CallExpression=1, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=4, dependency=1	LANG-45/CallExpression=2, LANG-56/Identifier=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=5
patterns/examples/fair-share/main.tsx	rejected	62	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toISOString=1	LANG-45/CallExpression=21, LANG-47/NewExpression=1, LANG-56/CallExpression=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=54, PLAN-63/PropertyAccessExpression=1, dependency=1	LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6
patterns/examples/fetch-json/main.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-69/AnyKeyword=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=1	-
patterns/examples/fetch-program-test/fetch-program-test.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=3, LANG-70/Identifier=4	-
patterns/examples/form-demo/main.tsx	rejected	17	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=7, LANG-56/CallExpression=2, LANG-56/Identifier=2, LANG-70/Identifier=13, LANG-70/PropertyAccessExpression=31	-
patterns/examples/group-chat-lobby/main.tsx	rejected	14	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=8, LANG-47/PropertyAccessExpression=8, LANG-56/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=17, LANG-71/Identifier=1, dependency=2	LANG-18/PropertyAccessExpression=8, LANG-35/NewExpression=3, LANG-45/CallExpression=30, LANG-47/PropertyAccessExpression=6, LANG-56/CallExpression=6, LANG-70/Identifier=28, LANG-70/PropertyAccessExpression=32
patterns/examples/group-chat-room/group-chat-room.tsx	rejected	53	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=8, LANG-35/NewExpression=3, LANG-45/CallExpression=30, LANG-47/PropertyAccessExpression=6, LANG-56/CallExpression=6, LANG-70/Identifier=24, LANG-70/PropertyAccessExpression=26, dependency=1	LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6
patterns/examples/iframe-cursor-canvas/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=3, dependency=1	LANG-96/NullKeyword=1
patterns/examples/iframe-cursor-canvas/model.ts	rejected	16	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, Math.imul=1	LANG-68/GreaterThanGreaterThanGreaterThanToken=1, LANG-68/LastBinaryOperator=1, PLAN-63/PropertyAccessExpression=2, dependency=2	LANG-35/NewExpression=1, LANG-69/NonNullExpression=1, LANG-70/PropertyAccessExpression=1, LANG-96/NullKeyword=1, PLAN-63/PropertyAccessExpression=1
patterns/examples/iframe-donut-menu/main.tsx	rejected	3	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2, dependency=1	LANG-96/NullKeyword=1
patterns/examples/iframe-verb-list/main.tsx	rejected	5	0	0	0	1	2	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6, LANG-9/PropertyAccessExpression=1	-
patterns/examples/image/main.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=2	-
patterns/examples/indexed-topics/main.tsx	rejected	13	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=3, LANG-56/CallExpression=1, LANG-70/Identifier=14, LANG-70/PropertyAccessExpression=8, TS2322/JsxExpression=1	-
patterns/examples/instantiate-pattern/main.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=2, LANG-69/AnyKeyword=1, LANG-70/Identifier=10, LANG-70/PropertyAccessExpression=4	-
patterns/examples/link-preview/main.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=1	-
patterns/examples/llm/main.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=3	-
patterns/examples/map-demo/main.tsx	rejected	43	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=20, LANG-56/CallExpression=2, LANG-56/Identifier=1, LANG-70/Identifier=19, LANG-70/PropertyAccessExpression=59	-
patterns/examples/math-note/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/examples/mobile-app-demo/main.tsx	rejected	13	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=1, LANG-56/Identifier=3, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=6, LANG-9/Identifier=1	-
patterns/examples/multi-option-selection/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/examples/nested-counter/main.tsx	rejected	12	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=5, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=9	-
patterns/examples/nested-mentionables/nested-mentionables.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-69/AnyKeyword=1, LANG-70/Identifier=2	-
patterns/examples/output_schema/main.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-56/CallExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/examples/pattern-index/main.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=1	-
patterns/examples/phonetic-speller/main.tsx	rejected	6	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=1	-
patterns/examples/profile-aware-writer/main.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=4	-
patterns/examples/profile-group-chat/main.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=6, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=3	-
patterns/examples/profile-roster-live-demo/profile-roster-live-demo.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=4	-
patterns/examples/queue-test/queue-test.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=2	-
patterns/examples/reactive-now/main.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.getHours=1, Date.getMinutes=1, Date.getSeconds=1	LANG-35/NewExpression=4, LANG-45/CallExpression=5, LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=7, PLAN-63/PropertyAccessExpression=3	-
patterns/examples/reading-list/main.tsx	rejected	26	0	0	0	0	1	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	LANG-35/NewExpression=4, LANG-45/CallExpression=8, LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=20, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=1, dependency=1	LANG-45/CallExpression=3, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=11
patterns/examples/reading-list/reading-item-detail.tsx	rejected	7	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=11	-
patterns/examples/router/main.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=3, LANG-70/Identifier=8, dependency=1	LANG-35/NewExpression=1, LANG-45/CallExpression=2, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=5, LANG-9/CallExpression=2
patterns/examples/router/router.tsx	rejected	6	0	0	0	2	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=2, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=5, LANG-9/CallExpression=2	-
patterns/examples/scoped-group-chat/plain-inputs/main.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=2, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=19	-
patterns/examples/scoped-group-chat/writable-inputs/main.tsx	rejected	10	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=1, LANG-56/Identifier=2, LANG-70/Identifier=9, LANG-70/PropertyAccessExpression=29	-
patterns/examples/scoped-user-directory/main.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=9	-
patterns/examples/shared-profile-demo/main.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=2, LANG-70/Identifier=3	-
patterns/examples/shared-profile-roster/main.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=4, dependency=1	LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6
patterns/examples/simple-list/main.tsx	rejected	15	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=3, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=15	-
patterns/examples/suggestable/budget-planner.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=7, LANG-69/AnyKeyword=1, LANG-70/Identifier=3	-
patterns/examples/suggestable/checklist.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=4, LANG-69/AnyKeyword=1, LANG-70/Identifier=3	-
patterns/examples/suggestable/diagram.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=4, LANG-69/AnyKeyword=1, LANG-70/Identifier=3	-
patterns/examples/suggestable/event-list.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=4	-
patterns/examples/suggestable/people-list.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=4	-
patterns/examples/suggestable/question.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=7, LANG-69/AnyKeyword=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=1	-
patterns/examples/suggestable/suggestion.ts	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/examples/suggestable/summary.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=4, LANG-69/AnyKeyword=1, LANG-70/Identifier=3	-
patterns/examples/suggestable/svg-diagram.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=4, LANG-69/AnyKeyword=1, LANG-70/Identifier=3	-
patterns/examples/suggestion-test/suggestion-test.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=3, dependency=12	LANG-18/PropertyAccessExpression=3, LANG-35/NewExpression=8, LANG-40/TryStatement=2, LANG-45/CallExpression=63, LANG-69/AnyKeyword=19, LANG-69/NonNullExpression=2, LANG-70/Identifier=88, LANG-70/PropertyAccessExpression=41, LANG-71/Identifier=18, PLAN-63/PropertyAccessExpression=9
patterns/examples/summary-index-tester/summary-index-tester.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=4, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=1, dependency=2	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=2, LANG-45/CallExpression=11, LANG-70/Identifier=9, LANG-70/PropertyAccessExpression=22, PLAN-63/PropertyAccessExpression=6
patterns/examples/text-swapper/main.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-56/CallExpression=5, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=28	-
patterns/examples/todo-list/main.tsx	rejected	26	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=11, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=12	-
patterns/examples/ui-variants/ui-variants-demo.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/examples/ui-variants/ui-variants-host.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=3, dependency=2	LANG-45/CallExpression=2, LANG-56/Identifier=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=5
patterns/examples/wish-note-example/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-69/NonNullExpression=1, LANG-70/Identifier=2	-
patterns/examples/write-and-run/main.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=6, LANG-56/CallExpression=1, LANG-69/AnyKeyword=1, LANG-70/Identifier=13, LANG-70/PropertyAccessExpression=1	-
patterns/product/collection-naming/allocator.ts	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-69/NonNullExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=3, LANG-9/OmittedExpression=1	-
patterns/product/collection-naming/board.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=3, dependency=4	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=3, LANG-45/CallExpression=3, LANG-56/Identifier=3, LANG-69/AsExpression=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=10, LANG-70/PropertyAccessExpression=35, LANG-9/OmittedExpression=2
patterns/product/collection-naming/item.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-56/Identifier=3, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=15	-
patterns/product/collection-naming/mentionable.ts	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/PropertyAccessExpression=1	-
patterns/product/collection-naming/naming.ts	rejected	13	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=2, LANG-69/AsExpression=4, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=16, LANG-9/OmittedExpression=1, dependency=1	LANG-69/NonNullExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=3, LANG-9/OmittedExpression=1
patterns/product/lobby/lobby.tsx	rejected	42	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=4, LANG-45/CallExpression=16, LANG-56/Identifier=4, LANG-69/AsExpression=3, LANG-69/NonNullExpression=1, LANG-70/Identifier=26, LANG-70/PropertyAccessExpression=24, dependency=1	LANG-18/PropertyAccessExpression=3, LANG-69/AnyKeyword=1, LANG-69/AsExpression=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=2
patterns/product/primitives/amount-ledger.tsx	rejected	22	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-45/CallExpression=11, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=22	-
patterns/product/primitives/bills-this-month.tsx	rejected	36	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=14, LANG-70/Identifier=2	-
patterns/product/primitives/budget-vs-actual.tsx	rejected	31	0	0	0	1	2	0	n/a	0	n/a	n/a	ObjectConstructor.hasOwn=1, ReadonlyMap.get=1	LANG-45/CallExpression=15, LANG-70/Identifier=3, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=2	-
patterns/product/primitives/check-list.tsx	rejected	22	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=7, LANG-56/Identifier=1, LANG-70/Identifier=8, LANG-70/PropertyAccessExpression=24	-
patterns/product/primitives/counter.tsx	rejected	8	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-56/Identifier=3, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=19	-
patterns/product/primitives/demo/atoms-demo.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=2, dependency=6	LANG-35/NewExpression=5, LANG-45/CallExpression=29, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=5, LANG-70/Identifier=27, LANG-70/PropertyAccessExpression=91, PLAN-63/PropertyAccessExpression=1
patterns/product/primitives/dice-roller.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=6	-
patterns/product/primitives/ledger-month-transactions.tsx	rejected	18	0	0	0	0	1	0	n/a	0	n/a	n/a	Error.message=1	LANG-45/CallExpression=11, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=1	-
patterns/product/primitives/mailbox-month-headers.tsx	rejected	18	0	0	0	0	1	0	n/a	0	n/a	n/a	Error.message=1	LANG-45/CallExpression=11, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=1	-
patterns/product/primitives/option-picker.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=3, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=8	-
patterns/product/primitives/sortable-table.tsx	rejected	14	0	0	0	0	0	0	n/a	0	n/a	n/a	String.localeCompare=1	LANG-35/NewExpression=2, LANG-45/CallExpression=3, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=12, PLAN-63/PropertyAccessExpression=1	-
patterns/product/primitives/source-row-count.tsx	rejected	12	0	0	0	0	1	0	n/a	0	n/a	n/a	Error.message=1	LANG-45/CallExpression=8, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=1	-
patterns/product/primitives/spend-by-category.tsx	rejected	18	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=11, LANG-70/Identifier=3	-
patterns/product/workbench/session-key.ts	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=2	-
patterns/product/workbench/sessions.ts	rejected	35	0	0	0	0	2	0	n/a	0	n/a	n/a	String.localeCompare=1	LANG-18/PropertyAccessExpression=2, LANG-45/CallExpression=9, LANG-70/PropertyAccessExpression=15, PLAN-63/PropertyAccessExpression=1, dependency=1	LANG-70/Identifier=2
patterns/product/workbench/start.ts	rejected	23	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toISOString=1	LANG-18/PropertyAccessExpression=7, LANG-40/TryStatement=1, LANG-45/CallExpression=6, LANG-47/NewExpression=1, LANG-47/PropertyAccessExpression=1, LANG-68/AmpersandToken=1, LANG-68/BarToken=1, LANG-70/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=1, dependency=2	LANG-18/PropertyAccessExpression=2, LANG-45/CallExpression=9, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=15, PLAN-63/PropertyAccessExpression=1
patterns/showcase/battleship/multiplayer/main.tsx	rejected	26	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=16, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=2, LANG-70/Identifier=15, LANG-70/PropertyAccessExpression=38, dependency=4	LANG-45/CallExpression=9, LANG-47/PropertyAccessExpression=3, LANG-53/JsxAttribute=6, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=40, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=5, LANG-9/PropertyAccessExpression=2, LANG-9/TemplateExpression=2, LANG-96/NullKeyword=1
patterns/showcase/battleship/multiplayer/room-view.ts	rejected	12	0	0	0	0	1	0	n/a	0	n/a	n/a	-	dependency=5	LANG-47/PropertyAccessExpression=3, LANG-69/AsExpression=3, LANG-70/Identifier=9, LANG-70/ParenthesizedExpression=3, LANG-70/PropertyAccessExpression=11, LANG-9/Identifier=8, LANG-9/PropertyAccessExpression=1, LANG-9/TemplateExpression=1, LANG-96/NullKeyword=1, PLAN-63/PropertyAccessExpression=6
patterns/showcase/battleship/multiplayer/room.tsx	rejected	25	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=9, LANG-53/JsxAttribute=6, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=33, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=3, LANG-9/PropertyAccessExpression=1, LANG-9/TemplateExpression=1, dependency=3	LANG-47/PropertyAccessExpression=3, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=7, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, LANG-9/TemplateExpression=1, LANG-96/NullKeyword=1
patterns/showcase/battleship/multiplayer/schemas.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-96/NullKeyword=1, dependency=2	LANG-47/PropertyAccessExpression=3, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=7, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, LANG-9/TemplateExpression=1
patterns/showcase/battleship/pass-and-play/main.tsx	rejected	25	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=9, LANG-53/JsxAttribute=2, LANG-56/Identifier=4, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=15, LANG-9/PropertyAccessExpression=1, LANG-9/TemplateExpression=1, dependency=1	LANG-47/PropertyAccessExpression=3, LANG-70/PropertyAccessExpression=1, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, LANG-9/TemplateExpression=1
patterns/showcase/battleship/pass-and-play/schemas.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	dependency=1	LANG-47/PropertyAccessExpression=3, LANG-70/PropertyAccessExpression=1, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, LANG-9/TemplateExpression=1
patterns/showcase/battleship/shared/board-view.ts	rejected	7	0	0	0	0	1	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	PLAN-63/PropertyAccessExpression=1, dependency=1	LANG-69/AsExpression=3, LANG-70/Identifier=5, LANG-70/ParenthesizedExpression=3, LANG-70/PropertyAccessExpression=4, LANG-9/Identifier=6, PLAN-63/PropertyAccessExpression=5
patterns/showcase/battleship/shared/constants.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/showcase/battleship/shared/game-logic.tsx	rejected	17	0	0	0	1	1	0	n/a	0	n/a	n/a	-	LANG-47/PropertyAccessExpression=3, LANG-70/PropertyAccessExpression=1, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, LANG-9/TemplateExpression=1	-
patterns/showcase/battleship/shared/types.tsx	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/showcase/card-piles/main.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=4, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=12	-
patterns/showcase/dice/dice-handlers.ts	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=3	-
patterns/showcase/dice/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-56/CallExpression=3, LANG-70/Identifier=5, dependency=1	LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=3
patterns/showcase/iframe-firebreak-commons/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=3	-
patterns/showcase/iframe-firebreak-commons/simulation.ts	rejected	35	0	0	0	0	1	0	n/a	0	n/a	n/a	Error.message=2, Error.stack=1, Math.imul=3, String.localeCompare=6	LANG-40/ThrowStatement=1, LANG-40/TryStatement=1, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=7, LANG-68/LastBinaryOperator=2, LANG-69/AsExpression=3, LANG-70/Identifier=3, LANG-9/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=12	-
patterns/showcase/iframe-impossible-machine/flow-lifecycle.ts	rejected	7	0	0	0	5	0	0	n/a	0	n/a	n/a	-	LANG-17/DeleteExpression=1, LANG-69/AsExpression=1, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=3	-
patterns/showcase/iframe-impossible-machine/interaction.ts	rejected	20	0	0	0	3	0	0	n/a	0	n/a	n/a	Promise.finally=1, Promise.then=2, PromiseConstructor.resolve=5	LANG-17/DeleteExpression=1, LANG-40/TryStatement=2, LANG-41/AsyncKeyword=3, LANG-41/AwaitExpression=4, LANG-41/Identifier=18, LANG-69/NonNullExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=7, LANG-71/Identifier=37, LANG-9/Identifier=3, PLAN-63/PropertyAccessExpression=8	-
patterns/showcase/iframe-impossible-machine/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=3, dependency=1	LANG-96/NullKeyword=1
patterns/showcase/iframe-impossible-machine/model.ts	rejected	22	0	0	0	1	0	0	n/a	0	n/a	n/a	BigInt.toString=1, Math.imul=1, ReadonlyMap.get=2	LANG-68/GreaterThanGreaterThanGreaterThanToken=1, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=2, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=4, dependency=2	LANG-17/DeleteExpression=1, LANG-40/TryStatement=2, LANG-41/AsyncKeyword=3, LANG-41/AwaitExpression=4, LANG-41/Identifier=18, LANG-69/NonNullExpression=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=7, LANG-71/Identifier=37, LANG-9/Identifier=3, LANG-96/NullKeyword=1, PLAN-63/PropertyAccessExpression=8
patterns/showcase/iframe-orbital-salvage-yard/geometry.ts	rejected	14	0	0	0	0	1	0	n/a	0	n/a	n/a	-	dependency=1	LANG-9/Identifier=1
patterns/showcase/iframe-orbital-salvage-yard/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=3, dependency=1	LANG-9/Identifier=1
patterns/showcase/iframe-orbital-salvage-yard/model.ts	rejected	41	0	0	0	6	1	0	n/a	0	n/a	n/a	BigInt.toString=1, Math.PI=1, Math.cos=1, Math.imul=1, Math.sin=1, ObjectConstructor.fromEntries=1, ReadonlySet.has=1, String.localeCompare=3	LANG-40/ThrowStatement=1, LANG-40/TryStatement=1, LANG-41/AsyncKeyword=1, LANG-41/AwaitExpression=4, LANG-41/Identifier=5, LANG-68/GreaterThanGreaterThanGreaterThanToken=1, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=5, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=7, LANG-9/Identifier=4, LANG-9/OmittedExpression=1, LANG-9/PropertyAccessExpression=4, PLAN-63/PropertyAccessExpression=10, dependency=1	LANG-9/Identifier=1
patterns/showcase/iframe-ring-loops/frame.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=5, dependency=1	LANG-96/NullKeyword=1
patterns/showcase/iframe-ring-loops/main.tsx	rejected	18	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=16, LANG-70/PropertyAccessExpression=20, LANG-9/ComputedPropertyName=1, dependency=4	LANG-35/NewExpression=17, LANG-40/ThrowStatement=16, LANG-40/TryStatement=1, LANG-68/GreaterThanGreaterThanGreaterThanToken=1, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=1, LANG-9/OmittedExpression=1, LANG-96/NullKeyword=1, PLAN-63/PropertyAccessExpression=9
patterns/showcase/iframe-ring-loops/model.ts	rejected	74	0	0	0	2	2	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=4, Math.PI=1, Math.atan2=1, Math.imul=1, String.localeCompare=1	LANG-35/NewExpression=15, LANG-40/ThrowStatement=16, LANG-40/TryStatement=1, LANG-68/GreaterThanGreaterThanGreaterThanToken=1, LANG-68/LastBinaryOperator=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=1, LANG-9/OmittedExpression=1, PLAN-63/PropertyAccessExpression=8, dependency=2	LANG-35/NewExpression=1, LANG-69/NonNullExpression=1, LANG-70/PropertyAccessExpression=1, LANG-96/NullKeyword=1, PLAN-63/PropertyAccessExpression=1
patterns/showcase/iframe-shared-tape-lab/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=3, dependency=1	LANG-96/NullKeyword=2
patterns/showcase/iframe-shared-tape-lab/model.ts	rejected	20	0	0	0	0	0	0	n/a	0	n/a	n/a	DataView.setInt16=1, DataView.setUint16=4, DataView.setUint32=5, DataView.setUint8=1, Math.PI=5, Math.imul=1, Math.sin=6, ObjectConstructor.fromEntries=1, ObjectConstructor.hasOwn=1, PromiseConstructor.all=1	LANG-35/NewExpression=2, LANG-41/AsyncKeyword=1, LANG-41/AwaitExpression=1, LANG-41/Identifier=3, LANG-68/GreaterThanGreaterThanGreaterThanToken=1, LANG-69/NonNullExpression=1, LANG-70/PropertyAccessExpression=2, LANG-9/Identifier=4, PLAN-63/PropertyAccessExpression=26, dependency=1	LANG-96/NullKeyword=2
patterns/showcase/iframe-signal-atlas/main.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=6, dependency=1	LANG-96/NullKeyword=1
patterns/showcase/iframe-signal-atlas/model.ts	rejected	17	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-41/AsyncKeyword=2, LANG-41/AwaitExpression=3, LANG-41/Identifier=8, LANG-70/Identifier=6, dependency=1	LANG-96/NullKeyword=1
patterns/showcase/inductor/lofi/history-card.tsx	rejected	6	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-70/Identifier=1, dependency=3	LANG-21/CallExpression=2, LANG-40/ThrowStatement=3, LANG-40/TryStatement=4, LANG-47/PropertyAccessExpression=4, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=4, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=3, LANG-70/NewExpression=4, LANG-70/PropertyAccessExpression=7, LANG-71/Identifier=30, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=11
patterns/showcase/inductor/lofi/induction.ts	rejected	66	0	0	0	2	8	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, ObjectConstructor.fromEntries=1	LANG-21/CallExpression=1, LANG-70/Identifier=1, LANG-70/NewExpression=2, LANG-9/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=2, dependency=2	LANG-21/CallExpression=1, LANG-40/ThrowStatement=3, LANG-40/TryStatement=4, LANG-47/PropertyAccessExpression=4, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=4, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=2, LANG-70/NewExpression=2, LANG-70/PropertyAccessExpression=7, LANG-71/Identifier=30, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=9
patterns/showcase/inductor/lofi/items-card.tsx	rejected	9	0	0	0	3	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=5, LANG-56/Identifier=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=4, LANG-9/PropertyAccessExpression=3, dependency=3	LANG-21/CallExpression=2, LANG-40/ThrowStatement=3, LANG-40/TryStatement=4, LANG-47/PropertyAccessExpression=4, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=4, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=3, LANG-70/NewExpression=4, LANG-70/PropertyAccessExpression=7, LANG-71/Identifier=30, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=11
patterns/showcase/inductor/lofi/lofi-inductor-test-fixture.ts	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	dependency=1	LANG-40/ThrowStatement=3, LANG-40/TryStatement=3, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=2, LANG-70/NewExpression=1, LANG-71/Identifier=30, PLAN-63/PropertyAccessExpression=8
patterns/showcase/inductor/lofi/main.tsx	rejected	42	0	0	0	1	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	LANG-35/NewExpression=1, LANG-45/CallExpression=18, LANG-47/PropertyAccessExpression=5, LANG-56/Identifier=1, LANG-70/Identifier=25, LANG-70/PropertyAccessExpression=78, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=1, dependency=10	LANG-18/PropertyAccessExpression=1, LANG-21/CallExpression=2, LANG-35/NewExpression=5, LANG-40/ThrowStatement=3, LANG-40/TryStatement=4, LANG-45/CallExpression=35, LANG-47/PropertyAccessExpression=5, LANG-56/Identifier=3, LANG-68/AmpersandToken=17, LANG-68/BarToken=29, LANG-68/CaretToken=17, LANG-68/GreaterThanGreaterThanGreaterThanToken=15, LANG-68/GreaterThanGreaterThanToken=6, LANG-68/LessThanLessThanToken=7, LANG-68/PrefixUnaryExpression=1, LANG-69/AsExpression=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=17, LANG-70/NewExpression=4, LANG-70/PropertyAccessExpression=37, LANG-71/Identifier=30, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=6, PLAN-63/PropertyAccessExpression=13, TS2307/StringLiteral=1
patterns/showcase/inductor/lofi/pool-card.tsx	rejected	19	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=11, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=3, dependency=3	LANG-21/CallExpression=2, LANG-40/ThrowStatement=3, LANG-40/TryStatement=4, LANG-47/PropertyAccessExpression=4, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=4, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=3, LANG-70/NewExpression=4, LANG-70/PropertyAccessExpression=7, LANG-71/Identifier=30, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=11
patterns/showcase/inductor/lofi/rules-card.tsx	rejected	18	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=11, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=4, dependency=3	LANG-21/CallExpression=2, LANG-40/ThrowStatement=3, LANG-40/TryStatement=4, LANG-47/PropertyAccessExpression=4, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=4, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=3, LANG-70/NewExpression=4, LANG-70/PropertyAccessExpression=7, LANG-71/Identifier=30, LANG-9/Identifier=2, LANG-9/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=11
patterns/showcase/inductor/lofi/settings-card.tsx	rejected	7	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=4, LANG-56/Identifier=2, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=11	-
patterns/showcase/inductor/pool/consensus.ts	rejected	21	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=2	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=1, LANG-68/AmpersandToken=17, LANG-68/BarToken=29, LANG-68/CaretToken=13, LANG-68/GreaterThanGreaterThanGreaterThanToken=11, LANG-68/GreaterThanGreaterThanToken=6, LANG-68/LessThanLessThanToken=7, LANG-68/PrefixUnaryExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=1, PLAN-63/PropertyAccessExpression=2, dependency=1	LANG-40/ThrowStatement=3, LANG-40/TryStatement=3, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=2, LANG-70/NewExpression=1, LANG-71/Identifier=30, PLAN-63/PropertyAccessExpression=8
patterns/showcase/inductor/pool/inductor-pool-test-fixture.ts	rejected	7	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=7, dependency=3	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=1, LANG-40/ThrowStatement=3, LANG-40/TryStatement=3, LANG-45/CallExpression=2, LANG-47/PropertyAccessExpression=1, LANG-68/AmpersandToken=17, LANG-68/BarToken=29, LANG-68/CaretToken=17, LANG-68/GreaterThanGreaterThanGreaterThanToken=15, LANG-68/GreaterThanGreaterThanToken=6, LANG-68/LessThanLessThanToken=7, LANG-68/PrefixUnaryExpression=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=8, LANG-70/NewExpression=1, LANG-70/PropertyAccessExpression=8, LANG-71/Identifier=30, PLAN-63/PropertyAccessExpression=10, TS2307/StringLiteral=1
patterns/showcase/inductor/pool/main.tsx	rejected	11	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=6, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=1, dependency=3	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=1, LANG-40/ThrowStatement=3, LANG-40/TryStatement=3, LANG-45/CallExpression=2, LANG-47/PropertyAccessExpression=1, LANG-68/AmpersandToken=17, LANG-68/BarToken=29, LANG-68/CaretToken=17, LANG-68/GreaterThanGreaterThanGreaterThanToken=15, LANG-68/GreaterThanGreaterThanToken=6, LANG-68/LessThanLessThanToken=7, LANG-68/PrefixUnaryExpression=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=8, LANG-70/NewExpression=1, LANG-70/PropertyAccessExpression=8, LANG-71/Identifier=30, PLAN-63/PropertyAccessExpression=10, TS2307/StringLiteral=1
patterns/showcase/inductor/pool/pool-policy.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=8, TS2307/StringLiteral=1, dependency=2	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=1, LANG-40/ThrowStatement=3, LANG-40/TryStatement=3, LANG-68/AmpersandToken=17, LANG-68/BarToken=29, LANG-68/CaretToken=17, LANG-68/GreaterThanGreaterThanGreaterThanToken=15, LANG-68/GreaterThanGreaterThanToken=6, LANG-68/LessThanLessThanToken=7, LANG-68/PrefixUnaryExpression=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=3, LANG-70/NewExpression=1, LANG-71/Identifier=30, PLAN-63/PropertyAccessExpression=10
patterns/showcase/inductor/shared/rule-grammar.ts	rejected	65	0	0	0	0	3	0	n/a	0	n/a	n/a	Error.message=1, Error.name=3, Math.imul=2, StringConstructor.fromCharCode=2	LANG-40/ThrowStatement=3, LANG-40/TryStatement=3, LANG-68/CaretToken=4, LANG-68/GreaterThanGreaterThanGreaterThanToken=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=2, LANG-70/NewExpression=1, LANG-71/Identifier=30, PLAN-63/PropertyAccessExpression=8	-
patterns/showcase/scrabble/main.tsx	rejected	97	0	0	0	1	4	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=4, LANG-45/CallExpression=17, LANG-47/PropertyAccessExpression=9, LANG-56/Identifier=4, LANG-70/Identifier=21, LANG-70/PropertyAccessExpression=115, LANG-71/Identifier=1, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=2	-
patterns/showcase/wordsearch/generator.ts	rejected	50	0	0	0	0	2	0	n/a	0	n/a	n/a	Math.imul=2	LANG-35/NewExpression=2, LANG-40/ThrowStatement=1, LANG-68/BarToken=2, LANG-68/CaretToken=3, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=1, LANG-71/Identifier=3, PLAN-63/PropertyAccessExpression=2	-
patterns/showcase/wordsearch/main.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=4, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=3, dependency=4	LANG-35/NewExpression=3, LANG-40/ThrowStatement=2, LANG-45/CallExpression=25, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=2, LANG-68/BarToken=2, LANG-68/CaretToken=3, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=27, LANG-71/Identifier=3, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=2
patterns/showcase/wordsearch/pdf.ts	rejected	33	0	0	0	1	3	0	n/a	0	n/a	n/a	-	LANG-9/Identifier=1, dependency=1	LANG-35/NewExpression=2, LANG-40/ThrowStatement=1, LANG-68/BarToken=2, LANG-68/CaretToken=3, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=1, LANG-71/Identifier=3, PLAN-63/PropertyAccessExpression=2
patterns/showcase/wordsearch/play.tsx	rejected	28	0	0	0	0	2	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-40/ThrowStatement=1, LANG-45/CallExpression=15, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=24, dependency=1	LANG-35/NewExpression=2, LANG-40/ThrowStatement=1, LANG-68/BarToken=2, LANG-68/CaretToken=3, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=1, LANG-71/Identifier=3, PLAN-63/PropertyAccessExpression=2
patterns/showcase/wordsearch/view.ts	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	dependency=1	LANG-35/NewExpression=2, LANG-40/ThrowStatement=1, LANG-68/BarToken=2, LANG-68/CaretToken=3, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=1, LANG-71/Identifier=3, PLAN-63/PropertyAccessExpression=2
patterns/showcase/wordsearch/wordsearch.tsx	rejected	20	0	0	0	0	2	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=10, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=3, dependency=2	LANG-35/NewExpression=2, LANG-40/ThrowStatement=1, LANG-68/BarToken=2, LANG-68/CaretToken=3, LANG-68/GreaterThanGreaterThanGreaterThanToken=6, LANG-68/LastBinaryOperator=1, LANG-69/NonNullExpression=2, LANG-70/Identifier=1, LANG-71/Identifier=3, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=2
patterns/system/agent-queue/agent-queue.tsx	rejected	9	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=2, LANG-45/CallExpression=4, LANG-56/CallExpression=1, LANG-69/AnyKeyword=3, LANG-69/AsExpression=2, LANG-70/Identifier=12, LANG-70/PropertyAccessExpression=10, dependency=1	LANG-45/CallExpression=10, LANG-47/NewExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=11, PLAN-63/PropertyAccessExpression=2
patterns/system/agent-run/agent-run.tsx	rejected	15	0	0	0	0	1	0	n/a	0	n/a	n/a	Date.toISOString=1, DateConstructor.parse=1	LANG-45/CallExpression=10, LANG-47/NewExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=11, PLAN-63/PropertyAccessExpression=2	-
patterns/system/backlinks-index/backlinks-index.tsx	rejected	15	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=3, String.toString=1	LANG-35/NewExpression=1, LANG-45/CallExpression=6, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=19, PLAN-63/PropertyAccessExpression=4	-
patterns/system/cfc/admin/mod.ts	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=3, LANG-69/AnyKeyword=1, LANG-69/AsExpression=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=2	-
patterns/system/cfc/prompt-injection/atoms.ts	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/PropertyAccessExpression=6, TS2307/StringLiteral=1	-
patterns/system/cfc/prompt-injection/mod.ts	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	dependency=5	LANG-21/CallExpression=1, LANG-40/TryStatement=1, LANG-45/CallExpression=2, LANG-69/AnyKeyword=5, LANG-69/AsExpression=2, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6, PLAN-63/PropertyAccessExpression=2, TS2307/StringLiteral=2
patterns/system/cfc/prompt-injection/prompt.ts	rejected	2	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-69/AnyKeyword=1	-
patterns/system/cfc/prompt-injection/result-schema.ts	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=2	LANG-21/CallExpression=1, LANG-40/TryStatement=1, LANG-69/AnyKeyword=1, LANG-69/AsExpression=2, PLAN-63/PropertyAccessExpression=2	-
patterns/system/cfc/prompt-injection/schemas.ts	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	TS2307/StringLiteral=1	-
patterns/system/cfc/prompt-injection/sub-agent.tsx	rejected	3	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=2, LANG-69/AnyKeyword=3, LANG-70/Identifier=4, dependency=1	LANG-21/CallExpression=1, LANG-40/TryStatement=1, LANG-69/AnyKeyword=1, LANG-69/AsExpression=2, PLAN-63/PropertyAccessExpression=2
patterns/system/cfc/prompt-injection/tools.ts	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	dependency=1	TS2307/StringLiteral=1
patterns/system/cfc/trusted-surfaces/audience-publish.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=2, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=6	-
patterns/system/cfc/trusted-surfaces/conversation-send.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=4	-
patterns/system/cfc/trusted-surfaces/direct-command.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=3, LANG-70/Identifier=7, LANG-70/PropertyAccessExpression=8	-
patterns/system/cfc/trusted-surfaces/disclaimer-ack.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/system/cfc/trusted-surfaces/fact-check-gate.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/system/cfc/trusted-surfaces/forward.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=2, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=6	-
patterns/system/cfc/trusted-surfaces/long-running-job.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=2, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=6	-
patterns/system/cfc/trusted-surfaces/mod.ts	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	dependency=17	LANG-45/CallExpression=17, LANG-56/Identifier=23, LANG-70/Identifier=63, LANG-70/PropertyAccessExpression=65
patterns/system/cfc/trusted-surfaces/provenance-review.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/system/cfc/trusted-surfaces/publish.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=4	-
patterns/system/cfc/trusted-surfaces/recipient-confirm.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=3	-
patterns/system/cfc/trusted-surfaces/redacted-release.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=3	-
patterns/system/cfc/trusted-surfaces/review.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=4	-
patterns/system/cfc/trusted-surfaces/safe-link.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=2, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=4	-
patterns/system/cfc/trusted-surfaces/save-draft.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=4	-
patterns/system/cfc/trusted-surfaces/save.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/system/cfc/trusted-surfaces/share-policy.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=3	-
patterns/system/cfc/trusted-surfaces/song-id-recording.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/system/chatbot/main.tsx	rejected	11	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=4, LANG-56/CallExpression=1, LANG-69/AnyKeyword=4, LANG-69/AsExpression=1, LANG-70/Identifier=14, LANG-70/PropertyAccessExpression=5, dependency=2	LANG-35/NewExpression=1, LANG-45/CallExpression=6, LANG-69/AnyKeyword=1, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=19, PLAN-63/PropertyAccessExpression=4
patterns/system/common-fabric/common-fabric.tsx	rejected	25	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-40/TryStatement=2, LANG-45/CallExpression=7, LANG-69/AnyKeyword=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=27, LANG-70/PropertyAccessExpression=5, LANG-71/Identifier=18, dependency=1	LANG-35/NewExpression=1, LANG-45/CallExpression=6, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=19, PLAN-63/PropertyAccessExpression=4
patterns/system/default-app/default-app.tsx	rejected	23	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-45/CallExpression=8, LANG-56/CallExpression=6, LANG-69/AnyKeyword=2, LANG-70/Identifier=32, LANG-70/PropertyAccessExpression=20, dependency=9	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=22, LANG-45/CallExpression=64, LANG-56/CallExpression=10, LANG-56/Identifier=20, LANG-69/AnyKeyword=7, LANG-69/AsExpression=1, LANG-69/NonNullExpression=7, LANG-70/Identifier=142, LANG-70/PropertyAccessExpression=239, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=9
patterns/system/fabrichat/adapter.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=4, LANG-70/Identifier=1, dependency=6	CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=20, LANG-35/NewExpression=16, LANG-45/CallExpression=28, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=9, LANG-69/AnyKeyword=8, LANG-69/NonNullExpression=1, LANG-70/Identifier=109, LANG-70/PropertyAccessExpression=155, LANG-9/Identifier=2, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=6
patterns/system/fabrichat/logic.ts	rejected	12	0	0	0	0	2	0	n/a	0	n/a	n/a	ObjectConstructor.fromEntries=2	CORE-88/NewExpression=1, LANG-18/PropertyAccessExpression=2, LANG-70/Identifier=1, PLAN-63/PropertyAccessExpression=2	-
patterns/system/fabrichat/manager.tsx	rejected	139	0	0	0	12	1	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, ObjectConstructor.fromEntries=2, ReadonlySet.has=1	LANG-18/PropertyAccessExpression=45, LANG-35/NewExpression=5, LANG-45/CallExpression=18, LANG-47/PropertyAccessExpression=3, LANG-56/CallExpression=3, LANG-56/Identifier=2, LANG-56/PropertyAccessExpression=1, LANG-69/AsExpression=8, LANG-70/CallExpression=3, LANG-70/Identifier=102, LANG-70/PropertyAccessExpression=139, LANG-9/BinaryExpression=8, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=10, LANG-9/OmittedExpression=2, LANG-9/PropertyAccessExpression=1, PLAN-63/PropertyAccessExpression=4, dependency=15	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=78, LANG-35/NewExpression=50, LANG-40/ThrowStatement=13, LANG-40/TryStatement=6, LANG-45/CallExpression=110, LANG-47/PropertyAccessExpression=8, LANG-56/CallExpression=16, LANG-56/Identifier=23, LANG-69/AnyKeyword=11, LANG-69/AsExpression=6, LANG-69/NonNullExpression=1, LANG-70/CallExpression=1, LANG-70/Identifier=334, LANG-70/PropertyAccessExpression=502, LANG-71/Identifier=1, LANG-9/AsExpression=1, LANG-9/CallExpression=1, LANG-9/Identifier=13, LANG-9/OmittedExpression=2, LANG-9/PropertyAccessExpression=8, PLAN-63/PropertyAccessExpression=24
patterns/system/fabrichat/message-row.tsx	rejected	33	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=4, LANG-35/NewExpression=2, LANG-45/CallExpression=11, LANG-56/CallExpression=3, LANG-56/Identifier=12, LANG-70/Identifier=23, LANG-70/PropertyAccessExpression=35, dependency=15	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=119, LANG-35/NewExpression=53, LANG-40/ThrowStatement=13, LANG-40/TryStatement=6, LANG-45/CallExpression=117, LANG-47/PropertyAccessExpression=11, LANG-56/CallExpression=16, LANG-56/Identifier=13, LANG-56/PropertyAccessExpression=1, LANG-69/AnyKeyword=11, LANG-69/AsExpression=14, LANG-69/NonNullExpression=1, LANG-70/CallExpression=4, LANG-70/Identifier=413, LANG-70/PropertyAccessExpression=606, LANG-71/Identifier=1, LANG-9/AsExpression=1, LANG-9/BinaryExpression=8, LANG-9/CallExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=23, LANG-9/OmittedExpression=4, LANG-9/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=28
patterns/system/fabrichat/placement.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=3, LANG-45/CallExpression=9, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6, dependency=5	CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=17, LANG-35/NewExpression=16, LANG-45/CallExpression=19, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=9, LANG-69/AnyKeyword=8, LANG-69/NonNullExpression=1, LANG-70/Identifier=105, LANG-70/PropertyAccessExpression=149, LANG-9/Identifier=2, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=6
patterns/system/fabrichat/room-records.tsx	rejected	82	0	0	0	1	0	0	n/a	0	n/a	n/a	ObjectConstructor.fromEntries=1, ObjectConstructor.hasOwn=2	LANG-18/PropertyAccessExpression=23, LANG-35/NewExpression=1, LANG-47/PropertyAccessExpression=1, LANG-69/AsExpression=3, LANG-70/Identifier=40, LANG-70/PropertyAccessExpression=138, LANG-71/Identifier=1, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=3, dependency=15	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=100, LANG-35/NewExpression=54, LANG-40/ThrowStatement=13, LANG-40/TryStatement=6, LANG-45/CallExpression=128, LANG-47/PropertyAccessExpression=10, LANG-56/CallExpression=19, LANG-56/Identifier=25, LANG-56/PropertyAccessExpression=1, LANG-69/AnyKeyword=11, LANG-69/AsExpression=11, LANG-69/NonNullExpression=1, LANG-70/CallExpression=4, LANG-70/Identifier=396, LANG-70/PropertyAccessExpression=503, LANG-9/AsExpression=1, LANG-9/BinaryExpression=8, LANG-9/CallExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=22, LANG-9/OmittedExpression=4, LANG-9/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=25
patterns/system/fabrichat/room-test-fixture.ts	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=2, dependency=16	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=123, LANG-35/NewExpression=55, LANG-40/ThrowStatement=13, LANG-40/TryStatement=6, LANG-45/CallExpression=128, LANG-47/PropertyAccessExpression=11, LANG-56/CallExpression=19, LANG-56/Identifier=25, LANG-56/PropertyAccessExpression=1, LANG-69/AnyKeyword=11, LANG-69/AsExpression=14, LANG-69/NonNullExpression=1, LANG-70/CallExpression=4, LANG-70/Identifier=436, LANG-70/PropertyAccessExpression=641, LANG-71/Identifier=1, LANG-9/AsExpression=1, LANG-9/BinaryExpression=8, LANG-9/CallExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=23, LANG-9/OmittedExpression=4, LANG-9/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=28
patterns/system/fabrichat/room.tsx	rejected	116	0	0	0	8	0	0	n/a	0	n/a	n/a	Error.message=1, ObjectConstructor.fromEntries=2, ReadonlyMap.get=1	LANG-18/PropertyAccessExpression=13, LANG-35/NewExpression=16, LANG-40/TryStatement=1, LANG-45/CallExpression=64, LANG-56/CallExpression=3, LANG-56/Identifier=11, LANG-70/Identifier=72, LANG-70/PropertyAccessExpression=82, LANG-9/CallExpression=1, LANG-9/Identifier=3, LANG-9/PropertyAccessExpression=4, PLAN-63/PropertyAccessExpression=4, dependency=15	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=110, LANG-35/NewExpression=39, LANG-40/ThrowStatement=13, LANG-40/TryStatement=5, LANG-45/CallExpression=64, LANG-47/PropertyAccessExpression=11, LANG-56/CallExpression=16, LANG-56/Identifier=14, LANG-56/PropertyAccessExpression=1, LANG-69/AnyKeyword=11, LANG-69/AsExpression=14, LANG-69/NonNullExpression=1, LANG-70/CallExpression=4, LANG-70/Identifier=364, LANG-70/PropertyAccessExpression=559, LANG-71/Identifier=1, LANG-9/AsExpression=1, LANG-9/BinaryExpression=8, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=20, LANG-9/OmittedExpression=4, LANG-9/PropertyAccessExpression=5, PLAN-63/PropertyAccessExpression=24
patterns/system/fabrichat/schemas.tsx	rejected	16	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=2, LANG-70/Identifier=3, dependency=4	CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=17, LANG-35/NewExpression=14, LANG-45/CallExpression=19, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=9, LANG-69/AnyKeyword=8, LANG-69/NonNullExpression=1, LANG-70/Identifier=102, LANG-70/PropertyAccessExpression=149, LANG-9/Identifier=2, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=6
patterns/system/fabrifile/names.ts	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	CORE-88/RegularExpressionLiteral=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=2	-
patterns/system/fabrifile/schemas.tsx	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1	-
patterns/system/fabrifile/store.tsx	rejected	31	0	0	0	0	0	0	n/a	0	n/a	n/a	ObjectConstructor.fromEntries=1	LANG-45/CallExpression=4, LANG-47/PropertyAccessExpression=1, LANG-70/Identifier=28, LANG-70/PropertyAccessExpression=51, PLAN-63/PropertyAccessExpression=1, dependency=2	CORE-88/RegularExpressionLiteral=1, LANG-35/NewExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=2
patterns/system/fabrifile/view.tsx	rejected	29	0	0	0	1	0	0	n/a	0	n/a	n/a	ObjectConstructor.fromEntries=1	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=1, LANG-45/CallExpression=15, LANG-47/PropertyAccessExpression=2, LANG-56/CallExpression=1, LANG-70/Identifier=16, LANG-70/PropertyAccessExpression=20, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=1, dependency=1	LANG-35/NewExpression=1
patterns/system/favorites-manager/favorites-manager.tsx	rejected	5	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-56/CallExpression=1, LANG-69/NonNullExpression=3, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=8	-
patterns/system/home/home.tsx	rejected	19	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toLocaleString=1	LANG-35/NewExpression=19, LANG-45/CallExpression=9, LANG-56/CallExpression=1, LANG-56/Identifier=1, LANG-69/AsExpression=2, LANG-70/Identifier=46, LANG-70/PropertyAccessExpression=62, LANG-9/Identifier=1, PLAN-63/PropertyAccessExpression=1, dependency=24	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=131, LANG-35/NewExpression=69, LANG-40/ThrowStatement=13, LANG-40/TryStatement=6, LANG-45/CallExpression=164, LANG-47/NewExpression=1, LANG-47/PropertyAccessExpression=15, LANG-56/CallExpression=32, LANG-56/Identifier=29, LANG-56/PropertyAccessExpression=1, LANG-69/AnyKeyword=14, LANG-69/AsExpression=16, LANG-69/NonNullExpression=4, LANG-70/CallExpression=5, LANG-70/Identifier=558, LANG-70/PropertyAccessExpression=751, LANG-71/Identifier=1, LANG-9/AsExpression=1, LANG-9/BinaryExpression=8, LANG-9/CallExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=26, LANG-9/OmittedExpression=4, LANG-9/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=34
patterns/system/journal/main.tsx	rejected	10	0	0	0	2	0	0	n/a	0	n/a	n/a	Date.getTime=2, Date.toLocaleDateString=1	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=2, LANG-45/CallExpression=3, LANG-56/CallExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=1, LANG-9/Identifier=2, PLAN-63/PropertyAccessExpression=3	-
patterns/system/knowledge-graph/main.tsx	rejected	43	0	0	0	0	2	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, String.toString=3	LANG-45/CallExpression=15, LANG-56/CallExpression=2, LANG-69/AnyKeyword=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=18, LANG-70/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=4, dependency=1	LANG-35/NewExpression=1, LANG-45/CallExpression=6, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=19, PLAN-63/PropertyAccessExpression=4
patterns/system/loom/admission.tsx	rejected	18	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=3, LANG-40/TryStatement=1, LANG-70/Identifier=11, LANG-70/PropertyAccessExpression=17, dependency=6	CORE-88/RegularExpressionLiteral=1, LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=1, LANG-45/CallExpression=4, LANG-47/PropertyAccessExpression=1, LANG-69/AnyKeyword=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=33, LANG-70/PropertyAccessExpression=58, PLAN-63/PropertyAccessExpression=1
patterns/system/loom/main.tsx	rejected	92	0	0	0	0	0	0	n/a	0	n/a	n/a	ObjectConstructor.getPrototypeOf=2, ObjectConstructor.prototype=2	LANG-35/NewExpression=1, LANG-45/CallExpression=14, LANG-56/CallExpression=2, LANG-69/NonNullExpression=2, LANG-70/Identifier=52, LANG-70/PropertyAccessExpression=129, PLAN-63/PropertyAccessExpression=4, dependency=18	CORE-88/NewExpression=1, CORE-88/RegularExpressionLiteral=2, LANG-18/PropertyAccessExpression=123, LANG-35/NewExpression=58, LANG-40/ThrowStatement=13, LANG-40/TryStatement=7, LANG-45/CallExpression=128, LANG-47/PropertyAccessExpression=11, LANG-56/CallExpression=19, LANG-56/Identifier=25, LANG-56/PropertyAccessExpression=1, LANG-69/AnyKeyword=12, LANG-69/AsExpression=14, LANG-69/NonNullExpression=1, LANG-70/CallExpression=4, LANG-70/Identifier=447, LANG-70/PropertyAccessExpression=658, LANG-71/Identifier=1, LANG-9/AsExpression=1, LANG-9/BinaryExpression=8, LANG-9/CallExpression=1, LANG-9/ComputedPropertyName=1, LANG-9/Identifier=23, LANG-9/OmittedExpression=4, LANG-9/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=28
patterns/system/loom/participants.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=7	-
patterns/system/loom/schemas.tsx	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-69/AnyKeyword=1, dependency=6	CORE-88/RegularExpressionLiteral=1, LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=4, LANG-40/TryStatement=1, LANG-45/CallExpression=4, LANG-47/PropertyAccessExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=44, LANG-70/PropertyAccessExpression=75, PLAN-63/PropertyAccessExpression=1
patterns/system/mentionables-inspector/mentionables-inspector.tsx	rejected	2	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-69/NonNullExpression=1, LANG-70/Identifier=2	-
patterns/system/notes/daily-journal.tsx	rejected	33	0	0	0	0	3	0	n/a	0	n/a	n/a	Date.getDate=2, Date.getFullYear=2, Date.getMonth=1, Date.setDate=1, Date.toLocaleDateString=3, String.localeCompare=1	LANG-35/NewExpression=8, LANG-45/CallExpression=16, LANG-47/PropertyAccessExpression=1, LANG-56/CallExpression=1, LANG-56/Identifier=3, LANG-69/AnyKeyword=1, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=27, LANG-70/PropertyAccessExpression=24, PLAN-63/PropertyAccessExpression=10, dependency=8	LANG-18/PropertyAccessExpression=3, LANG-35/NewExpression=12, LANG-40/TryStatement=2, LANG-45/CallExpression=64, LANG-56/CallExpression=2, LANG-56/Identifier=7, LANG-69/AnyKeyword=19, LANG-69/AsExpression=1, LANG-69/NonNullExpression=8, LANG-70/Identifier=116, LANG-70/PropertyAccessExpression=91, LANG-71/Identifier=18, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=12
patterns/system/notes/note-md.tsx	rejected	14	0	0	0	2	0	0	n/a	0	n/a	n/a	RegExp.lastIndex=1, RegExpExecArray.0=1, RegExpExecArray.index=2	LANG-45/CallExpression=6, LANG-56/Identifier=1, LANG-70/Identifier=9, LANG-70/PropertyAccessExpression=4, LANG-9/Identifier=2, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3, dependency=1	LANG-69/AnyKeyword=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=6, LANG-9/Identifier=1
patterns/system/notes/note-test-fixtures.tsx	rejected	3	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=2	-
patterns/system/notes/note.tsx	rejected	54	0	0	0	4	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-45/CallExpression=23, LANG-56/CallExpression=2, LANG-56/Identifier=6, LANG-69/AnyKeyword=3, LANG-69/AsExpression=1, LANG-69/NonNullExpression=6, LANG-70/Identifier=43, LANG-70/PropertyAccessExpression=41, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=3, dependency=2	LANG-45/CallExpression=6, LANG-56/Identifier=1, LANG-69/AnyKeyword=2, LANG-70/Identifier=10, LANG-70/PropertyAccessExpression=10, LANG-9/Identifier=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3
patterns/system/notes/notebook.tsx	rejected	85	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=15, LANG-45/CallExpression=23, LANG-56/CallExpression=8, LANG-56/Identifier=13, LANG-69/AnyKeyword=2, LANG-69/NonNullExpression=1, LANG-70/Identifier=75, LANG-70/PropertyAccessExpression=159, dependency=3	LANG-35/NewExpression=5, LANG-45/CallExpression=29, LANG-56/CallExpression=2, LANG-56/Identifier=7, LANG-69/AnyKeyword=5, LANG-69/AsExpression=1, LANG-69/NonNullExpression=6, LANG-70/Identifier=53, LANG-70/PropertyAccessExpression=51, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=3
patterns/system/notes/reference-address.ts	rejected	2	0	0	0	1	0	0	n/a	0	n/a	n/a	-	LANG-69/AnyKeyword=2, LANG-70/Identifier=1, LANG-70/PropertyAccessExpression=6, LANG-9/Identifier=1	-
patterns/system/notes/reference-block.ts	rejected	3	0	0	0	0	2	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/system/notes/schemas.tsx	rejected	0	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/system/notes/voice-note.tsx	rejected	10	0	0	0	0	0	0	n/a	0	n/a	n/a	Date.toLocaleString=1	LANG-35/NewExpression=3, LANG-45/CallExpression=5, LANG-56/CallExpression=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=9, PLAN-63/PropertyAccessExpression=1	-
patterns/system/omnibox-fab/omnibox-fab.tsx	rejected	21	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=3, LANG-45/CallExpression=10, LANG-56/CallExpression=3, LANG-69/AnyKeyword=7, LANG-69/NonNullExpression=1, LANG-70/Identifier=31, LANG-70/PropertyAccessExpression=13, dependency=5	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=3, LANG-40/TryStatement=2, LANG-45/CallExpression=22, LANG-56/CallExpression=1, LANG-69/AnyKeyword=9, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=50, LANG-70/PropertyAccessExpression=32, LANG-71/Identifier=18, PLAN-63/PropertyAccessExpression=6
patterns/system/pattern-catalog/fake-catalog.tsx	rejected	14	0	0	0	2	0	0	n/a	0	n/a	n/a	ObjectConstructor.fromEntries=1	LANG-45/CallExpression=4, LANG-70/Identifier=3, LANG-70/PropertyAccessExpression=12, LANG-9/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=1, dependency=1	LANG-45/CallExpression=10, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=5, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=1
patterns/system/pattern-catalog/pattern-catalog.tsx	rejected	19	0	0	0	3	1	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1	LANG-45/CallExpression=10, LANG-47/PropertyAccessExpression=1, LANG-56/Identifier=1, LANG-70/Identifier=6, LANG-70/PropertyAccessExpression=5, LANG-9/Identifier=1, LANG-9/PropertyAccessExpression=2, PLAN-63/PropertyAccessExpression=1	-
patterns/system/piece-grid/piece-grid.tsx	rejected	4	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=1, LANG-70/Identifier=2	-
patterns/system/private-inbox/private-inbox-refusal-text.ts	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	PLAN-61/SourceFile=1	-
patterns/system/private-inbox/private-inbox.tsx	rejected	51	0	0	0	2	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=2, ObjectConstructor.fromEntries=1	LANG-18/PropertyAccessExpression=16, LANG-35/NewExpression=1, LANG-40/ThrowStatement=1, LANG-40/TryStatement=2, LANG-45/CallExpression=1, LANG-47/PropertyAccessExpression=3, LANG-69/AsExpression=2, LANG-70/CallExpression=1, LANG-70/Identifier=39, LANG-70/PropertyAccessExpression=45, LANG-9/Identifier=2, PLAN-63/PropertyAccessExpression=3, dependency=1	CORE-88/RegularExpressionLiteral=1, LANG-18/PropertyAccessExpression=17, LANG-35/NewExpression=13, LANG-45/CallExpression=15, LANG-56/CallExpression=9, LANG-69/AnyKeyword=8, LANG-70/Identifier=72, LANG-70/PropertyAccessExpression=98, LANG-9/Identifier=2, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=5
patterns/system/profile-create/profile-create.tsx	rejected	30	0	0	0	0	0	0	n/a	0	n/a	n/a	NumberConstructor.MAX_SAFE_INTEGER=1	LANG-18/PropertyAccessExpression=7, LANG-45/CallExpression=5, LANG-56/Identifier=2, LANG-70/CallExpression=1, LANG-70/Identifier=36, LANG-70/PropertyAccessExpression=19, PLAN-63/PropertyAccessExpression=1, dependency=1	CORE-88/RegularExpressionLiteral=1, LANG-18/PropertyAccessExpression=17, LANG-35/NewExpression=13, LANG-45/CallExpression=15, LANG-56/CallExpression=9, LANG-69/AnyKeyword=8, LANG-70/Identifier=72, LANG-70/PropertyAccessExpression=98, LANG-9/Identifier=2, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=5
patterns/system/profile-embed/profile-embed.tsx	rejected	14	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-18/PropertyAccessExpression=4, LANG-35/NewExpression=3, LANG-45/CallExpression=7, LANG-56/CallExpression=4, LANG-69/AsExpression=3, LANG-70/Identifier=16, LANG-70/PropertyAccessExpression=15, dependency=1	CORE-88/RegularExpressionLiteral=1, LANG-18/PropertyAccessExpression=17, LANG-35/NewExpression=13, LANG-45/CallExpression=15, LANG-56/CallExpression=9, LANG-69/AnyKeyword=8, LANG-70/Identifier=72, LANG-70/PropertyAccessExpression=98, LANG-9/Identifier=2, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=5
patterns/system/profile-face/profile-face.ts	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6	-
patterns/system/profile-home/profile-home.tsx	rejected	63	0	0	0	2	1	0	n/a	0	n/a	n/a	Date.getUTCDate=1, Date.toISOString=1, DateConstructor.UTC=1, DateConstructor.parse=2	CORE-88/RegularExpressionLiteral=1, LANG-18/PropertyAccessExpression=17, LANG-35/NewExpression=13, LANG-45/CallExpression=15, LANG-56/CallExpression=9, LANG-69/AnyKeyword=8, LANG-70/Identifier=72, LANG-70/PropertyAccessExpression=98, LANG-9/Identifier=2, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=5	-
patterns/system/profile-picker/profile-picker.tsx	rejected	23	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-45/CallExpression=9, LANG-56/CallExpression=6, LANG-70/Identifier=39, LANG-70/PropertyAccessExpression=8, dependency=2	CORE-88/RegularExpressionLiteral=1, LANG-18/PropertyAccessExpression=24, LANG-35/NewExpression=13, LANG-45/CallExpression=20, LANG-56/CallExpression=9, LANG-56/Identifier=2, LANG-69/AnyKeyword=8, LANG-70/CallExpression=1, LANG-70/Identifier=108, LANG-70/PropertyAccessExpression=117, LANG-9/Identifier=2, LANG-9/OmittedExpression=2, PLAN-63/PropertyAccessExpression=6
patterns/system/quick-capture/quick-capture.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=4, LANG-56/CallExpression=1, LANG-69/AnyKeyword=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=20, LANG-70/PropertyAccessExpression=8, dependency=8	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=22, LANG-40/TryStatement=2, LANG-45/CallExpression=70, LANG-56/CallExpression=10, LANG-56/Identifier=20, LANG-69/AnyKeyword=12, LANG-69/AsExpression=1, LANG-69/NonNullExpression=8, LANG-70/Identifier=164, LANG-70/PropertyAccessExpression=237, LANG-71/Identifier=18, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=3, PLAN-63/ElementAccessExpression=1, PLAN-63/PropertyAccessExpression=9
patterns/system/self/self.tsx	rejected	31	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=8, LANG-45/CallExpression=2, LANG-47/PropertyAccessExpression=4, LANG-56/CallExpression=5, LANG-70/Identifier=22, LANG-70/PropertyAccessExpression=48	-
patterns/system/shared-space/shared-space-catalog.ts	rejected	40	0	0	0	9	2	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, ObjectConstructor.fromEntries=1, ObjectConstructor.getPrototypeOf=2, ObjectConstructor.prototype=1	LANG-35/NewExpression=13, LANG-40/ThrowStatement=12, LANG-40/TryStatement=3, LANG-47/PropertyAccessExpression=1, LANG-69/AnyKeyword=3, LANG-69/AsExpression=1, LANG-70/Identifier=34, LANG-70/PropertyAccessExpression=26, LANG-9/AsExpression=1, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=4, PLAN-63/PropertyAccessExpression=5	-
patterns/system/shared-space/shared-space-collection.tsx	rejected	13	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=4, LANG-45/CallExpression=6, LANG-56/Identifier=1, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=6, dependency=2	LANG-35/NewExpression=13, LANG-40/ThrowStatement=12, LANG-40/TryStatement=3, LANG-47/PropertyAccessExpression=1, LANG-69/AnyKeyword=3, LANG-69/AsExpression=1, LANG-70/Identifier=34, LANG-70/PropertyAccessExpression=26, LANG-9/AsExpression=1, LANG-9/Identifier=7, LANG-9/PropertyAccessExpression=4, PLAN-63/PropertyAccessExpression=8
patterns/system/shared-space/shared-space-interface.ts	rejected	11	0	0	0	3	0	0	n/a	0	n/a	n/a	ObjectConstructor.create=2, ObjectConstructor.hasOwn=1	LANG-9/Identifier=3, PLAN-63/PropertyAccessExpression=3, dependency=1	LANG-35/NewExpression=13, LANG-40/ThrowStatement=12, LANG-40/TryStatement=3, LANG-47/PropertyAccessExpression=1, LANG-69/AnyKeyword=3, LANG-69/AsExpression=1, LANG-70/Identifier=34, LANG-70/PropertyAccessExpression=26, LANG-9/AsExpression=1, LANG-9/Identifier=4, LANG-9/PropertyAccessExpression=4, PLAN-63/PropertyAccessExpression=5
patterns/system/social-space/member-set.ts	rejected	1	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1, dependency=1	LANG-18/PropertyAccessExpression=1, LANG-70/Identifier=2, LANG-70/PropertyAccessExpression=7
patterns/system/social-space/short-did.ts	rejected	1	0	0	0	0	1	0	n/a	0	n/a	n/a	-	LANG-70/Identifier=1	-
patterns/system/space-overview/main.tsx	rejected	12	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=1, LANG-45/CallExpression=6, LANG-69/AsExpression=1, LANG-69/NonNullExpression=1, LANG-70/Identifier=12, LANG-70/PropertyAccessExpression=1, dependency=3	LANG-18/PropertyAccessExpression=2, LANG-35/NewExpression=2, LANG-40/TryStatement=2, LANG-45/CallExpression=18, LANG-69/AnyKeyword=4, LANG-69/NonNullExpression=1, LANG-70/Identifier=36, LANG-70/PropertyAccessExpression=27, LANG-71/Identifier=18, PLAN-63/PropertyAccessExpression=6
patterns/system/suggestion-history/suggestion-history.tsx	rejected	14	0	0	0	0	2	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=3	LANG-18/PropertyAccessExpression=1, LANG-45/CallExpression=2, LANG-69/AnyKeyword=7, LANG-70/Identifier=4, PLAN-63/PropertyAccessExpression=3	-
patterns/system/suggestion/suggestion.tsx	rejected	22	0	0	0	0	0	0	n/a	0	n/a	n/a	-	LANG-35/NewExpression=5, LANG-45/CallExpression=15, LANG-69/AnyKeyword=3, LANG-69/NonNullExpression=1, LANG-70/Identifier=23, LANG-70/PropertyAccessExpression=13, dependency=4	LANG-18/PropertyAccessExpression=3, LANG-35/NewExpression=2, LANG-40/TryStatement=2, LANG-45/CallExpression=20, LANG-69/AnyKeyword=11, LANG-69/NonNullExpression=1, LANG-70/Identifier=40, LANG-70/PropertyAccessExpression=27, LANG-71/Identifier=18, PLAN-63/PropertyAccessExpression=9
patterns/system/summary-index/summary-index.tsx	rejected	11	0	0	0	0	0	0	n/a	0	n/a	n/a	ArrayConstructor.isArray=1, String.toString=1	LANG-18/PropertyAccessExpression=1, LANG-35/NewExpression=1, LANG-45/CallExpression=5, LANG-70/Identifier=4, LANG-70/PropertyAccessExpression=3, PLAN-63/PropertyAccessExpression=2, dependency=1	LANG-35/NewExpression=1, LANG-45/CallExpression=6, LANG-70/Identifier=5, LANG-70/PropertyAccessExpression=19, PLAN-63/PropertyAccessExpression=4
```

## Directories read

```text
connectors/agents/debug-view
connectors/agents/debug-view/test
connectors/github/activity-view
connectors/github/activity-view/tools
patterns
patterns/apps
patterns/apps/activity-log
patterns/apps/agent
patterns/apps/annotation
patterns/apps/annotation-manager
patterns/apps/assumption-surfacer
patterns/apps/base
patterns/apps/book-recommendations
patterns/apps/bookmarks
patterns/apps/budget-tracker
patterns/apps/calendar
patterns/apps/cheeseboard
patterns/apps/codenames-helper
patterns/apps/contacts
patterns/apps/cozy-poll
patterns/apps/deep-research
patterns/apps/file-share
patterns/apps/food-recipe
patterns/apps/habit-tracker
patterns/apps/image-analysis
patterns/apps/lunch-poll
patterns/apps/meal-orchestrator
patterns/apps/person-workbench
patterns/apps/project-list
patterns/apps/recommend-a-book
patterns/apps/recommend-a-book/library
patterns/apps/redactor
patterns/apps/reward-spinner
patterns/apps/self-improving-classifier
patterns/apps/shared-note
patterns/apps/shopping-list
patterns/apps/smart-rubric
patterns/apps/star-chart
patterns/apps/store-mapper
patterns/apps/story-weaver
patterns/apps/topic-workbench
patterns/apps/topics
patterns/apps/topics/tools
patterns/apps/weekly-calendar
patterns/apps/work-snapshot
patterns/baselines
patterns/baselines/agent-sessions-debug
patterns/baselines/agent-sessions-debug/main.tsx
patterns/baselines/apps
patterns/baselines/apps/activity-log
patterns/baselines/apps/activity-log/activity-log.tsx
patterns/baselines/apps/agent
patterns/baselines/apps/agent/agent.tsx
patterns/baselines/apps/annotation
patterns/baselines/apps/annotation-manager
patterns/baselines/apps/annotation-manager/annotation-manager.tsx
patterns/baselines/apps/annotation/annotation.tsx
patterns/baselines/apps/assumption-surfacer
patterns/baselines/apps/assumption-surfacer/assumption-surfacer.tsx
patterns/baselines/apps/base
patterns/baselines/apps/base/contacts.tsx
patterns/baselines/apps/base/family-member.tsx
patterns/baselines/apps/base/person.tsx
patterns/baselines/apps/book-recommendations
patterns/baselines/apps/book-recommendations/main.tsx
patterns/baselines/apps/book-recommendations/seeded-live-demo.tsx
patterns/baselines/apps/book-recommendations/view.tsx
patterns/baselines/apps/bookmarks
patterns/baselines/apps/bookmarks/bookmarks.tsx
patterns/baselines/apps/budget-tracker
patterns/baselines/apps/budget-tracker/confidential.tsx
patterns/baselines/apps/budget-tracker/data-view.tsx
patterns/baselines/apps/budget-tracker/expense-form.tsx
patterns/baselines/apps/budget-tracker/main.tsx
patterns/baselines/apps/calendar
patterns/baselines/apps/calendar/calendar.tsx
patterns/baselines/apps/calendar/event-detail.tsx
patterns/baselines/apps/cheeseboard
patterns/baselines/apps/cheeseboard/cheeseboard.tsx
patterns/baselines/apps/codenames-helper
patterns/baselines/apps/codenames-helper/codenames-helper.tsx
patterns/baselines/apps/contacts
patterns/baselines/apps/contacts/contact-book.tsx
patterns/baselines/apps/contacts/contact-detail.tsx
patterns/baselines/apps/cozy-poll
patterns/baselines/apps/cozy-poll/main.tsx
patterns/baselines/apps/deep-research
patterns/baselines/apps/deep-research/deep-research.tsx
patterns/baselines/apps/file-share
patterns/baselines/apps/file-share/main.tsx
patterns/baselines/apps/food-recipe
patterns/baselines/apps/food-recipe/food-recipe.tsx
patterns/baselines/apps/food-recipe/prepared-food.tsx
patterns/baselines/apps/food-recipe/recipe-analyzer.tsx
patterns/baselines/apps/food-recipe/viewer.tsx
patterns/baselines/apps/habit-tracker
patterns/baselines/apps/habit-tracker/habit-tracker.tsx
patterns/baselines/apps/image-analysis
patterns/baselines/apps/image-analysis/image-analysis.tsx
patterns/baselines/apps/lunch-poll
patterns/baselines/apps/lunch-poll/generated-art.tsx
patterns/baselines/apps/lunch-poll/main.tsx
patterns/baselines/apps/lunch-poll/participant-identity-card.tsx
patterns/baselines/apps/lunch-poll/poll-option-card.tsx
patterns/baselines/apps/meal-orchestrator
patterns/baselines/apps/meal-orchestrator/meal-orchestrator.tsx
patterns/baselines/apps/person-workbench
patterns/baselines/apps/person-workbench/main.tsx
patterns/baselines/apps/project-list
patterns/baselines/apps/project-list/main.tsx
patterns/baselines/apps/recommend-a-book
patterns/baselines/apps/recommend-a-book/library.tsx
patterns/baselines/apps/recommend-a-book/main.tsx
patterns/baselines/apps/recommend-a-book/shared-invitation.tsx
patterns/baselines/apps/redactor
patterns/baselines/apps/redactor/redactor.tsx
patterns/baselines/apps/redactor/vault.tsx
patterns/baselines/apps/reward-spinner
patterns/baselines/apps/reward-spinner/reward-spinner.tsx
patterns/baselines/apps/self-improving-classifier
patterns/baselines/apps/self-improving-classifier/self-improving-classifier.tsx
patterns/baselines/apps/shared-note
patterns/baselines/apps/shared-note/main.tsx
patterns/baselines/apps/shopping-list
patterns/baselines/apps/shopping-list/shopping-list.tsx
patterns/baselines/apps/smart-rubric
patterns/baselines/apps/smart-rubric/smart-rubric.tsx
patterns/baselines/apps/star-chart
patterns/baselines/apps/star-chart/star-chart.tsx
patterns/baselines/apps/store-mapper
patterns/baselines/apps/store-mapper/store-mapper.tsx
patterns/baselines/apps/story-weaver
patterns/baselines/apps/story-weaver/story-weaver.tsx
patterns/baselines/apps/topic-workbench
patterns/baselines/apps/topic-workbench/main.tsx
patterns/baselines/apps/topics
patterns/baselines/apps/topics/main.tsx
patterns/baselines/apps/topics/topic.tsx
patterns/baselines/apps/weekly-calendar
patterns/baselines/apps/weekly-calendar/event.tsx
patterns/baselines/apps/weekly-calendar/weekly-calendar.tsx
patterns/baselines/apps/work-snapshot
patterns/baselines/apps/work-snapshot/main.tsx
patterns/baselines/dev
patterns/baselines/dev/catalog
patterns/baselines/dev/catalog/catalog.tsx
patterns/baselines/dev/catalog/stories
patterns/baselines/dev/catalog/stories/cf-alert-story.tsx
patterns/baselines/dev/catalog/stories/cf-autocomplete-story.tsx
patterns/baselines/dev/catalog/stories/cf-avatar-story.tsx
patterns/baselines/dev/catalog/stories/cf-badge-story.tsx
patterns/baselines/dev/catalog/stories/cf-button-story.tsx
patterns/baselines/dev/catalog/stories/cf-calendar-story.tsx
patterns/baselines/dev/catalog/stories/cf-card-story.tsx
patterns/baselines/dev/catalog/stories/cf-chart-story.tsx
patterns/baselines/dev/catalog/stories/cf-chat-story.tsx
patterns/baselines/dev/catalog/stories/cf-checkbox-story.tsx
patterns/baselines/dev/catalog/stories/cf-chip-story.tsx
patterns/baselines/dev/catalog/stories/cf-code-editor-story.tsx
patterns/baselines/dev/catalog/stories/cf-collapsible-story.tsx
patterns/baselines/dev/catalog/stories/cf-copy-button-story.tsx
patterns/baselines/dev/catalog/stories/cf-empty-state-story.tsx
patterns/baselines/dev/catalog/stories/cf-field-story.tsx
patterns/baselines/dev/catalog/stories/cf-grid-story.tsx
patterns/baselines/dev/catalog/stories/cf-heading-story.tsx
patterns/baselines/dev/catalog/stories/cf-hgroup-story.tsx
patterns/baselines/dev/catalog/stories/cf-hover-card-story.tsx
patterns/baselines/dev/catalog/stories/cf-hover-reveal-story.tsx
patterns/baselines/dev/catalog/stories/cf-hscroll-story.tsx
patterns/baselines/dev/catalog/stories/cf-hstack-story.tsx
patterns/baselines/dev/catalog/stories/cf-input-story.tsx
patterns/baselines/dev/catalog/stories/cf-kbd-story.tsx
patterns/baselines/dev/catalog/stories/cf-label-story.tsx
patterns/baselines/dev/catalog/stories/cf-list-item-story.tsx
patterns/baselines/dev/catalog/stories/cf-loader-story.tsx
patterns/baselines/dev/catalog/stories/cf-markdown-story.tsx
patterns/baselines/dev/catalog/stories/cf-message-input-story.tsx
patterns/baselines/dev/catalog/stories/cf-modal-story.tsx
patterns/baselines/dev/catalog/stories/cf-picker-story.tsx
patterns/baselines/dev/catalog/stories/cf-profile-badge-story.tsx
patterns/baselines/dev/catalog/stories/cf-progress-story.tsx
patterns/baselines/dev/catalog/stories/cf-radio-story.tsx
patterns/baselines/dev/catalog/stories/cf-render-story.tsx
patterns/baselines/dev/catalog/stories/cf-select-story.tsx
patterns/baselines/dev/catalog/stories/cf-separator-story.tsx
patterns/baselines/dev/catalog/stories/cf-skeleton-story.tsx
patterns/baselines/dev/catalog/stories/cf-slider-story.tsx
patterns/baselines/dev/catalog/stories/cf-submit-input-story.tsx
patterns/baselines/dev/catalog/stories/cf-svg-story.tsx
patterns/baselines/dev/catalog/stories/cf-switch-story.tsx
patterns/baselines/dev/catalog/stories/cf-tab-bar-story.tsx
patterns/baselines/dev/catalog/stories/cf-tab-list-story.tsx
patterns/baselines/dev/catalog/stories/cf-table-story.tsx
patterns/baselines/dev/catalog/stories/cf-tabs-story.tsx
patterns/baselines/dev/catalog/stories/cf-tags-story.tsx
patterns/baselines/dev/catalog/stories/cf-text-story.tsx
patterns/baselines/dev/catalog/stories/cf-textarea-story.tsx
patterns/baselines/dev/catalog/stories/cf-toast-story.tsx
patterns/baselines/dev/catalog/stories/cf-toggle-group-story.tsx
patterns/baselines/dev/catalog/stories/cf-toggle-story.tsx
patterns/baselines/dev/catalog/stories/cf-toolbar-story.tsx
patterns/baselines/dev/catalog/stories/cf-vgroup-story.tsx
patterns/baselines/dev/catalog/stories/cf-vscroll-story.tsx
patterns/baselines/dev/catalog/stories/cf-vstack-story.tsx
patterns/baselines/dev/catalog/stories/kitchen-sink-story.tsx
patterns/baselines/dev/catalog/stories/note-story.tsx
patterns/baselines/dev/catalog/stories/style-tokens-story.tsx
patterns/baselines/dev/catalog/stories/theme-sampler-story.tsx
patterns/baselines/dev/catalog/stories/vignette-finance-story.tsx
patterns/baselines/dev/catalog/stories/vignette-mobile-app-story.tsx
patterns/baselines/dev/catalog/stories/vignette-recipe-story.tsx
patterns/baselines/dev/catalog/ui
patterns/baselines/dev/catalog/ui/story-renderer.tsx
patterns/baselines/dev/cell-link
patterns/baselines/dev/cell-link/cell-link.tsx
patterns/baselines/dev/collaborative-note
patterns/baselines/dev/collaborative-note/main.tsx
patterns/baselines/dev/default-app-ben
patterns/baselines/dev/default-app-ben/default-app-ben.tsx
patterns/baselines/dev/experimental
patterns/baselines/dev/experimental/chat-note.tsx
patterns/baselines/dev/experimental/folksonomy-aggregator.tsx
patterns/baselines/dev/experimental/folksonomy-demo.tsx
patterns/baselines/dev/experimental/folksonomy-stress-test.tsx
patterns/baselines/dev/experimental/folksonomy-tags.tsx
patterns/baselines/dev/factory-outputs
patterns/baselines/dev/factory-outputs/lot-watch
patterns/baselines/dev/factory-outputs/lot-watch/main.tsx
patterns/baselines/dev/factory-outputs/lot-with-coordinator-demo
patterns/baselines/dev/factory-outputs/lot-with-coordinator-demo/main.tsx
patterns/baselines/dev/factory-outputs/parking-coordinator
patterns/baselines/dev/factory-outputs/parking-coordinator/main.tsx
patterns/baselines/dev/gideon-tests
patterns/baselines/dev/gideon-tests/array-length-repro.tsx
patterns/baselines/dev/gideon-tests/computed-array-repro.tsx
patterns/baselines/dev/gideon-tests/notebook-nest-bug
patterns/baselines/dev/gideon-tests/notebook-nest-bug/main.tsx
patterns/baselines/dev/gideon-tests/proxy-length-repro.tsx
patterns/baselines/dev/gideon-tests/test-30-fetchjson-dynamic-instantiation.tsx
patterns/baselines/dev/gideon-tests/test-33-computed-projection-writability.tsx
patterns/baselines/dev/gideon-tests/test-cell-equals-diagnostic.tsx
patterns/baselines/dev/gideon-tests/test-cell-equals.tsx
patterns/baselines/dev/gideon-tests/test-checkbox-computed.tsx
patterns/baselines/dev/gideon-tests/test-cross-piece-client.tsx
patterns/baselines/dev/gideon-tests/test-cross-piece-server.tsx
patterns/baselines/dev/gideon-tests/test-generateobject-error-handling.tsx
patterns/baselines/dev/gideon-tests/test-idempotent-side-effects.tsx
patterns/baselines/dev/gideon-tests/test-llm-dumb-map-generateobject.tsx
patterns/baselines/dev/gideon-tests/test-onclick-ifelse-simple-cell-working.tsx
patterns/baselines/dev/gideon-tests/test-onclick-toplevel-disabled-working.tsx
patterns/baselines/dev/gideon-tests/test-pattern-composition-shared-cells.tsx
patterns/baselines/dev/gideon-tests/test-reactive.tsx
patterns/baselines/dev/gideon-tests/test-reactivity-jsx-automatic.tsx
patterns/baselines/dev/gideon-tests/test-record-key-set-56.tsx
patterns/baselines/dev/loom-chat-room-fixture
patterns/baselines/dev/loom-chat-room-fixture/main.tsx
patterns/baselines/dev/loom-overlay-fixture
patterns/baselines/dev/loom-overlay-fixture/main.tsx
patterns/baselines/dev/map-captured-object-spread
patterns/baselines/dev/map-captured-object-spread/main.tsx
patterns/baselines/dev/nested-map-ifelse-test
patterns/baselines/dev/nested-map-ifelse-test/nested-map-ifelse-test.tsx
patterns/baselines/dev/plain-array-callback-locals
patterns/baselines/dev/plain-array-callback-locals/main.tsx
patterns/baselines/dev/render-test
patterns/baselines/dev/render-test/render-test.tsx
patterns/baselines/dev/scope-bug-computed-vnode-blank
patterns/baselines/dev/scope-bug-computed-vnode-blank/main.tsx
patterns/baselines/dev/scope-bug-ct1597-forward
patterns/baselines/dev/scope-bug-ct1597-forward/MINIMAL-REPRO.tsx
patterns/baselines/dev/scope-bug-ct1597-reduce
patterns/baselines/dev/scope-bug-ct1597-reduce/main.tsx
patterns/baselines/dev/self-reference-test
patterns/baselines/dev/self-reference-test/self-reference-test.tsx
patterns/baselines/dev/test
patterns/baselines/dev/test/autosave-test.tsx
patterns/baselines/dev/test/cfc-trusted-write
patterns/baselines/dev/test/cfc-trusted-write/frozen.tsx
patterns/baselines/dev/test/cfc-trusted-write/main.tsx
patterns/baselines/dev/test/cfc-trusted-write/other-writer.tsx
patterns/baselines/dev/test/data-model-test.tsx
patterns/baselines/dev/test/inferred-result-scope
patterns/baselines/dev/test/inferred-result-scope/main.tsx
patterns/baselines/dev/test/non-idempotent
patterns/baselines/dev/test/non-idempotent/accumulator.tsx
patterns/baselines/dev/test/non-idempotent/set-to-array.tsx
patterns/baselines/dev/test/non-idempotent/shuffle.tsx
patterns/baselines/dev/test/non-idempotent/timestamp.tsx
patterns/baselines/dev/test/share-space-declassify
patterns/baselines/dev/test/share-space-declassify/share-live.tsx
patterns/baselines/dev/test/share-space-declassify/share-owner.tsx
patterns/baselines/dev/test/share-space-declassify/share-readers.tsx
patterns/baselines/dev/test/share-space-declassify/share.tsx
patterns/baselines/dev/test/share-space-declassify/sqlite-source.tsx
patterns/baselines/dev/test/silent-computed-crash.tsx
patterns/baselines/dev/test/webhook-test.tsx
patterns/baselines/dev/test/writer-policy
patterns/baselines/dev/test/writer-policy/main.tsx
patterns/baselines/examples
patterns/baselines/examples/arbitrary-wish-example
patterns/baselines/examples/arbitrary-wish-example/arbitrary-wish-example.tsx
patterns/baselines/examples/array-in-cell-with-remove-editable
patterns/baselines/examples/array-in-cell-with-remove-editable/array-in-cell-with-remove-editable.tsx
patterns/baselines/examples/aside
patterns/baselines/examples/aside/aside.tsx
patterns/baselines/examples/cf-chart-demo
patterns/baselines/examples/cf-chart-demo/cf-chart-demo.tsx
patterns/baselines/examples/cf-checkbox-cell
patterns/baselines/examples/cf-checkbox-cell/cf-checkbox-cell.tsx
patterns/baselines/examples/cf-code-editor-cell
patterns/baselines/examples/cf-code-editor-cell/cf-code-editor-cell.tsx
patterns/baselines/examples/cf-picker
patterns/baselines/examples/cf-picker/cf-picker.tsx
patterns/baselines/examples/cf-render
patterns/baselines/examples/cf-render-subpath
patterns/baselines/examples/cf-render-subpath/cf-render-subpath.tsx
patterns/baselines/examples/cf-render/cf-render.tsx
patterns/baselines/examples/cf-tags
patterns/baselines/examples/cf-tags/cf-tags.tsx
patterns/baselines/examples/cfc-agent-prompt-injection-demo
patterns/baselines/examples/cfc-agent-prompt-injection-demo/main.tsx
patterns/baselines/examples/cfc-authorized-save
patterns/baselines/examples/cfc-authorized-save/main.tsx
patterns/baselines/examples/cfc-authorship-chat
patterns/baselines/examples/cfc-authorship-chat/main.tsx
patterns/baselines/examples/cfc-exchange-rules
patterns/baselines/examples/cfc-exchange-rules/blessed-computation.tsx
patterns/baselines/examples/cfc-exchange-rules/blessed-object.tsx
patterns/baselines/examples/cfc-exchange-rules/custody-answer-room.tsx
patterns/baselines/examples/cfc-exchange-rules/custody-projector.tsx
patterns/baselines/examples/cfc-exchange-rules/direct-release.tsx
patterns/baselines/examples/cfc-exchange-rules/imported-policy.tsx
patterns/baselines/examples/cfc-exchange-rules/witnessed-chain.tsx
patterns/baselines/examples/cfc-group-chat-demo
patterns/baselines/examples/cfc-group-chat-demo/main.tsx
patterns/baselines/examples/cfc-input-cell-demo
patterns/baselines/examples/cfc-input-cell-demo/briefing.tsx
patterns/baselines/examples/cfc-input-cell-demo/seed.tsx
patterns/baselines/examples/cfc-render-policy-demo
patterns/baselines/examples/cfc-render-policy-demo/main.tsx
patterns/baselines/examples/cfc-row-label-mailbox
patterns/baselines/examples/cfc-row-label-mailbox/main.tsx
patterns/baselines/examples/cfc-row-label-records
patterns/baselines/examples/cfc-row-label-records/main.tsx
patterns/baselines/examples/cfc-spec-gallery
patterns/baselines/examples/cfc-spec-gallery/main.tsx
patterns/baselines/examples/cfc-staged-publish
patterns/baselines/examples/cfc-staged-publish/main.tsx
patterns/baselines/examples/cfc-trusted-component-examples
patterns/baselines/examples/cfc-trusted-component-examples/confirmation-release-examples.tsx
patterns/baselines/examples/cfc-trusted-component-examples/disclaimer-examples.tsx
patterns/baselines/examples/cfc-trusted-component-examples/main.tsx
patterns/baselines/examples/cfc-trusted-component-examples/process-examples.tsx
patterns/baselines/examples/cfc-trusted-component-examples/send-publish-examples.tsx
patterns/baselines/examples/cfc-trusted-surfaces
patterns/baselines/examples/cfc-trusted-surfaces/main.tsx
patterns/baselines/examples/clock
patterns/baselines/examples/clock/clock.tsx
patterns/baselines/examples/compiler
patterns/baselines/examples/compiler/compiler.tsx
patterns/baselines/examples/counter
patterns/baselines/examples/counter/counter.tsx
patterns/baselines/examples/do-list
patterns/baselines/examples/do-list/do-list.tsx
patterns/baselines/examples/drag-drop-demo
patterns/baselines/examples/drag-drop-demo/drag-drop-demo.tsx
patterns/baselines/examples/fair-share
patterns/baselines/examples/fair-share/main.tsx
patterns/baselines/examples/fetch-json
patterns/baselines/examples/fetch-json/fetch-json.tsx
patterns/baselines/examples/fetch-program-test
patterns/baselines/examples/fetch-program-test/fetch-program-test.tsx
patterns/baselines/examples/form-demo
patterns/baselines/examples/form-demo/form-demo.tsx
patterns/baselines/examples/group-chat-lobby
patterns/baselines/examples/group-chat-lobby/group-chat-lobby.tsx
patterns/baselines/examples/group-chat-room
patterns/baselines/examples/group-chat-room/group-chat-room.tsx
patterns/baselines/examples/iframe-cursor-canvas
patterns/baselines/examples/iframe-cursor-canvas/main.tsx
patterns/baselines/examples/iframe-donut-menu
patterns/baselines/examples/iframe-donut-menu/main.tsx
patterns/baselines/examples/iframe-verb-list
patterns/baselines/examples/iframe-verb-list/main.tsx
patterns/baselines/examples/image
patterns/baselines/examples/image/image.tsx
patterns/baselines/examples/indexed-topics
patterns/baselines/examples/indexed-topics/main.tsx
patterns/baselines/examples/instantiate-pattern
patterns/baselines/examples/instantiate-pattern/instantiate-pattern.tsx
patterns/baselines/examples/link-preview
patterns/baselines/examples/link-preview/link-preview.tsx
patterns/baselines/examples/llm
patterns/baselines/examples/llm/llm.tsx
patterns/baselines/examples/map-demo
patterns/baselines/examples/map-demo/map-demo.tsx
patterns/baselines/examples/math-note
patterns/baselines/examples/math-note/main.tsx
patterns/baselines/examples/mobile-app-demo
patterns/baselines/examples/mobile-app-demo/mobile-app-demo.tsx
patterns/baselines/examples/multi-option-selection
patterns/baselines/examples/multi-option-selection/multi-option-selection.tsx
patterns/baselines/examples/nested-counter
patterns/baselines/examples/nested-counter/nested-counter.tsx
patterns/baselines/examples/nested-mentionables
patterns/baselines/examples/nested-mentionables/nested-mentionables.tsx
patterns/baselines/examples/output_schema
patterns/baselines/examples/output_schema/output_schema.tsx
patterns/baselines/examples/pattern-index
patterns/baselines/examples/pattern-index/pattern-index.tsx
patterns/baselines/examples/phonetic-speller
patterns/baselines/examples/phonetic-speller/phonetic-speller.tsx
patterns/baselines/examples/profile-aware-writer
patterns/baselines/examples/profile-aware-writer/profile-aware-writer.tsx
patterns/baselines/examples/profile-group-chat
patterns/baselines/examples/profile-group-chat/main.tsx
patterns/baselines/examples/profile-roster-live-demo
patterns/baselines/examples/profile-roster-live-demo/profile-roster-live-demo.tsx
patterns/baselines/examples/queue-test
patterns/baselines/examples/queue-test/queue-test.tsx
patterns/baselines/examples/reactive-now
patterns/baselines/examples/reactive-now/reactive-now.tsx
patterns/baselines/examples/reading-list
patterns/baselines/examples/reading-list/reading-item-detail.tsx
patterns/baselines/examples/reading-list/reading-list.tsx
patterns/baselines/examples/router
patterns/baselines/examples/router/main.tsx
patterns/baselines/examples/scoped-group-chat
patterns/baselines/examples/scoped-group-chat/main-plain-inputs.tsx
patterns/baselines/examples/scoped-group-chat/main-with-writable-inputs.tsx
patterns/baselines/examples/scoped-user-directory
patterns/baselines/examples/scoped-user-directory/main.tsx
patterns/baselines/examples/shared-profile-demo
patterns/baselines/examples/shared-profile-demo/main.tsx
patterns/baselines/examples/shared-profile-roster
patterns/baselines/examples/shared-profile-roster/main.tsx
patterns/baselines/examples/simple-list
patterns/baselines/examples/simple-list/simple-list.tsx
patterns/baselines/examples/suggestable
patterns/baselines/examples/suggestable/budget-planner.tsx
patterns/baselines/examples/suggestable/checklist.tsx
patterns/baselines/examples/suggestable/diagram.tsx
patterns/baselines/examples/suggestable/event-list.tsx
patterns/baselines/examples/suggestable/people-list.tsx
patterns/baselines/examples/suggestable/question.tsx
patterns/baselines/examples/suggestable/summary.tsx
patterns/baselines/examples/suggestable/svg-diagram.tsx
patterns/baselines/examples/suggestion-test
patterns/baselines/examples/suggestion-test/suggestion-test.tsx
patterns/baselines/examples/summary-index-tester
patterns/baselines/examples/summary-index-tester/summary-index-tester.tsx
patterns/baselines/examples/text-swapper
patterns/baselines/examples/text-swapper/text-swapper.tsx
patterns/baselines/examples/todo-list
patterns/baselines/examples/todo-list/todo-list.tsx
patterns/baselines/examples/ui-variants
patterns/baselines/examples/ui-variants/ui-variants-demo.tsx
patterns/baselines/examples/ui-variants/ui-variants-host.tsx
patterns/baselines/examples/wish-note-example
patterns/baselines/examples/wish-note-example/wish-note-example.tsx
patterns/baselines/examples/write-and-run
patterns/baselines/examples/write-and-run/write-and-run.tsx
patterns/baselines/github-activity
patterns/baselines/github-activity/main.tsx
patterns/baselines/product
patterns/baselines/product/collection-naming
patterns/baselines/product/collection-naming/board.tsx
patterns/baselines/product/collection-naming/item.tsx
patterns/baselines/product/lobby
patterns/baselines/product/lobby/main.tsx
patterns/baselines/product/primitives
patterns/baselines/product/primitives/amount-ledger.tsx
patterns/baselines/product/primitives/bills-this-month.tsx
patterns/baselines/product/primitives/budget-vs-actual.tsx
patterns/baselines/product/primitives/check-list.tsx
patterns/baselines/product/primitives/counter.tsx
patterns/baselines/product/primitives/demo
patterns/baselines/product/primitives/demo/atoms-demo.tsx
patterns/baselines/product/primitives/dice-roller.tsx
patterns/baselines/product/primitives/ledger-month-transactions.tsx
patterns/baselines/product/primitives/mailbox-month-headers.tsx
patterns/baselines/product/primitives/option-picker.tsx
patterns/baselines/product/primitives/sortable-table.tsx
patterns/baselines/product/primitives/source-row-count.tsx
patterns/baselines/product/primitives/spend-by-category.tsx
patterns/baselines/showcase
patterns/baselines/showcase/battleship
patterns/baselines/showcase/battleship/multiplayer
patterns/baselines/showcase/battleship/multiplayer/lobby.tsx
patterns/baselines/showcase/battleship/multiplayer/room.tsx
patterns/baselines/showcase/battleship/pass-and-play
patterns/baselines/showcase/battleship/pass-and-play/main.tsx
patterns/baselines/showcase/card-piles
patterns/baselines/showcase/card-piles/main.tsx
patterns/baselines/showcase/dice
patterns/baselines/showcase/dice/dice.tsx
patterns/baselines/showcase/iframe-firebreak-commons
patterns/baselines/showcase/iframe-firebreak-commons/main.tsx
patterns/baselines/showcase/iframe-impossible-machine
patterns/baselines/showcase/iframe-impossible-machine/main.tsx
patterns/baselines/showcase/iframe-orbital-salvage-yard
patterns/baselines/showcase/iframe-orbital-salvage-yard/main.tsx
patterns/baselines/showcase/iframe-ring-loops
patterns/baselines/showcase/iframe-ring-loops/frame.tsx
patterns/baselines/showcase/iframe-ring-loops/main.tsx
patterns/baselines/showcase/iframe-shared-tape-lab
patterns/baselines/showcase/iframe-shared-tape-lab/main.tsx
patterns/baselines/showcase/iframe-signal-atlas
patterns/baselines/showcase/iframe-signal-atlas/main.tsx
patterns/baselines/showcase/inductor
patterns/baselines/showcase/inductor/lofi
patterns/baselines/showcase/inductor/lofi/history-card.tsx
patterns/baselines/showcase/inductor/lofi/items-card.tsx
patterns/baselines/showcase/inductor/lofi/lofi-inductor.tsx
patterns/baselines/showcase/inductor/lofi/pool-card.tsx
patterns/baselines/showcase/inductor/lofi/rules-card.tsx
patterns/baselines/showcase/inductor/lofi/settings-card.tsx
patterns/baselines/showcase/inductor/pool
patterns/baselines/showcase/inductor/pool/inductor-pool.tsx
patterns/baselines/showcase/scrabble
patterns/baselines/showcase/scrabble/scrabble.tsx
patterns/baselines/showcase/wordsearch
patterns/baselines/showcase/wordsearch/main.tsx
patterns/baselines/showcase/wordsearch/play.tsx
patterns/baselines/showcase/wordsearch/wordsearch.tsx
patterns/baselines/system
patterns/baselines/system/agent-queue
patterns/baselines/system/agent-queue/agent-queue.tsx
patterns/baselines/system/agent-run
patterns/baselines/system/agent-run/agent-run.tsx
patterns/baselines/system/backlinks-index
patterns/baselines/system/backlinks-index/backlinks-index.tsx
patterns/baselines/system/chatbot
patterns/baselines/system/chatbot/chatbot.tsx
patterns/baselines/system/common-fabric
patterns/baselines/system/common-fabric/common-fabric.tsx
patterns/baselines/system/default-app
patterns/baselines/system/default-app/default-app.tsx
patterns/baselines/system/fabrichat
patterns/baselines/system/fabrichat/adapter.tsx
patterns/baselines/system/fabrichat/manager.tsx
patterns/baselines/system/fabrichat/placement.tsx
patterns/baselines/system/fabrichat/room.tsx
patterns/baselines/system/fabrifile
patterns/baselines/system/fabrifile/store.tsx
patterns/baselines/system/fabrifile/view.tsx
patterns/baselines/system/favorites-manager
patterns/baselines/system/favorites-manager/favorites-manager.tsx
patterns/baselines/system/home
patterns/baselines/system/home/home.tsx
patterns/baselines/system/journal
patterns/baselines/system/journal/journal.tsx
patterns/baselines/system/knowledge-graph
patterns/baselines/system/knowledge-graph/knowledge-graph.tsx
patterns/baselines/system/loom
patterns/baselines/system/loom/main.tsx
patterns/baselines/system/mentionables-inspector
patterns/baselines/system/mentionables-inspector/mentionables-inspector.tsx
patterns/baselines/system/notes
patterns/baselines/system/notes/daily-journal.tsx
patterns/baselines/system/notes/note-md.tsx
patterns/baselines/system/notes/note.tsx
patterns/baselines/system/notes/notebook.tsx
patterns/baselines/system/notes/voice-note.tsx
patterns/baselines/system/omnibox-fab
patterns/baselines/system/omnibox-fab/omnibox-fab.tsx
patterns/baselines/system/pattern-catalog
patterns/baselines/system/pattern-catalog/fake-catalog.tsx
patterns/baselines/system/piece-grid
patterns/baselines/system/piece-grid/piece-grid.tsx
patterns/baselines/system/private-inbox
patterns/baselines/system/private-inbox/private-inbox.tsx
patterns/baselines/system/profile-create
patterns/baselines/system/profile-create/profile-create.tsx
patterns/baselines/system/profile-embed
patterns/baselines/system/profile-embed/profile-embed.tsx
patterns/baselines/system/profile-home
patterns/baselines/system/profile-home/profile-home.tsx
patterns/baselines/system/profile-picker
patterns/baselines/system/profile-picker/profile-picker.tsx
patterns/baselines/system/quick-capture
patterns/baselines/system/quick-capture/quick-capture.tsx
patterns/baselines/system/self
patterns/baselines/system/self/self.tsx
patterns/baselines/system/shared-space
patterns/baselines/system/shared-space/shared-space-collection.tsx
patterns/baselines/system/space-overview
patterns/baselines/system/space-overview/space-overview.tsx
patterns/baselines/system/suggestion
patterns/baselines/system/suggestion-history
patterns/baselines/system/suggestion-history/suggestion-history.tsx
patterns/baselines/system/suggestion/suggestion.tsx
patterns/baselines/system/summary-index
patterns/baselines/system/summary-index/summary-index.tsx
patterns/dev
patterns/dev/catalog
patterns/dev/catalog/stories
patterns/dev/catalog/ui
patterns/dev/catalog/ui/controls
patterns/dev/catalog/ui/sidebar
patterns/dev/cell-link
patterns/dev/checks
patterns/dev/collaborative-note
patterns/dev/default-app-ben
patterns/dev/experimental
patterns/dev/factory-outputs
patterns/dev/factory-outputs/lot-watch
patterns/dev/factory-outputs/lot-with-coordinator-demo
patterns/dev/factory-outputs/parking-coordinator
patterns/dev/gideon-tests
patterns/dev/gideon-tests/notebook-nest-bug
patterns/dev/loom-chat-room-fixture
patterns/dev/loom-overlay-fixture
patterns/dev/map-captured-object-spread
patterns/dev/nested-map-ifelse-test
patterns/dev/plain-array-callback-locals
patterns/dev/regression
patterns/dev/render-test
patterns/dev/scope-bug-computed-vnode-blank
patterns/dev/scope-bug-ct1597-forward
patterns/dev/scope-bug-ct1597-reduce
patterns/dev/self-reference-test
patterns/dev/test
patterns/dev/test/cfc-trusted-write
patterns/dev/test/inferred-result-scope
patterns/dev/test/input-self
patterns/dev/test/non-idempotent
patterns/dev/test/share-space-declassify
patterns/dev/test/source-coverage
patterns/dev/test/static-key-reads
patterns/dev/test/writer-policy
patterns/examples
patterns/examples/arbitrary-wish-example
patterns/examples/array-in-cell-with-remove-editable
patterns/examples/aside
patterns/examples/cf-chart-demo
patterns/examples/cf-checkbox-cell
patterns/examples/cf-code-editor-cell
patterns/examples/cf-picker
patterns/examples/cf-render
patterns/examples/cf-render-subpath
patterns/examples/cf-tags
patterns/examples/cfc-agent-prompt-injection-demo
patterns/examples/cfc-authorized-save
patterns/examples/cfc-authorship-chat
patterns/examples/cfc-exchange-rules
patterns/examples/cfc-group-chat-demo
patterns/examples/cfc-input-cell-demo
patterns/examples/cfc-render-policy-demo
patterns/examples/cfc-row-label-mailbox
patterns/examples/cfc-row-label-records
patterns/examples/cfc-spec-gallery
patterns/examples/cfc-staged-publish
patterns/examples/cfc-trusted-component-examples
patterns/examples/cfc-trusted-surfaces
patterns/examples/clock
patterns/examples/compiler
patterns/examples/counter
patterns/examples/do-list
patterns/examples/drag-drop-demo
patterns/examples/fair-share
patterns/examples/fetch-json
patterns/examples/fetch-program-test
patterns/examples/form-demo
patterns/examples/group-chat-lobby
patterns/examples/group-chat-room
patterns/examples/iframe-cursor-canvas
patterns/examples/iframe-donut-menu
patterns/examples/iframe-donut-menu/assets
patterns/examples/iframe-verb-list
patterns/examples/image
patterns/examples/indexed-topics
patterns/examples/instantiate-pattern
patterns/examples/link-preview
patterns/examples/llm
patterns/examples/map-demo
patterns/examples/math-note
patterns/examples/mobile-app-demo
patterns/examples/multi-option-selection
patterns/examples/nested-counter
patterns/examples/nested-mentionables
patterns/examples/output_schema
patterns/examples/pattern-index
patterns/examples/phonetic-speller
patterns/examples/phonetic-speller/data
patterns/examples/profile-aware-writer
patterns/examples/profile-group-chat
patterns/examples/profile-roster-live-demo
patterns/examples/queue-test
patterns/examples/reactive-now
patterns/examples/reading-list
patterns/examples/router
patterns/examples/scoped-group-chat
patterns/examples/scoped-group-chat/plain-inputs
patterns/examples/scoped-group-chat/writable-inputs
patterns/examples/scoped-user-directory
patterns/examples/shared-profile-demo
patterns/examples/shared-profile-roster
patterns/examples/simple-list
patterns/examples/suggestable
patterns/examples/suggestion-test
patterns/examples/summary-index-tester
patterns/examples/text-swapper
patterns/examples/todo-list
patterns/examples/ui-variants
patterns/examples/wish-note-example
patterns/examples/write-and-run
patterns/integration
patterns/integration/controls
patterns/integration/fixtures
patterns/integration/fixtures/cf-iframe-bridge-multi-user
patterns/integration/fixtures/cfc-prepare
patterns/integration/fixtures/convergence-chat
patterns/integration/fixtures/convergence-chat-noderived
patterns/integration/fixtures/convergence-chat-optlink
patterns/integration/fixtures/convergence-chat-plain
patterns/integration/fixtures/convergence-chat-spacelink
patterns/integration/fixtures/data-file-multi-runtime
patterns/integration/fixtures/data-file-multi-runtime/data
patterns/integration/fixtures/drafted-chat
patterns/integration/fixtures/fabric-value-echo
patterns/integration/fixtures/fabrichat-add-offer
patterns/integration/fixtures/fabrichat-file-store
patterns/integration/fixtures/fabrichat-flat-manager-send
patterns/integration/fixtures/fabrichat-labeled-inbox
patterns/integration/fixtures/fabrichat-labeled-manager
patterns/integration/fixtures/fabrichat-labeled-own-profile
patterns/integration/fixtures/fabrichat-manager-profile-wish
patterns/integration/fixtures/fabrichat-private-catalog
patterns/integration/fixtures/fabrichat-room-profile-wish
patterns/integration/fixtures/fabrichat-rooms-unservable-entry
patterns/integration/fixtures/fabrichat-spaces
patterns/integration/fixtures/fabrichat-stamped-catalog
patterns/integration/fixtures/fabrichat-update-rehearsal
patterns/integration/fixtures/fabrichat-update-rehearsal/system
patterns/integration/fixtures/fabrichat-update-rehearsal/system/fabrichat
patterns/integration/fixtures/fabrichat-update-rehearsal/system/loom
patterns/integration/fixtures/fabrifile-store-profile-wish
patterns/integration/fixtures/home-catalog-commands
patterns/integration/fixtures/home-interface-schemas
patterns/integration/fixtures/home-interface-upgrade
patterns/integration/fixtures/list-scoped-element
patterns/integration/fixtures/lunch-poll-keyed-votes
patterns/integration/fixtures/lunch-poll-read-scale
patterns/integration/fixtures/lww-list
patterns/integration/fixtures/owner-private-inbox
patterns/integration/fixtures/private-inbox
patterns/integration/fixtures/reactive-vote-rows
patterns/integration/fixtures/recommend-a-book
patterns/integration/fixtures/share-intake
patterns/integration/fixtures/social-space-people
patterns/integration/fixtures/space-access-multi-runtime
patterns/integration/fixtures/sqlite-db-owner
patterns/integration/fixtures/sqlite-read-clearance
patterns/integration/reload
patterns/product
patterns/product/collection-naming
patterns/product/lobby
patterns/product/primitives
patterns/product/primitives/demo
patterns/product/workbench
patterns/showcase
patterns/showcase/battleship
patterns/showcase/battleship/multiplayer
patterns/showcase/battleship/pass-and-play
patterns/showcase/battleship/shared
patterns/showcase/card-piles
patterns/showcase/dice
patterns/showcase/iframe-firebreak-commons
patterns/showcase/iframe-impossible-machine
patterns/showcase/iframe-impossible-machine/machine-canvas
patterns/showcase/iframe-orbital-salvage-yard
patterns/showcase/iframe-ring-loops
patterns/showcase/iframe-shared-tape-lab
patterns/showcase/iframe-signal-atlas
patterns/showcase/inductor
patterns/showcase/inductor/lofi
patterns/showcase/inductor/pool
patterns/showcase/inductor/shared
patterns/showcase/scrabble
patterns/showcase/wordsearch
patterns/system
patterns/system/agent-queue
patterns/system/agent-run
patterns/system/backlinks-index
patterns/system/cfc
patterns/system/cfc/admin
patterns/system/cfc/prompt-injection
patterns/system/cfc/trusted-surfaces
patterns/system/chatbot
patterns/system/common-fabric
patterns/system/default-app
patterns/system/fabrichat
patterns/system/fabrifile
patterns/system/favorites-manager
patterns/system/home
patterns/system/journal
patterns/system/knowledge-graph
patterns/system/loom
patterns/system/mentionables-inspector
patterns/system/notes
patterns/system/omnibox-fab
patterns/system/pattern-catalog
patterns/system/piece-grid
patterns/system/private-inbox
patterns/system/profile-create
patterns/system/profile-embed
patterns/system/profile-face
patterns/system/profile-home
patterns/system/profile-picker
patterns/system/quick-capture
patterns/system/self
patterns/system/shared-space
patterns/system/social-space
patterns/system/space-overview
patterns/system/suggestion
patterns/system/suggestion-history
patterns/system/summary-index
patterns/tools
patterns/tools/test-support
```

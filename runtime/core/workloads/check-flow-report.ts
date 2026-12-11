/** Checks authored flow diagnostics against the shipped portable Wasm ABI. */

import {
  analyzePatternFlows,
  compilePattern,
} from "@commonfabric/pattern-compiler";
import { assert, assertEquals, assertStringIncludes } from "@std/assert";
import { fromFileUrl } from "@std/path";
import { loadFlowCheck } from "./report-flows.ts";

const [wasmPath] = Deno.args;
assert(wasmPath, "Pass the portable Wasm module");
const check = await loadFlowCheck(wasmPath);

function path(relative: string): string {
  return fromFileUrl(new URL(`../../../${relative}`, import.meta.url));
}

const fixture = path("base/pattern-compiler/test/fixtures/declared-flow.ts");
const report = analyzePatternFlows(fixture, check);
assert(report.ok, JSON.stringify(report));
assertEquals(
  report.sites.map((
    { event, declaredVerdict, verdict },
  ) => [event, declaredVerdict, verdict]),
  [
    ["guarded", "refused", "not_static"],
    ["sameAudience", "allowed", "not_static"],
    ["constant", "allowed", "allowed"],
    ["supplied", "allowed", "not_static"],
    ["empty", "allowed", "not_static"],
  ],
);
assertEquals(report.diagnostics.length, 1);
assertEquals(report.diagnostics[0].code, "DeclaredFlowRefused");
assertEquals(report.diagnostics[0].severity, "notice");
assertStringIncludes(report.diagnostics[0].message, "signals.flag");
assertStringIncludes(report.diagnostics[0].message, "publicRows.message");
assertStringIncludes(report.diagnostics[0].message, "did:example:alice");
const [guard] = report.sites;
const text = await Deno.readTextFile(fixture);
const rows = text.split("\n");
assertStringIncludes(rows[guard.line - 1], "publicRows.putKey");
assertEquals(guard.influences[0].kind, "control");
assertStringIncludes(
  rows[guard.influences[0].line - 1],
  'signals.field("probe", "flag")',
);
const membership = report.sites.find((site) => site.event === "empty")!;
assertEquals(membership.influences.map(({ read, kind }) => [read, kind]), [
  ["signals", "control"],
]);
assertStringIncludes(rows[membership.influences[0].line - 1], "signals.length");
assert(
  !compilePattern(fixture).ok,
  "The ordinary compiler cannot emit an unprotected plan",
);

for (const workload of ["home", "fabrichat", "topics", "lunch_poll"]) {
  const source = path(`row-patterns/playable/${workload}.tsx`);
  assert(compilePattern(source, undefined, true).ok, workload);
  const diagnostics = analyzePatternFlows(source, check);
  assert(diagnostics.ok, JSON.stringify(diagnostics));
  assert(diagnostics.sites.length > 0);
  assert(diagnostics.sites.every((site) => site.verdict === "not_static"));
  assertEquals(diagnostics.diagnostics, []);
  console.log(
    `${workload}: ${diagnostics.sites.length} runtime-dependent flow sites`,
  );
}
console.log(
  "Authored flow diagnostics matched the portable checker, including the lookup and write positions.",
);

const queryFixture = path(
  "base/pattern-compiler/test/fixtures/query-observations.ts",
);
const query = analyzePatternFlows(queryFixture, check);
assert(query.ok, JSON.stringify(query));
const queryText = (await Deno.readTextFile(queryFixture)).split("\n");
const cases = [
  [
    "matchingCount",
    "count",
    "signals.active",
    "signal.active === true",
    ".length",
  ],
  [
    "matchedNames",
    "membership",
    "signals.active",
    "signal.active === false",
    "matchedNames",
  ],
  [
    "rankedNames",
    "order",
    "signals.priority",
    "a.priority - b.priority",
    "rankedNames",
  ],
] as const;
for (const [name, kind, field, expression, output] of cases) {
  const site = query.sites.find(({ target }) => target === `output.${name}`);
  assert(site, `Missing output site for ${name}`);
  assertEquals(site.declaredVerdict, "refused");
  const influence = site.influences.find((item) => item.read === field);
  assert(influence);
  assertEquals(influence.kind, kind);
  assertStringIncludes(
    queryText[influence.line - 1].slice(influence.column - 1),
    expression,
  );
  const diagnostic = query.diagnostics.find(({ message }) =>
    message.includes(`output.${name}`)
  );
  assert(diagnostic);
  assertStringIncludes(diagnostic.message, kind);
  assertStringIncludes(diagnostic.message, field);
  assertStringIncludes(queryText[diagnostic.line - 1], output);
}
for (
  const name of ["publicCount", "publicNames", "publicGroups", "audienceCount"]
) {
  const site = query.sites.find(({ target }) => target === `output.${name}`);
  assertEquals(site?.declaredVerdict, "allowed");
}
const floorOnly = query.sites.find((site) =>
  site.target === "output.floorOnlyCount"
);
assertEquals(floorOnly?.declaredVerdict, "not_static");
assertEquals(floorOnly?.verdict, "not_static");
assertEquals(query.diagnostics.length, 3);
assert(
  !compilePattern(queryFixture).ok,
  "The report cannot emit an executable for confidential relations",
);
console.log(
  "Query count, membership and order point to the actual private read",
);

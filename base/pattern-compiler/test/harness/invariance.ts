/** Source-level and compiled checks of binding, behavior, and lock stability. */

import { assertEquals } from "@std/assert";
import ts from "typescript";

import { admitted, rejected } from "./fixtures.ts";
import {
  checkFixture,
  createHarnessProgram,
  type HarnessArtifact,
  type HarnessFixture,
  type HarnessOptions,
  type PatternCompiler,
  runLoweringHarness,
} from "./mod.ts";
import { fixtureView, runPlainProbe } from "./plain-module.ts";

const imports =
  'import { handler, pattern, UI, type Confidential, type PerSpace } from "@commonfabric/pattern-language";\n';

const original =
  'import { handler, pattern, UI } from "@commonfabric/pattern-language";\n' + `
  interface Row { title: string; points: number }
  type State = { rows: Row[] };
  type Ordinary<T, _Ignored> = T;

  function score(row: Row): number {
    if (row.points < 0) return 0;
    return row.points * 2;
  }
  function summarize(state: State): Ordinary<number[], "ordinary alias"> {
    return state.rows.map((row) => score(row));
  }
  function edit(state: State, event: { name: string; delta: number }) {
    const row = state.rows.find((item) => item.title === event.name);
    if (row !== undefined) row.points += event.delta;
  }

  const update = handler<{ name: string; delta: number }, State>((event, state) => edit(state, event));
  export default pattern<State>((state) => ({
    values: summarize(state),
    update: update(state),
    [UI]: <div>{summarize(state).join(",")}</div>,
  }));
`;

// Resolve by symbol so an unrelated property, literal, or shadowing local keeps its spelling.
const renamedBindings = new Map([
  ["Row", "Entry"],
  ["State", "Model"],
  ["Ordinary", "Confidential"],
  ["score", "measure"],
  ["summarize", "collectValues"],
  ["edit", "applyChange"],
  ["update", "changeValue"],
]);

/** Renames the fixture's declarations and reverses all dependency-safe groups. */
export function renameAndReorder(source = original): string {
  const program = createHarnessProgram(source);
  const file = program.getSourceFile("/fixture.tsx")!;
  const checker = program.getTypeChecker();
  const names = new Map<ts.Symbol, string>();
  for (const statement of file.statements) {
    const declarations = ts.isVariableStatement(statement)
      ? statement.declarationList.declarations
      : ts.isFunctionDeclaration(statement) ||
          ts.isInterfaceDeclaration(statement) ||
          ts.isTypeAliasDeclaration(statement)
      ? [statement]
      : [];
    for (const declaration of declarations) {
      const name = ts.getNameOfDeclaration(declaration);
      if (!name || !ts.isIdentifier(name)) continue;
      const renamed = renamedBindings.get(name.text);
      const symbol = checker.getSymbolAtLocation(name);
      if (symbol && renamed) names.set(symbol, renamed);
    }
  }
  assertEquals(
    names.size,
    renamedBindings.size,
    "Every helper must be renamed",
  );
  const sections = file.statements.map((node) => {
    const start = node.getStart(file);
    let text = node.getText(file);
    const edits: { start: number; end: number; name: string }[] = [];
    const visit = (child: ts.Node): void => {
      if (ts.isIdentifier(child)) {
        const symbol = checker.getSymbolAtLocation(child);
        const name = symbol && names.get(symbol);
        if (name) {
          edits.push({
            start: child.getStart(file) - start,
            end: child.end - start,
            name,
          });
        }
      }
      ts.forEachChild(child, visit);
    };
    visit(node);
    for (const edit of edits.reverse()) {
      text = text.slice(0, edit.start) + edit.name + text.slice(edit.end);
    }
    return text;
  });
  // Imports are hoisted by ES modules. The exported callback reads the
  // bound handler only when invoked, after module initialization.
  const [importSection, ...declarations] = sections;
  return [importSection, ...declarations.reverse()].join("\n");
}

const events = [
  { name: "pear", delta: 2 },
  { name: "apple", delta: -3 },
  { name: "missing", delta: 20 },
];

const invariance = admitted(original, [
  { values: [0, 4], view: { tag: "div", props: { children: "0,4" } } },
  { values: [2, 4], view: { tag: "div", props: { children: "2,4" } } },
  { values: [2, 0], view: { tag: "div", props: { children: "2,0" } } },
  { values: [2, 0], view: { tag: "div", props: { children: "2,0" } } },
], {
  requiredSections: ["handlers", "views", "templates"],
  probes: [{
    name: "derived view and events",
    inputs: () => ({
      args: [{
        rows: [{ title: "pear", points: -1 }, { title: "apple", points: 2 }],
      }, events.map((event) => ({ ...event }))],
    }),
    observe: ({ default: pattern }, state, batch) => {
      if (typeof pattern !== "function" || !Array.isArray(batch)) {
        throw new Error("Expected a pattern and event sequence");
      }
      const snapshot = () => {
        const result = pattern(state);
        return { values: result.values, view: fixtureView(result) };
      };
      const observations = [snapshot()];
      for (const event of batch) {
        pattern(state).update(event);
        observations.push(snapshot());
      }
      return observations;
    },
  }],
});

/** Checks both source variants before a compiler is available. */
export function assertPlainRenameReorderInvariance(): void {
  for (const source of [original, renameAndReorder()]) {
    const { program, entry } = checkFixture({ ...invariance.fixture, source });
    assertEquals(
      runPlainProbe(program, entry, invariance.fixture.probes![0]),
      invariance.expected,
    );
  }
}

/** Applies Rule 6 to both source variants and compares their compiled behavior. */
export async function assertRenameReorderInvariance(
  compiler: PatternCompiler,
  options: HarnessOptions = {},
): Promise<void> {
  const first = await runLoweringHarness(invariance.fixture, compiler, options);
  const second = await runLoweringHarness(
    { ...invariance.fixture, source: renameAndReorder() },
    compiler,
    options,
  );
  assertEquals(first.observations, second.observations);
}

/** Closed-name, mixed-number, and stored-null fixtures required by M7.1. */
export const requiredRejections = {
  policy: rejected(
    imports +
      'declare const readers: readonly [{ kind: "reader" }]; export default pattern<{ title: Confidential<string, typeof readers> }>(() => ({}));',
    "LANG-27",
    "typeof readers",
  ),
  component: rejected(
    'import { Component } from "./absent.ts"; export const view = <Component />;',
    "TS2307",
    '"./absent.ts"',
  ),
  mixed: rejected("export const value = 2n + 0.5;", "LANG-68", "+"),
  row: rejected(
    imports +
      "interface Row { nested: (number | null)[] } export default pattern<{ rows: PerSpace<Row[]> }>(() => ({}));",
    "LANG-96",
    "(number | null)[]",
  ),
  input: rejected(
    imports + "export default pattern<{ input: number | null }>(() => ({}));",
    "LANG-96",
    "number | null",
  ),
  output: rejected(
    imports + "export default pattern<{}>(() => ({ output: null }));",
    "LANG-97",
    "null",
  ),
  event: rejected(
    imports + "const update = handler<{ event: number | null }, {}>(() => {});",
    "LANG-98",
    "number | null",
  ),
  query: rejected(
    imports +
      "export default pattern<{ query: (param: number | null) => number[] }>(() => ({}));",
    "LANG-98",
    "number | null",
  ),
};

const lockSource = `
  import { handler, pattern, type PerSpace } from "@commonfabric/pattern-language";
  interface Reading { oldField: number }
  type State = { readings: PerSpace<Reading[]> };
  const add = handler<void, State>((_, state) => { state.readings.push({ oldField: 7 }); });
  export default pattern<State>((state) => ({ value: state.readings[0]?.oldField, add: add(state) }));
`;

/** Builds the same logical read against the original or updated schema. */
function lockFixture(source: string, field: string): HarnessFixture {
  return {
    source,
    requiredSections: ["relations", "handlers"],
    probes: [{
      name: "existing reading",
      inputs: () => ({ args: [{ readings: [{ [field]: 23 }] }] }),
      observe: ({ default: pattern }, state) => {
        if (typeof pattern !== "function") {
          throw new Error("Missing lock fixture pattern");
        }
        return pattern(state).value;
      },
    }],
  };
}

/** Requires a compiled artifact and the lock the fixture actually used. */
function requireLock(artifact: HarnessArtifact | undefined) {
  if (!artifact?.lock) throw new Error("T-PLAN-16 requires an emitted lock");
  return artifact.lock;
}

/** One persisted row addressed by the plan's permanent identifiers. */
export interface StoredReading {
  readonly relationId: number;
  readonly fields: ReadonlyMap<number, number>;
}

/** Includes a runner for a preexisting row, shared across schema versions. */
export interface LockHarnessOptions extends HarnessOptions {
  readonly readStored: (
    artifact: HarnessArtifact,
    row: StoredReading,
  ) => unknown | Promise<unknown>;
}

/** Exercises frozen compilation, field rename, retirement, and site stability. */
export async function assertLockInvariance(
  compiler: PatternCompiler,
  options: LockHarnessOptions,
): Promise<void> {
  const initial = await runLoweringHarness(
    lockFixture(lockSource, "oldField"),
    compiler,
    { ...options, updateLock: true },
  );
  const lock = requireLock(initial.artifact);
  if (Object.keys(lock.derivedSites.active).length === 0) {
    throw new Error("PLAN-12: the row allocation site is absent from the lock");
  }
  const relation = Object.entries(lock.fields).find(([, fields]) =>
    Object.hasOwn(fields.active, "oldField")
  );
  if (!relation) throw new Error("PLAN-8: the field is absent from the lock");
  const [relationId, fields] = relation;
  const fieldId = fields.active.oldField;
  const renamedSource = lockSource.replaceAll("oldField", "renamedField");
  const formatted = lockSource.replaceAll("\n", "\n\n");
  const frozen = { ...options, lock, updateLock: false };
  const unchanged = await runLoweringHarness(
    lockFixture(lockSource, "oldField"),
    compiler,
    frozen,
  );
  assertEquals(
    unchanged.artifact?.bytes,
    initial.artifact?.bytes,
    "PLAN-11: unchanged source must retain its plan",
  );
  const reformatted = await runLoweringHarness(
    lockFixture(formatted, "oldField"),
    compiler,
    frozen,
  );
  assertEquals(
    reformatted.artifact?.bytes,
    initial.artifact?.bytes,
    "PLAN-12: formatting must retain sites",
  );
  const renames = [{
    kind: "fields" as const,
    relationId: Number(relationId),
    from: "oldField",
    to: "renamedField",
  }];
  await runLoweringHarness(
    {
      source: renamedSource,
      rejection: {
        stage: "lower",
        diagnostic: {
          rule: "PLAN-11",
          construct: "PropertySignature",
          text: "renamedField: number",
        },
      },
    },
    compiler,
    { ...frozen, renames },
  );
  const renamed = await runLoweringHarness(
    lockFixture(renamedSource, "renamedField"),
    compiler,
    {
      ...frozen,
      updateLock: true,
      renames,
    },
  );
  const renamedLock = requireLock(renamed.artifact);
  assertEquals(
    renamedLock.fields[relationId].active.renamedField,
    fieldId,
    "PLAN-9: a rename retains the field ID",
  );
  assertEquals(renamed.observations, initial.observations);
  const persisted = {
    relationId: Number(relationId),
    fields: new Map([[fieldId, 23]]),
  };
  for (const artifact of [initial.artifact!, renamed.artifact!]) {
    assertEquals(
      await options.readStored(artifact, persisted),
      23,
      "T-PLAN-16: both plans must read the same persisted field",
    );
  }
  const replaced = await runLoweringHarness(
    lockFixture(
      renamedSource.replaceAll("renamedField", "replacement"),
      "replacement",
    ),
    compiler,
    {
      ...options,
      lock: renamedLock,
      updateLock: true,
      retire: [{
        kind: "fields",
        relationId: Number(relationId),
        name: "renamedField",
      }],
    },
  );
  const replacement = requireLock(replaced.artifact).fields[relationId];
  if (
    !replacement.retired.includes(fieldId) ||
    !Object.hasOwn(replacement.active, "replacement") ||
    replacement.active.replacement === fieldId
  ) {
    throw new Error("PLAN-10: a replaced field must retire its ID permanently");
  }
}

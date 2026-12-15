/** Checks plain evaluation under binding renames and declaration reordering. */

import { assertEquals } from "@std/assert";
import ts from "typescript";

import { admitted } from "./fixtures.ts";
import { fixtureView, runPlainProbe } from "./plain-module.ts";
import { createHarnessProgram } from "./program.ts";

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
function renameAndReorder(source = original): string {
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

/** Checks both source variants against the same expected events and views. */
export function assertPlainRenameReorderInvariance(): void {
  for (const source of [original, renameAndReorder()]) {
    const entry = "/fixture.tsx";
    const program = createHarnessProgram(source, entry);
    assertEquals(
      runPlainProbe(program, entry, invariance.fixture.probes![0]),
      invariance.expected,
    );
  }
}

/** Varies a pattern by renaming its bindings and reordering its declarations. */

import { assertEquals } from "@std/assert";
import ts from "typescript";

import { type FixtureCase, stepped } from "./fixtures.ts";
import { createHarnessProgram } from "./program.ts";

const original =
  'import { type Default, handler, pattern, type PatternState, UI } from "@commonfabric/pattern-language";\n' +
  `
  interface Row { title: string; points: number }
  type State = { rows: Default<Row[], []> };
  type Ordinary<T, _Ignored> = T;

  function score(row: Row): number {
    if (row.points < 0) return 0;
    return row.points * 2;
  }
  function summarize(rows: readonly Row[]): Ordinary<number, "ordinary alias"> {
    return rows.reduce((total, row) => total + score(row), 0);
  }
  function edit(row: Row, delta: number) {
    row.points += delta;
  }

  const add = handler<{ name: string; start: number }, State>((event, state) => { state.rows.push({ title: event.name, points: event.start }); });
  const update = handler<{ name: string; delta: number }, State>((event, state) => {
    const row = state.rows.find((item) => item.title === event.name);
    if (row !== undefined) edit(row, event.delta);
  });
  export default pattern((state: PatternState<State>) => ({
    values: state.rows.map((row) => row.points),
    total: summarize(state.rows),
    add: add(state),
    update: update(state),
    [UI]: <div role="status" aria-label="scores">{summarize(state.rows)}</div>,
  }));
`;

// Resolve by symbol so an unrelated property, literal, or shadowing local keeps its spelling.
const renamedBindings = new Map([
  ["Row", "Entry"],
  ["State", "Model"],
  ["Ordinary", "Confidential"],
  ["score", "measure"],
  ["summarize", "addValues"],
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

const steps = `
  ada.sends(app.add, { name: "pear", start: -1 }),
  ada.sends(app.add, { name: "apple", start: 2 }),
  ada.sees(app.values, [-1, 2]), ada.sees(app.total, 4),
  ada.sends(app.update, { name: "pear", delta: 2 }),
  ada.sees(app.values, [1, 2]), ada.sees(app.total, 6),
  ada.sends(app.update, { name: "apple", delta: -3 }),
  ada.sees(app.values, [1, -1]), ada.sees(app.total, 2),
  ada.sends(app.update, { name: "missing", delta: 20 }),
  ada.sees(app.values, [1, -1]),
  ada.sees(control("status", "scores").all.textContent, ["2"]),
`;

/** Both variants answer the same events with the same values and view. */
export function* renameAndReorderCases(): Iterable<
  readonly [string, FixtureCase]
> {
  yield ["declarations in order", stepped(original, steps)];
  yield [
    "declarations renamed and reversed",
    stepped(renameAndReorder(), steps),
  ];
}

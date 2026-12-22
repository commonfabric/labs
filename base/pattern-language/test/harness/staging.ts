/** Writes the modules that compare one program's compiled and plain results. */

import ts from "typescript";

import type { CompiledCase } from "./compiled.ts";
import type { AdmittedFixture, HarnessFixture } from "./fixtures.ts";
import { evaluateScript, numberText, textExpression } from "./observation.ts";
import { createHarnessProgram } from "./program.ts";

/** Where a program computes its result. */
export type Place = "handler" | "view";

const language = "@commonfabric/pattern-language";

function files({ source, file = "/fixture.tsx", modules }: HarnessFixture) {
  return Object.fromEntries(
    Object.entries({ ...modules, [file]: source })
      .map(([path, text]) => [path.slice(1), text]),
  );
}

/** Types the call of a module's exported `probe()`. */
function probeType(program: ts.Program, entry: string) {
  const checker = program.getTypeChecker();
  const file = program.getSourceFile(entry)!;
  const probe = checker.getExportsOfModule(checker.getSymbolAtLocation(file)!)
    .find(({ name }) => name === "probe");
  if (!probe) throw new Error(`No \`probe()\` in ${entry}`);
  const [signature] = checker.getTypeOfSymbolAtLocation(probe, file)
    .getCallSignatures();
  return { checker, type: signature.getReturnType() };
}

/** Stages a module whose `probe()` gives a known value. */
function valueCases(
  id: string,
  fixture: HarnessFixture,
  value: unknown,
): CompiledCase[] {
  const entry = fixture.file ?? "/fixture.tsx";
  const { checker, type } = probeType(
    createHarnessProgram(fixture.source, entry, fixture.modules),
    entry,
  );
  const show = textExpression(checker, type, "value");
  const expected = JSON.stringify(
    evaluateScript(`${numberText} return ${show};`, { value }),
  );
  const helper = show.includes("numberText") ? numberText + "\n" : "";
  return (["handler", "view"] as const satisfies readonly Place[]).map(
    (place) => ({
      id: `${id}-${place}`,
      files: {
        ...files(fixture),
        "main.tsx":
          `import { type Default, handler, pattern, type PatternState } from "${language}";
import { probe } from ".${entry}";
type State = { shown: Default<string, ""> };
${helper}function show(): string { const value = probe(); return ${show}; }
const run = handler<void, State>((_, state) => { state.shown = ${
            place === "handler" ? "show()" : '"unused"'
          }; });
export default pattern((state: PatternState<State>) => ({ run: run(state), shown: ${
            place === "handler" ? "state.shown" : "show()"
          } }));
`,
        "main.test.ts": testModule(
          `${id}-${place}`,
          `ada.sends(app.run, undefined), ada.sees(app.shown, ${expected})`,
        ),
      },
    }),
  );
}

/** Writes a test of `./main.tsx`, or of `entry`, that takes `steps` in order. */
export function testModule(
  id: string,
  steps: string,
  { entry = "/main.tsx", inputs = "{}" } = {},
): string {
  // The compiler refuses an unused import, so import the selectors in use.
  const imports = ["control", "test", "wait"].filter((name) =>
    name === "test" || steps.includes(name + "(")
  );
  const actors = [
    ["ben", 't.writer("Ben")'],
    ["cyd", 't.sender("Cyd")'],
    ["tab", 'ada.session("Other tab")'],
  ].filter(([name]) => steps.includes(name + "."))
    .map(([name, value]) => `  const ${name} = ${value};\n`).join("");
  return `import { ${imports.join(", ")} } from "${language}/test";
import Fixture from ".${entry}";
export const only = test(${JSON.stringify(id)}, (t) => {
  const ada = t.owner("Ada");
${actors}  const app = Fixture(${inputs});
  return [${steps}];
});
`;
}

/** Stages what an admitted fixture says about its behavior. */
export function fixtureStages(
  id: string,
  { fixture, observation }: AdmittedFixture,
): CompiledCase[] {
  if (observation === "types") return [];
  if ("value" in observation) {
    return valueCases(id, fixture, observation.value);
  }
  return [{
    id,
    files: {
      ...files(fixture),
      "main.test.ts": testModule(id, observation.steps, {
        entry: fixture.file ?? "/fixture.tsx",
        inputs: observation.inputs,
      }),
    },
  }];
}

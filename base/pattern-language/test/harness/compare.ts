/**
 * Compares compiled programs with JavaScript.
 *
 * Run it as a script to compare more generated programs than the test does, or
 * with `--record` to rewrite the list of fixtures the compiler refuses.
 */

import { parseArgs } from "@std/cli/parse-args";
import ts from "typescript";

import * as language from "@commonfabric/pattern-language";

import { runCompiled } from "./compiled.ts";
import { fixtureCases } from "./coverage.ts";
import type { HarnessFixture } from "./fixtures.ts";
import { functionCases } from "./generated-functions.ts";
import { queryCases } from "./generated-queries.ts";
import { fixtureStages } from "./staging.ts";

/** The recorded list of fixtures the compiler refuses. */
export const refusedRecord = new URL("refused.tsv", import.meta.url);

/** What compiling and running a set of programs showed. */
export interface Comparison {
  /** Programs whose compiled result differs, with what the test reported. */
  readonly failures: readonly string[];

  /** Programs the compiler refuses, one tab-separated line for each. */
  readonly refusals: readonly string[];

  readonly ran: number;
}

/** Compares every admitted fixture with its stated behavior. */
export async function compareFixtures(): Promise<Comparison> {
  const names = new Map<string, string>();
  const cases = [];
  let index = 0;
  for (const [name, test] of fixtureCases()) {
    if (!test.admitted) continue;
    for (const stage of fixtureStages(`fixture-${index++}`, test)) {
      const place = stage.id.match(/-(handler|view)$/)?.[1];
      names.set(stage.id, place ? `${name}\t${place}` : `${name}\tpattern`);
      cases.push(stage);
    }
  }
  const outcomes = await runCompiled(cases);
  const failures = [];
  const refusals = [];
  for (const { id } of cases) {
    const outcome = outcomes.get(id)!;
    const name = names.get(id)!;
    if ("refused" in outcome) {
      const { file, line, rule, message } = outcome.refused;
      refusals.push([name, file, line, rule, message].join("\t"));
    } else {
      for (const failure of outcome.failures) {
        failures.push(`${name}: ${failure}`);
      }
    }
  }
  return { failures, refusals, ran: cases.length - refusals.length };
}

/** Compares generated functions and queries with JavaScript. */
export async function compareGenerated(
  { seed, functions, queries }: {
    seed: number;
    functions: number;
    queries: number;
  },
): Promise<Comparison> {
  const cases = [
    ...functionCases(seed, functions),
    ...queryCases(seed, queries),
  ];
  const outcomes = await runCompiled(cases);
  const failures = [];
  const refusals = [];
  for (const { id, files } of cases) {
    const outcome = outcomes.get(id)!;
    if ("refused" in outcome) {
      const { rule, message } = outcome.refused;
      refusals.push(`${id.split("-")[0]}\t${rule}\t${message}`);
    } else if (outcome.failures.length) {
      failures.push(
        [id, ...outcome.failures, ...Object.values(files)].join("\n"),
      );
    }
  }
  return { failures, refusals, ran: cases.length - refusals.length };
}

/** Answers what JavaScript gives for a fixture's exported `probe()`. */
export function evaluateFixture(
  { source, file = "/fixture.tsx", modules }: HarnessFixture,
): unknown {
  const sources: Record<string, string> = { ...modules, [file]: source };
  const loaded = new Map<string, Record<string, unknown>>();
  const load = (path: string) => {
    const known = loaded.get(path);
    if (known) return known;
    if (!(path in sources)) throw new Error(`Unknown module ${path}`);
    const exports: Record<string, unknown> = {};
    loaded.set(path, exports);
    const { outputText } = ts.transpileModule(sources[path], {
      compilerOptions: {
        module: ts.ModuleKind.CommonJS,
        target: ts.ScriptTarget.ESNext,
      },
    });
    new Function("exports", "require", outputText)(
      exports,
      (specifier: string) =>
        specifier === "@commonfabric/pattern-language"
          ? language
          : load(specifier.replace(/^\./, "")),
    );
    return exports;
  };
  const { probe } = load(file);
  if (typeof probe !== "function") throw new Error(`No \`probe()\` in ${file}`);
  return probe();
}

if (import.meta.main) {
  const { record, seed, functions, queries } = parseArgs(Deno.args, {
    boolean: ["record"],
    string: ["seed", "functions", "queries"],
    default: { seed: "1", functions: "1000", queries: "1000" },
  });
  if (record) {
    const { refusals } = await compareFixtures();
    await Deno.writeTextFile(refusedRecord, refusals.join("\n") + "\n");
  } else {
    const { failures, refusals, ran } = await compareGenerated({
      seed: Number(seed),
      functions: Number(functions),
      queries: Number(queries),
    });
    for (const failure of failures) console.log(failure + "\n");
    for (const refusal of new Set(refusals)) {
      const count = refusals.filter((other) => other === refusal).length;
      console.log(`refused ${count}\t${refusal}`);
    }
    console.log(`${ran} ran, ${failures.length} differ from JavaScript`);
    if (failures.length) Deno.exit(1);
  }
}

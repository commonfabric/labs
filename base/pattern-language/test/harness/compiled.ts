/** Runs staged pattern modules through `cf test` and groups what it reports. */

import { dirname, fromFileUrl, join, resolve } from "@std/path";

/** Files of one compiled case, keyed by path relative to its directory. */
export interface CompiledCase {
  readonly id: string;

  /** Includes `main.test.ts`, whose tests carry the case's id as their name. */
  readonly files: Readonly<Record<string, string>>;
}

/** Where and why the compiler refused a module. */
export interface Refusal {
  readonly file: string;
  readonly line: number;
  readonly rule: string;
  readonly message: string;
}

/** A case either ran, with one entry per failed test, or did not compile. */
export type Outcome =
  | { readonly refused: Refusal }
  | { readonly failures: readonly string[] };

interface Report {
  readonly tests: readonly {
    readonly name: string;
    readonly passed: boolean;
    readonly failure: unknown;
  }[];
  readonly diagnostics: readonly (Refusal & { readonly severity: string })[];
}

const core = fromFileUrl(new URL("../../../../runtime/core/", import.meta.url));

// Refused modules stop a whole invocation, so a small group limits how many
// cases run again without them.
const groupSize = 40;

/** Builds `cf` unless the environment names a directory that has it. */
async function binary(): Promise<string> {
  const prebuilt = Deno.env.get("CF_TEST_BIN_DIR");
  if (prebuilt) return resolve(prebuilt, "cf");
  const { success } = await new Deno.Command("cargo", {
    cwd: core,
    args: ["build", "--quiet", "--locked", "--bin", "cf"],
  }).spawn().status;
  if (!success) throw new Error("Building `cf` failed");
  return resolve(
    core,
    Deno.env.get("CARGO_TARGET_DIR") || "target",
    "debug/cf",
  );
}

async function cfTest(
  cf: string,
  root: string,
  ids: readonly string[],
): Promise<Report> {
  const { stdout, stderr } = await new Deno.Command(cf, {
    args: [
      "test",
      "--json",
      "--root",
      ".",
      ...ids.map((id) => `${id}/main.test.ts`),
    ],
    cwd: root,
  }).output();
  const text = new TextDecoder().decode(stdout);
  try {
    return JSON.parse(text);
  } catch {
    throw new Error(
      `\`cf test\` gave no report\n${new TextDecoder().decode(stderr)}${text}`,
    );
  }
}

/** Runs one group again without its refused cases until every module compiles. */
async function runGroup(
  cf: string,
  root: string,
  group: readonly CompiledCase[],
): Promise<ReadonlyMap<string, Outcome>> {
  const outcomes = new Map<string, Outcome>();
  let ids = group.map(({ id }) => id);
  while (ids.length) {
    const { tests, diagnostics } = await cfTest(cf, root, ids);
    const errors = diagnostics.filter(({ severity }) => severity === "Error");
    for (const { file, line, rule, message } of errors) {
      const [, id, name] = file.match(/^(?:\.\/)?([^/]+)\/(.+)$/) ?? [];
      if (!ids.includes(id)) {
        throw new Error(`Diagnostic outside the cases: ${file} ${message}`);
      }
      if (!outcomes.has(id)) {
        outcomes.set(id, { refused: { file: name, line, rule, message } });
      }
    }
    if (errors.length) {
      ids = ids.filter((id) => !outcomes.has(id));
      continue;
    }
    for (const id of ids) {
      const own = tests.filter(({ name }) => name === id);
      if (!own.length) throw new Error(`\`cf test\` ran no test of ${id}`);
      outcomes.set(id, {
        failures: own.filter(({ passed }) => !passed)
          .map(({ failure }) => JSON.stringify(failure)),
      });
    }
    break;
  }
  return outcomes;
}

/** Compiles and runs every case, and answers its outcome under its id. */
export async function runCompiled(
  cases: readonly CompiledCase[],
): Promise<ReadonlyMap<string, Outcome>> {
  if (new Set(cases.map(({ id }) => id)).size !== cases.length) {
    throw new Error("Expected a distinct id for each case");
  }
  const cf = await binary();
  const root = await Deno.makeTempDir({ prefix: "compiled-" });
  try {
    for (const { id, files } of cases) {
      for (const [name, source] of Object.entries(files)) {
        const path = join(root, id, name);
        await Deno.mkdir(dirname(path), { recursive: true });
        await Deno.writeTextFile(path, source);
      }
    }
    const groups: CompiledCase[][] = [];
    for (let i = 0; i < cases.length; i += groupSize) {
      groups.push(cases.slice(i, i + groupSize));
    }
    const outcomes = new Map<string, Outcome>();
    const workers = Math.max(1, Math.floor(navigator.hardwareConcurrency / 2));
    await Promise.all(Array.from({ length: workers }, async () => {
      for (let group = groups.pop(); group; group = groups.pop()) {
        for (const [id, outcome] of await runGroup(cf, root, group)) {
          outcomes.set(id, outcome);
        }
      }
    }));
    return outcomes;
  } finally {
    await Deno.remove(root, { recursive: true });
  }
}

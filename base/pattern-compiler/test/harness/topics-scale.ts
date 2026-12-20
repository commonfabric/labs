/** Supplies the native scale test with the Topics plans and locked query IDs. */

import { fromFileUrl, join, resolve } from "@std/path";

import { decodeExecutablePlan, parsePlanLock } from "../../src/plan/mod.ts";

const core = fromFileUrl(new URL("../../../../runtime/core/", import.meta.url));
const output = resolve(
  core,
  Deno.env.get("CARGO_TARGET_DIR") || "target",
  "topics-scale",
);

// The Rust test reads the fixtures in a process with read access only.
if (Deno.args[0] === "--prepare") {
  await Deno.mkdir(output, { recursive: true });
  const board = join(output, "board.ts");
  await Deno.writeTextFile(
    board,
    `
    import {pattern,type PatternState,type PerSpace,type Default} from "@commonfabric/pattern-language";
    interface Topic { title: string }
    interface State { topics: PerSpace<Default<Topic[], []>> }
    export const Board = pattern((state: PatternState<State>) => ({
      page: state.topics.map(row=>({title:row.title})).slice(0,50),
      all: state.topics.map(row=>({label:row.title})),
    }));
  `,
  );
  const topics = join(
    core,
    "../../base/pattern-language/survey/topics/main.ts",
  );
  for (const [name, path] of [["Topics", topics], ["Board", board]]) {
    const status = await new Deno.Command("cargo", {
      cwd: core,
      args: [
        "run",
        "--quiet",
        "--locked",
        "--bin",
        "commonfabric-compiler",
        "--",
        "--compile",
        path,
        "--out-dir",
        join(output, name),
      ],
    }).spawn().status;
    if (!status.success) throw new Error("Scale fixture compilation failed");
  }
} else {
  console.log(JSON.stringify([
    ...fixtures("Topics", ["activity"]),
    ...fixtures("Board", ["page", "all"]),
  ]));
}

/** Resolves each output through the lock of the same executable. */
function fixtures(name: string, scenarios: string[]) {
  const bytes = Deno.readFileSync(join(output, name, "root.plan"));
  const plan = decodeExecutablePlan(bytes);
  const lock = parsePlanLock(
    Deno.readTextFileSync(join(output, name, "root.lock")),
  );
  const relation = lock.relations.active[`entry#${name}.topics`];
  const fields = lock.fields[relation].active;
  return scenarios.map((scenario) => {
    const query = lock.exports.active[`output:entry#${name}.${scenario}`];
    if (!plan.queries.has(query)) throw new Error("Missing scale query");
    return { plan: bytes.toHex(), query, relation, fields, scenario };
  });
}

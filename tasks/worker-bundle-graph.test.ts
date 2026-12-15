import { assert, assertEquals } from "@std/assert";
import { test } from "@commonfabric/test-support/test";

const WORKER_ENTRY = "runtime/row-client/src/worker/core-worker.ts";

const REQUIRED_SUFFIXES = [
  "runtime/row-client/src/protocol/binary.ts",
  "runtime/row-client/src/worker/wasm.ts",
];
type DenoInfoDependency = {
  code?: { specifier?: string };
  type?: { specifier?: string };
};

type DenoInfoModule = {
  specifier: string;
  dependencies?: DenoInfoDependency[];
};

type DenoInfoGraph = {
  roots: string[];
  redirects?: Record<string, string>;
  modules: DenoInfoModule[];
};

/** The specifiers reachable from the graph's roots over CODE edges only
 * (dynamic imports included — they ship too; type-only edges skipped:
 * they erase at compile). Redirects are resolved before lookup. */
const codeReachable = (graph: DenoInfoGraph): Set<string> => {
  const redirects = graph.redirects ?? {};
  const resolve = (specifier: string): string =>
    redirects[specifier] ?? specifier;
  const bySpecifier = new Map(
    graph.modules.map((module) => [module.specifier, module]),
  );
  const reached = new Set<string>();
  const queue = graph.roots.map(resolve);
  while (queue.length > 0) {
    const specifier = queue.pop()!;
    if (reached.has(specifier)) continue;
    reached.add(specifier);
    const module = bySpecifier.get(specifier);
    if (module === undefined) continue;
    for (const dependency of module.dependencies ?? []) {
      const code = dependency.code?.specifier;
      if (code !== undefined) queue.push(resolve(code));
    }
  }
  return reached;
};

test("the client worker's code-reachable module set holds no server-only module (and really reaches the runtime graph)", async () => {
  const repoRoot = new URL("../", import.meta.url);
  const command = new Deno.Command(Deno.execPath(), {
    args: ["info", "--no-lock", "--json", WORKER_ENTRY],
    cwd: repoRoot,
    stdout: "piped",
    stderr: "piped",
  });
  const output = await command.output();
  if (!output.success) {
    throw new Error(
      `deno info failed: ${new TextDecoder().decode(output.stderr)}`,
    );
  }
  const graph = JSON.parse(
    new TextDecoder().decode(output.stdout),
  ) as DenoInfoGraph;
  assertEquals(graph.roots.length, 1);
  const reached = codeReachable(graph);

  for (const suffix of REQUIRED_SUFFIXES) {
    assert(
      [...reached].some((specifier) => specifier.endsWith(suffix)),
      `the code walk no longer reaches ${suffix} — the sanity anchor ` +
        "moved; update REQUIRED_SUFFIXES with the graph change that " +
        "moved it",
    );
  }

  assertEquals(
    [...reached].filter((path) =>
      /\/runtime\/(?:runner|memory|html|runtime-client|toolshed)\//.test(path)
    ),
    [],
  );
});

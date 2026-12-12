// deno-lint-ignore-file cf-imports/no-inline-module-import -- each tool
// loads only its own module and the repository value it takes, so one that
// holds a write token runs no code it does not need.

/**
 * Every continuous-integration tool this repository runs, by name, each
 * handed this repository's value: `LABS`, or `LABS_RECORDS`, whose module
 * loads no topology, for a tool that holds a write token. The personal key
 * tool is handed the key broker, `LABS_KEY_BROKER`, instead, and
 * tomorrow's-order tool the few constants it reads, so that it loads no
 * topology either.
 *
 *   deno run --unstable-lazy-dynamic-imports <permissions> tasks/ci.ts \
 *     <tool> [args]
 *
 * A tool's modules are imported only when it is named, and that option
 * keeps Deno from reading the other tools' modules before it starts.
 */

import type { RecordsRepository } from "@commonfabric/ci/record-store";
import type { Repository } from "@commonfabric/ci/repository";

/** One tool: it runs with the arguments after its name, and says the status. */
type Tool = (args: string[]) => Promise<number>;

/** What a tool's module offers: a `main()` taking the repository value `R`. */
type Module<R> = Promise<{
  main(args: string[], deps: { repository: R }): Promise<number>;
}>;

/** The tool whose module `load()` imports, handed `LABS`. */
function labs(load: () => Module<Repository>): Tool {
  return async (args) =>
    (await load()).main(args, {
      repository: (await import("./ci-repository.ts")).LABS,
    });
}

/** The tool whose module `load()` imports, handed `LABS_RECORDS`. */
function records(load: () => Module<RecordsRepository>): Tool {
  return async (args) =>
    (await load()).main(args, {
      repository: (await import("./test-records-config.ts")).LABS_RECORDS,
    });
}

const TOOLS: Record<string, Tool> = {
  "lane": labs(() => import("@commonfabric/ci/lane")),
  "explain": labs(() => import("@commonfabric/ci/explain")),
  "publish": labs(() => import("@commonfabric/ci/publish")),
  "coverage-gate": labs(() => import("@commonfabric/ci/coverage-gate")),
  "coverage-report": labs(() => import("@commonfabric/ci/coverage-report")),
  "coverage-metrics": labs(() => import("@commonfabric/ci/coverage-metrics")),
  "check-topology": labs(() => import("@commonfabric/ci/check-topology")),
  "main-report": labs(() => import("@commonfabric/ci/main-report")),
  "coverage-comment": records(() =>
    import("@commonfabric/ci/coverage-comment")
  ),
  "records-relay": records(() => import("@commonfabric/ci/records-relay")),
  "records-compact": records(() => import("@commonfabric/ci/records-compact")),
  "records-report": records(() => import("@commonfabric/ci/records-report")),
  "test-order-tomorrow": async (args) => {
    const [{ main }, { CI_WORKFLOW, ORDER_JOB_NAME, REPO }] = await Promise
      .all([
        import("@commonfabric/ci/test-order-tomorrow"),
        import("./test-records-config.ts"),
      ]);
    return main(args, {
      name: REPO,
      workflow: CI_WORKFLOW,
      job: ORDER_JOB_NAME,
    });
  },
  "test-records-key": async (args) => {
    const [{ defaultDeps, main }, { LABS_KEY_BROKER }] = await Promise.all([
      import("@commonfabric/ci/records-key"),
      import("./test-records-config.ts"),
    ]);
    return main(args, defaultDeps(LABS_KEY_BROKER));
  },
  "test-seed": async (args) =>
    (await import("@commonfabric/ci/test-seed")).main(args),
  "write-coverage-lcov": async (args) => {
    const [{ main }, { isTrackedSourcePath }, { dirname, fromFileUrl }] =
      await Promise.all([
        import("@commonfabric/ci/write-coverage-lcov"),
        import("./coverage-paths.ts"),
        import("@std/path"),
      ]);
    return main(args, {
      tracks: isTrackedSourcePath,
      // Taken from this file's own location rather than the working
      // directory, which the conversion inherits from its caller.
      root: dirname(dirname(fromFileUrl(import.meta.url))),
    });
  },
};

if (import.meta.main) {
  const [name = "", ...args] = Deno.args;
  const tool = Object.hasOwn(TOOLS, name) ? TOOLS[name] : undefined;
  if (tool === undefined) {
    console.error(
      `usage: ci.ts <tool> [args], where <tool> is one of ${
        Object.keys(TOOLS).join(", ")
      }`,
    );
    Deno.exitCode = 2;
  } else {
    Deno.exitCode = await tool(args);
  }
}

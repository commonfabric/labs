/** Connector fixtures and generated-pattern integration tests. */
import * as path from "@std/path";
import { PATTERN_TREES } from "../pattern-files.ts";
import {
  type CommandContext,
  fileSuite,
  type Invocation,
  type Location,
  type Suite,
} from "./suite.ts";

/** Test files directly inside a directory, repository-relative and sorted. */
async function filesIn(
  root: string,
  directory: string,
  suffix = ".test.ts",
): Promise<string[]> {
  const found: string[] = [];
  try {
    for await (const entry of Deno.readDir(path.join(root, directory))) {
      if (entry.isFile && entry.name.endsWith(suffix)) {
        found.push(`${directory}/${entry.name}`);
      }
    }
  } catch (error) {
    // A directory the tree does not hold contributes nothing, which is
    // what a package without integration tests looks like. Anything else
    // would silently take tests out of the topology, so it is raised.
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  }
  return found.sort();
}

/** Every `.test.tsx` pattern the unit suite runs, repository-relative. */
async function patternTestFiles(root: string): Promise<string[]> {
  const found: string[] = [];
  const walk = async (directory: string): Promise<void> => {
    // Read before any entry is followed, so a directory that vanishes
    // mid-walk ends its own subtree rather than every level above it.
    let entries: Deno.DirEntry[];
    try {
      entries = await Array.fromAsync(
        Deno.readDir(path.join(root, directory)),
      );
    } catch (error) {
      if (error instanceof Deno.errors.NotFound) return;
      throw error;
    }
    for (const entry of entries) {
      if (entry.isDirectory) await walk(`${directory}/${entry.name}`);
      else if (entry.isFile && entry.name.endsWith(".test.tsx")) {
        found.push(`${directory}/${entry.name}`);
      }
    }
  };
  for (const tree of PATTERN_TREES) await walk(tree.directory);
  return found.sort();
}

function coverageEnv(
  context: CommandContext,
  slug: string,
): Record<string, string> {
  return {
    ...(context.coverageDir === undefined
      ? {}
      : { DENO_COVERAGE_DIR: path.join(context.coverageDir, slug) }),
    ...(context.patternCoverageDir === undefined
      ? {}
      : { CF_PATTERN_COVERAGE_DIR: context.patternCoverageDir }),
  };
}

async function patternUnitSuite(root: string): Promise<Suite> {
  const units = await patternTestFiles(root);
  const known = new Set(units);
  return {
    id: "pattern-unit",
    recordSurfaces: [{ kind: "pattern", scope: "patterns" }],
    needs: ["deno", "compile-cache"],
    units,
    unavailable: [],
    // Each file is one identity, so a unit holds nothing to leave out.
    whole: units,
    locate(record): Location | undefined {
      if (record.test.v !== undefined) return undefined;
      if (record.test.k !== "pattern" || record.test.s !== "patterns") {
        return undefined;
      }
      return known.has(record.test.n)
        ? { level: "unit", unit: record.test.n }
        : undefined;
    },
    async command(requests, context): Promise<Invocation[]> {
      const lines = requests
        .map((request) => request.unit)
        .filter((unit) => known.has(unit));
      if (lines.length === 0) return [];
      const listPath = path.join(context.outputDir, "pattern-unit.files");
      await Deno.mkdir(context.outputDir, { recursive: true });
      await Deno.writeTextFile(listPath, `${lines.join("\n")}\n`);
      return [{
        command: [
          Deno.execPath(),
          "task",
          "integration",
          `--files=${listPath}`,
          "pattern-tests",
        ],
        cwd: context.root,
        env: coverageEnv(context, "pattern-unit"),
      }];
    },
  };
}

/** The generated-pattern integration tests. */
async function generatedPatternSuite(root: string): Promise<Suite> {
  const packageDir = "runtime/generated-patterns";
  return fileSuite({
    id: "generated-patterns",
    needs: ["deno", "compile-cache"],
    parts: [{
      packageDir,
      flags: ["--trace-leaks", "-A", "--parallel"],
      env: { LOG_LEVEL: "warn" },
      records: { kind: "integration", scope: "generated-patterns" },
      files: await filesIn(root, `${packageDir}/integration/patterns`),
    }],
  });
}

/** Every pattern suite, read from the working tree. */
export async function loadPatternSuites(
  root: string,
): Promise<Suite[]> {
  return [
    await patternUnitSuite(root),
    await generatedPatternSuite(root),
  ];
}

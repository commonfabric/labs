/** Generated-pattern integration tests. */
import * as path from "@std/path";
import { fileSuite, type Suite } from "@commonfabric/ci/suite";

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
    await generatedPatternSuite(root),
  ];
}

/** Harness integration against a deployment supplied through API_URL. */
import { fileSuite, type Suite } from "@commonfabric/ci/suite";
/** Test files directly inside a package's integration directory. */
async function integrationFiles(
  root: string,
  packageDir: string,
): Promise<string[]> {
  const found: string[] = [];
  try {
    for await (
      const entry of Deno.readDir(`${root}/${packageDir}/integration`)
    ) {
      if (entry.isFile && entry.name.endsWith(".test.ts")) {
        found.push(`${packageDir}/integration/${entry.name}`);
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
/** Collects harness tests independently of the native browser suites. */
export async function loadPackageIntegrationSuites(
  root: string,
): Promise<Suite[]> {
  return [fileSuite({
    id: "deployed-topology",
    needs: ["deno"],
    parts: [{
      packageDir: "runtime/cf-harness",
      flags: ["-A"],
      records: { kind: "integration", scope: "cf-harness" },
      files: await integrationFiles(root, "runtime/cf-harness"),
    }],
  })];
}

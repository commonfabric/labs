/** One recorded build for the shipped binary. */
import { BINARY_NAMES, type BinaryName } from "../build-binaries.ts";
import {
  claimsIdentity,
  type Invocation,
  type Location,
  type Suite,
  type Unit,
} from "@commonfabric/ci/suite";

/** What a unit's record is named for. */
const PREFIX = "build-binary";

/** The one record surface these suites share. */
const SURFACE = [{ kind: "gate", scope: "repo" }] as const;

/** One suite over a set of binaries, in one configuration. */
function binarySuite(
  id: string,
  binaries: readonly BinaryName[],
  options: { variant?: string; env?: Record<string, string> } = {},
): Suite {
  const known = new Set<Unit>(binaries);
  const surfaces = {
    recordSurfaces: SURFACE,
    ...(options.variant === undefined ? {} : { variant: options.variant }),
  };
  return {
    id,
    recordSurfaces: SURFACE,
    ...(options.variant === undefined ? {} : { variant: options.variant }),
    needs: ["deno"],
    units: [...binaries],
    unavailable: [],
    // Each build is one identity, so a lane either builds it or does not.
    whole: [...binaries],

    locate(record): Location | undefined {
      if (!claimsIdentity(surfaces, record.test)) return undefined;
      if (!record.test.n.startsWith(`${PREFIX} `)) return undefined;
      const binary = record.test.n.slice(PREFIX.length + 1);
      return known.has(binary) ? { level: "unit", unit: binary } : undefined;
    },

    command(requests, context): Promise<Invocation[]> {
      return Promise.resolve(
        requests
          .filter((request) => known.has(request.unit))
          .map((request) => ({
            // One invocation per binary rather than one for all of them:
            // a build that fails takes its own identity down and leaves
            // the others to report for themselves.
            command: [
              Deno.execPath(),
              "task",
              "run-recorded",
              "gate",
              "repo",
              `${PREFIX} ${request.unit}`,
              "--",
              Deno.execPath(),
              "task",
              "build-binaries",
              request.unit,
            ],
            cwd: context.root,
          })),
      );
    },
  };
}

/** The release build runs on pull requests as well as main. */
export function loadBinarySuites(): Suite[] {
  return [binarySuite("binaries", BINARY_NAMES)];
}

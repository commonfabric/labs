/** Checks LIFE-39 decisions against independently discovered tests and completed runs. */

/** A decision for every original test, identified by its repository path and case. */
export type ParityMap = readonly (
  | {
    originalTest: string;
    status: "covered";
    counterpart: string;
    /** Additional behavior checked through the native pattern test runner. */
    patternTest?: string;
  }
  | { originalTest: string; status: "dropped"; reason: string }
)[];

/** The two independent executions required for a covered behavior. */
export interface Counterpart {
  plain: () => void | Promise<void>;
  rendered: () => void | Promise<void>;
}

/** Fails on drift in either direction or a counterpart missing either passing run. */
export function validateParityMap(
  originals: readonly string[],
  map: ParityMap,
  passed: ReadonlyMap<string, ReadonlySet<keyof Counterpart>>,
) {
  const remaining = new Set(originals);
  if (!remaining.size || remaining.size !== originals.length) {
    throw new Error("Expected unique original tests");
  }
  for (const entry of map) {
    if (!remaining.delete(entry.originalTest)) {
      throw new Error("Unknown or duplicate original " + entry.originalTest);
    }
    if (entry.status === "dropped") {
      if (!entry.reason?.trim()) {
        throw new Error("Missing drop reason for " + entry.originalTest);
      }
    } else {
      const runs = passed.get(entry.counterpart);
      if (
        entry.status !== "covered" || !entry.counterpart?.trim() ||
        !runs?.has("plain") || !runs.has("rendered")
      ) {
        throw new Error(
          "Missing passing counterpart for " + entry.originalTest,
        );
      }
    }
  }
  if (remaining.size) {
    throw new Error("Unmapped original tests " + [...remaining].join(", "));
  }
}

/** Records a pass only after the route's assertions have completed. */
export async function runParity(
  originals: readonly string[],
  map: ParityMap,
  cases: ReadonlyMap<string, Counterpart>,
) {
  const passed = new Map<string, Set<keyof Counterpart>>();
  for (const [name, test] of cases) {
    const runs = new Set<keyof Counterpart>();
    for (const route of ["plain", "rendered"] as const) {
      try {
        await test[route]();
      } catch (cause) {
        throw new Error(name + " failed in " + route, { cause });
      }
      runs.add(route);
    }
    passed.set(name, runs);
  }
  validateParityMap(originals, map, passed);
}

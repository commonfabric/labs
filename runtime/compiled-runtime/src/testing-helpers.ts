import { createWorkCounters, type WorkCounters } from "./types.ts";

/** Returns a fresh zero-initialized `WorkCounters` record for unit tests. */
export function createWorkCountersForTestingOnly(): WorkCounters {
  return createWorkCounters();
}

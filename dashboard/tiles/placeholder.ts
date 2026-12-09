import type { Tile } from "../types.ts";

/**
 * Holds a place in the grid for a measurement nobody has built yet, and says
 * where the instructions for building one are. It reads nothing, so it is
 * gray, which leaves the dashboard's favicon alone.
 */
export const placeholder: Tile = {
  label: "your metric here",
  intervalMs: 60 * 60_000,
  collect: () =>
    Promise.resolve({
      status: "unknown",
      value: "—",
      sub: "see dashboard/README.md",
    }),
};

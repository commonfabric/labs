/** Measures native server memory and fixture storage outside timed actions. */

import { walk } from "@std/fs";

import { isObjectNotArray } from "@commonfabric/js-values/types";

import { chatLayout } from "./bench-chat.ts";
import {
  formatTable,
  matchesFixture,
  type TopicsFixture,
} from "./bench-stats.ts";

const KiB = 1024, MiB = KiB * KiB;

/** Returns bytes for one resident set reported in KiB by macOS or Linux. */
export function parseRss(output: string): number | null {
  const value = output.trim();
  const bytes = Number(value) * KiB;
  return /^\d+$/.test(value) && Number.isSafeInteger(bytes) && bytes > 0
    ? bytes
    : null;
}

/** Returns null when the server has exited or the host lacks `ps`. */
export async function rssBytes(pid: number): Promise<number | null> {
  if (Deno.build.os !== "darwin" && Deno.build.os !== "linux") return null;
  try {
    const result = await new Deno.Command("ps", {
      args: ["-o", "rss=", "-p", String(pid)],
    }).output();
    return result.success
      ? parseRss(new TextDecoder().decode(result.stdout))
      : null;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return null;
    throw error;
  }
}

/** Counts regular files by length, including metadata outside SQLite. */
export async function directorySizes(dir: string) {
  const sizes = emptySizes();
  for await (const file of walk(dir, { includeDirs: false })) {
    if (!file.isFile) continue;
    const { size } = await Deno.lstat(file.path);
    sizes.fileCount++;
    sizes.totalDirBytes += size;
    if (/\.(db|sqlite|sqlite3)$/i.test(file.name)) sizes.dbBytes += size;
    else if (/-(wal|shm)$/i.test(file.name)) sizes.walBytes += size;
  }
  return sizes;
}

function emptySizes() {
  return { dbBytes: 0, walBytes: 0, totalDirBytes: 0, fileCount: 0 };
}

/** One data directory at a single lifecycle boundary. */
type Sizes = ReturnType<typeof emptySizes>;

/** Boundary observations for one native server, in launch order. */
export interface ServerMemory {
  /** Preparation step or measured layer, including its warmup. */
  phase: string;

  /** Resident bytes when the listener is ready. */
  startRssBytes: number | null;

  /** Resident bytes after the visit and before shutdown. */
  endRssBytes: number | null;
}

/** Keeps missing measurements distinct from zero. */
function peak(a: number | null, b: number | null) {
  return a === null ? b : b === null ? a : Math.max(a, b);
}

/** Summarizes all restarts and the last live copy of a prepared fixture. */
export function fixtureResources(
  prepared: Sizes,
  servers: ServerMemory[],
  sampled: Sizes,
) {
  let peakRssBytes: number | null = null;
  for (const { startRssBytes, endRssBytes } of servers) {
    peakRssBytes = peak(peakRssBytes, peak(startRssBytes, endRssBytes));
  }
  return {
    prepared,
    ...sampled,
    servers,
    startRssBytes: servers[0].startRssBytes,
    endRssBytes: servers.at(-1)!.endRssBytes,
    peakRssBytes,
  };
}

/** Resources keyed by the same demo and scale names as the timing rows. */
export type Fixtures = Record<string, ReturnType<typeof fixtureResources>>;

/** Sums one copy per fixture and takes the peak across sequential hosts. */
export function runResources(fixtures: Fixtures) {
  const prepared = emptySizes(), sampled = emptySizes();
  let peakRssBytes: number | null = null;
  for (const fixture of Object.values(fixtures)) {
    peakRssBytes = peak(peakRssBytes, fixture.peakRssBytes);
    for (
      const key of [
        "dbBytes",
        "walBytes",
        "totalDirBytes",
        "fileCount",
      ] as const
    ) {
      prepared[key] += fixture.prepared[key];
      sampled[key] += fixture[key];
    }
  }
  return { fixtures, totals: { peakRssBytes, prepared, ...sampled } };
}

/** Formats a file length without rounding small files down to zero. */
function storage(bytes: number) {
  if (bytes < KiB) return bytes + " B";
  if (bytes < MiB) return (bytes / KiB).toFixed(1) + " KiB";
  return (bytes / MiB).toFixed(2) + " MiB";
}

/** Shows signed changes from the latest comparable run for each fixture. */
export function resourceTable(
  current: {
    resources: ReturnType<typeof runResources>;
    quick: boolean;
    snapshot: TopicsFixture;
    layers: string;
    rttMs: number | number[];
    mbps?: number;
  },
  history: Record<string, unknown>[],
) {
  const { fixtures, totals } = current.resources;
  const keys = Object.keys(fixtures);
  const lines = [[
    "Fixture",
    "Peak RSS (MiB)",
    "End RSS (MiB)",
    "DB Size",
    "WAL Size",
    "Total Dir Size",
  ]];

  /** Requires the same fixture set when comparing run totals. */
  function previous(key?: string) {
    const names = key ? [key] : keys;
    for (const row of history) {
      if (
        row.layers !== current.layers ||
        (row.layers !== "server" &&
          (JSON.stringify(row.rttMs) !== JSON.stringify(current.rttMs) ||
            row.mbps !== current.mbps)) ||
        !isObjectNotArray(row.resources)
      ) continue;
      const prior = row.resources.fixtures;
      if (
        !isObjectNotArray(prior) ||
        (!key && Object.keys(prior).length !== names.length) ||
        !names.every((name) =>
          Object.hasOwn(prior, name) &&
          matchesFixture(row, name, current.quick, current.snapshot, chatLayout)
        )
      ) continue;
      const data = key ? prior[key] : row.resources.totals;
      if (isObjectNotArray(data)) return data;
    }
  }

  /** Adds absolute deltas in size units, including for a zero baseline. */
  function add(
    data: typeof totals & { endRssBytes?: number | null },
    key?: string,
  ) {
    const old = previous(key);
    const cell = (field: keyof typeof data, rss = false) => {
      const bytes = data[field];
      if (typeof bytes !== "number") return "-";
      const value = rss ? (bytes / MiB).toFixed(2) : storage(bytes);
      const prior = old?.[field];
      if (typeof prior !== "number") return value;
      if (prior === bytes) return value + " (0 B)";
      return value + " (" + (bytes > prior ? "+" : "-") +
        storage(Math.abs(bytes - prior)) + ")";
    };
    lines.push([
      key ?? "Overall",
      cell("peakRssBytes", true),
      cell("endRssBytes", true),
      cell("dbBytes"),
      cell("walBytes"),
      cell("totalDirBytes"),
    ]);
  }

  for (const [key, fixture] of Object.entries(fixtures)) add(fixture, key);
  add(totals);
  return "\nMemory & Database Size\n" +
    "RSS sampled at server start and end. Sizes include the last live copy of each fixture.\n" +
    formatTable(lines);
}

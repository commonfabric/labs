/** Summarizes diagnostic runs and compares like endpoints against Module 01. */

import { dirname, resolve } from "@std/path";

/** Milliseconds for two points of a distribution or its budget. */
export interface Timing {
  /** Middle observation, interpolated for even samples. */
  medianMs: number;
  /** Nearest rank at 95 percent. */
  p95Ms: number;
}

/** Keeps the original observations in execution order for diagnostics. */
export function summarize(values: number[]): Timing {
  if (!values.length || values.some((v) => !Number.isFinite(v) || v < 0)) {
    throw new RangeError("Invalid timing sample");
  }
  const sorted = values.toSorted((a, b) => a - b);
  const n = sorted.length;
  return {
    medianMs: (sorted[Math.floor((n - 1) / 2)] + sorted[Math.floor(n / 2)]) / 2,
    p95Ms: sorted[Math.ceil(n * 0.95) - 1],
  };
}

const budget = (medianMs: number, p95Ms: number) => ({ medianMs, p95Ms });
const wake = budget(15, 40),
  read = budget(0.1, 0.4),
  commit = budget(1.5, 4),
  search = budget(8, 20);
const targets: Record<string, Timing> = {
  cold: budget(250, 500),
  local: budget(1000 / 60, 50),
  peer: budget(100, 250),
  ack: budget(100, 200),
  wake,
  read,
  commit,
  search,
  cold_open: wake,
  handler: budget(0.2, 0.8),
  batch: budget(25, 60),
  settle: budget(25, 60),
  setup: commit,
  join: budget(0.4, 1),
  cfc: budget(0.1, 0.3),
  current: budget(0.02, 0.1),
  catch_up: budget(1, 3),
  cold_view: budget(1.5, 4),
  follow: budget(0.3, 1),
  rule: budget(3, 8),
  warm: budget(5, 15),
  parked: budget(40, 100),
  window: read,
  activity_window: read,
  wake_from_disk_and_first_window: wake,
  fts5_text_search: search,
  durable_edit_and_window: commit,
  durable_create_and_window: commit,
  durable_100_event_batch_and_window: budget(25, 60),
  two_hop_join_loaded_world: budget(0.4, 1),
  parked_positions_unchanged: budget(0.02, 0.1),
  catch_up_50_parked_changes_and_window: budget(1, 3),
  send: commit,
  cast: commit,
  recast: commit,
  edit: commit,
  add: budget(2, 5),
  add_favorite: commit,
  remove_favorite: commit,
  toggle_summaries: commit,
  expand_quote: commit,
  create: commit,
  summary: budget(1.5, 4),
};

/** Selects a reference budget. Warm navigations and UI-only switches have none. */
export function targetFor(key: string): Timing | undefined {
  if (
    /^server\.topics\.(?:scale\.\d+\.)?(?:add|comment|reference)$/.test(key)
  ) {
    return commit;
  }
  const [layer, , ...parts] = key.split(".");
  const end = parts.at(-1);
  if (!end || !Object.hasOwn(targets, end)) return;
  if (layer === "browser") {
    return ["cold", "local", "peer", "ack"].includes(end)
      ? targets[end]
      : undefined;
  }
  if (layer === "server") return targets[end];
}

/** Flags median growth beyond both noise limits or loss of a passing budget. */
export function compare(key: string, current: Timing, previous?: Timing) {
  const target = targetFor(key);
  const passes = (timing: Timing) =>
    !!target && Number.isFinite(timing.p95Ms) &&
    timing.medianMs <= target.medianMs &&
    timing.p95Ms <= target.p95Ms;
  const status = !target || !Number.isFinite(current.p95Ms)
    ? "WARN"
    : passes(current)
    ? "PASS"
    : "OVER";
  if (!previous) return { status, regression: false };
  const deltaMs = current.medianMs - previous.medianMs;
  const deltaPct = previous.medianMs
    ? 100 * deltaMs / previous.medianMs
    : undefined;
  const slower = (deltaPct === undefined || deltaPct > 15) &&
    (previous.medianMs >= 100 || deltaMs > 20);
  return {
    status,
    deltaMs,
    deltaPct,
    regression: slower || (passes(previous) && status === "OVER"),
  };
}

/** Aligns numeric columns while keeping fixture and endpoint labels flush left. */
export function formatTable(lines: string[][]) {
  const widths = lines[0].map((_, i) =>
    lines.reduce((width, line) => Math.max(width, line[i].length), 0)
  );
  return lines.map((line) =>
    line.map((v, i) => i === 0 ? v.padEnd(widths[i]) : v.padStart(widths[i]))
      .join("  ")
  ).join("\n");
}

export interface TopicsFixture {
  digest: string;
  count: number;
  pattern: string;

  /** Names the shape of the generated boards, on records that state one. */
  generated?: string;
}

/** Checks run mode and fixture identity for both timings and resource deltas. */
export function matchesFixture(
  row: Record<string, unknown>,
  fixture: string | undefined,
  quick: boolean,
  snapshot: TopicsFixture,
  layout?: { history: number[]; recent: number },
) {
  // Historical builds can be measured after the run that sets the baseline.
  if (row.backfill === true) return false;
  if (row.schemaVersion !== 1 || row.quick !== quick) return false;
  if (fixture === "chat.scale.10000") {
    const recorded = row.chatScale10000;
    if (layout) {
      if (
        !recorded || typeof recorded !== "object" ||
        Reflect.get(recorded, "recent") !== layout.recent ||
        JSON.stringify(Reflect.get(recorded, "history")) !==
          JSON.stringify(layout.history)
      ) return false;
    } else if (recorded !== undefined) return false;
  }
  if (fixture === "topics" || fixture?.startsWith("topics.scale.")) {
    const board = row.snapshot;
    if (
      !board || typeof board !== "object" ||
      Reflect.get(board, "pattern") !== snapshot.pattern
    ) return false;
    // Generated boards depend on their size, their shape and the app, not the
    // export.
    if (
      fixture !== "topics" &&
      Reflect.get(board, "generated") !== snapshot.generated
    ) return false;
    if (
      fixture === "topics" && (
        Reflect.get(board, "digest") !== snapshot.digest ||
        Reflect.get(board, "count") !== snapshot.count
      )
    ) return false;
  }
  return true;
}

/** Finds the most recent matching endpoint, including across partial runs. */
export function previous(
  history: Record<string, unknown>[],
  key: string,
  quick: boolean,
  snapshot: TopicsFixture,
  layout?: { history: number[]; recent: number },
): Timing | undefined {
  const fixture = key.includes(".chat.scale.10000.")
    ? "chat.scale.10000"
    : key.match(
      /^(?:server|browser\.\d+ms(?:-\d+mbps)?)\.(topics(?:\.scale\.\d+)?)\./,
    )?.[1];
  for (const row of history) {
    if (!matchesFixture(row, fixture, quick, snapshot, layout)) continue;
    const layer = key.startsWith("server.") ? "server" : "browser";
    const data = row[layer];
    if (!data || typeof data !== "object") continue;
    const value = Reflect.get(data, key.slice(layer.length + 1));
    if (value && typeof value.medianMs === "number") return value;
  }
}

/** Reads complete runs and rejects corrupt history before appending to it. */
export async function readHistory(
  path: string,
): Promise<Record<string, unknown>[]> {
  let text;
  try {
    text = await Deno.readTextFile(path);
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return [];
    throw error;
  }
  return text.split("\n").filter((line) => line.trim()).map((line) => {
    const record = JSON.parse(line);
    if (!record || typeof record !== "object" || Array.isArray(record)) {
      throw new Error("Invalid history record");
    }
    return record;
  });
}

/** Rejects snapshot destinations even through directory aliases and hard links. */
export async function writableDestination(path: string) {
  const name = resolve(path);
  const info = await Deno.lstat(name).catch((error) => {
    if (!(error instanceof Deno.errors.NotFound)) throw error;
  });
  if (info && (!info.isFile || info.nlink !== 1)) {
    throw new Error("Expected an unlinked regular file");
  }
  await outsideSnapshots(dirname(name));
}

/** Checks even a not-yet-created directory against the read-only snapshot root. */
export async function outsideSnapshots(path: string) {
  const home = Deno.env.get("HOME");
  if (home) {
    const root = resolve(home, "cf-snapshots");
    const destination = resolve(path);
    if (destination === root || destination.startsWith(root + "/")) {
      throw new Error("Snapshots are read-only");
    }
    const snapshots = await Deno.realPath(root).catch((error) => {
      if (error instanceof Deno.errors.NotFound) return root;
      throw error;
    });
    let parent = destination;
    while (true) {
      try {
        parent = await Deno.realPath(parent);
        break;
      } catch (error) {
        if (!(error instanceof Deno.errors.NotFound)) throw error;
        parent = dirname(parent);
      }
    }
    if (parent === snapshots || parent.startsWith(snapshots + "/")) {
      throw new Error("Snapshots are read-only");
    }
  }
}

/** Appends one newline-terminated record, preserving a final unterminated line. */
export async function appendHistory(
  path: string,
  record: Record<string, unknown>,
) {
  await writableDestination(path);
  using file = await Deno.open(path, {
    read: true,
    append: true,
    create: true,
  });
  const last = new Uint8Array(1);
  if (file.statSync().size) {
    await file.seek(-1, Deno.SeekMode.End);
    await file.read(last);
  }
  const prefix = last[0] && last[0] !== 10 ? "\n" : "";
  const bytes = new TextEncoder().encode(
    prefix + JSON.stringify(record) + "\n",
  );
  for (let i = 0; i < bytes.length;) i += await file.write(bytes.subarray(i));
  await file.sync();
}

/** A single endpoint observation. Byte counts are actual application payloads. */
export interface Sample {
  /** Wall time through the endpoint. */
  ms: number;
  /** Outbound and inbound WebSocket bytes. */
  payloadBytes: number;
  /** Outbound WebSocket bytes. */
  sentBytes: number;
  /** Navigation transfers including dedicated worker resources. */
  http?: { jsBytes: number; wasmBytes: number; totalInitialBytes: number };
}

/** All endpoints observed during one iteration. */
export type Samples = Record<string, Sample | Sample[]>;

/** The smallest, mean, upper-quartile (nearest rank) and largest time. */
export function spread(ms: number[]) {
  const sorted = ms.toSorted((a, b) => a - b);
  return {
    minMs: sorted[0],
    avgMs: ms.reduce((sum, value) => sum + value, 0) / ms.length,
    p75Ms: sorted[Math.ceil(ms.length * 0.75) - 1],
    maxMs: sorted[ms.length - 1],
  };
}

/** Aggregates matched samples with separate transfer medians. */
export function aggregate(runs: Samples[]) {
  const keys = Object.keys(runs[0]);
  if (runs.some((run) => Object.keys(run).length !== keys.length)) {
    throw new Error("Mismatched benchmark endpoints");
  }
  return Object.fromEntries(
    keys.map((key) => {
      const first = runs[0][key];
      const samples = runs.flatMap((run) => {
        const value = run[key];
        if (
          !value || Array.isArray(value) !== Array.isArray(first) ||
          (Array.isArray(value) && Array.isArray(first) &&
            value.length !== first.length)
        ) throw new Error("Inconsistent sample count for " + key);
        return value;
      });
      const median = (fn: (sample: Sample) => number) =>
        summarize(samples.map(fn)).medianMs;
      return [key, {
        ...summarize(samples.map((s) => s.ms)),
        ...spread(samples.map((s) => s.ms)),
        samples: samples.length,
        payloadBytes: median((s) => s.payloadBytes),
        sentBytes: median((s) => s.sentBytes),
        ...(samples[0].http
          ? {
            jsBytes: median((s) => s.http!.jsBytes),
            wasmBytes: median((s) => s.http!.wasmBytes),
            totalInitialBytes: median((s) => s.http!.totalInitialBytes),
          }
          : {}),
      }];
    }),
  );
}

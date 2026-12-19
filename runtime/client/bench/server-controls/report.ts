/** Defines the JSON exchange format used by the M0 control runners. */

export interface ControlRow {
  target: string;
  status: "ok" | "no_counterpart" | "failed";
  reason?: string;
  samples: number;
  medianMs?: number;
  p95Ms?: number;
  counts: Record<string, number>;
  missingCounts: string[];
  exercises: string[];
  leavesOut: string[];
  historyRows?: number;
  readClass?: "first" | "afterWrite" | "anotherViewer" | "repeat";
  warmupSamples: number;
}

export function sampleCount(args: readonly string[]): number {
  if (args.length === 0) return 300;
  const match = args.length === 1 && /^--samples=([1-9][0-9]*)$/.exec(args[0]);
  const count = match ? Number(match[1]) : NaN;
  if (!Number.isSafeInteger(count)) {
    throw new Error("Use --samples=N with a positive integer");
  }
  return count;
}

export function summarize(times: readonly number[]) {
  if (times.some((time) => !Number.isFinite(time) || time < 0)) {
    throw new Error("A latency sample is negative or non-finite");
  }
  const sorted = times.toSorted((a, b) => a - b);
  const samples = sorted.length;
  const midpoint = Math.floor(samples / 2);
  return {
    samples,
    ...(samples >= 30
      ? {
        medianMs: (sorted[Math.floor((samples - 1) / 2)] + sorted[midpoint]) /
          2,
      }
      : {}),
    ...(samples >= 300 ? { p95Ms: sorted[Math.ceil(samples * 0.95) - 1] } : {}),
  };
}

export function unavailable(
  target: string,
  status: "failed" | "no_counterpart",
  reason: string,
  exercises: string[] = [],
  leavesOut: string[] = [],
): ControlRow {
  return {
    target,
    status,
    reason,
    samples: 0,
    counts: {},
    missingCounts: [
      "rows read",
      "pages read",
      "syncs",
      "core entries",
      "round trips",
      "wire bytes",
    ],
    exercises,
    leavesOut,
    warmupSamples: 0,
  };
}

export async function report(controls: ControlRow[]) {
  const git = await new Deno.Command("git", { args: ["rev-parse", "HEAD"] })
    .output();
  if (!git.success) throw new Error("Unable to identify the measured commit");
  return {
    commit: new TextDecoder().decode(git.stdout).trim(),
    machine: {
      hostname: Deno.hostname(),
      os: Deno.build.os,
      release: Deno.osRelease(),
      arch: Deno.build.arch,
      logicalCores: navigator.hardwareConcurrency,
      memoryBytes: Deno.systemMemoryInfo().total,
      loadAverage: Deno.loadavg(),
      deno: Deno.version.deno,
    },
    controls,
  };
}

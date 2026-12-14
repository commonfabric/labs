/** Runs the release demo benchmarks and appends one diagnostic JSONL record. */

import { parseArgs } from "@std/cli/parse-args";
import { join, resolve } from "@std/path";

import { chrome, run } from "../integration/browser.ts";
import { browserSample, calibrate, type Network } from "./bench-chrome.ts";
import { core, prepare } from "./bench-fixtures.ts";
import {
  aggregate,
  appendHistory,
  compare,
  outsideSnapshots,
  previous,
  readHistory,
  type Samples,
  targetFor,
  writableDestination,
} from "./bench-stats.ts";
import { wire } from "./bench-wire.ts";
import { buildRelease, type Metrics, workloads } from "./bench-workloads.ts";

const usage = `deno task bench-row-demos [--only server|browser] [--port 8340]
  [--iterations 7] [--rtt-ms 0 | --with-rtt] [--topics-snapshot FILE]
  [--history FILE] [--no-record] [--fail-on-regression] [--rebuild]
  [--quick | --refresh-figures]
Full mode runs the 300-sample Rust workloads concurrently with the demo suite.
Allow 15 minutes or more. --rebuild also builds the binaries independently.
Quick mode uses two demo samples, Gate A smoke and up to 100 local topics.
An explicit snapshot always uses the entire board. One demo warmup is discarded.
--with-rtt measures both 0 and 50 ms in separate browser contexts.`;

/** Validates mode, sample counts and the dedicated loopback port before spawning. */
function options() {
  const flags = parseArgs(Deno.args, {
    string: [
      "iterations",
      "rtt-ms",
      "only",
      "port",
      "topics-snapshot",
      "history",
    ],
    boolean: [
      "help",
      "quick",
      "with-rtt",
      "no-record",
      "fail-on-regression",
      "rebuild",
      "refresh-figures",
    ],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) {
    console.log(usage);
    Deno.exit(0);
  }
  const port = Number(flags.port ?? 8340),
    iterations = Number(flags.iterations ?? (flags.quick ? 2 : 7)),
    rtt = Number(flags["rtt-ms"] ?? 0);
  if (
    !Number.isSafeInteger(port) || port < 1024 || port > 65535 ||
    [8090, 8091, 8099].includes(port) ||
    !Number.isSafeInteger(iterations) || iterations < 1 ||
    !Number.isSafeInteger(rtt) || rtt < 0 ||
    (flags.only !== undefined && !["server", "browser"].includes(flags.only)) ||
    (flags["with-rtt"] && flags["rtt-ms"] !== undefined) ||
    (flags["refresh-figures"] && (flags.quick || flags.only === "browser")) ||
    flags["topics-snapshot"] === "" || flags.history === ""
  ) throw new Error(usage);
  return {
    ...flags,
    port,
    iterations,
    rtts: flags["with-rtt"] ? [0, 50] : [rtt],
    history: resolve(
      flags.history ?? join(core, "workloads/demo-timings.jsonl"),
    ),
  };
}

const format = (value?: number) =>
  value === undefined || !Number.isFinite(value)
    ? "-"
    : String(Number(value.toPrecision(5)));

/** Prints each timing, including both Rust storage arms and their actual sample counts. */
function report(
  server: Metrics,
  browser: Metrics,
  history: Record<string, unknown>[],
  quick: boolean,
  snapshot: { digest: string; count: number },
) {
  const regressions: string[] = [];
  const targetChecks: Record<string, unknown> = {};
  const lines = [[
    "Endpoint",
    "n/warm",
    "median",
    "p95",
    "WS B",
    "JS B",
    "Wasm B",
    "total B",
    "prior",
    "Δ ms",
    "Δ %",
    "target ms",
    "status",
  ]];
  for (const [layer, metrics] of Object.entries({ server, browser })) {
    for (const [name, metric] of Object.entries(metrics)) {
      const key = layer + "." + name;
      const old = previous(history, key, quick, snapshot);
      const target = targetFor(key);
      const result = compare(key, metric, old);
      if (result.regression) regressions.push(key);
      targetChecks[key] = {
        target,
        ...result,
        previousMedianMs: old?.medianMs,
      };
      lines.push([
        key,
        metric.samples + "/" + (name.startsWith("rust.") ? "0" : "1"),
        format(metric.medianMs),
        format(metric.p95Ms),
        String(metric.payloadBytes ?? "-"),
        String(metric.jsBytes ?? "-"),
        String(metric.wasmBytes ?? "-"),
        String(metric.totalInitialBytes ?? "-"),
        format(old?.medianMs),
        format(result.deltaMs),
        format(result.deltaPct),
        target ? format(target.medianMs) + "/" + target.p95Ms : "-",
        result.status + (result.regression ? " REGRESSION" : ""),
      ]);
    }
  }
  const widths = lines[0].map((_, i) =>
    lines.reduce((width, line) => Math.max(width, line[i].length), 0)
  );
  console.log(
    "Diagnostic milliseconds. Module 01 budgets are references. WARN indicates missing budget or p95.",
  );
  console.log(
    lines.map((line) =>
      line.map((v, i) => i === 0 ? v.padEnd(widths[i]) : v.padStart(widths[i]))
        .join("  ")
    ).join("\n"),
  );
  return { regressions, targetChecks };
}

/** Samples fresh restarts against independent copies of the signed fixture. */
async function demos(config: ReturnType<typeof options>, release: string) {
  const temp = await Deno.makeTempDir();
  try {
    const { demos, snapshot, jsBytes, wasmBytes } = await prepare(
      temp,
      release,
      config.port,
      config["topics-snapshot"],
      config.quick,
    );
    const sample = async (
      visit: (
        demo: typeof demos[number],
        url: string,
        index: number,
      ) => Promise<Samples>,
    ) => {
      const runs: Samples[] = [];
      for (let i = 0; i <= config.iterations; i++) {
        const samples: Samples = {};
        for (const demo of demos) {
          await demo.serve(async (url) => {
            Object.assign(samples, await visit(demo, url, i));
          });
        }
        if (i) runs.push(samples);
        console.error(i ? "Iteration " + i : "Warmup", "complete");
      }
      return aggregate(runs);
    };
    const direct = config.only === "browser" ? {} : await sample(wire);
    const browser: Metrics = {};
    const network: Network[] = [];
    let chromeVersion;
    if (config.only !== "server") {
      await chrome(async (page) => {
        const driver = page.context().browser()!;
        chromeVersion = driver.version();
        for (const rtt of config.rtts) {
          const net = await calibrate(driver, config.port, rtt);
          network.push(net);
          console.error("Chrome", chromeVersion, "RTT", net);
          const metrics = await sample((demo, url, i) =>
            browserSample(driver, demo, url, net, i)
          );
          for (const [name, metric] of Object.entries(metrics)) {
            browser[rtt + "ms." + name] = metric;
          }
        }
      }, ["--disable-features=AlignWakeUps"]);
    }
    return {
      direct,
      browser,
      network,
      chromeVersion,
      snapshot,
      jsBytes,
      wasmBytes,
    };
  } finally {
    await Deno.remove(temp, { recursive: true });
  }
}

/** Collects one record only after all selected layers have completed. */
async function main() {
  const config = options();
  for (
    const dir of [
      Deno.env.get("TMPDIR"),
      Deno.env.get("CARGO_HOME"),
      join(core, "target/browser"),
    ]
  ) {
    if (dir) await outsideSnapshots(dir);
  }
  if (!config["no-record"]) await writableDestination(config.history);
  const history = (await readHistory(config.history)).reverse();
  const timestamp = new Date().toISOString();
  const gitSha = (await run("git", ["rev-parse", "HEAD"])).trim();
  const gitDirty = !!(await run("git", ["status", "--porcelain"])).trim();
  const machine = {
    os: Deno.build.os,
    arch: Deno.build.arch,
    cpu: Deno.build.os === "darwin"
      ? (await run("sysctl", ["-n", "machdep.cpu.brand_string"])).trim()
      : navigator.hardwareConcurrency + " logical processors",
    host: Deno.hostname(),
    load: Deno.loadavg(),
  };
  const refresh = config["refresh-figures"];
  const { release, binaries } = await buildRelease(refresh, config.rebuild);
  const [native, measurements] = await Promise.allSettled([
    config.only === "browser"
      ? {}
      : workloads(binaries, config.quick, refresh, gitSha),
    demos(config, release).catch((error) => {
      console.error(error);
      throw error;
    }),
  ]);
  if (measurements.status === "rejected") throw measurements.reason;
  if (native.status === "rejected") throw native.reason;
  const {
    direct,
    browser,
    network,
    chromeVersion,
    snapshot,
    jsBytes,
    wasmBytes,
  } = measurements.value;
  const server: Metrics = { ...direct, ...native.value };
  const checks = report(
    server,
    browser,
    history,
    config.quick,
    snapshot,
  );
  const record = {
    schemaVersion: 1,
    timestamp,
    gitSha,
    gitDirty,
    machine,
    build: { mode: "release", wasmBytes, jsBytes, chromeVersion },
    rttMs: config.rtts.length === 1 ? config.rtts[0] : config.rtts,
    network,
    iterations: config.iterations,
    warmup: 1,
    quick: config.quick,
    layers: config.only ?? "both",
    snapshot,
    server,
    browser,
    ...checks,
  };
  if (!config["no-record"]) await appendHistory(config.history, record);
  if (config["fail-on-regression"] && checks.regressions.length) {
    Deno.exitCode = 1;
  }
}

if (import.meta.main) await main();

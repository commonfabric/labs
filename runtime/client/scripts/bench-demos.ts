/** Runs the release demo benchmarks and appends one diagnostic JSONL record. */

import { parseArgs } from "@std/cli/parse-args";
import { join, relative, resolve } from "@std/path";

import { chrome, packagedAssets, run } from "../integration/browser.ts";
import { chatLayout } from "./bench-chat.ts";
import {
  browserSample,
  calibrate,
  type Network,
  shellSample,
} from "./bench-chrome.ts";
import { core, entries, prepare } from "./bench-fixtures.ts";
import {
  fixtureResources,
  type Fixtures,
  resourceTable,
  runResources,
} from "./bench-resources.ts";
import {
  aggregate,
  appendHistory,
  compare,
  formatTable,
  outsideSnapshots,
  previous,
  readHistory,
  type Samples,
  targetFor,
  type TopicsFixture,
  writableDestination,
} from "./bench-stats.ts";
import { wire } from "./bench-wire.ts";
import { buildRelease, type Metrics, workloads } from "./bench-workloads.ts";

const usage = `deno task bench-row-demos [--only server|browser] [--port 8360]
  [--suite core|stress|topics|all] [--skip-rust-workloads]
  [--iterations 7] [--rtt-ms 0 | --with-rtt] [--mbps N]
  [--topics-snapshot FILE] [--topics-sizes 100,1000,10000] [--generated-only]
  [--shell] [--history FILE] [--no-record] [--fail-on-regression] [--rebuild]
  [--quick | --refresh-figures]
Default mode runs core and stress. The stress and topics suites omit Rust workloads.
The topics suite runs the snapshot and generated boards. --topics-sizes sets
the topic count of each generated board, with or without --quick. Sizes are
distinct and at least 100. --generated-only leaves out the snapshot board of
the topics suite.
CF_RELEASE_DIR reuses release binaries, ../browser/commonfabric_core_wasm.wasm
and the demo fixture loader (CF_FIXTURE or RELEASE_DIR/fixture) without builds.
Use --skip-rust-workloads when only demo executables are available.
Allow 15 minutes or more. --rebuild also builds the binaries independently.
Quick mode uses two demo samples, Gate A smoke and up to 100 local topics.
An explicit snapshot always uses the entire board. One demo warmup is discarded.
--with-rtt measures both 0 and 50 ms in separate browser contexts. --mbps
limits the download rate of the page's socket in megabits a second. Its files
are not limited. Without it, the size of a message costs almost no time.
--shell also opens each generated Topics board in the web shell, saves comments
on it without a page, and opens it again after 33 quiet seconds.`;

/** Validates mode, sample counts and the dedicated loopback port before spawning. */
function options() {
  const flags = parseArgs(Deno.args, {
    string: [
      "suite",
      "iterations",
      "rtt-ms",
      "mbps",
      "only",
      "port",
      "topics-snapshot",
      "topics-sizes",
      "history",
    ],
    boolean: [
      "skip-rust-workloads",
      "help",
      "quick",
      "with-rtt",
      "no-record",
      "fail-on-regression",
      "rebuild",
      "refresh-figures",
      "shell",
      "generated-only",
    ],
    unknown() {
      throw new Error(usage);
    },
  });
  if (flags.help) {
    console.log(usage);
    Deno.exit(0);
  }
  const port = Number(flags.port ?? 8360),
    iterations = Number(flags.iterations ?? (flags.quick ? 2 : 7)),
    rtt = Number(flags["rtt-ms"] ?? 0),
    mbps = Number(flags.mbps ?? 0),
    sizes = flags["topics-sizes"]?.split(",").map(Number);
  if (
    !Number.isSafeInteger(port) || port < 8360 || port > 65535 ||
    !["core", "stress", "topics", "all"].includes(flags.suite ?? "all") ||
    (flags["refresh-figures"] &&
      (flags["skip-rust-workloads"] || flags.suite === "stress" ||
        flags.suite === "topics")) ||
    !Number.isSafeInteger(iterations) || iterations < 1 ||
    !Number.isSafeInteger(rtt) || rtt < 0 ||
    !Number.isSafeInteger(mbps) || mbps < 0 || flags.mbps === "" ||
    // The page's first window needs 50 discussions with replies.
    sizes?.some((size) => !Number.isSafeInteger(size) || size < 100) ||
    new Set(sizes).size !== (sizes?.length ?? 0) ||
    (flags.only !== undefined && !["server", "browser"].includes(flags.only)) ||
    (flags["with-rtt"] && flags["rtt-ms"] !== undefined) ||
    (flags["refresh-figures"] && (flags.quick || flags.only === "browser")) ||
    flags["topics-snapshot"] === "" || flags.history === "" ||
    (flags["generated-only"] &&
      (flags.suite !== "topics" || flags["topics-snapshot"] !== undefined))
  ) throw new Error(usage);
  return {
    ...flags,
    suite: flags.suite ?? "all",
    port,
    iterations,
    rtts: flags["with-rtt"] ? [0, 50] : [rtt],
    mbps,
    sizes,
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
  snapshot: TopicsFixture,
  iterations: number,
) {
  const regressions: string[] = [];
  const targetChecks: Record<string, unknown> = {};
  const lines = [[
    "Endpoint",
    "samples/warmups",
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
      const old = previous(history, key, quick, snapshot, chatLayout);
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
        metric.samples + "/" +
        (name.startsWith("rust.")
          ? 0
          : name.endsWith(".commit") && name.includes(".burst.")
          ? metric.samples / iterations
          : 1),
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
  console.log(
    "Diagnostic milliseconds. Module 01 budgets are references. WARN indicates missing budget or p95.",
  );
  console.log(formatTable(lines));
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
      config.suite,
      config.rebuild,
      config.sizes,
      config["generated-only"],
    );
    const pattern = relative(resolve(core, "../.."), entries.topics);
    const topicsBoards = Object.fromEntries(
      demos.filter((demo) => demo.name === "topics").map(
        ({ key, root, topics }) => {
          const board = {
            pattern,
            source: key === "topics" ? snapshot.source : "synthetic",
            planHash: root.planHash,
            topics: topics.length,
            comments: topics.reduce((sum, t) => sum + t.comments.length, 0),
            links: topics.reduce((sum, t) => sum + t.links.length, 0),
            mentions: topics.reduce((sum, t) => sum + t.mentions.length, 0),
          };
          console.error(key, board);
          return [key, board];
        },
      ),
    );
    const fixtures: Fixtures = {};
    const sample = async (
      layer: string,
      finalLayer: boolean,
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
          console.error("Sampling", demo.key);
          const last = finalLayer && i === config.iterations;
          const sampled = await demo.serve(layer, last, async (url) => {
            Object.assign(samples, await visit(demo, url, i));
          });
          if (sampled) {
            fixtures[demo.key] = fixtureResources(
              demo.prepared,
              demo.servers,
              sampled,
            );
          }
        }
        if (i) runs.push(samples);
        console.error(i ? "Iteration " + i : "Warmup", "complete");
      }
      return aggregate(runs);
    };
    const direct = config.only === "browser"
      ? {}
      : await sample("server", config.only === "server", wire);
    const browser: Metrics = {};
    const network: Network[] = [];
    let chromeVersion;
    if (config.only !== "server") {
      const shell = config.shell
        ? await packagedAssets(join(temp, "shell"))
        : undefined;
      await chrome(async (page) => {
        const driver = page.context().browser()!;
        chromeVersion = driver.version();
        for (const rtt of config.rtts) {
          const net = await calibrate(
            driver,
            config.port,
            rtt,
            config.mbps,
          );
          const link = rtt + "ms" +
            (config.mbps ? "-" + config.mbps + "mbps" : "");
          network.push(net);
          console.error("Chrome", chromeVersion, "RTT", net);
          const metrics = await sample(
            "browser." + link,
            rtt === config.rtts.at(-1),
            (demo, url, i) => browserSample(driver, demo, url, net, i),
          );
          if (shell) {
            const runs: Samples[] = [];
            for (let i = 0; i <= config.iterations; i++) {
              const samples: Samples = {};
              for (const demo of demos) {
                if (demo.name !== "topics" || demo.scenario.kind !== "scale") {
                  continue;
                }
                await demo.serve("shell." + link, false, async (url) => {
                  Object.assign(
                    samples,
                    await shellSample(driver, demo, url, net),
                  );
                }, shell);
              }
              if (i) runs.push(samples);
              console.error("Web shell", i || "warmup", samples);
            }
            Object.assign(metrics, aggregate(runs));
          }
          for (const [name, metric] of Object.entries(metrics)) {
            browser[link + "." + name] = metric;
          }
        }
      }, ["--disable-features=AlignWakeUps"]);
    }
    return {
      direct,
      resources: runResources(fixtures),
      browser,
      network,
      chromeVersion,
      snapshot: {
        ...snapshot,
        pattern,
      },
      topicsBoards,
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
  console.error(
    "Diagnostic fixtures use the demo client. For the published shell and installed plans, see docs/development/watershed-benchmarks.md.",
  );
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
  const skip = config.only === "browser" || config.suite === "stress" ||
    config.suite === "topics" ||
    config["skip-rust-workloads"];
  const { release, binaries } = await buildRelease(
    refresh,
    config.rebuild,
    skip,
    config.quick,
  );
  const [native, measurements] = await Promise.allSettled([
    skip ? {} : workloads(binaries, config.quick, refresh, gitSha),
    demos(config, release).catch((error) => {
      console.error(error);
      throw error;
    }),
  ]);
  if (measurements.status === "rejected") throw measurements.reason;
  if (native.status === "rejected") throw native.reason;
  const {
    direct,
    resources,
    browser,
    network,
    chromeVersion,
    snapshot,
    topicsBoards,
    jsBytes,
    wasmBytes,
  } = measurements.value;
  const server: Metrics = { ...direct, ...native.value };
  const partitioned = config.suite !== "core" && config.suite !== "topics" &&
    !config.quick;
  if (partitioned) {
    console.log(
      "FabriChat 10k uses 3 × 3,000 history rows plus a 1,000-message live timeline. All four partitions contribute to the room count.",
    );
  }
  const checks = report(
    server,
    browser,
    history,
    config.quick,
    snapshot,
    config.iterations,
  );
  const record = {
    schemaVersion: 1,
    workload: "demo-fixtures",
    timestamp,
    gitSha,
    gitDirty,
    machine,
    build: { mode: "release", wasmBytes, jsBytes, chromeVersion },
    rttMs: config.rtts.length === 1 ? config.rtts[0] : config.rtts,
    mbps: config.mbps || undefined,
    network,
    iterations: config.iterations,
    warmup: 1,
    quick: config.quick,
    suite: config.suite,
    chatScale10000: partitioned ? chatLayout : undefined,
    rustWorkloads: !skip,
    layers: config.only ?? "both",
    burstOutcomes: Object.fromEntries(
      Object.entries(server).filter(([name]) =>
        name.includes(".burst.") && name.endsWith(".commit")
      ).map(([name, m]) => [name, { committed: m.samples, rollbacks: 0 }]),
    ),
    snapshot,
    topicsBoards,
    resources,
    server,
    browser,
    ...checks,
  };
  console.log(resourceTable(record, history));
  if (!config["no-record"]) await appendHistory(config.history, record);
  if (config["fail-on-regression"] && checks.regressions.length) {
    Deno.exitCode = 1;
  }
}

if (import.meta.main) await main();

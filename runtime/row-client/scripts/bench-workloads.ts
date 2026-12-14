/** Resolves Cargo's release artifacts and retains each measured workload arm. */

import { basename, dirname, join, resolve } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";

import { run } from "../integration/browser.ts";
import { core } from "./bench-fixtures.ts";
import type { Timing } from "./bench-stats.ts";
import { outsideSnapshots, writableDestination } from "./bench-stats.ts";

/** Uses Cargo's manifest to select the hashed integration test and verify each profile. */
export async function buildRelease(
  refresh: boolean,
  rebuild: boolean,
  skip: boolean,
  quick: boolean,
) {
  const release = resolve(
    Deno.env.get("CF_ROW_RELEASE_DIR") ?? join(core, "target/release"),
  );
  if (basename(release) !== "release" || release.split("/").includes("debug")) {
    throw new Error("Expected a Cargo release directory");
  }
  const target = dirname(release);
  await outsideSnapshots(target);
  await outsideSnapshots(release);
  const names = ["cf-row", "commonfabric-row-server", "commonfabric-compiler"];
  const tests = skip || quick
    ? []
    : ["topics-figures", ...(refresh ? ["gate-a-parked"] : [])];
  if (Deno.env.has("CF_ROW_RELEASE_DIR") && !rebuild) {
    const binaries: Record<string, string> = {};
    const directory = await Deno.realPath(release);
    const requireBinary = async (name: string, path: string) => {
      const file = await Deno.realPath(path);
      if (
        !file.startsWith(directory + "/") ||
        file.split("/").includes("debug") || !(await Deno.stat(file)).isFile
      ) throw new Error("Expected a release binary for " + name);
      binaries[name] = file;
    };
    for (const name of names) await requireBinary(name, join(release, name));
    if (!skip) {
      await requireBinary("gate-a", join(release, "examples/gate-a"));
      for (const name of tests) {
        const matches = [];
        for await (const file of Deno.readDir(join(release, "deps"))) {
          if (
            file.isFile &&
            new RegExp("^" + name.replaceAll("-", "_") + "-[a-f0-9]+$").test(
              file.name,
            )
          ) matches.push(file.name);
        }
        if (matches.length !== 1) {
          throw new Error(
            "Expected one release " + name +
              ". Use --skip-rust-workloads or --rebuild.",
          );
        }
        await requireBinary(name, join(release, "deps", matches[0]));
      }
    }
    return { release, binaries };
  }
  const args = [
    "build",
    "--locked",
    "--release",
    "--target-dir",
    target,
    "--message-format=json-render-diagnostics",
    ...names.flatMap((name) => ["--bin", name]),
    ...(skip ? [] : ["--example", "gate-a"]),
    ...tests.flatMap((name) => ["--test", name]),
  ];
  // A separate package selection forces Cargo to check the three shipped
  // executables independently of the example's feature set on rebuild.
  if (rebuild && !skip) {
    await run(
      "cargo",
      args.slice(0, args.indexOf("--example")),
      new URL("../../core/", import.meta.url),
    );
  }
  const result = await run(
    "cargo",
    args,
    new URL("../../core/", import.meta.url),
  );
  const binaries: Record<string, string> = {};
  for (const line of result.trim().split("\n")) {
    const artifact = JSON.parse(line);
    if (!artifact.executable) continue;
    const file = await Deno.realPath(artifact.executable);
    if (
      artifact.profile.debug_assertions || artifact.profile.opt_level === "0" ||
      !file.startsWith(await Deno.realPath(release) + "/") ||
      file.split("/").includes("debug")
    ) throw new Error("Refusing non-release executable " + file);
    binaries[artifact.target.name] = file;
  }
  for (const name of [...names, ...tests, ...(skip ? [] : ["gate-a"])]) {
    if (!binaries[name]) throw new Error("Missing release target " + name);
  }
  return { release, binaries };
}

/** Native counts are separate from payload bytes on the demo wire. */
export type Metric = Timing & {
  /** Number of measured iterations. */
  samples: number;
  /** Total binary frame payload on the author connection. */
  payloadBytes?: number;
  /** Navigation and subresource transfer plus socket payload. */
  totalInitialBytes?: number;
  /** JS and worker transfer. */
  jsBytes?: number;
  /** Browser core transfer. */
  wasmBytes?: number;
};

/** One independently comparable row per arm, size, plan count and read path. */
export type Metrics = Record<string, Metric>;

/** Keeps extra Gate A selectors in a refreshed document-control file. */
export async function workloads(
  binaries: Record<string, string>,
  quick: boolean,
  refresh: boolean,
  gitSha: string,
) {
  const selectors = ["home", "fabrichat", "document_control", "mixed"];
  if (!quick) selectors.push("topics");
  else {
    console.error(
      "Quick run skips topics-figures, which has no smoke mode.",
    );
  }
  if (refresh) selectors.push("server", "many", "changes");
  const datasets: Record<string, Record<string, unknown>[]> = {};
  const metrics: Metrics = {};
  const loads: Record<string, string[]> = {};
  const results = await Promise.allSettled(selectors.map(async (name) => {
    const exe = name === "topics"
      ? "topics-figures"
      : name === "changes"
      ? "gate-a-parked"
      : "gate-a";
    const args = exe === "gate-a"
      ? [name, ...(quick ? ["--smoke"] : [])]
      : ["--measure"];
    const load = () => Deno.loadavg().join(" ");
    const initial = load();
    const output = await run(
      binaries[exe],
      args,
      new URL("../../core/", import.meta.url),
    );
    loads[name] = [initial, load()];
    const rows = output.trim().split("\n").map((line) => JSON.parse(line));
    if (!rows.some((row) => row.kind === "figure")) {
      throw new Error("Missing figures for " + name);
    }
    if (
      name === "topics" &&
      (rows[0].mode !== "release" || rows.at(-1).kind !== "completion")
    ) throw new Error("Incomplete Topics figures");
    datasets[name] = rows;
    console.error(name, rows.length, "workload records");
  }));
  for (const result of results) {
    if (result.status === "rejected") throw result.reason;
  }
  for (const name of selectors) {
    for (const row of datasets[name]) {
      if (row.kind !== "figure") continue;
      const {
        median_ms: medianMs,
        p95_ms: p95Ms,
        samples,
        operation,
        workload,
        arm,
        size,
        plans,
        topics,
        topics_at_start,
        read,
        unrelated_history,
      } = row;
      const key = [
        "rust",
        workload ?? name,
        arm,
        size ?? topics ?? topics_at_start,
        plans,
        unrelated_history,
        read,
        operation,
      ].filter((v) => v !== undefined).join(".");
      if (
        Object.hasOwn(metrics, key) || typeof medianMs !== "number" ||
        (!Number.isFinite(medianMs) || medianMs < 0) ||
        typeof samples !== "number" ||
        samples !== (quick ? 2 : 300) ||
        (!quick &&
          (typeof p95Ms !== "number" || !Number.isFinite(p95Ms) ||
            p95Ms < medianMs))
      ) throw new Error("Invalid workload row " + key);
      metrics[key] = {
        ...row,
        medianMs,
        p95Ms: typeof p95Ms === "number" ? p95Ms : NaN,
        samples,
      };
    }
  }
  if (refresh) {
    const tree = (await run("git", ["rev-parse", "HEAD^{tree}"])).trim();
    const metadata = {
      kind: "metadata",
      command: "deno task bench-row-demos --refresh-figures",
      mode: "release",
      revision: gitSha,
      tree,
      primary_tree: tree,
      hardware: Deno.hostname(),
      machine: Deno.build.os === "darwin" ? "Darwin" : Deno.build.os,
      date: new Date().toISOString().slice(0, 10),
      samples_per_arm: 300,
      sha256: sha256(await Deno.readFile(binaries["gate-a"])).toHex(),
    };
    for (
      const name of ["home", "fabrichat", "mixed", "document_control", "topics"]
    ) {
      const names = name === "document_control"
        ? [name, "server", "many", "changes"]
        : [name];
      const rows = name === "topics" ? datasets.topics : [
        {
          ...metadata,
          selectors: names,
          loads: Object.fromEntries(names.map((n) => [n, loads[n]])),
        },
        ...names.flatMap((n) => datasets[n]),
      ];
      const path = join(core, "workloads", name, "figures.release.jsonl");
      await writableDestination(path);
      const temp = await Deno.makeTempFile({ dir: dirname(path) });
      try {
        await Deno.writeTextFile(
          temp,
          rows.map((row) => JSON.stringify(row) + "\n").join(""),
        );
        await Deno.rename(temp, path);
      } catch (error) {
        await Deno.remove(temp);
        throw error;
      }
    }
  }
  return metrics;
}

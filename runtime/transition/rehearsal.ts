/** Offline Topics rehearsal on a disposable loopback deployment. */

import { parseArgs } from "@std/cli/parse-args";
import { basename, dirname, join } from "@std/path";

import { tableNames } from "@commonfabric/state-inspector";

import { readKey } from "../cli/lib/row/client.ts";
import { RowDriver } from "../row-client/src/driver/mod.ts";
import { SigningKey } from "../row-client/src/identity/mod.ts";
import {
  type Binding,
  carryMaps,
  type Declaration,
  type Report,
  runTransition,
  TransitionFailure,
} from "./mod.ts";
import { loadProbe } from "./src/load-probe.ts";
import { buildServer, serveNative } from "./src/native.ts";
import { guarded, immutable, type Observer } from "./src/source.ts";
import { connect, destination, readWindow } from "./src/target.ts";
import { topicInventory, topicViews } from "./src/topic-inventory.ts";

const carry = ["topics", "comments"] as const;

const tables = [
  "authorization",
  "invocation",
  "commit",
  "revision",
  "snapshot",
  "branch",
  "blob_store",
  "head",
  "execution_lease",
  "scheduler_basis",
  "execution_outbox",
  "op_field_epoch",
  "op_submission",
  "op_integrated",
  "op_checkpoint",
];

/** Limits output keys and SQL identifiers to known store tables. */
function inspect(path: string) {
  const db = immutable(path);
  try {
    const names = tableNames(db.db);
    const counts: Record<string, number> = {};
    for (const table of tables) {
      if (names.includes(table)) {
        counts[table] =
          db.get<{ n: number }>(`SELECT count(*) n FROM "${table}"`)!.n;
      }
    }
    const entities = db.get<{ n: number }>(
      "SELECT count(distinct id) n FROM revision WHERE branch=''",
    )!.n;
    return { tables: counts, entities };
  } finally {
    db.close();
  }
}

/** A scratch parent must exist and be separate from the archive tree. */
function scratch(parent: string, source: string) {
  const dir = Deno.realPathSync(parent);
  if (
    dir === dirname(source) ||
    dir.split("/").some((part) => part.toLowerCase() === "cf-snapshots")
  ) {
    throw new Error("Use a separate scratch directory");
  }
  return Deno.makeTempDirSync({ dir, prefix: "row-rehearsal-" });
}

async function copy(source: string, path: string) {
  if (!source.endsWith(".gz")) return await Deno.copyFile(source, path);
  using input = await Deno.open(source);
  using output = await Deno.open(path, {
    write: true,
    createNew: true,
    mode: 0o600,
  });
  await input.readable.pipeThrough(new DecompressionStream("gzip")).pipeTo(
    output.writable,
  );
}

interface Source {
  path: string;
  legacy: string;
  catalog: Declaration[];
  bindings?: Binding[];
  observe?: Observer;
  limit?: number;
}

/** Runs a fresh target and restarts it to measure the first view request. */
async function measure(
  dir: string,
  build: Awaited<ReturnType<typeof buildServer>>,
  source: Source,
  viewers: SigningKey[],
) {
  Deno.mkdirSync(dir);
  const key = new SigningKey();
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const server = new SigningKey(seed).did;
  const privateFile = join(dir, "seed");
  Deno.writeFileSync(privateFile, seed, { mode: 0o600 });
  const config = join(dir, "server.json");
  const assets = join(dir, "public");
  const database = join(dir, "target.sqlite");
  const space = crypto.getRandomValues(new Uint8Array(32)).toHex();
  Deno.mkdirSync(assets);
  Deno.writeTextFileSync(
    config,
    JSON.stringify({
      listen: "127.0.0.1:0",
      server,
      principals: [key.did, viewers[0].did, viewers[1].did],
      pattern_owners: { [space]: key.did },
      static_dir: assets,
      database,
      space,
      plans: [build.plan],
      bootstrap: { inputs: build.inputs },
    }),
  );
  const result = await serveNative(
    build.binary,
    config,
    privateFile,
    async (url) => {
      const driver = await RowDriver.connect(url, key, server);
      const installation = {
        plan: build.plan,
        instance: driver.root.instanceId,
      };
      await driver.close();
      const busy = { retries: 0, requestedMs: 0 };
      const times = { scan: 0, commit: 0, compare: 0 };
      const start = performance.now();
      const report = await runTransition({
        source: source.path,
        server,
        url,
        key,
        viewers,
        createdAtMs: Date.now(),
        rehearsal: true,
        carry,
        bindings: source.bindings,
        spaces: {
          [basename(source.path)]: {
            legacy: source.legacy,
            space,
            catalog: source.catalog,
            installations: { topics: installation, comments: installation },
          },
        },
        topicLimit: source.limit,
        onDocument: source.observe,
        onBusy: (ms) => {
          busy.retries++;
          busy.requestedMs += ms;
        },
        onPhase: (phase) => times[phase] = performance.now(),
      });
      const elapsedMs = performance.now() - start;
      const { topics, comments } = report.counts;
      const commitMs = times.compare - times.commit;
      const carried = topics.carried + comments.carried;
      const parity = report.viewers.map((v, i) => {
        const fields: Record<string, number> = {};
        for (const diff of v.differences) {
          fields[diff.field] = (fields[diff.field] ?? 0) + 1;
        }
        return {
          role: ["owner", "member", "outsider"][i],
          matches: v.matches,
          differences: v.differences.length,
          fields,
        };
      });
      return {
        installation,
        metrics: {
          elapsedMs,
          scanMs: times.commit - times.scan,
          commitMs,
          busy,
          entitiesPerSecond: carried * 1000 / commitMs,
          topics,
          comments,
          parity,
          compared: carried > 0,
          ...(source.observe ? { copySha256: report.integrity[0].after } : {}),
        },
      };
    },
  );
  const target = destination(
    result.installation,
    carryMaps.find((m) => m.kind === "topics")!,
  );
  const reads = await serveNative(
    build.binary,
    config,
    privateFile,
    async (url) => {
      const session = await connect({ url, server }, viewers[0]);
      try {
        const window = async (count: number) => {
          const start = performance.now();
          const delivery = await readWindow(session, space, target, count);
          return {
            ms: performance.now() - start,
            rows: delivery.edits.filter((e) => e.kind === "place").length,
          };
        };
        return {
          cold50: await window(50),
          warm50: await window(50),
          firstRow: await window(1),
        };
      } finally {
        await session.close();
      }
    },
  );
  const databaseBytes = Deno.statSync(database).size;
  const storedBytes = Array.from(Deno.readDirSync(dir)).filter((e) =>
    e.name.startsWith("target.sqlite")
  ).reduce((sum, e) => sum + Deno.statSync(join(dir, e.name)).size, 0);
  return { ...result.metrics, databaseBytes, storedBytes, reads };
}

/** Keeps excluded view arguments separate from per-document carry attempts. */
function disposition(
  actual: Report["counts"][string],
  detached: { skipped: number; missingLabels: number },
) {
  if (actual.carried) return "compared";
  if (actual.refused) return "refused";
  if (actual.unmappedLabels || detached.missingLabels) {
    return "empty-unlabeled-held-for-LIFE-34";
  }
  if (actual.skipped) return "skipped";
  if (detached.skipped) return "skipped-detached";
  return "empty";
}

interface Inventory {
  legacy: string;
  catalog: Declaration[];
  bindings: Binding[];
  owner: string;
  member: string;
}

/** Scans all heads and caps signed writes in whole threads. */
export async function rehearse(
  snapshot: string,
  targetDir: string,
  limit?: number,
  options: {
    inventory?: Inventory;
    compiled?: Awaited<ReturnType<typeof buildServer>>;
  } = {},
) {
  if (limit !== undefined && (!Number.isSafeInteger(limit) || limit < 1)) {
    throw new Error("Expected a positive topic limit");
  }
  const start = performance.now();
  const source = Deno.realPathSync(snapshot);
  if (!Deno.statSync(source).isFile) {
    throw new Error("Expected a snapshot file");
  }
  const { result, integrity } = await guarded(source, async ([file]) => {
    const dir = scratch(targetDir, file);
    try {
      const path = join(dir, "space.sqlite");
      const config = options.inventory;
      const legacy = config?.legacy ??
        basename(file).replace(/\.sqlite(\.gz)?$/, "");
      const copyStart = performance.now();
      await copy(file, path);
      const copyMs = performance.now() - copyStart;
      const inventory = inspect(path);
      const { stats, threads, observe } = topicInventory(legacy, limit);
      const build = options.compiled ?? await buildServer(dir, true);
      if (
        config &&
        (!config.owner || !config.member || !config.legacy ||
          !Array.isArray(config.bindings) || !Array.isArray(config.catalog))
      ) throw new Error("Incomplete viewer inventory");
      const viewers = config
        ? [
          await readKey(config.owner),
          await readKey(config.member),
          new SigningKey(),
        ]
        : [new SigningKey(), new SigningKey(), new SigningKey()];
      if (viewers[0].did === viewers[1].did) {
        throw new Error("Expected distinct viewers");
      }
      const actual = await measure(join(dir, "actual"), build, {
        path,
        legacy,
        catalog: config?.catalog ?? topicViews,
        bindings: config?.bindings,
        limit,
        observe,
      }, viewers);
      let synthetic;
      if (threads.length && !actual.compared) {
        const probe = join(dir, "load.sqlite");
        const clients = [new SigningKey(), new SigningKey(), new SigningKey()];
        const fixture = await loadProbe(probe, threads, clients[0], clients[1]);
        synthetic = await measure(join(dir, "synthetic"), build, {
          path: probe,
          ...fixture,
        }, clients);
      }
      return {
        limit: limit ?? null,
        sourceBytes: Deno.statSync(file).size,
        sqliteBytes: Deno.statSync(path).size,
        copyMs,
        ...inventory,
        scan: stats,
        rowsPerSecond: stats.documents * 1000 / actual.scanMs,
        actual: {
          ...actual,
          dispositions: {
            topics: disposition(actual.topics, stats.topics),
            comments: disposition(actual.comments, stats.comments),
          },
        },
        synthetic,
      };
    } finally {
      Deno.removeSync(dir, { recursive: true });
    }
  });
  const { before, after } = integrity[0];
  return {
    ...result,
    integrity: { before, after, sidecars: false },
    totalMs: performance.now() - start,
  };
}

if (import.meta.main) {
  try {
    const args = parseArgs(Deno.args, {
      string: [
        "snapshot",
        "target-dir",
        "limit",
        "inventory",
        "allow-empty-kind",
      ],
      collect: ["allow-empty-kind"],
      boolean: ["full", "json", "require-actual-carry"],
      unknown: () => {
        throw new Error("Unknown option");
      },
    });
    if (
      !args.snapshot || args._.length || (args.full && args.limit !== undefined)
    ) throw new Error("Expected a snapshot and either a limit or full scan");
    const allowed = args["allow-empty-kind"];
    if (
      allowed.length &&
      (!args["require-actual-carry"] || allowed.length !== 1 ||
        !carry.some((kind) => kind === allowed[0]))
    ) {
      throw new Error("Expected one optional carry kind in strict mode");
    }
    const report = await rehearse(
      args.snapshot,
      args["target-dir"] ?? Deno.env.get("TMPDIR") ?? "/tmp",
      args.limit === undefined ? undefined : Number(args.limit),
      {
        inventory: args.inventory
          ? JSON.parse(Deno.readTextFileSync(args.inventory))
          : undefined,
      },
    );
    const missing = carry.filter((kind) =>
      kind !== allowed[0] && !(report.actual[kind].carried > 0)
    );
    console.log(JSON.stringify(
      {
        ...report,
        ...(args["require-actual-carry"]
          ? { strict: { allowedEmpty: allowed, missing } }
          : {}),
      },
      null,
      args.json ? 0 : 2,
    ));
    if (
      report.actual.parity.some((v) => v.differences) ||
      (args["require-actual-carry"] && missing.length > 0)
    ) Deno.exitCode = 1;
  } catch (error) {
    const item = error instanceof TransitionFailure
      ? error.integrity[0]
      : undefined;
    console.error(
      JSON.stringify({
        error:
          "Rehearsal failed. Check snapshot, scratch directory and native toolchain.",
        before: item?.before,
        after: item?.after,
      }),
    );
    Deno.exitCode = 1;
  }
}

/** Offline Topics rehearsal on a disposable loopback deployment. */

import { parseArgs } from "@std/cli/parse-args";
import { basename, dirname, join } from "@std/path";

import { tableNames } from "@commonfabric/state-inspector";

import { SigningKey } from "../row-client/src/identity/mod.ts";
import { confirmMembers } from "./cli.ts";
import { type Options, runTransition, TransitionFailure } from "./mod.ts";
import { corpus } from "./src/load-probe.ts";
import { guarded, immutable } from "./src/source.ts";
import { topicViews } from "./src/topic-inventory.ts";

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

/** Replays real current values in a disposable space with isolated test membership. */
export async function rehearse(
  snapshot: string,
  targetDir: string,
  limit?: number,
  options: {
    compiled?: Options["compiled"];
    confirm?: Options["confirm"];
    catalog?: typeof topicViews;
    legacy?: string;
  } = {},
) {
  const source = Deno.realPathSync(snapshot);
  const start = performance.now();
  const { result, integrity } = await guarded(source, async ([file]) => {
    const dir = scratch(targetDir, file);
    try {
      const path = join(dir, "space.sqlite");
      await copy(file, path);
      const sources = join(dir, "copies");
      Deno.mkdirSync(sources);
      const inventory = inspect(path);
      const legacy = options.legacy ??
        basename(file).replace(/\.sqlite(\.gz)?$/, "");
      const { result: { spaces, scan }, integrity: copyDigest } = await guarded(
        path,
        () => corpus(path, sources, legacy, options.catalog ?? topicViews),
      );
      const report = await runTransition({
        source: sources,
        target: join(dir, "target"),
        key: new SigningKey(),
        authority: "rehearsal.invalid",
        spaces,
        carry,
        rehearsal: true,
        topicLimit: limit,
        compiled: options.compiled,
        confirm: options.confirm ?? confirmMembers,
      });
      const { topics, comments } = report.counts;
      const parity = report.viewers.map((v) => ({
        role: v.role,
        matches: v.matches,
        differences: v.differences.length,
        unchecked: v.unchecked.length,
      }));
      return {
        limit: limit ?? null,
        sourceBytes: Deno.statSync(file).size,
        sqliteBytes: Deno.statSync(path).size,
        ...inventory,
        scan,
        copyDigest,
        access: "isolated test membership; no source principal carried",
        actual: {
          topics,
          comments,
          parity,
          grants: report.spaces.reduce((n, s) => n + s.grants.length, 0),
          revoked: report.spaces.reduce((n, s) => n + s.revoked.length, 0),
          left: report.spaces.filter((s) => s.left).length,
          compared: !!(topics.carried || comments.carried),
        },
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

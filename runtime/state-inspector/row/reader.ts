/** Reads complete offline backups. Only private copies can reach store recovery. */

import { join, toFileUrl } from "@std/path";
import { Database } from "@db/sqlite";

import { sha256 } from "@commonfabric/content-hash";
import {
  type Entity,
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/row-client/address";

import { didFromDigest } from "../../row-client/src/identity/mod.ts";
import { tableNames } from "../db.ts";
import { buildDecoder } from "./native.ts";

type RecordRow = Record<string, unknown>;
interface Relation {
  lineage: string;
  relation: number;
  count: number;
  rows: RecordRow[];
}

interface Native {
  spaceId: string | null;
  dictionary: Record<string, RecordRow>;
  changes: RecordRow[];
  plans: Record<string, RecordRow>;
  decoded: Record<string, unknown>;
  batches: RecordRow[];
  branches: RecordRow[];
  relations: Relation[];
}

const suffixes = ["", ".members", ".space", ".invitations", ".branches"];
const openReadOnly = 0x01, openUri = 0x40;

/** A backup is a checkpoint. Ignoring uncheckpointed WAL data would give a false report. */
function immutable<T>(path: string, read: (db: Database) => T) {
  const uri = toFileUrl(Deno.realPathSync(path));
  uri.search = "?mode=ro&immutable=1";
  const db = new Database(uri.href, {
    flags: openReadOnly | openUri,
    int64: true,
    parseJson: false,
  });
  try {
    db.exec("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON");
    return read(db);
  } finally {
    db.close();
  }
}

/** Recognizes the compiled store before any Memory v2 compatibility views run. */
export function isCompiledRowSpace(path: string) {
  return immutable(path, (db) => {
    const tables = new Set(tableNames(db));
    return ["meta", "batch_log", "plans"].every((name) => tables.has(name)) &&
      ["members", "instances", "relation_schema", "outbox"].some((name) =>
        tables.has(name)
      );
  });
}

function exists(path: string) {
  try {
    if (!Deno.lstatSync(path).isFile) {
      throw new Error("Expected a regular backup file");
    }
    return true;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
}

function inventory(path: string) {
  const files = new Map<string, string>();
  for (const suffix of suffixes) {
    const file = path + suffix;
    if (!exists(file)) continue;
    for (const extra of ["-wal", "-journal"]) {
      if (exists(file + extra) && Deno.statSync(file + extra).size) {
        throw new Error("Expected a checkpointed backup");
      }
    }
    files.set(suffix, sha256(Deno.readFileSync(file)).toHex());
  }
  return files;
}

/** Converts SQLite values without truncating positions or interpreting arbitrary text. */
function scalar(value: unknown) {
  if (value instanceof Uint8Array) return value.toHex();
  if (typeof value === "bigint") {
    return Number.isSafeInteger(Number(value)) ? Number(value) : String(value);
  }
  return value;
}

function records(db: Database) {
  const tables = new Set(tableNames(db));
  return (name: string): RecordRow[] => {
    if (!tables.has(name)) return [];
    const columns = db.prepare(
      "SELECT name FROM pragma_table_info(?) ORDER BY cid",
    ).all<{ name: string }>(name)
      .map((c) => c.name).filter((c) =>
        !/secret|digest.*secret|token/i.test(c)
      );
    if (!columns.length) return [];
    const quote = (key: string) => '"' + key.replaceAll('"', '""') + '"';
    return db.prepare(
      "SELECT " + columns.map(quote).join(",") + " FROM " + quote(name) +
        " ORDER BY " + columns.map(quote).join(","),
    ).all<RecordRow>()
      .map((row) =>
        Object.fromEntries(Object.entries(row).map(([k, v]) => [k, scalar(v)]))
      );
  };
}

function metadata(db: Database) {
  const meta = new Map<string, unknown>();
  for (
    const { k, v } of db.prepare("SELECT k,v FROM meta").all<
      { k: string; v: unknown }
    >()
  ) {
    if (
      ["batch", "generation", "history_floor"].includes(k) &&
      v instanceof Uint8Array && v.length === 8
    ) {
      meta.set(
        k,
        scalar(new DataView(v.buffer, v.byteOffset).getBigUint64(0, true)),
      );
    } else meta.set(k, scalar(v));
  }
  return meta;
}

function identifier(id: unknown) {
  if (typeof id !== "string") throw new TypeError("Missing row identifier");
  return Uint8Array.fromHex(id.replace(/^cfrow1:/, ""));
}

/** A deployment supplies the routing address when the backup has no space DID. */
function addresses(
  meta: Map<string, unknown>,
  id: string | null | undefined,
  address?: string,
) {
  const value = id ?? meta.get("space_id");
  const space = typeof value === "string"
    ? (value.startsWith("did:") ? value : didFromDigest(identifier(value)))
    : null;
  const base = address ? parseAddressStrict(address) : {
    authority: { host: "localhost", port: null },
    space,
    entity: null,
    tokens: [],
  };
  if (base.entity || !base.space && address || space && base.space !== space) {
    throw new TypeError("Expected the backup's space address");
  }
  return (entity: Entity | null) =>
    base.space ? formatAddress({ ...base, entity }) : null;
}

function report(
  db: Database,
  meta: Map<string, unknown>,
  files: Map<string, string>,
  path: string,
  coordinate?: string,
  native?: Native,
) {
  const read = records(db);
  const address = addresses(meta, native?.spaceId, coordinate);
  const root = read("space_root")[0]?.instance ??
    meta.get("root_instance_id") ?? null;
  const rowAddress = (id: unknown) =>
    address({ kind: "row", id: identifier(id) });
  const payloads = (table: string, key: string) =>
    read(table).map((row) => ({
      ...row,
      [key]: native?.decoded[table + "/" + row[key]] ?? row[key],
    }));
  const members = read("members");
  const changes = read("member_changes");
  const invitations = read("invitations");
  const redemptions = read("redemptions");
  const branches = native?.branches ?? read("branches");
  const delegations = read("delegations");
  const revocations = read("revocations");
  for (const suffix of files.keys()) {
    if (!suffix || native && suffix !== ".branches") continue;
    immutable(path + suffix, (side) => {
      const entries = records(side);
      const origin = entries("origin")[0]?.id;
      if (origin && origin !== meta.get("store_instance_id")) {
        throw new Error("Mismatched sidecar origin");
      }
      if (suffix === ".members" || suffix === ".space") {
        for (
          const change of [...entries("changes"), ...entries("member_changes")]
        ) {
          if (!changes.some((item) => item.position === change.position)) {
            changes.push(change);
          }
        }
      }
      if (suffix === ".invitations" && entries("changes").length) {
        throw new Error("Invitation journal requires the native store");
      }
      for (
        const [list, key] of [
          [branches, "branches"],
          [invitations, "invitations"],
          [redemptions, "redemptions"],
          [delegations, "delegations"],
          [revocations, "revocations"],
        ] as const
      ) {
        for (const item of entries(key)) list.push(item);
      }
    });
  }
  changes.sort((a, b) => Number(a.position) - Number(b.position));
  const dictionary = native?.dictionary ??
    Object.fromEntries(read("label_dict").map((row) => [row.id, row.class]));
  const relations: Relation[] = native?.relations ??
    tableNames(db).filter((t) => /^r_[0-9a-f]{64}_[0-9a-f]+$/.test(t)).map(
      (table) => {
        const [, lineage, relation] = table.split("_");
        const rows = read(table).map((row) => ({
          ...row,
          labels: {
            declared: { id: row.decl, label: dictionary[String(row.decl)] },
          },
        }));
        return {
          lineage,
          relation: parseInt(relation, 16),
          count: rows.length,
          rows,
        };
      },
    );
  const history = read("plan_history");
  const revisions = read("pattern_versions");
  const versioned = new Set(revisions.map((r) => r.lineage));
  for (const entry of history) {
    if (!versioned.has(entry.lineage)) {
      revisions.push({
        lineage: entry.lineage,
        hash: entry.plan,
        revision: entry.position,
      });
    }
  }
  const plans = read("plans").map(({ executable: _, ...p }) => {
    const decoded = native?.plans[String(p.hash)];
    if (native && !decoded) throw new Error("Installed plan hash mismatch");
    return { ...p, ...decoded };
  });
  const journal = new Map(native?.changes.map((c) => [c.position, c]));
  const memberChanges = changes.map((c) => ({
    ...c,
    ...journal.get(c.position),
  }));
  return {
    spaceMeta: {
      address: address(null),
      rootAddress: address({ kind: "root" }),
      generation: meta.get("generation") ?? 0,
      historyFloor: meta.get("history_floor") ?? 0,
      batchHead: meta.get("batch") ?? 0,
      rootInstanceId: root,
    },
    sha256: Object.fromEntries(files),
    plans,
    succession: history,
    revisions,
    sources: read("sources"),
    modules: read("modules"),
    instances: read("instances").map((instance) => ({
      ...instance,
      address: rowAddress(instance.id),
    })),
    bindings: payloads("bindings", "payload"),
    overrides: payloads("overrides", "payload"),
    names: read("names").map((entry) => ({
      ...entry,
      address: address({ kind: "name", name: String(entry.name) }),
    })),
    members,
    memberChanges,
    invitations,
    redemptions,
    branches,
    delegations,
    revocations,
    actsFor: read("acts_for"),
    batchLog: native?.batches ?? read("batch_log"),
    events: payloads("events", "outcome"),
    outbox: read("outbox"),
    attempts: payloads("outbox_attempts", "reservation"),
    egress: payloads("outbox_egress", "outcome"),
    responses: read("outbox_responses"),
    dictionary,
    relations: relations.map((r) => ({
      ...r,
      rows: r.rows.map((row) => ({ ...row, address: rowAddress(row.id) })),
    })),
  };
}

/** When a backup lacks a journal, give the scratch store just the prefix
 * already recorded in its SQL projection. No later positions are inferred. */
function restoreMissingJournals(copy: string) {
  immutable(copy, (db) => {
    for (
      const [suffix, table, columns] of [[
        ".members",
        "member_changes",
        "position,subject,role",
      ], [".invitations", "invitation_log", "position,event"]]
    ) {
      if (exists(copy + suffix) || !tableNames(db).includes(table)) continue;
      const rows = db.prepare("SELECT " + columns + " FROM " + table).values();
      if (!rows.length) continue;
      const origin = db.prepare(
        "SELECT v FROM meta WHERE k='store_instance_id'",
      ).get<{ v: Uint8Array }>()!;
      const journal = new Database(copy + suffix);
      try {
        journal.exec(
          "CREATE TABLE origin(singleton INTEGER PRIMARY KEY,id BLOB); CREATE TABLE changes(" +
            columns + ")",
        );
        journal.prepare("INSERT INTO origin VALUES(1,?)").run(origin.v);
        const insert = journal.prepare(
          "INSERT INTO changes VALUES(" + columns.split(",").map(() =>
            "?"
          ).join(",") + ")",
        );
        journal.transaction(() => {
          for (const row of rows) insert.run(...row);
        })();
      } finally {
        journal.close();
      }
    }
  });
}

/** JSON-safe operator report with file hashes and exact source and outcome records. */
export type CompiledRowSpaceInspection = ReturnType<typeof report>;

/** Checks all backup bytes across inspection, including on decoder failure. */
export function inspectCompiledRowSpace(
  path: string,
  address?: string,
  decoderPath?: string,
): CompiledRowSpaceInspection {
  const files = inventory(path);
  using cleanup = new DisposableStack();
  cleanup.defer(() => {
    const after = inventory(path);
    if (
      files.size !== after.size ||
      Array.from(files).some(([suffix, hash]) => after.get(suffix) !== hash)
    ) throw new Error("Backup changed during inspection");
  });

  if (!isCompiledRowSpace(path)) {
    throw new TypeError("Expected a compiled-row space");
  }
  const meta = immutable(path, metadata);
  if (!meta.has("store_instance_id")) {
    return immutable(path, (db) => report(db, meta, files, path, address));
  }
  const dir = Deno.makeTempDirSync();
  cleanup.defer(() => Deno.removeSync(dir, { recursive: true }));
  const copy = join(dir, "snapshot");
  for (const suffix of files.keys()) {
    Deno.copyFileSync(path + suffix, copy + suffix);
    Deno.chmodSync(copy + suffix, 0o600);
  }
  restoreMissingJournals(copy);
  const command = decoderPath ?? Deno.env.get("CF_ROW_INSPECTOR_DECODER") ??
    buildDecoder(dir);
  const result = new Deno.Command(command, { args: [copy] }).outputSync();
  const decoder = new TextDecoder();
  if (!result.success) throw new Error(decoder.decode(result.stderr));
  const native: Native = JSON.parse(decoder.decode(result.stdout));
  return immutable(
    copy,
    (db) => report(db, meta, files, path, address, native),
  );
}

/** Reads complete offline backups. Only private copies can reach store recovery. */

import { basename, dirname, join, toFileUrl } from "@std/path";
import { Database } from "@db/sqlite";

import { sha256 } from "@commonfabric/content-hash";
import {
  type Entity,
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/client/address";

import { tableNames } from "../db.ts";
import { buildDecoder } from "./native.ts";

type RecordRow = Record<string, unknown>;
interface Relation {
  lineage: string;
  relation: number;
  count: number;
  rows: RecordRow[];
}

/** Sections emitted by the native store reader, before address formatting. */
interface Native {
  space: string | null;
  rootInstanceId: string | null;
  generation: number | string;
  historyFloor: number | string;
  batchHead: number | string;
  dictionary: Record<string, RecordRow>;
  relations: Relation[];
  plans: RecordRow[];
  succession: RecordRow[];
  publications: RecordRow[];
  releaseStatements: RecordRow[];
  follows: RecordRow[];
  standingFollows: RecordRow[];
  followHistoryValid: boolean;
  upgradeRecords: RecordRow[];
  writerUpdates: RecordRow[];
  revisions: RecordRow[];
  sources: RecordRow[];
  modules: RecordRow[];
  instances: RecordRow[];
  bindings: RecordRow[];
  overrides: RecordRow[];
  names: RecordRow[];
  members: RecordRow[];
  memberChanges: RecordRow[];
  invitations: RecordRow[];
  redemptions: RecordRow[];
  branches: RecordRow[];
  delegations: RecordRow[];
  revocations: RecordRow[];
  actsFor: RecordRow[];
  batchLog: RecordRow[];
  events: RecordRow[];
  outbox: RecordRow[];
  attempts: RecordRow[];
  egress: RecordRow[];
  responses: RecordRow[];
}

const suffixes = [
  "",
  ".members",
  ".space",
  ".invitations",
  ".branches",
  ".outbox",
];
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
  const inputs = [...suffixes];
  const prefix = basename(path) + ".upgrade-";
  for (const entry of Deno.readDirSync(dirname(path))) {
    if (!entry.name.startsWith(prefix)) continue;
    const generation = entry.name.slice(prefix.length);
    if (!/^[0-9a-f]{16}$/.test(generation)) continue;
    if (!entry.isDirectory) throw new Error("Expected a generation directory");
    inputs.push(
      ".upgrade-" + generation + "/rows",
      ".upgrade-" + generation + "/succession",
    );
  }
  for (const suffix of inputs) {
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

function identifier(id: unknown) {
  if (typeof id !== "string") throw new TypeError("Missing row identifier");
  return Uint8Array.fromHex(id.replace(/^cfrow1:/, ""));
}

/** A deployment supplies the routing address when the backup has no space DID. */
function addresses(space: string | null, address?: string) {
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

/** Adds canonical addresses only after the native decoder validates the store. */
function report(
  native: Native,
  files: Map<string, string>,
  coordinate?: string,
) {
  const {
    space,
    rootInstanceId,
    generation,
    historyFloor,
    batchHead,
    ...sections
  } = native;
  const address = addresses(space, coordinate);
  const rowAddress = (id: unknown) =>
    address({ kind: "row", id: identifier(id) });
  return {
    spaceMeta: {
      address: address(null),
      rootAddress: address({ kind: "root" }),
      generation,
      historyFloor,
      batchHead,
      rootInstanceId,
    },
    sha256: Object.fromEntries(files),
    ...sections,
    instances: sections.instances.map((instance) => ({
      ...instance,
      address: rowAddress(instance.id),
    })),
    names: sections.names.map((entry) => ({
      ...entry,
      address: address({ kind: "name", name: String(entry.name) }),
    })),
    relations: sections.relations.map((r) => ({
      ...r,
      rows: r.rows.map((row) => ({ ...row, address: rowAddress(row.id) })),
    })),
  };
}

/** JSON-safe operator report with file hashes and exact source and outcome records. */
export type CompiledRowSpaceInspection = ReturnType<typeof report>;

/** Copies checkpointed files and checks the originals again on every exit. */
function snapshot(path: string, copy: string, cleanup: DisposableStack) {
  const files = inventory(path);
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
  for (const suffix of files.keys()) {
    if (suffix.includes("/")) {
      Deno.mkdirSync(dirname(copy + suffix), { recursive: true });
    }
    Deno.copyFileSync(path + suffix, copy + suffix);
    Deno.chmodSync(copy + suffix, 0o600);
  }
  const copied = inventory(copy);
  if (copied.size !== files.size) throw new Error("Incomplete backup copy");
  for (const [suffix, hash] of copied) {
    if (files.get(suffix) !== hash) throw new Error("Backup copy mismatch");
  }
  return files;
}

/** Checks all backup bytes across inspection, including on decoder failure. */
export function inspectCompiledRowSpace(
  path: string,
  address?: string,
  decoderPath?: string,
  options: {
    /** Trusted deployment DID for the signed upgrades. */
    serverDid?: string;

    /** Publisher checkpoint supplying the signed release history. */
    publicationSource?: string;
  } = {},
): CompiledRowSpaceInspection {
  using cleanup = new DisposableStack();
  const dir = Deno.makeTempDirSync();
  cleanup.defer(() => Deno.removeSync(dir, { recursive: true }));
  const copy = join(dir, "snapshot");
  const files = snapshot(path, copy, cleanup);
  const args = [copy, options.serverDid ?? ""];
  if (options.publicationSource) {
    const source = join(dir, "publication");
    snapshot(options.publicationSource, source, cleanup);
    args.push(source);
  }
  const command = decoderPath ?? Deno.env.get("CF_INSPECTOR_DECODER") ??
    buildDecoder(dir);
  const result = new Deno.Command(command, { args }).outputSync();
  const decoder = new TextDecoder();
  if (!result.success) throw new Error(decoder.decode(result.stderr));
  const native: Native = JSON.parse(decoder.decode(result.stdout));
  return report(native, files, address);
}

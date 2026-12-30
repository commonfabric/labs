/** CRAB source payloads for the session host (CLIENT-86 and CLIENT-87). */

import { utf8Compare } from "@commonfabric/text/utf8";

import { type Bytes, FrameReader, FrameWriter } from "./binary.ts";
import type {
  Installation,
  LockMode,
  SaveCondition,
  SavePattern,
  SavePatternResult,
  SaveReport,
  SaveResult,
  SourceBundle,
  SourceDiagnostic,
  SourceReply,
  SourceResult,
} from "./messages.ts";
import { readResponse, writeResponse } from "./outcome.ts";

/** Byte tags in compiler policy order. */
export const lockModes: readonly LockMode[] = ["check", "init", "update"];

const maxModules = 4096;
const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true });

function text(value: string): string {
  if (!value || !value.isWellFormed()) {
    throw new TypeError("Invalid source text");
  }
  return value;
}

function path(value: string): string {
  if (
    text(value).length > 1024 || encoder.encode(value).length > 1024 ||
    /[\0\\:?#]/.test(value) ||
    value.split("/").some((s) => !s || s === "." || s === "..")
  ) throw new TypeError("Invalid module path");
  return value;
}

/** Requires the root and any declaring module to be present. */
function requireModule(bundle: SourceBundle, name: string): string {
  if (!bundle.modules.has(name)) throw new TypeError("Missing source module");
  return name;
}

/** Writes the module table in byte order, independent of insertion order. */
export function writeBundle(w: FrameWriter, bundle: SourceBundle): void {
  w.text(requireModule(bundle, bundle.entry));
  if (bundle.modules.size > maxModules) {
    throw new RangeError("Too many modules");
  }
  const modules = [...bundle.modules];
  modules.sort(([a], [b]) => utf8Compare(a, b));
  w.list(modules, ([name, bytes]) => {
    w.text(path(name));
    w.blob(bytes);
    if (name.endsWith(".ts") || name.endsWith(".tsx")) decoder.decode(bytes);
  });
  w.bool(bundle.lock !== undefined);
  if (bundle.lock !== undefined) w.blob(bundle.lock);
}

/** Rejects duplicate and out-of-order keys before constructing the map. */
export function readBundle(r: FrameReader): SourceBundle {
  const entry = path(r.text());
  let previous = "";
  const modules = new Map(r.list(() => {
    const name = path(r.text());
    if (utf8Compare(previous, name) >= 0) {
      throw new TypeError("Unsorted or duplicate modules");
    }
    previous = name;
    const bytes = r.blob();
    if (name.endsWith(".ts") || name.endsWith(".tsx")) decoder.decode(bytes);
    return [name, bytes] as const;
  }, maxModules));
  const bundle = { entry, modules };
  requireModule(bundle, entry);
  return r.bool() ? { ...bundle, lock: r.blob() } : bundle;
}

/** Writes a canonical plan or bundle digest as 32 raw bytes. */
export function writeHash(w: FrameWriter, hash: string): void {
  if (!/^[0-9a-f]{64}$/.test(hash)) throw new TypeError("Invalid hash");
  w.bytes(Uint8Array.fromHex(hash));
}

/** Enforces the native codec's succession invariants in both directions. */
function checkHistory(history: readonly Installation[]) {
  if (
    history.length < 2 || history[0].sameBundle ||
    history.some((item, i) =>
      i > 0 && (
        item.planHash === history[i - 1].planHash ||
        item.sameBundle !== (item.bundleHash === history[i - 1].bundleHash)
      )
    )
  ) throw new TypeError("Invalid installation history");
  return history;
}

/** Emits a uniform refusal without any server-supplied detail. */
export function writeSourceResult(w: FrameWriter, result: SourceResult): void {
  writeHash(w, result.planHash);
  switch (result.kind) {
    case "found":
      w.u8(result.history ? 3 : 0);
      writeHash(w, result.bundleHash);
      writeBundle(w, result);
      w.text(text(result.compilerVersion));
      w.bool(result.declaration !== undefined);
      if (result.declaration) {
        w.text(requireModule(result, result.declaration.module));
        w.text(text(result.declaration.export));
      }
      w.bool(result.debug !== undefined);
      if (result.debug !== undefined) w.blob(result.debug);
      if (result.history) {
        w.list(checkHistory(result.history), (item) => {
          writeHash(w, item.planHash);
          writeHash(w, item.bundleHash);
          w.bool(item.sameBundle);
        });
      }
      break;
    case "no-source":
      w.u8(1);
      break;
    case "refused":
      if (result.reason !== "refused") throw new TypeError("Invalid refusal");
      w.u8(2);
      break;
    default:
      throw new TypeError("Invalid source result");
  }
}

/** Reads the requested plan's source and optional debug section. */
export function readSourceResult(r: FrameReader): SourceResult {
  const planHash = r.bytes(32).toHex();
  const tag = r.u8();
  switch (tag) {
    case 0:
    case 3: {
      const bundleHash = r.bytes(32).toHex();
      const bundle = readBundle(r);
      const compilerVersion = text(r.text());
      const declaration = r.bool()
        ? { module: requireModule(bundle, r.text()), export: text(r.text()) }
        : undefined;
      return {
        kind: "found",
        planHash,
        bundleHash,
        ...bundle,
        compilerVersion,
        ...(declaration && { declaration }),
        ...(r.bool() && { debug: r.blob() }),
        ...(tag === 3 && {
          history: checkHistory(r.list(() => ({
            planHash: r.bytes(32).toHex(),
            bundleHash: r.bytes(32).toHex(),
            sameBundle: r.bool(),
          }))),
        }),
      };
    }
    case 1:
      return { kind: "no-source", planHash };
    case 2:
      return { kind: "refused", planHash, reason: "refused" };
    default:
      throw new TypeError("Invalid source result");
  }
}

function location(value: number): number {
  if (value === 0) throw new RangeError("Invalid diagnostic location");
  return value;
}

function writeDiagnostics(
  w: FrameWriter,
  diagnostics: readonly SourceDiagnostic[],
) {
  w.list(diagnostics, (d) => {
    w.text(text(d.file));
    w.u32(location(d.line));
    w.u32(location(d.column));
    w.text(text(d.rule));
    w.u8(["error", "notice"].indexOf(d.severity));
    w.text(text(d.message));
  });
}

function readDiagnostics(r: FrameReader) {
  return r.list<SourceDiagnostic>(() => ({
    file: text(r.text()),
    line: location(r.u32()),
    column: location(r.u32()),
    rule: text(r.text()),
    severity: r.bool() ? "notice" : "error",
    message: text(r.text()),
  }));
}

/** Checks that a compiler error prevents admission and a mismatch differs. */
function checked(result: SaveResult): SaveResult {
  if (
    "diagnostics" in result &&
    result.diagnostics.some((d) => d.severity === "error") !==
      (result.kind === "rejected")
  ) throw new TypeError("Inconsistent save diagnostics");
  if (
    result.kind === "mismatch" && result.expectedPlanHash === result.planHash
  ) {
    throw new TypeError("Expected different plan hashes");
  }
  return result;
}

/** Writes the install outcome and locations returned to the editor. */
export function writeSaveResult(
  w: FrameWriter,
  result: SaveResult,
  requestId: number,
): void {
  if (result.kind === "accepted" && result.outcome.requestId !== requestId) {
    throw new TypeError("Mismatched installation request");
  }
  checked(result);
  switch (result.kind) {
    case "accepted":
    case "rejected":
      if (result.kind === "accepted") {
        w.u8(0);
        writeHash(w, result.planHash);
        w.list(result.subPlanHashes, (hash) => writeHash(w, hash));
        w.blob(result.lock);
      } else w.u8(1);
      writeDiagnostics(w, result.diagnostics);
      if (result.kind === "accepted") writeResponse(w, result.outcome);
      break;
    case "busy":
      w.u8(2);
      w.u32(result.retryAfterMs);
      break;
    case "mismatch":
      w.u8(3);
      writeHash(w, result.expectedPlanHash);
      writeHash(w, result.planHash);
      w.text(text(result.compilerVersion));
      break;
    case "refused":
      w.u8(4);
      break;
    case "fault":
      w.u8(5);
      break;
    default:
      throw new TypeError("Invalid save result");
  }
}

/** Requires a settled installation after a successful compile. */
function readInstall(r: FrameReader, requestId: number) {
  const outcome = readResponse(r);
  if (
    outcome.kind === "busy" || outcome.kind === "rejected" ||
    outcome.kind === "unknown"
  ) {
    throw new TypeError("Missing installation receipt");
  }
  if (outcome.requestId !== requestId) {
    throw new TypeError("Mismatched installation request");
  }
  return { ...outcome, requestId };
}

/** Reads a compile or admission result, including a server retry interval. */
export function readSaveResult(r: FrameReader, requestId: number): SaveResult {
  switch (r.u8()) {
    case 0:
      return checked({
        kind: "accepted",
        planHash: r.bytes(32).toHex(),
        subPlanHashes: r.list(() => r.bytes(32).toHex()),
        lock: r.blob(),
        diagnostics: readDiagnostics(r),
        outcome: readInstall(r, requestId),
      });
    case 1:
      return checked({ kind: "rejected", diagnostics: readDiagnostics(r) });
    case 2:
      return { kind: "busy", retryAfterMs: r.u32() };
    case 3:
      return checked({
        kind: "mismatch",
        expectedPlanHash: r.bytes(32).toHex(),
        planHash: r.bytes(32).toHex(),
        compilerVersion: text(r.text()),
      });
    case 4:
      return { kind: "refused" };
    case 5:
      return { kind: "fault" };
    default:
      throw new TypeError("Invalid save result");
  }
}

/** Encodes the same branch tag on every request that can target a branch. */
export function branchField(id: bigint): [number, Bytes] {
  const w = new FrameWriter("payload");
  w.u64(id);
  return [6, w.finish()];
}

/** Rejects ambiguous branch routing before delivering the message. */
export function readBranch(bytes: Bytes, previous?: bigint): bigint {
  if (previous !== undefined || bytes.length !== 8) {
    throw new TypeError("Invalid branch");
  }
  return new FrameReader(bytes, "payload").u64();
}

type SourceFrame = SavePattern | SavePatternResult | SourceReply;

function validateCheckNotices(m: SourceFrame) {
  if (
    m.kind === "saved" && m.checkNotices?.length && (
      !m.check || m.result.kind !== "refused" || !m.report?.planHash ||
      m.report.refusal || m.checkNotices.some((d) => d.severity !== "notice")
    )
  ) throw new TypeError("Invalid check notices");
}

/** Writes LIFE-63..70 extensions without changing a legacy frame. */
export function writeAdministration(m: SourceFrame, fields: [number, Bytes][]) {
  const add = (tag: number, write: (w: FrameWriter) => void) => {
    const w = new FrameWriter("payload");
    write(w);
    fields.push([tag, w.finish()]);
  };
  if (m.kind === "save") {
    if (m.branch !== undefined) fields.push(branchField(m.branch));
    if (m.createdAtMs !== undefined) {
      const time = m.createdAtMs;
      add(16, (w) => w.u64(time));
    }
    const c = m.condition;
    if (c) {
      add(7, (w) => {
        switch (c.kind) {
          case "first":
            return w.u8(0);
          case "expectedRevision":
            w.u8(1);
            return w.u64(c.revision);
          case "expectedPlan":
            w.u8(2);
            return writeHash(w, c.planHash);
          default:
            throw new TypeError("Invalid condition");
        }
      });
    }
  }
  if (m.kind !== "bundle") {
    if (m.check) fields.push([8, Uint8Array.of(1)]);
    if (m.clientEventId !== undefined) {
      const id = Uint8Array.fromHex(m.clientEventId);
      if (
        id.length < 16 || id.length > 65536 || id.toHex() !== m.clientEventId
      ) throw new TypeError("Invalid save event ID");
      fields.push([9, id]);
    }
  }
  if (m.kind === "save" && m.edits?.length) {
    if (m.lockMode !== "update") throw new TypeError("Expected lock update");
    const edits = m.edits;
    add(14, (w) => {
      w.list(edits, ({ section, name, renameTo }) => {
        w.text(text(section));
        w.text(text(name));
        w.bool(renameTo !== undefined);
        if (renameTo !== undefined) w.text(text(renameTo));
      });
    });
  }
  if (m.kind !== "save" && m.revision !== undefined) {
    fields.push([10, branchField(m.revision)[1]]);
  }
  if (m.kind === "saved") {
    const { bundleId, report, guests, checkNotices } = m;
    if (bundleId !== undefined) add(11, (w) => writeHash(w, bundleId));
    if (report) {
      add(12, (w) => {
        w.bool(report.planHash !== undefined);
        if (report.planHash !== undefined) writeHash(w, report.planHash);
        w.text(report.refusal ?? "");
        w.list(report.changes, (change) => w.text(change));
      });
    }
    if (guests?.length) {
      add(15, (w) => w.list(guests, (guest) => w.text(text(guest))));
    }
    if (checkNotices?.length) {
      validateCheckNotices(m);
      add(17, (w) => writeDiagnostics(w, checkNotices));
    }
  }
}

/** Checks each known extension once, including lengths and nested types. */
export function readAdministration(
  m: SourceFrame,
  r: FrameReader,
): SourceFrame {
  const seen = new Set<number>();
  let branch: bigint | undefined, revision: bigint | undefined;
  let createdAtMs: bigint | undefined;
  let guests: string[] | undefined;
  let checkNotices: SourceDiagnostic[] | undefined;
  let edits: SavePattern["edits"];
  let condition: SaveCondition | undefined, report: SaveReport | undefined;
  let check = false,
    clientEventId: string | undefined,
    bundleId: string | undefined;
  const route = r.endMessage((tag, b) => {
    if (
      m.kind === "bundle"
        ? tag !== 10
        : m.kind === "save"
        ? tag !== 16 && tag !== 14 && (tag < 6 || tag > 9)
        : tag !== 17 && tag !== 15 && (tag < 8 || tag > 12)
    ) return;
    if (seen.has(tag)) throw new TypeError("Duplicate administration field");
    seen.add(tag);
    const f = new FrameReader(b, "payload");
    switch (tag) {
      case 6:
        branch = f.u64();
        break;
      case 7: {
        switch (f.u8()) {
          case 0:
            condition = { kind: "first" };
            break;
          case 1:
            condition = { kind: "expectedRevision", revision: f.u64() };
            break;
          case 2:
            condition = { kind: "expectedPlan", planHash: f.bytes(32).toHex() };
            break;
          default:
            throw new TypeError("Invalid save condition");
        }
        break;
      }
      case 8:
        check = f.bool();
        break;
      case 9:
        if (b.length < 16 || b.length > 65536) {
          throw new TypeError("Invalid save event ID");
        }
        clientEventId = b.toHex();
        return;
      case 10:
        revision = f.u64();
        break;
      case 11:
        bundleId = f.bytes(32).toHex();
        break;
      case 16:
        createdAtMs = f.u64();
        break;
      case 15:
        guests = f.list(() => text(f.text()));
        if (!guests.length) throw new TypeError("Empty guest inventory");
        break;
      case 17:
        checkNotices = readDiagnostics(f);
        if (!checkNotices.length) throw new TypeError("Empty check notices");
        break;
      case 14:
        if (m.kind !== "save" || m.lockMode !== "update") {
          throw new TypeError("Expected lock update");
        }
        edits = f.list(() => ({
          section: text(f.text()),
          name: text(f.text()),
          ...(f.bool() && { renameTo: text(f.text()) }),
        }));
        if (!edits.length) throw new TypeError("Empty lock edits");
        break;
      case 12: {
        const planHash = f.bool() ? f.bytes(32).toHex() : undefined;
        const refusal = f.text();
        report = {
          ...(planHash && { planHash }),
          ...(refusal && { refusal }),
          changes: f.list(() => f.text()),
        };
      }
    }
    f.end();
  });
  const frame: SourceFrame = {
    ...m,
    ...route,
    ...(branch !== undefined && { branch }),
    ...(createdAtMs !== undefined && { createdAtMs }),
    ...(revision !== undefined && { revision }),
    ...(condition && { condition }),
    ...(edits && { edits }),
    ...(check ? { check } : {}),
    ...(clientEventId && { clientEventId }),
    ...(bundleId && { bundleId }),
    ...(report && { report }),
    ...(guests && { guests }),
    ...(checkNotices && { checkNotices }),
  };
  validateCheckNotices(frame);
  return frame;
}

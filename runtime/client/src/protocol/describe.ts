/** CRAB structural interfaces shared by row readers and tool builders. */

import {
  type Bytes,
  FrameReader,
  FrameWriter,
  readEnvelope,
  type Session,
} from "./binary.ts";
import { PUBLIC_KEY_LENGTH } from "@commonfabric/identity/cose";
import {
  type ObservationLabel,
  readObservation,
  writeObservation,
} from "./outcome.ts";
import { branchField, readBranch, writeHash } from "./source.ts";

/** Requests the interface of an instance known to the session. */
export interface Describe extends Session {
  readonly kind: "describe";
  readonly branch?: bigint;
  readonly requestId: number;
  readonly space: string;
  readonly instance: string;
}

/** A plan-independent field declaration, keyed by permanent identifier. */
export interface InterfaceField {
  readonly id: number;
  readonly name: string;
  readonly optional: boolean;
  readonly label: string;
  readonly type: StructuralType;
}

/** Union field identifiers are the case tags. */
export type StructuralType =
  | { readonly kind: "scalar"; readonly name: string }
  | {
    readonly kind: "record" | "union";
    readonly fields: readonly InterfaceField[];
  }
  | { readonly kind: "array" | "optional"; readonly element: StructuralType }
  | { readonly kind: "reference"; readonly rowType: number }
  | { readonly kind: "instance"; readonly interfaceId: number };

/** Whether `null` is the only value of the type. */
export function isNull(type: StructuralType): boolean {
  return type.kind === "scalar" && type.name === "null";
}

/** Whether `null` is one of the values of the type. */
export function admitsNull(type: StructuralType): boolean {
  return isNull(type) ||
    (type.kind === "optional" && admitsNull(type.element)) ||
    (type.kind === "union" && type.fields.some((f) => isNull(f.type)));
}

/**
 * The case `T` of `T | null`, whose values need no case name to identify them.
 * A case without a value of its own is known only by its name.
 */
export function besideNull(type: StructuralType): InterfaceField | undefined {
  if (type.kind !== "union" || type.fields.length !== 2) return;
  const others = type.fields.filter((f) => !isNull(f.type));
  if (others.length !== 1) return;
  const { type: other } = others[0];
  if (other.kind !== "scalar" || other.name !== "unit") return others[0];
}

const kinds = ["view", "query", "verb", "output", "title"] as const;
const calls = ["meets", "doesNotMeet", "atCommit"] as const;

/** One public declaration with its caller requirements and static work. */
export type InterfaceExport =
  & {
    readonly id: number;
    readonly name: string;
    /** Identifiers in an inherited declaration belong to its provider. */
    readonly origin?: {
      readonly instance: string;
      readonly lineage: string;
      readonly planHash: string;
    };
    readonly description?: string;
    readonly parameters: readonly InterfaceField[];
    readonly effects: readonly string[];
    readonly requirements: readonly string[];
    readonly work: {
      readonly rowsReturned: boolean;
      readonly changesSinceRead: boolean;
      readonly relationsScanned: readonly number[];
      readonly referenceHops: number;
      readonly otherSpaces: number;
      readonly firstResultRoundTrips: number;
    };
  }
  & ({
    readonly kind: "verb";
    readonly event: StructuralType;
    readonly result: StructuralType | {
      readonly kind: "opened";
      readonly element: StructuralType;
    };
    /** Whether invocation requires evidence from the person. */
    readonly needsPerson: boolean;
    readonly callable: typeof calls[number];
  } | {
    readonly kind: "view" | "query" | "output" | "title";
    readonly rows: StructuralType;
  });

/** A declaration that delivers rows. */
export type ReadableExport = Exclude<InterfaceExport, { kind: "verb" }>;

/** The interface at a specific executable hash. */
export interface Described extends Session {
  readonly kind: "described";
  readonly spaceKey?: Bytes;
  readonly existence?: ObservationLabel;
  readonly seq: bigint;
  readonly requestId: number;
  readonly lineage: string;
  readonly planHash: string;
  /** The server supplies this plan and enforces rules of its own for it. */
  readonly system?: true;
  readonly exports: readonly InterfaceExport[];
  /** Provider upgrades can change this interface without changing planHash. */
  readonly delegated?: true;
  /** The ordered keys used by the exported query expressions. */
  readonly indexes?: readonly {
    readonly relation: number;
    readonly index: number;
    readonly query: number;
    readonly expression: string;
    readonly keys: readonly string[];
  }[];
}

function unique<T>(
  items: readonly T[],
  key: (value: T) => number | string,
): readonly T[] {
  if (new Set(items.map(key)).size !== items.length) {
    throw new TypeError("Duplicate interface identifier");
  }
  return items;
}

function scans(ids: readonly number[]): readonly number[] {
  if (ids.some((id, i) => i > 0 && ids[i - 1]! >= id)) {
    throw new TypeError("Invalid relation order");
  }
  return ids;
}

function readFields(r: FrameReader, depth: number): readonly InterfaceField[] {
  return unique(
    r.list(() => ({
      id: r.u32(),
      name: r.text(),
      optional: r.bool(),
      label: r.text(),
      type: readType(r, depth),
    })),
    (f) => f.id,
  );
}

/** Only a verb result may request navigation. */
function readResult(r: FrameReader) {
  const tag = r.u8();
  if (tag !== 7) return readType(r, 0, tag);
  const element = readType(r, 1);
  // The handler can also end without a reference.
  const target = element.kind === "optional" ? element.element : element;
  if (target.kind !== "reference" && target.kind !== "instance") {
    throw new TypeError("Invalid opened result");
  }
  return { kind: "opened", element } as const;
}

function readType(r: FrameReader, depth = 0, tag?: number): StructuralType {
  if (depth >= 32) throw new RangeError("Type exceeds depth limit");
  switch (tag ?? r.u8()) {
    case 0:
      return { kind: "scalar", name: r.text() };
    case 1:
      return { kind: "record", fields: readFields(r, depth + 1) };
    case 2:
      return { kind: "union", fields: readFields(r, depth + 1) };
    case 3:
      return { kind: "array", element: readType(r, depth + 1) };
    case 4:
      return { kind: "reference", rowType: r.u32() };
    case 6:
      return { kind: "instance", interfaceId: r.u32() };
    case 5:
      return { kind: "optional", element: readType(r, depth + 1) };
    default:
      throw new TypeError("Invalid structural type");
  }
}

function writeFields(
  w: FrameWriter,
  fields: readonly InterfaceField[],
  depth: number,
): void {
  w.list(unique(fields, (f) => f.id), (f) => {
    w.u32(f.id);
    w.text(f.name);
    w.bool(f.optional);
    w.text(f.label);
    writeType(w, f.type, depth);
  });
}

function writeType(w: FrameWriter, t: StructuralType, depth = 0): void {
  if (depth >= 32) throw new RangeError("Type exceeds depth limit");
  switch (t.kind) {
    case "scalar":
      w.u8(0);
      return w.text(t.name);
    case "record":
    case "union":
      w.u8(t.kind === "record" ? 1 : 2);
      return writeFields(w, t.fields, depth + 1);
    case "array":
    case "optional":
      w.u8(t.kind === "array" ? 3 : 5);
      return writeType(w, t.element, depth + 1);
    case "instance":
      w.u8(6);
      return w.u32(t.interfaceId);
    case "reference":
      w.u8(4);
      return w.u32(t.rowType);
    default:
      throw new TypeError("Invalid structural type");
  }
}

function readExport(r: FrameReader, evidence?: FrameReader): InterfaceExport {
  const id = r.u32(), name = r.text(), kind = kinds[r.u8()];
  if (!kind) throw new TypeError("Invalid export kind");
  const description = r.bool() ? { description: r.text() } : {};
  const parameters = readFields(r, 0);
  const types = kind === "verb"
    ? {
      kind,
      event: readType(r),
      result: readResult(r),
      needsPerson: evidence?.bool() ?? false,
      callable: calls[r.u8()],
    } as const
    : { kind, rows: readType(r) } as const;
  const effects = r.list(() => r.text()), requirements = r.list(() => r.text());
  const work = {
    rowsReturned: r.bool(),
    changesSinceRead: r.bool(),
    relationsScanned: scans(r.list(() => r.u32())),
    referenceHops: r.u32(),
    otherSpaces: r.u32(),
    firstResultRoundTrips: r.u32(),
  };
  const common = {
    id,
    name,
    ...description,
    parameters,
    effects,
    requirements,
    work,
  };
  if (types.kind !== "verb") return { ...common, ...types };
  if (!types.callable) throw new TypeError("Invalid callability");
  return { ...common, ...types, callable: types.callable };
}

function writeExport(body: FrameWriter, e: InterfaceExport): void {
  body.u32(e.id);
  body.text(e.name);
  body.u8(kinds.indexOf(e.kind));
  body.bool(e.description !== undefined);
  if (e.description !== undefined) body.text(e.description);
  writeFields(body, e.parameters, 0);
  if (e.kind === "verb") {
    writeType(body, e.event);
    if (e.result.kind === "opened") {
      body.u8(7);
      writeType(body, e.result.element, 1);
    } else writeType(body, e.result);
    body.u8(calls.indexOf(e.callable));
  } else writeType(body, e.rows);
  for (const items of [e.effects, e.requirements]) {
    body.list(items, (item) => body.text(item));
  }
  body.bool(e.work.rowsReturned);
  body.bool(e.work.changesSinceRead);
  body.list(scans(e.work.relationsScanned), (id) => body.u32(id));
  body.u32(e.work.referenceHops);
  body.u32(e.work.otherSpaces);
  body.u32(e.work.firstResultRoundTrips);
}

function exportKey(e: InterfaceExport): string {
  return (e.origin?.instance ?? "") + "." + e.kind + "." + e.id;
}

/** Encodes the interface without compiler or execution data. */
export function encodeDescription(m: Describe | Described): Bytes {
  const w = new FrameWriter();
  const id = new FrameWriter("payload");
  if (!m.requestId) throw new RangeError("Missing request identifier");
  id.u32(m.requestId);
  const fields: [number, Bytes][] = [[1, id.finish()]];
  const hash = (tag: number, value: string) => {
    const item = new FrameWriter("payload");
    writeHash(item, value);
    fields.push([tag, item.finish()]);
  };
  if (m.kind === "describe") {
    w.messageKind(22);
    hash(2, m.space);
    hash(3, m.instance);
    if (m.branch !== undefined) fields.push(branchField(m.branch));
  } else {
    w.messageKind(23);
    if (!m.seq) throw new RangeError("Missing sequence number");
    w.u64(m.seq);
    hash(2, m.lineage);
    hash(3, m.planHash);
    const body = new FrameWriter("payload");
    const local = unique(m.exports, exportKey).filter((e) => !e.origin);
    body.list(local, (e) => writeExport(body, e));
    fields.push([4, body.finish()]);
    if (m.existence) fields.push([5, writeObservation(m.existence)]);
    const verbs = local.filter((e) => e.kind === "verb");
    if (verbs.length) {
      fields.push([
        6,
        Uint8Array.from(verbs, (v) => Number(v.needsPerson)),
      ]);
    }
    if (m.indexes?.length) {
      const reads = new FrameWriter("payload");
      reads.list(m.indexes, (read) => {
        reads.u32(read.relation);
        reads.u32(read.index);
        reads.u32(read.query);
        reads.text(read.expression);
        reads.list(read.keys, (key) => reads.text(key));
      });
      fields.push([7, reads.finish()]);
    }
    if (m.delegated || local.length !== m.exports.length) {
      if (m.exports.length > 65536) throw new RangeError("Too many exports");
      const inherited = new FrameWriter("payload");
      inherited.list(
        unique(m.exports, (e) => e.name).filter((e) => e.origin),
        (e) => {
          writeHash(inherited, e.origin!.instance);
          writeHash(inherited, e.origin!.lineage);
          writeHash(inherited, e.origin!.planHash);
          inherited.bool(e.kind === "verb" && e.needsPerson);
          writeExport(inherited, e);
        },
      );
      fields.push([8, inherited.finish()]);
    }
    if (m.system) fields.push([9, new Uint8Array()]);
    if (m.spaceKey) fields.push([16, m.spaceKey]);
  }
  return w.finishMessage(fields, m.session);
}

/** Checks all required fields and skips unknown tagged extensions. */
export function decodeDescription(bytes: Bytes): Describe | Described {
  const { kind, body } = readEnvelope(bytes);
  if (kind !== 22 && kind !== 23) {
    throw new TypeError("Expected interface message");
  }
  const r = new FrameReader(body, "payload");
  const seq = kind === 23 ? r.u64() : undefined;
  const fields = new Map<number, Bytes>();
  let branch: bigint | undefined;
  const route = r.endMessage((tag, b) => {
    if (kind === 22 && tag === 6) branch = readBranch(b, branch);
    if (kind === 23 && tag === 16) {
      if (b.length !== PUBLIC_KEY_LENGTH) {
        throw new TypeError("Invalid space key");
      }
    } else if (tag < 1 || tag > (kind === 23 ? 9 : 3)) return;
    if (fields.has(tag)) throw new TypeError("Duplicate interface field");
    fields.set(tag, b);
  });
  const id = fields.get(1), a = fields.get(2), b = fields.get(3);
  if (id?.length !== 4 || a?.length !== 32 || b?.length !== 32) {
    throw new TypeError("Invalid interface field");
  }
  const requestId = new FrameReader(id, "payload").u32();
  if (!requestId || seq === 0n) {
    throw new RangeError("Invalid interface number");
  }
  if (seq === undefined) {
    return {
      ...route,
      kind: "describe",
      ...(branch !== undefined && { branch }),
      requestId,
      space: a.toHex(),
      instance: b.toHex(),
    };
  }
  const payload = fields.get(4);
  if (!payload) throw new TypeError("Missing exports");
  const entries = new FrameReader(payload, "payload");
  const flags = fields.get(6);
  const evidence = flags && new FrameReader(flags, "payload");
  const exports = entries.list(() => readExport(entries, evidence));
  const inherited = fields.get(8);
  if (inherited) {
    const r = new FrameReader(inherited, "payload");
    const items = r.list(() => {
      const origin = {
        instance: r.bytes(32).toHex(),
        lineage: r.bytes(32).toHex(),
        planHash: r.bytes(32).toHex(),
      };
      const needsPerson = r.bool();
      const e = readExport(r);
      if (e.kind === "verb") return { ...e, origin, needsPerson };
      if (needsPerson) throw new TypeError("Unexpected evidence requirement");
      return { ...e, origin };
    }, 65536 - exports.length);
    r.end();
    for (const item of items) exports.push(item);
    unique(exports, (e) => e.name);
  }
  unique(exports, exportKey);
  if (fields.get(9)?.length) throw new TypeError("Invalid system mark");
  const declarations = fields.get(7);
  const reads = declarations && new FrameReader(declarations, "payload");
  const indexes = reads?.list(() => ({
    relation: reads.u32(),
    index: reads.u32(),
    query: reads.u32(),
    expression: reads.text(),
    keys: reads.list(() => reads.text()),
  }));
  reads?.end();
  evidence?.end();
  entries.end();
  return {
    ...route,
    kind: "described",
    ...(fields.has(16) && { spaceKey: fields.get(16) }),
    ...(fields.has(5) && { existence: readObservation(fields.get(5)!) }),
    requestId,
    seq,
    lineage: a.toHex(),
    planHash: b.toHex(),
    ...(fields.has(9) && { system: true as const }),
    ...(indexes && { indexes }),
    ...(inherited && { delegated: true as const }),
    exports,
  };
}

/** Tagged address resolution requests and replies (ADDR-14). */

import { parseAddressStrict } from "../address/mod.ts";
import { PUBLIC_KEY_LENGTH } from "@commonfabric/identity/cose";
import {
  type Bytes,
  FrameReader,
  FrameWriter,
  readEnvelope,
  type Session,
} from "./binary.ts";
import type { Described } from "./describe.ts";
import { branchField, readBranch, writeHash } from "./source.ts";

/** A canonical designation at the session's deployment. */
export interface Resolve extends Session {
  readonly kind: "resolve";
  readonly coordinates?: boolean;
  readonly branch?: bigint;
  readonly requestId: number;
  readonly address: string;
}

const exports = ["view", "query", "verb", "output", "title"] as const;

/** Permanent identities returned for the selected designation. */
export type Designation =
  | { readonly kind: "space" }
  | {
    readonly kind: "instance";
    readonly lineage: string;
    readonly plan: string;
  }
  | {
    readonly kind: "export";
    readonly export: number;
    readonly what: typeof exports[number];
  }
  | { readonly kind: "row"; readonly instance?: string }
  | { readonly kind: "field"; readonly path: readonly number[] };

/** Selects the UI only when the address designates that interface. */
export function interfaceExport(
  designation: Designation,
  description: Described,
  target = "web",
) {
  if (designation.kind === "export") {
    return description.exports.find((e) =>
      !e.origin && designation.export === e.id && designation.what === e.kind &&
      (e.name === "[UI]" && e.kind !== "verb" ||
        e.kind === "view" && e.name.startsWith("[UI."))
    );
  }
  if (
    designation.kind !== "instance" &&
    !(designation.kind === "row" && designation.instance)
  ) return;
  const named = description.exports.find((e) =>
    e.name === `[UI.${target}]` && e.kind === "view"
  );
  if (named || target !== "web") return named;
  return description.exports.find((e) =>
    e.name === "[UI]" && e.kind !== "verb"
  );
}

/** One sequenced response, correlated by the client's request number. */
export interface ResolvedMessage extends Session {
  readonly kind: "resolved";
  readonly spaceKey?: Bytes;
  readonly reservedPlan?: string;
  readonly seq: bigint;
  readonly requestId: number;
  readonly result:
    | { readonly kind: "notFound" }
    | { readonly kind: "unavailable"; readonly retryAfterMs: number }
    | {
      readonly kind: "found";
      readonly target: Designation;
      readonly space: string;
      readonly entity: string;
      readonly canonical: string;
    };
}

function address(bytes: Bytes): string {
  const text = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true })
    .decode(bytes);
  parseAddressStrict(text);
  return text;
}

function writeAddress(text: string): Bytes {
  parseAddressStrict(text);
  return new TextEncoder().encode(text);
}

function readTarget(r: FrameReader): Designation {
  switch (r.u8()) {
    case 0:
      return { kind: "space" };
    case 1:
      return {
        kind: "instance",
        lineage: r.bytes(32).toHex(),
        plan: r.bytes(32).toHex(),
      };
    case 2: {
      const id = r.u32();
      const what = exports[r.u8()];
      if (!what) throw new TypeError("Invalid export kind");
      return { kind: "export", export: id, what };
    }
    case 5:
      return { kind: "row", instance: r.bytes(32).toHex() };
    case 3:
      return { kind: "row" };
    case 4: {
      const path = r.list(() => r.u32(), 1024);
      if (!path.length) throw new TypeError("Empty field path");
      return { kind: "field", path };
    }
    default:
      throw new TypeError("Invalid designation");
  }
}

function writeTarget(w: FrameWriter, target: Designation): void {
  switch (target.kind) {
    case "space":
      return w.u8(0);
    case "instance":
      w.u8(1);
      writeHash(w, target.lineage);
      return writeHash(w, target.plan);
    case "export":
      w.u8(2);
      w.u32(target.export);
      return w.u8(exports.indexOf(target.what));
    case "row":
      if (target.instance) {
        w.u8(5);
        return writeHash(w, target.instance);
      }
      return w.u8(3);
    case "field":
      if (!target.path.length || target.path.length > 1024) {
        throw new RangeError("Invalid field path");
      }
      w.u8(4);
      return w.list(target.path, (id) => w.u32(id));
    default:
      throw new TypeError("Invalid designation");
  }
}

/** Writes the two required fields after the server's delivery prefix. */
export function encodeResolution(message: Resolve | ResolvedMessage): Bytes {
  const w = new FrameWriter();
  const request = new FrameWriter("payload");
  if (!message.requestId) throw new RangeError("Missing request number");
  request.u32(message.requestId);
  const body = new FrameWriter("payload");
  if (message.kind === "resolve") {
    w.messageKind(20);
    body.bytes(writeAddress(message.address));
  } else {
    w.messageKind(21);
    if (!message.seq) throw new RangeError("Missing sequence number");
    w.u64(message.seq);
    const result = message.result;
    switch (result.kind) {
      case "notFound":
        body.u8(0);
        break;
      case "unavailable":
        body.u8(1);
        body.u32(result.retryAfterMs);
        break;
      case "found":
        body.u8(2);
        writeHash(body, result.space);
        writeHash(body, result.entity);
        writeTarget(body, result.target);
        body.bytes(writeAddress(result.canonical));
        break;
      default:
        throw new TypeError("Invalid resolution");
    }
  }
  const fields: [number, Bytes][] = [[1, request.finish()], [2, body.finish()]];
  if (message.kind === "resolve" && message.branch !== undefined) {
    fields.push(branchField(message.branch));
  }
  if (message.kind === "resolve") {
    if (message.coordinates) fields.push([3, Uint8Array.of(1)]);
  } else {
    if (message.spaceKey) fields.push([16, message.spaceKey]);
    if (message.reservedPlan) {
      fields.push([17, Uint8Array.fromHex(message.reservedPlan)]);
    }
  }
  return w.finishMessage(fields, message.session);
}

/** Reads known fields once each and skips bounded extensions in any order. */
function readResolution(
  r: FrameReader,
  tag: 20 | 21,
): Resolve | ResolvedMessage {
  const seq = tag === 21 ? r.u64() : undefined;
  const fields = new Map<number, Bytes>();
  let branch: bigint | undefined;
  const route = r.endMessage((key, value) => {
    if (tag === 20 && key === 6) branch = readBranch(value, branch);
    if (
      key !== 1 && key !== 2 &&
      !(tag === 20 ? key === 3 : key === 16 || key === 17)
    ) return;
    if (fields.has(key)) throw new TypeError("Duplicate resolution field");
    fields.set(key, value);
  });
  const request = fields.get(1);
  const payload = fields.get(2);
  if (request?.length !== 4 || !payload) {
    throw new TypeError("Missing resolution field");
  }
  const requestId = new FrameReader(request, "payload").u32();
  if (!requestId || seq === 0n) {
    throw new RangeError("Invalid resolution number");
  }
  if (seq === undefined) {
    return {
      ...route,
      kind: "resolve",
      ...(branch !== undefined && { branch }),
      requestId,
      address: address(payload),
      ...(fields.get(3)?.toHex() === "01" && { coordinates: true }),
    };
  }
  const body = new FrameReader(payload, "payload");
  let result: ResolvedMessage["result"];
  switch (body.u8()) {
    case 0:
      result = { kind: "notFound" };
      break;
    case 1:
      result = { kind: "unavailable", retryAfterMs: body.u32() };
      break;
    case 2:
      result = {
        kind: "found",
        space: body.bytes(32).toHex(),
        entity: body.bytes(32).toHex(),
        target: readTarget(body),
        canonical: address(body.rest()),
      };
      break;
    default:
      throw new TypeError("Invalid resolution");
  }
  body.end();
  const spaceKey = fields.get(16);
  const plan = fields.get(17);
  if (
    spaceKey && spaceKey.length !== PUBLIC_KEY_LENGTH ||
    plan && plan.length !== 32
  ) {
    throw new TypeError("Invalid signing coordinates");
  }
  return {
    ...route,
    kind: "resolved",
    seq,
    requestId,
    result,
    ...(spaceKey && { spaceKey }),
    ...(plan && { reservedPlan: plan.toHex() }),
  };
}

/** Decodes one complete resolution request or reply. */
export function decodeResolution(bytes: Bytes): Resolve | ResolvedMessage {
  const { kind, body } = readEnvelope(bytes);
  if (kind !== 20 && kind !== 21) {
    throw new TypeError("Expected resolution message");
  }
  return readResolution(new FrameReader(body, "payload"), kind);
}

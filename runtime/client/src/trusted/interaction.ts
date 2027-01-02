/** Session-bound interaction frames and canonical signature transcripts. */

import { hmac } from "@noble/hashes/hmac.js";
import { sha256 } from "@noble/hashes/sha2.js";

import {
  didFromDigest,
  didFromPublicKey,
  type SessionKey,
  type Signs,
  signWith,
  verifyCose,
} from "../identity/mod.ts";
import {
  PUBLIC_KEY_LENGTH,
  SIGNATURE_LENGTH,
} from "@commonfabric/identity/cose";
import {
  type Bytes,
  FrameReader,
  FrameWriter,
  readEnvelope,
} from "../protocol/binary.ts";
import { inviteReview, spaceVerbs } from "../protocol/space.ts";
import { statementTag } from "../protocol/codec.ts";
import {
  editorOccurrence,
  type PatternStep,
  writePatternPath,
} from "../protocol/collaborative.ts";
import {
  lockModes,
  writeAdministration,
  writeBundle,
} from "../protocol/source.ts";
import type {
  EventMessage,
  OutcomeQuery,
  SavePattern,
} from "../protocol/messages.ts";
import type { ResultValue } from "../protocol/outcome.ts";
import {
  type DeliveredMount,
  type MountAddress,
  projectionEdits,
  type readWindows,
} from "../protocol/rows.ts";
import { type CoreSupport, decodeControl } from "../protocol/session.ts";

function check(ok: boolean): asserts ok {
  if (!ok) throw new TypeError("Invalid interaction");
}
function fixed(bytes: Bytes, n = 32) {
  check(bytes.length === n);
  return bytes;
}
function cat(...parts: Uint8Array[]) {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let i = 0;
  for (const p of parts) {
    out.set(p, i);
    i += p.length;
  }
  return out;
}
const text = new TextEncoder();
function hash(...parts: Uint8Array[]) {
  return new Uint8Array(sha256(cat(...parts)));
}
function payload(write: (w: FrameWriter) => void) {
  const w = new FrameWriter("payload");
  write(w);
  return w.finish();
}
/** Encodes the same ordered identifier list used by an event. */
function dependencyBytes(ids: readonly string[]) {
  if (!ids.length) return new Uint8Array();
  check(new Set(ids).size === ids.length);
  return payload((w) => w.list([...ids], (id) => w.identifier(id)));
}

function short(w: FrameWriter, n: number) {
  check(Number.isInteger(n) && n >= 0 && n <= 65535);
  w.u8(n & 255);
  w.u8(n >>> 8);
}
function readShort(r: FrameReader) {
  return r.u8() + 256 * r.u8();
}
function be64(n: bigint) {
  return payload((w) => w.u64(n)).reverse();
}
function be32(n: number) {
  return payload((w) => w.u32(n)).reverse();
}
function option(w: FrameWriter, v: Bytes | undefined, n = 16) {
  w.bool(v !== undefined);
  if (v) w.bytes(fixed(v, n));
}
function opt(r: FrameReader, n = 16) {
  return r.bool() ? r.bytes(n) : undefined;
}
function same(a: Bytes, b: Bytes) {
  return a.length === b.length &&
    a.reduce((d, v, i) => d | (v ^ b[i]), 0) === 0;
}

export function spaceDigest(spaceId: Bytes) {
  return hash(text.encode("cf-space-id-v2\0"), spaceId);
}
export function sessionAnchor(
  serverDid: string,
  challenge: Bytes,
  client: Bytes,
  key: Bytes,
) {
  return hash(
    text.encode("cf-session-v2\0"),
    text.encode(serverDid),
    fixed(challenge, 16),
    fixed(client, 16),
    fixed(key, PUBLIC_KEY_LENGTH),
  );
}

export interface Session {
  /** Whether the welcome offers explicit membership acts. */
  signedActs?: boolean;

  sessionSlot: number;
  sessionAnchor: Bytes;
  welcome?: {
    microMacKey: Bytes;
    sealAgeMs: number;
    maxUnsealedFrames: number;
    maxUnsealedBytes: number;
    sealDeadlineMs: number;
    renderValidityMs: bigint;
  };
}

export function decodeSession(bytes: Bytes): Session {
  const control = decodeControl(bytes);
  check(control.kind === "open" || control.kind === "welcome");
  let extension: Bytes | undefined;
  new FrameReader(readEnvelope(bytes).body, "payload").endMessage((tag, v) => {
    if (tag === 14) {
      check(extension === undefined);
      extension = v;
    }
  });
  if (!extension) throw new TypeError("Missing session binding");
  const r = new FrameReader(extension, "payload");
  const session: Session = {
    sessionSlot: readShort(r),
    sessionAnchor: r.bytes(32),
  };
  if (control.kind === "welcome") {
    const l = {
      microMacKey: r.bytes(32),
      sealAgeMs: r.u32(),
      maxUnsealedFrames: r.u32(),
      maxUnsealedBytes: r.u32(),
      sealDeadlineMs: r.u32(),
      renderValidityMs: r.u64(),
    };
    check(
      l.sealAgeMs > 0 && l.maxUnsealedFrames > 0 &&
        l.maxUnsealedFrames <= 65535 && l.maxUnsealedBytes > 0 &&
        l.sealDeadlineMs >= l.sealAgeMs,
    );
    session.welcome = l;
  }
  r.end();
  return session;
}

export function attachSession(control: Bytes, session: Session) {
  const { kind, body } = readEnvelope(control);
  check(kind === (session.welcome ? 15 : 14));
  const decoded = decodeControl(control);
  if (decoded.kind === "welcome" && decoded.interaction) {
    const bound = decodeSession(control);
    check(
      same(bound.sessionAnchor, session.sessionAnchor) &&
        bound.sessionSlot === session.sessionSlot,
    );
    return control;
  }
  const r = new FrameReader(body, "payload");
  const w = new FrameWriter();
  w.u8(kind);
  w.blob(payload((fields) => {
    fields.u32(r.u32() + 1);
    fields.bytes(r.rest());
    fields.u8(14);
    fields.blob(payload((v) => {
      short(v, session.sessionSlot);
      v.bytes(fixed(session.sessionAnchor));
      const l = session.welcome;
      if (l) {
        v.bytes(fixed(l.microMacKey));
        v.u32(l.sealAgeMs);
        v.u32(l.maxUnsealedFrames);
        v.u32(l.maxUnsealedBytes);
        v.u32(l.sealDeadlineMs);
        v.u64(l.renderValidityMs);
      }
    }));
  }));
  const f = w.finish();
  decodeSession(f);
  return f;
}

export interface Binding {
  name: Bytes;
  value: Bytes;
  label: Bytes;
  provenance: Bytes;
  threshold: Bytes;
}
function digest(bindings: readonly Binding[], labeled: boolean) {
  const sorted = bindings.map((b) => ({ key: b.name.toHex(), b })).sort((
    a,
    b,
  ) => a.key < b.key ? -1 : a.key > b.key ? 1 : 0);
  check(new Set(sorted.map((x) => x.key)).size === sorted.length);
  return hash(payload((w) =>
    w.list(sorted, ({ b }) => {
      w.blob(b.name);
      w.blob(b.value);
      if (labeled) {
        w.blob(b.label);
        w.blob(b.provenance);
        w.blob(b.threshold);
      }
    })
  ));
}
export function snapshotDigest(bindings: readonly Binding[]) {
  return digest(bindings, true);
}
export function disclosesDigest(bindings: readonly Binding[]) {
  return digest(bindings, false);
}

export interface Target {
  instance: Bytes;
  handler: number;
  owningRow?: Bytes;
}
function target(t: Target, exported = false) {
  return payload((w) => {
    w.bytes(fixed(t.instance));
    w.u32(t.handler);
    if (exported) {
      w.u8(t.owningRow ? 3 : 2);
      if (t.owningRow) w.bytes(fixed(t.owningRow));
    } else option(w, t.owningRow, 32);
  });
}
function readTarget(r: FrameReader): Target {
  return { instance: r.bytes(32), handler: r.u32(), owningRow: opt(r, 32) };
}
interface Burst {
  burstId: Bytes;
  afterBurstId?: Bytes;
  createdAtMs: bigint;
  planHash: Bytes;
}
export interface Opening extends Burst {
  spaceDigest: Bytes;
  target: Target;
}
export interface Micro {
  sessionSlot: number;
  burstSlot: number;
  burstSeq: number;
  opening?: Opening;
  stepBytes: Bytes;
  mac: Bytes;
}
export function initialHead(anchor: Bytes, o: Opening) {
  return hash(
    text.encode("cf-burst-init-v2\0"),
    fixed(anchor),
    fixed(o.spaceDigest),
    fixed(o.planHash),
    fixed(o.burstId, 16),
    payload((w) => option(w, o.afterBurstId)),
    be64(o.createdAtMs),
    target(o.target),
  );
}
export function stepHead(head: Bytes, seq: number, stepBytes: Bytes) {
  return hash(
    text.encode("cf-step-v2\0"),
    fixed(head),
    be32(seq),
    hash(stepBytes),
  );
}

function writeIds(w: FrameWriter, b: Burst) {
  check(!b.afterBurstId || !same(b.burstId, b.afterBurstId));
  w.bytes(fixed(b.burstId, 16));
  option(w, b.afterBurstId);
}
export function encodeMicro(m: Micro) {
  const w = new FrameWriter();
  w.u8(39);
  w.blob(payload((body) => {
    short(body, m.sessionSlot);
    short(body, m.burstSlot);
    short(body, m.burstSeq);
    check(m.burstSeq > 0 && (m.burstSeq === 1) === (m.opening !== undefined));
    const o = m.opening;
    if (o) {
      body.bytes(fixed(o.spaceDigest));
      body.bytes(fixed(o.planHash));
      body.bytes(target(o.target));
      writeIds(body, o);
      body.u64(o.createdAtMs);
    }
    const n = m.stepBytes.length;
    check(n > 0 && n <= 0xffffff);
    short(body, n & 65535);
    body.u8(n >>> 16);
    body.bytes(m.stepBytes);
    body.bytes(fixed(m.mac, 16));
    body.u8(0);
  }));
  return w.finish();
}
function mac(key: Bytes, bytes: Bytes) {
  return new Uint8Array(hmac(sha256, fixed(key), bytes).subarray(0, 16));
}
export function authenticate(m: Omit<Micro, "mac">, key: Bytes): Micro {
  return {
    ...m,
    mac: mac(key, encodeMicro({ ...m, mac: new Uint8Array(16) })),
  };
}
export function decodeMicro(bytes: Bytes, slot: number, key: Bytes): Micro {
  const { kind, body } = readEnvelope(bytes);
  check(kind === 39);
  const r = new FrameReader(body, "payload");
  const sessionSlot = readShort(r),
    burstSlot = readShort(r),
    burstSeq = readShort(r);
  check(slot === sessionSlot && burstSeq !== 0);
  const opening = burstSeq === 1
    ? {
      spaceDigest: r.bytes(32),
      planHash: r.bytes(32),
      target: readTarget(r),
      burstId: r.bytes(16),
      afterBurstId: opt(r),
      createdAtMs: r.u64(),
    }
    : undefined;
  if (opening?.afterBurstId) {
    check(!same(opening.burstId, opening.afterBurstId));
  }
  const stepBytes = r.bytes(readShort(r) + 65536 * r.u8());
  check(stepBytes.length > 0);
  const tag = r.bytes(16);
  for (let i = r.u8(); i > 0; i--) {
    check(![6, 13].includes(r.u8()));
    r.blob();
  }
  r.end();
  const offset = tag.byteOffset - bytes.byteOffset;
  check(same(tag, mac(key, bytes.slice().fill(0, offset, offset + 16))));
  return { sessionSlot, burstSlot, burstSeq, opening, stepBytes, mac: tag };
}

export interface LiveBurst extends Burst {
  kind: "live";
  burstSlot: number;
  toSeq: number;
  chainHead: Bytes;
}
export interface ReplayBurst extends Burst {
  sentGeneration?: bigint;
  kind: "replay";
  target: Target;
  coalescedArgument: Bytes;
}

/** Canonical terms drawn by a trusted control, including the destination. */
export interface Act {
  space: Bytes;
  verb: number;
  terms: Bytes;
}

function writeAct(w: FrameWriter, act: Act) {
  w.bytes(fixed(act.space));
  w.u32(act.verb);
  w.blob(act.terms);
}

function readAct(r: FrameReader): Act {
  return { space: r.bytes(32), verb: r.u32(), terms: r.blob() };
}

function readActs(r: FrameReader): Act[] {
  const count = r.u32();
  check(count > 0 && count <= 65536);
  return Array.from({ length: count }, () => readAct(r));
}

export interface Review {
  kind: "review";
  templateHash: Bytes;
  actionNode: number;
  path: Bytes;
  instanceHandle: Bytes;
  rowHandle: Bytes;
  renderedPositions: Bytes;
  renderSeq: bigint;
  snapshotDigest: Bytes;
  disclosesDigest: Bytes;
  inputsDigest: Bytes;
  acts: Act[];
}
interface Common {
  requestId: number;
  sessionSlot: number;
}
interface Stamp extends Common {
  spaceId: Bytes;
  branch?: bigint;
  clientEventId: Bytes;
  eventSeq: bigint;
  createdAtMs: bigint;
}
export interface Event extends Stamp {
  kind: "event";
  target: Target;
  planHash: Bytes;
  afterBurstId?: Bytes;
  sealedBurst?: LiveBurst | ReplayBurst;
  arguments: Bytes;
  dependencies: Bytes;
  sessionScopeValues: Bytes;
  authority:
    | Review
    | { kind: "ordinary" }
    | { kind: "export" }
    | { kind: "spaceConfirmation"; surface: number }
    | { kind: "space"; surface: number; untilMs: bigint; act: Act }
    | { kind: "guest"; taint: Bytes };
  /** What the core states with the event. The signature covers it. */
  statement?: Bytes;
}
export interface Save extends Stamp {
  kind: "save";
  bundle: Bytes;
  compileOptions: Bytes;
  expectedPlanHash?: Bytes;
  condition: Bytes;
}
export interface Seal extends Common {
  kind: "seal";
  spaceDigest: Bytes;
  burst: LiveBurst;
  sealedAtMs: bigint;
}
export type Interaction = Seal | Event | Save;
export type Signed = Interaction & { signature: Bytes };

export function recover(
  common: Common & { spaceId: Bytes },
  b: ReplayBurst,
  eventSeq: bigint,
): Event {
  return {
    ...common,
    sealedBurst: undefined,
    kind: "event",
    eventSeq,
    clientEventId: b.burstId,
    createdAtMs: b.createdAtMs,
    target: b.target,
    planHash: b.planHash,
    afterBurstId: b.afterBurstId,
    arguments: b.coalescedArgument,
    dependencies: new Uint8Array(),
    sessionScopeValues: new Uint8Array(),
    authority: { kind: "ordinary" },
  };
}
function writeLive(w: FrameWriter, b: LiveBurst) {
  check(b.toSeq !== 0);
  short(w, b.burstSlot);
  writeIds(w, b);
  w.bytes(fixed(b.planHash));
  w.u64(b.createdAtMs);
  w.u32(b.toSeq);
  w.bytes(fixed(b.chainHead));
}
function readLive(r: FrameReader): LiveBurst {
  return {
    kind: "live",
    burstSlot: readShort(r),
    burstId: r.bytes(16),
    afterBurstId: opt(r),
    planHash: r.bytes(32),
    createdAtMs: r.u64(),
    toSeq: r.u32(),
    chainHead: r.bytes(32),
  };
}
function ordering(e: Event) {
  return payload((w) => {
    const b = e.sealedBurst;
    check(e.branch === undefined || (!e.afterBurstId && !b));
    if (e.afterBurstId) {
      check(
        !b && e.clientEventId.length === 16 &&
          !same(e.clientEventId, e.afterBurstId),
      );
    }
    option(w, e.afterBurstId);
    if (!b) {
      w.u8(0);
      return;
    }
    check(!same(e.clientEventId, b.burstId));
    if (b.kind === "live") {
      w.u8(1);
      writeLive(w, b);
    } else {
      w.u8(2);
      writeIds(w, b);
      w.bytes(target(b.target));
      w.bytes(fixed(b.planHash));
      w.u64(b.createdAtMs);
      w.blob(b.coalescedArgument);
    }
  });
}
function data(e: Event) {
  return payload((w) => {
    w.blob(e.arguments);
    w.blob(e.dependencies);
    w.blob(e.sessionScopeValues);
  });
}
/** An event without a statement has the signature that every server expects. */
function signedData(e: Event) {
  const { statement } = e;
  return statement ? cat(data(e), payload((w) => w.blob(statement))) : data(e);
}
function review(a: Review, signing: boolean) {
  return payload((w) => {
    w.bytes(fixed(a.templateHash));
    w.u32(a.actionNode);
    for (
      const v of [a.path, a.instanceHandle, a.rowHandle, a.renderedPositions]
    ) w.blob(v);
    if (signing) w.bytes(be64(a.renderSeq));
    else w.u64(a.renderSeq);
    w.bytes(fixed(a.snapshotDigest));
    w.bytes(fixed(a.disclosesDigest));
    w.bytes(fixed(a.inputsDigest));
    if (a.acts.length) {
      check(a.acts.length <= 65536);
      w.u32(a.acts.length);
      for (const act of a.acts) writeAct(w, act);
    }
  });
}
function bundle(s: Save) {
  return payload((w) => {
    w.blob(s.bundle);
    w.blob(s.compileOptions);
  });
}
function condition(s: Save) {
  return payload((w) => {
    option(w, s.expectedPlanHash, 32);
    w.blob(s.condition);
  });
}
function branch(i: Stamp) {
  return payload((w) => {
    w.bool(i.branch !== undefined);
    if (i.branch !== undefined) w.u64(i.branch);
  });
}

function unsigned(i: Interaction) {
  const w = new FrameWriter();
  w.messageKind(i.kind === "seal" ? 40 : i.kind === "event" ? 41 : 42);
  w.u32(i.requestId);
  short(w, i.sessionSlot);
  w.bytes(
    i.kind === "seal"
      ? fixed(i.spaceDigest)
      : fixed(i.spaceId, PUBLIC_KEY_LENGTH),
  );
  if (i.kind === "seal") {
    writeLive(w, i.burst);
    w.u64(i.sealedAtMs);
    return w;
  }
  check(i.clientEventId.length >= 16);
  w.bytes(branch(i));
  w.blob(i.clientEventId);
  w.u64(i.eventSeq);
  w.u64(i.createdAtMs);
  if (i.kind === "save") {
    w.bytes(bundle(i));
    w.bytes(condition(i));
    return w;
  }
  w.bytes(target(i.target));
  w.bytes(fixed(i.planHash));
  w.bytes(ordering(i));
  w.bytes(data(i));
  const a = i.authority;
  switch (a.kind) {
    case "export":
      check(!i.afterBurstId && !i.sealedBurst);
      w.u8(4);
      break;
    case "ordinary":
      w.u8(0);
      break;
    case "review":
      w.u8(a.acts.length ? 5 : 1);
      w.bytes(review(a, false));
      break;
    case "spaceConfirmation":
    case "space":
      check(
        [1, 2, 3].includes(a.surface) && i.branch === undefined &&
          !i.afterBurstId && !i.sealedBurst && !i.target.owningRow &&
          !i.dependencies.length && !i.sessionScopeValues.length &&
          !i.statement,
      );
      w.u8(a.kind === "space" ? 6 : 2);
      w.u8(a.surface);
      if (a.kind === "space") {
        w.u64(a.untilMs);
        writeAct(w, a.act);
      }
      break;
    case "guest":
      w.u8(3);
      w.blob(a.taint);
      break;
  }
  return w;
}
export function encodeSigned(i: Signed) {
  return withSignature(unsigned(i), advisory(i), i.signature);
}

/** The fields of `i` that an older server passes over, copied. */
function advisory(i: Interaction): [number, Bytes][] {
  return i.kind === "event" && i.statement
    ? [[statementTag, i.statement.slice()]]
    : [];
}

/** Ends a message that `unsigned()` wrote with its signature. */
function withSignature(
  message: FrameWriter,
  fields: [number, Bytes][],
  signature: Bytes,
) {
  message.bytes(fixed(signature, SIGNATURE_LENGTH));
  return message.finishMessage(fields);
}

function readAuthority(r: FrameReader): Event["authority"] {
  const tag = r.u8();
  switch (tag) {
    case 0:
      return { kind: "ordinary" };
    case 1:
    case 5:
      return {
        kind: "review",
        templateHash: r.bytes(32),
        actionNode: r.u32(),
        path: r.blob(),
        instanceHandle: r.blob(),
        rowHandle: r.blob(),
        renderedPositions: r.blob(),
        renderSeq: r.u64(),
        snapshotDigest: r.bytes(32),
        disclosesDigest: r.bytes(32),
        inputsDigest: r.bytes(32),
        acts: tag === 5 ? readActs(r) : [],
      };
    case 2:
      return { kind: "spaceConfirmation", surface: r.u8() };
    case 6:
      return {
        kind: "space",
        surface: r.u8(),
        untilMs: r.u64(),
        act: readAct(r),
      };
    case 3:
      return { kind: "guest", taint: r.blob() };
    case 4:
      return { kind: "export" };
    default:
      throw new TypeError("Invalid authority");
  }
}
function readAction(kind: number, r: FrameReader): Interaction {
  const common = {
    requestId: r.u32(),
    sessionSlot: readShort(r),
  };
  if (kind === 40) {
    return {
      ...common,
      spaceDigest: r.bytes(32),
      kind: "seal",
      burst: readLive(r),
      sealedAtMs: r.u64(),
    };
  }
  const stamp = {
    ...common,
    spaceId: r.bytes(PUBLIC_KEY_LENGTH),
    branch: r.bool() ? r.u64() : undefined,
    clientEventId: r.blob(),
    eventSeq: r.u64(),
    createdAtMs: r.u64(),
  };
  if (kind === 42) {
    return {
      ...stamp,
      kind: "save",
      bundle: r.blob(),
      compileOptions: r.blob(),
      expectedPlanHash: opt(r, 32),
      condition: r.blob(),
    };
  }
  check(kind === 41);
  const target = readTarget(r), planHash = r.bytes(32), afterBurstId = opt(r);
  const tag = r.u8();
  check(tag <= 2);
  const sealedBurst: Event["sealedBurst"] = tag === 0
    ? undefined
    : tag === 1
    ? readLive(r)
    : {
      kind: "replay",
      burstId: r.bytes(16),
      afterBurstId: opt(r),
      target: readTarget(r),
      planHash: r.bytes(32),
      createdAtMs: r.u64(),
      coalescedArgument: r.blob(),
    };
  return {
    ...stamp,
    kind: "event",
    target,
    planHash,
    afterBurstId,
    sealedBurst,
    arguments: r.blob(),
    dependencies: r.blob(),
    sessionScopeValues: r.blob(),
    authority: readAuthority(r),
  };
}
export function decodeSigned(bytes: Bytes): Signed {
  const { kind, body } = readEnvelope(bytes);
  const r = new FrameReader(body, "payload");
  const i = readAction(kind, r);
  const signature = r.bytes(SIGNATURE_LENGTH);
  let statement: Bytes | undefined;
  check(
    !r.endMessage((tag, value) => {
      check(tag !== 6);
      if (tag !== statementTag) return;
      check(!statement && value.length > 0);
      statement = value;
    }).session,
  );
  if (i.kind === "event" && statement) i.statement = statement;
  unsigned(i);
  return { ...i, signature };
}

export function signingPayload(
  i: Interaction,
  anchor: Bytes,
  sealTarget?: Target,
) {
  unsigned(i);
  const start = (domain: string) =>
    cat(
      text.encode(domain + "\0"),
      fixed(anchor),
      i.kind === "seal" ? i.spaceDigest : spaceDigest(i.spaceId),
    );
  if (i.kind === "seal") {
    check(sealTarget !== undefined);
    const b = i.burst;
    return cat(
      start("cf-batch-sig-v2"),
      b.planHash,
      target(sealTarget),
      b.burstId,
      payload((w) => option(w, b.afterBurstId)),
      be64(b.createdAtMs),
      be32(b.toSeq),
      b.chainHead,
      be64(i.sealedAtMs),
    );
  }
  const stamp = cat(
    payload((w) => w.blob(i.clientEventId)),
    be64(i.eventSeq),
    be64(i.createdAtMs),
  );
  if (i.kind === "save") {
    return cat(
      start("cf-save-v2"),
      branch(i),
      stamp,
      hash(bundle(i)),
      condition(i),
    );
  }
  const a = i.authority;
  if (a.kind === "spaceConfirmation") {
    return cat(
      start("cf-space-gesture-v2"),
      payload((w) => w.u32(i.target.handler)),
      hash(i.arguments),
      stamp,
      Uint8Array.of(a.surface),
    );
  }
  if (a.kind === "space") {
    return cat(
      start("cf-space-gesture-v3"),
      payload((w) => writeAct(w, a.act)),
      hash(i.arguments),
      stamp,
      Uint8Array.of(a.surface),
      payload((w) => w.u64(a.untilMs)),
    );
  }
  const body = cat(
    branch(i),
    target(i.target, a.kind === "export"),
    i.planHash,
    stamp,
    ordering(i),
    hash(signedData(i)),
  );
  switch (a.kind) {
    case "export":
    case "ordinary":
      return cat(start("cf-event-v2"), body);
    case "guest":
      return cat(
        start("cf-guest-event-v2"),
        body,
        payload((w) => w.blob(a.taint)),
      );
    case "review":
      return cat(start("cf-gesture-v2"), body, review(a, true));
  }
}
export function sign<K extends SessionKey>(
  i: Interaction,
  anchor: Bytes,
  key: K,
  sealTarget?: Target,
): Signs<K, Signed> {
  return signWith(
    key,
    signingPayload(i, anchor, sealTarget),
    (signature): Signed => ({ ...i, signature }),
  );
}

/** Signs `i` for `binding` and returns the message that carries it. */
function signMessage<K extends SessionKey>(
  i: Interaction,
  binding: Session,
  key: K,
): Signs<K, Bytes> {
  // Written before the key answers, so that the message carries the bytes that
  // were signed even where the caller reuses a buffer in the meantime.
  const message = unsigned(i);
  const fields = advisory(i);
  return signWith(
    key,
    signingPayload(i, binding.sessionAnchor),
    (signature) => withSignature(message, fields, signature),
  );
}

export function verify(
  i: Signed,
  session: Session,
  key: Bytes,
  space: { digest: Bytes; instance: Bytes; planHash: Bytes },
  sealTarget?: Target,
) {
  if (
    !same(
      space.digest,
      i.kind === "seal" ? i.spaceDigest : spaceDigest(i.spaceId),
    )
  ) return false;
  if (i.kind === "event") {
    const reserved = same(space.instance, i.target.instance);
    if (
      i.authority.kind === "spaceConfirmation" &&
      (!reserved || !same(space.planHash, i.planHash) ||
        i.target.handler !== spaceVerbs.recover)
    ) return false;
    if (
      i.authority.kind === "space" &&
      (!reserved || !same(space.planHash, i.planHash) ||
        i.spaceId.length !== PUBLIC_KEY_LENGTH ||
        i.authority.act.space.length !== 32 ||
        didFromPublicKey(i.spaceId) !== didFromDigest(i.authority.act.space) ||
        i.authority.act.verb !== i.target.handler ||
        i.authority.untilMs !== i.createdAtMs + 86_400_000n)
    ) return false;
    if (reserved && i.sealedBurst) return false;
  }
  return session.sessionSlot === i.sessionSlot &&
    verifyCose(
        key,
        signingPayload(i, session.sessionAnchor, sealTarget),
        i.signature,
      ) !== undefined;
}

export type Failure =
  & { session?: number; seq: bigint; requestId: number; clientEventId: Bytes }
  & (
    | { reason: "expired-burst"; burstId: Bytes }
    | { reason: "stale-render" }
    /** A reason that this client does not know, without data of its own. */
    | { reason: "unknown" }
    | {
      reason: "budget";
      bound: "batch-pair";
      value: bigint;
    }
  );
export function encodeFailure(f: Failure) {
  const w = new FrameWriter();
  w.messageKind(43);
  check(f.seq > 0n);
  w.u64(f.seq);
  w.u32(f.requestId);
  check(f.clientEventId.length >= 16);
  w.blob(f.clientEventId);
  if (f.reason === "budget") {
    w.u8(3);
    w.u64(f.value);
  } else if (f.reason === "expired-burst") {
    w.u8(1);
    w.bytes(fixed(f.burstId, 16));
  } else w.u8(f.reason === "unknown" ? 255 : 2);
  return w.finishMessage([], f.session);
}
export function decodeFailure(bytes: Bytes): Failure {
  const { kind, body } = readEnvelope(bytes);
  check(kind === 43);
  const r = new FrameReader(body, "payload");
  const f = { seq: r.u64(), requestId: r.u32(), clientEventId: r.blob() };
  check(f.seq > 0n);
  const tag = r.u8();
  check(tag >= 1 && f.clientEventId.length >= 16);
  const result: Failure = tag === 3
    ? { ...f, reason: "budget", bound: "batch-pair", value: r.u64() }
    : tag === 1
    ? { ...f, reason: "expired-burst", burstId: r.bytes(16) }
    : { ...f, reason: tag === 2 ? "stale-render" : "unknown" };
  return { ...result, ...r.endMessage((tag) => check(tag !== 6)) };
}

/** Checks the confirmed session delivery and the current disclosed bindings. */
export function checkDelivery(
  delivery: {
    expected: Review;
    renderedAtMs: bigint;

    /** Until when the action can commit (CLIENT-68). */
    validUntilMs: bigint;

    actsFor: boolean;
  },
  evidence: Review,
  nowMs: bigint,
  current: readonly Binding[],
) {
  if (
    delivery.actsFor || nowMs < delivery.renderedAtMs ||
    !same(review(delivery.expected, true), review(evidence, true))
  ) return "invalid";
  if (nowMs > delivery.validUntilMs) return "stale-render";
  return same(snapshotDigest(current), evidence.snapshotDigest) &&
      same(disclosesDigest(current), evidence.disclosesDigest)
    ? "valid"
    : "invalid";
}

const compactEvidence = "d52-compact";
const signedActs = "signed-acts";

/** Every feature a session of this client can list as understood (CONN-7). */
export const understoodFeatures = [
  "base",
  "presence",
  "release-session",
  "mount-reuse",
  "mount-moves",
  "removed-rows",
  "compact-views",
  "parts",
  "failed-parts",
  "called-values",
  "unanswered-events",
  "list-reason",
  "tab-list-changes",
  "computed-views",
  "computed-links",
  "looked-up-values",
  "computed-files",
  "first-view",
  editorOccurrence,
  "first-drawing",
  "held-plans",
  "d52",
  compactEvidence,
  signedActs,
] as const;

/** A feature a session of this client can list as understood. */
export type Feature = typeof understoodFeatures[number];

/**
 * A live page can subscribe to the instances it shows. A renderer of a
 * single delivery needs their drawings in that delivery, even with a core.
 */
export const pageFeatures = ["base", "presence", "parts"] as const;

/** Features that change what the server sends and that a browser core reads. */
const coreFeatures: readonly Feature[] = [
  "mount-reuse",
  "mount-moves",
  "removed-rows",
  "compact-views",
  "failed-parts",
  "called-values",
  "unanswered-events",
  "list-reason",
  "tab-list-changes",
  "computed-views",
  "computed-links",
  "looked-up-values",
  "computed-files",
];

/**
 * Requires compact reviewed evidence on every signed session (CONN-7). A
 * session with a browser core also understands every feature of the core, so a
 * host that opens its own session leaves none of them out.
 */
export function interactionFeatures(
  understands: readonly Feature[],
  requires: readonly string[] = ["base"],
  core?: CoreSupport,
) {
  const features = core ? [...understands, ...coreFeatures] : understands;
  return {
    understands: [
      ...new Set([
        ...features,
        editorOccurrence,
        "d52",
        compactEvidence,
        signedActs,
      ]),
    ],
    requires: [...new Set([...requires, compactEvidence])],
  };
}

/** Verifies the evidence format and transcript before installing transport keys. */
export function checkedWelcome(
  bytes: Bytes,
  slot: number,
  anchor: Bytes,
  offers: readonly string[] | undefined,
) {
  if (!offers?.includes(compactEvidence)) {
    throw new Error("Missing required feature " + compactEvidence);
  }
  const binding = decodeSession(bytes);
  check(
    binding.welcome !== undefined && binding.sessionSlot === slot &&
      same(anchor, binding.sessionAnchor),
  );
  binding.signedActs = offers.includes(signedActs);
  return binding;
}

/** A literal keeps the tag that the hole's case names resolve. */
interface ConfirmedColumn {
  readonly labels: readonly Bytes[];
  readonly scalar?: string | Bytes | { readonly literal: number };
}

/** Matches `disclosure_text()` in `exec/src/cfc/review.rs`. */
function confirmedScalar(
  value: ResultValue | undefined,
): ConfirmedColumn["scalar"] {
  switch (value?.kind) {
    case "text":
    case "int":
    case "number":
    case "bool":
      return String(value.value);
    case "opaque":
      // A principal carries the DID as an opaque UTF-8 index key.
      // Compare its bytes without a lossy text conversion.
      return value.value.slice();
    case "enum":
      return { literal: value.value };
    case "union":
      return confirmedScalar(value.value);
  }
}

interface ReviewRow {
  label?: Bytes;
  columns: Map<number, ConfirmedColumn>;
}

interface ReviewWindow {
  label?: Bytes;
  rows: Map<string, ReviewRow>;
}

interface ReviewMount extends MountAddress {
  key: string;
  labels: ReviewLabels;
}

function stepKey({ template, row, slot }: PatternStep) {
  return "/" + template + "/" + row + "/" + slot;
}

/** Keeps confirmed labels across incremental edits until focus pins a review. */
export class ReviewLabels {
  readonly #windows = new Map<string, ReviewWindow>();
  #mounts: ReviewMount[] = [];
  #parts = new Map<string, ReviewMount>();

  /** Replaces the mounted windows, including any retained by ordinal. */
  mount(mounts: readonly DeliveredMount[]) {
    const next: ReviewMount[] = [];
    const parts = new Map<string, ReviewMount>();
    let first = 0;
    for (const mount of mounts) {
      let entry;
      if (typeof mount === "number" || "index" in mount) {
        const index = typeof mount === "number" ? mount : mount.index;
        check(index >= first && index < this.#mounts.length);
        first = index + 1;
        const prior = this.#mounts[index];
        entry = typeof mount === "number"
          ? prior
          : { ...prior, parent: mount.parent };
      } else {
        entry = mount;
      }
      const parent = entry.parent === 0 ? "" : next[entry.parent - 1]?.key;
      check(parent !== undefined);
      const key = parent + stepKey(entry.step);
      const labels = "labels" in entry ? entry.labels : new ReviewLabels();
      if ("windows" in entry) labels.#apply(entry.windows);
      const part = {
        parent: entry.parent,
        step: entry.step,
        plan: entry.plan,
        key,
        labels,
      };
      parts.set(key, part);
      next.push(part);
    }
    this.#mounts = next;
    this.#parts = parts;
  }

  /** Applies label-only edits as well as replacements and removals. */
  apply(bytes: Bytes, delta: boolean) {
    if (!delta) this.#windows.clear();
    if (!bytes.length) return;
    this.#apply(projectionEdits(bytes, delta, "review"));
  }

  #apply(windows: ReturnType<typeof readWindows>) {
    for (const { view, template, edits } of windows) {
      const key = view + "/" + template;
      const window: ReviewWindow = this.#windows.get(key) ??
        { rows: new Map() };
      this.#windows.set(key, window);
      for (const edit of edits) {
        if (edit.kind === "existence") window.label = edit.label.slice();
        if (edit.kind === "remove") window.rows.delete(edit.id);
        if (edit.kind !== "update" || edit.support !== undefined) continue;
        const row: ReviewRow = window.rows.get(edit.id) ??
          { columns: new Map() };
        if (edit.label) row.label = edit.label.slice();
        for (const [column, field] of edit.fields) {
          if (field) {
            // A delivery can replace a scalar without changing any of its
            // labels, so keep both.
            row.columns.set(column, {
              labels: field.labels.map((label) => label.slice()),
              scalar: confirmedScalar(field.value),
            });
          } else row.columns.delete(column);
        }
        window.rows.set(edit.id, row);
      }
    }
  }

  /** Copies only the mounted row's disclosed fields into the gesture. */
  bindings(
    target: {
      view: number;
      template: number;
      owningRow?: string;
      path?: readonly PatternStep[];
      columns: ReadonlyMap<string, number>;
      cases?: ReadonlyMap<string, ReadonlyMap<number, string>>;
      disclosed: Record<string, string>;
      planHash: string;
    },
    source: "shown" | "confirmed" = "shown",
  ): Binding[] | undefined {
    if (target.path?.length) {
      const part = this.#parts.get(target.path.map(stepKey).join(""));
      if (!part || part.plan !== target.planHash) return;
      return part.labels.bindings({
        ...target,
        path: [],
        owningRow: target.template === 0 ? undefined : target.owningRow,
      }, source);
    }
    if (!target.columns.size) return [];
    const window = this.#windows.get(target.view + "/" + target.template);
    if (!window?.label) return;
    const id = target.owningRow ??
      (window.rows.size === 1 ? window.rows.keys().next().value : undefined);
    if (!id) return;
    const row = window.rows.get(id);
    if (!row?.label) return;
    const result: Binding[] = [];
    for (const [name, column] of target.columns) {
      const field = row.columns.get(column);
      if (!field) return;
      const shown = target.disclosed[name];
      if (shown === undefined) return;
      const value = text.encode(shown);
      if (source === "confirmed") {
        const { scalar } = field;
        const matches = scalar instanceof Uint8Array
          ? same(scalar, value)
          : (typeof scalar === "object"
            ? target.cases?.get(name)?.get(scalar.literal)
            : scalar) === shown;
        if (!matches) return;
      }
      const records = [window.label, row.label, ...field.labels];
      result.push({
        name: text.encode(name),
        value,
        threshold: Uint8Array.fromHex(target.planHash),
        label: payload((w) => {
          for (const record of records) w.blob(record);
        }),
        provenance: payload((w) => {
          w.u32(target.view);
          w.bytes(Uint8Array.fromHex(id));
          w.u32(column);
        }),
      });
    }
    return result;
  }
}

/** Binds a shell confirmation to the confirmed delivery that supplied the action. */
export function templateEvidence(
  render: { seq: bigint; bindings: Binding[] },
  sub: { subId: number; view: number },
  positions: { space: bigint; user?: bigint },
  json: string,
  path: readonly PatternStep[] = [],
  acts: Act[] = [],
) {
  const e = JSON.parse(json);
  const inputs = Object.entries<string>(e.user_inputs).map(([k, v]) => ({
    name: text.encode(k),
    value: text.encode(v),
    label: new Uint8Array(),
    provenance: new Uint8Array(),
    threshold: new Uint8Array(),
  }));
  const evidence: Review = {
    kind: "review",
    templateHash: Uint8Array.fromHex(e.template_hash),
    actionNode: Number(e.action_node),
    path: payload((w) => {
      w.u32(sub.subId);
      w.u32(sub.view);
      if (path.length) writePatternPath(w, path);
      w.bytes(text.encode(json));
    }),
    instanceHandle: Uint8Array.fromHex(e.instance),
    rowHandle: Uint8Array.fromHex(e.owning_row),
    renderedPositions: payload((w) => {
      w.u64(positions.space);
      if (positions.user !== undefined) w.u64(positions.user);
    }),
    renderSeq: render.seq,
    snapshotDigest: snapshotDigest(render.bindings),
    disclosesDigest: disclosesDigest(render.bindings),
    inputsDigest: disclosesDigest(inputs),
    acts,
  };
  return payload((w) => {
    w.u8(2);
    w.u64(BigInt(e.gesture_time));
    w.u8(evidence.acts.length ? 5 : 1);
    w.bytes(review(evidence, false));
  });
}

/** Signs the logical invocation at send time, including after session replacement. */
export function signInvocation<K extends SessionKey>(
  request: EventMessage,
  spaceId: Bytes,
  binding: Session,
  key: K,
  eventSeq: bigint,
  requestId: number,
  reviewedSpace: boolean | "terminal" = false,
  exported = false,
): Signs<K, Bytes> {
  if (
    !request.planHash || (reviewedSpace && !!request.evidence) ||
    didFromPublicKey(spaceId) !==
      didFromDigest(Uint8Array.fromHex(request.space))
  ) throw new Error("Invalid signed event target");
  const surface = reviewedSpace === "terminal" ? 2 : 1;
  let authority: Event["authority"] = reviewedSpace
    ? binding.signedActs === false ? { kind: "spaceConfirmation", surface } : {
      kind: "space",
      surface,
      untilMs: BigInt(request.createdAtMs) + 86_400_000n,
      act: {
        space: Uint8Array.fromHex(request.space),
        verb: request.handler,
        terms: request.handler === spaceVerbs.invite
          ? inviteReview(request.arguments)
          : request.arguments.slice(),
      },
    }
    : exported
    ? { kind: "export" }
    : { kind: "ordinary" };
  let createdAtMs = BigInt(request.createdAtMs);
  if (request.evidence) {
    const r = new FrameReader(request.evidence, "payload");
    check(r.u8() === 2);
    createdAtMs = r.u64();
    authority = readAuthority(r);
    check(
      authority.kind === "review" &&
        (!authority.acts.length || binding.signedActs !== false),
    );
    r.end();
  }
  return signMessage(
    {
      kind: "event",
      spaceId,
      sessionSlot: binding.sessionSlot,
      requestId,
      eventSeq,
      createdAtMs,
      clientEventId: Uint8Array.fromHex(request.clientEventId),
      branch: request.branch,
      planHash: Uint8Array.fromHex(request.planHash),
      target: {
        instance: Uint8Array.fromHex(request.instance),
        handler: request.handler,
        owningRow: request.owningRow,
      },
      arguments: request.arguments,
      sessionScopeValues: request.sessionValues,
      dependencies: dependencyBytes(request.dependencies),
      authority,
      // The log of a space event has no place for it.
      statement: reviewedSpace ? undefined : request.statement,
    },
    binding,
    key,
  );
}

/** Addresses the installation receipt independently of the source request ID. */
export function saveOutcomeQuery(
  requestId: number,
  space: string,
  clientEventId: string,
): OutcomeQuery {
  return {
    kind: "outcome",
    requestId,
    space,
    clientEventId,
    target: sha256(text.encode("cf-save-v2\0")).toHex(),
  };
}

/** Signs the same source ABI fields consumed by the installation writer. */
export function signSave<K extends SessionKey>(
  request: SavePattern,
  spaceId: Bytes,
  binding: Session,
  key: K,
  eventSeq: bigint,
  createdAtMs = BigInt(Date.now()),
): Signs<K, Bytes> {
  if (
    request.check || !request.clientEventId ||
    didFromPublicKey(spaceId) !==
      didFromDigest(Uint8Array.fromHex(request.space))
  ) throw new Error("Invalid signed save target");
  const fields: [number, Bytes][] = [];
  writeAdministration(request, fields);
  const field = (tag: number) =>
    fields.find(([id]) => id === tag)?.[1] ?? new Uint8Array();
  return signMessage(
    {
      kind: "save",
      requestId: request.requestId,
      sessionSlot: binding.sessionSlot,
      spaceId,
      eventSeq,
      createdAtMs,
      clientEventId: Uint8Array.fromHex(request.clientEventId),
      branch: request.branch,
      bundle: payload((w) => writeBundle(w, request.bundle)),
      compileOptions: cat(
        Uint8Array.of(lockModes.indexOf(request.lockMode)),
        field(14),
      ),
      expectedPlanHash: request.expectedPlanHash
        ? Uint8Array.fromHex(request.expectedPlanHash)
        : undefined,
      condition: field(7),
    },
    binding,
    key,
  );
}

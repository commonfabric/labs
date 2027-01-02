/**
 * Defines the browser-host wire contract for compiled-row session messages
 * using the TypeScript CRAB v1 envelope. The browser adapter assigns a
 * separate delivery number to each fragment passed to the core.
 */

import { sha256 } from "@commonfabric/content-hash";

import {
  baselineMode,
  type Bytes,
  FrameReader,
  FrameWriter,
  readEnvelope,
} from "./binary.ts";
import {
  editorField,
  editorFields,
  readEditor,
  writeEditor,
} from "./collaborative.ts";
import { limits } from "./limits.ts";
import type {
  ClientMessage,
  EventMessage,
  EventOutcome,
  FrameMessage,
  OutcomeQuery,
  Positions,
  RowMessage,
  ServerMessage,
  Settled,
  SettledState,
  UnknownMessage,
  ViewWindow,
} from "./messages.ts";
import { readResponse, writeResponse } from "./outcome.ts";
import {
  branchField,
  lockModes,
  readAdministration,
  readBranch,
  readBundle,
  readSaveResult,
  readSourceResult,
  writeAdministration,
  writeBundle,
  writeHash,
  writeSaveResult,
  writeSourceResult,
} from "./source.ts";

function optional<T>(read: FrameReader, decode: () => T): T | undefined {
  return read.bool() ? decode() : undefined;
}

function writeOptional<T>(
  writer: FrameWriter,
  value: T | undefined,
  write: (value: T) => void,
): void {
  writer.bool(value !== undefined);
  if (value !== undefined) write(value);
}

function positions(read: FrameReader): Positions {
  const space = read.u64();
  const user = optional(read, () => read.u64());
  return user === undefined ? { space } : { space, user };
}

function writePositions(writer: FrameWriter, value: Positions): void {
  writer.u64(value.space);
  writeOptional(writer, value.user, (user) => writer.u64(user));
}

function windowFields(read: FrameReader): ViewWindow {
  return { cursor: read.blob(), count: read.u32() };
}

function writeWindow(writer: FrameWriter, value: ViewWindow): void {
  writer.blob(value.cursor);
  writer.u32(value.count);
}

function distinct<T>(values: T[]): T[] {
  if (new Set(values).size !== values.length) {
    throw new TypeError("Duplicate frame field");
  }
  return values;
}

function positive<T extends number | bigint>(value: T): T {
  if (value <= 0) throw new RangeError("Invalid sequence or request number");
  return value;
}

function readOutcome(read: FrameReader): EventOutcome {
  return { clientEventId: read.identifier(), ...readResponse(read) };
}

function writeOutcome(writer: FrameWriter, outcome: EventOutcome): void {
  writer.identifier(outcome.clientEventId);
  writeResponse(writer, outcome);
}

function eventTime(nowMs: number): number {
  if (!Number.isFinite(nowMs) || nowMs < 0 || Object.is(nowMs, -0)) {
    throw new RangeError("Invalid event creation time");
  }
  return nowMs;
}

function dictionaries(read: FrameReader) {
  return { plans: read.blob(), identifiers: read.blob(), labels: read.blob() };
}

const eventPlanTag = 1;

/** The feature of a server that reads what the core states with an event. */
export const eventProvenance = "event-provenance";
export const statementTag = 12;

function readStatement(value: Bytes, previous: Bytes | undefined) {
  if (previous || value.length < 8) throw new TypeError("Invalid statement");
  return value;
}

/**
 * Removes the number of the delivery that the page showed, before an event goes
 * out on another connection. The numbers start again there.
 */
export function withoutDelivery(bytes: Bytes): Bytes {
  const event = decodeMessage(bytes);
  if (event.kind !== "event" || !event.statement) return bytes;
  const start = event.statement.byteOffset - bytes.byteOffset;
  return bytes.slice().fill(0, start, start + 8);
}

/** Returns the number that `withDelivery` has put into an event. */
export function deliveryOf({ statement }: EventMessage): bigint {
  if (!statement) return 0n;
  const { buffer, byteOffset } = statement;
  return new DataView(buffer, byteOffset).getBigUint64(0, true);
}

/** States which delivery the page showed when the person made an event. */
export function withDelivery(event: EventMessage, delivery: bigint) {
  if (!event.statement) return event;
  const statement = event.statement.slice();
  new DataView(statement.buffer).setBigUint64(0, delivery, true);
  return { ...event, statement };
}

/** Encodes a session message with its tagged fields. */
export function encodeMessage(message: RowMessage): Bytes {
  const writer = new FrameWriter();
  switch (message.kind) {
    case "editor":
    case "snapshot":
    case "edit":
    case "presence":
    case "editorClosed":
    case "editors":
      writeEditor(writer, message);
      break;
    case "subscribe":
      writer.messageKind(0);
      writer.u32(message.subId);
      writer.u32(positive(message.requestId));
      writer.identifier(message.space);
      if (message.instance === undefined) writer.u32(0);
      else writer.identifier(message.instance);
      writer.u32(message.view);
      writer.blob(message.parameters);
      writeWindow(writer, message.window);
      writer.list(
        distinct([...message.heldPlanHashes]).sort(),
        (hash) => writeHash(writer, hash),
      );
      writeOptional(writer, message.positions, (value) => {
        writePositions(writer, value);
      });
      writer.bool(message.includeChanges);
      break;
    case "window":
      writer.messageKind(1);
      writer.u32(message.subId);
      writer.u32(positive(message.requestId));
      writeWindow(writer, message.window);
      break;
    case "unsubscribe":
      writer.messageKind(2);
      writer.u32(message.subId);
      break;
    case "designateRoot":
      writer.messageKind(12);
      writer.identifier(message.clientEventId);
      writer.identifier(message.space);
      writeOptional(writer, message.instance, (id) => writer.identifier(id));
      break;
    case "event":
      writer.messageKind(3);
      writer.identifier(message.clientEventId);
      writer.identifier(message.space);
      writer.identifier(message.instance);
      writer.u32(message.handler);
      writer.f64(eventTime(message.createdAtMs));
      writeOptional(writer, message.owningRow, (row) => writer.blob(row));
      writer.blob(message.arguments);
      writer.blob(message.sessionValues);
      writer.list(
        distinct([...message.dependencies]),
        (id) => writer.identifier(id),
      );
      writeOptional(writer, message.evidence, (value) => writer.blob(value));
      break;
    case "save":
      writer.messageKind(8);
      writer.u32(positive(message.requestId));
      writer.identifier(message.space);
      writeBundle(writer, message.bundle);
      writer.u8(lockModes.indexOf(message.lockMode));
      writeOptional(
        writer,
        message.expectedPlanHash,
        (hash) => writeHash(writer, hash),
      );
      break;
    case "source":
      writer.messageKind(9);
      writer.u32(positive(message.requestId));
      writer.identifier(message.space);
      writeHash(writer, message.planHash);
      break;
    case "saved":
    case "bundle":
      writer.messageKind(message.kind === "saved" ? 10 : 11);
      writer.u64(positive(message.seq));
      writer.u32(positive(message.requestId));
      if (message.kind === "saved") {
        writeSaveResult(writer, message.result, message.requestId);
      } else writeSourceResult(writer, message.result);
      break;
    case "first":
      writer.messageKind(4);
      writer.u64(positive(message.seq));
      writer.u32(message.subId);
      writer.u32(positive(message.requestId));
      writePositions(writer, message.positions);
      writer.blob(message.plans);
      writer.blob(message.identifiers);
      writer.blob(message.labels);
      writer.blob(message.rows);
      writer.blob(message.supportRows);
      writeOptional(writer, message.changes, (value) => writer.blob(value));
      break;
    case "frame":
      writer.messageKind(5);
      writer.u64(positive(message.seq));
      writer.blob(message.plans);
      writer.blob(message.identifiers);
      writer.blob(message.labels);
      distinct(message.deltas.map((delta) => delta.subId));
      writer.list(message.deltas, (delta) => {
        writer.u32(delta.subId);
        writer.u32(
          delta.requestId === undefined ? 0 : positive(delta.requestId),
        );
        writePositions(writer, delta.positions);
        writer.blob(delta.delta);
      });
      distinct(message.outcomes.map((outcome) => outcome.clientEventId));
      writer.list(message.outcomes, (outcome) => writeOutcome(writer, outcome));
      break;
    case "refusal":
      writer.messageKind(6);
      writer.u64(positive(message.seq));
      writer.u32(message.subId);
      writer.u32(positive(message.requestId));
      if (message.reason === "refused" && message.code === "not-found") {
        writer.u8(message.subId === 0 ? 2 : 3);
        break;
      }
      if (message.reason === "refused" && message.code === "unavailable") {
        writer.u8(5);
        break;
      }
      if (message.reason === "refused" && message.code === "unknown") {
        writer.u8(255);
        break;
      }
      if (
        message.reason === "refused" &&
        (message.code === "not-supported" || message.code === "no-view")
      ) {
        writer.u8(message.code === "not-supported" ? 6 : 7);
        break;
      }
      if (message.reason === "refused" && message.code === "budget") {
        writer.u8(4);
        writer.u8(limits.indexOf(message.bound.limit));
        writer.u64(message.bound.value);
        break;
      }
      if (message.reason !== "busy" && message.reason !== "refused") {
        throw new TypeError("Invalid refusal reason");
      }
      writer.bool(message.reason === "busy");
      if (message.reason === "busy") writer.u32(message.retryAfterMs);
      break;
    case "stream":
      writer.messageKind(7);
      writer.u64(positive(message.seq));
      writer.u32(message.subId);
      writer.blob(message.hole);
      writer.text(message.text);
      break;
    default:
      throw new TypeError("Invalid message tag");
  }
  const extensions: [number, Bytes][] = "view" in message && "hole" in message
    ? editorFields(message)
    : [];
  if (message.kind === "event" && message.planHash !== undefined) {
    if (!/^[0-9a-f]{64}$/.test(message.planHash)) {
      throw new TypeError("Invalid event plan hash");
    }
    extensions.push([
      eventPlanTag,
      Uint8Array.fromHex(message.planHash),
    ]);
  }
  const generation = message.kind === "frame"
    ? message.deltas[0]?.positions.generation ?? message.generation
    : message.kind === "first" || message.kind === "subscribe"
    ? message.positions?.generation
    : undefined;
  if (
    message.kind === "frame" &&
    message.deltas.some((d) => d.positions.generation !== generation)
  ) {
    throw new TypeError("Mixed space generations");
  }
  if (generation !== undefined) {
    const field = new FrameWriter("payload");
    field.u64(generation);
    extensions.push([2, field.finish()]);
  }
  if (message.kind === "subscribe") {
    if (message.page) {
      if (message.view !== 0) throw new TypeError("Page with a view number");
      extensions.push([
        11,
        new TextEncoder().encode(
          (message.page === "public" ? "\x00" : "\x01") + "[UI]",
        ),
      ]);
    }
    if (message.once) extensions.push([3, Uint8Array.of(1)]);
    if (message.projection !== undefined) {
      const field = new FrameWriter("payload");
      field.list(distinct([...message.projection]), (id) => field.u32(id));
      extensions.push([4, field.finish()]);
    }
  }
  if (message.kind === "frame" && message.refusals?.length) {
    const field = new FrameWriter("payload");
    const ids = message.deltas.map((d) => d.subId);
    if (message.refusals.length > 65536) {
      throw new TypeError("Too many refusals");
    }
    for (const denial of message.refusals) {
      ids.push(denial.subId);
      field.u32(denial.subId);
      field.u32(positive(denial.requestId));
    }
    distinct(ids);
    extensions.push([5, field.finish()]);
  }
  if (
    (message.kind === "event" || message.kind === "subscribe") &&
    message.branch !== undefined
  ) extensions.push(branchField(message.branch));
  if (message.kind === "subscribe") {
    if (message.rows) extensions.push([9, Uint8Array.of(1)]);
    if (message.sessionValues?.length) {
      extensions.push([10, message.sessionValues]);
    }
    if (message.provenance?.length) {
      if (!message.sessionValues?.length) {
        throw new TypeError("Provenance without session values");
      }
      extensions.push([statementTag, message.provenance]);
    }
  }
  if (message.kind === "event" && message.statement?.length) {
    extensions.push([statementTag, message.statement]);
  }
  if (
    message.kind === "save" || message.kind === "saved" ||
    message.kind === "bundle"
  ) writeAdministration(message, extensions);
  return writer.finishMessage(extensions, message.session);
}

/** Whether the frame carries an editor request or update. */
export function isEditorMessage(kind: number): kind is 34 | 35 | 36 | 45 {
  return kind === 34 || kind === 35 || kind === 36 || kind === 45;
}

/** How to pass over the payload of a message kind that has a session route. */
function routedPayload(kind: number): "message" | "seq" | "fields" | undefined {
  if (kind <= 12 || isEditorMessage(kind)) return "message";
  if (kind >= 20 && kind <= 29) return kind % 2 ? "seq" : "fields";
  if (kind === 17 || kind === 37 || kind === 38) return "fields";
}

/** Whether `routeFrame()` can route this message kind. */
export function hasRoute(kind: number): boolean {
  return routedPayload(kind) !== undefined;
}

/** Translates a row frame between the connection and a single-session client.
 * Reads the positional payload to locate the extension list. A tag in a blob
 * cannot select a session. Only the route changes, preserving unknown fields.
 */
export function routeFrame(bytes: Bytes, target?: number) {
  const { kind, body } = readEnvelope(bytes);
  const reader = new FrameReader(body, "payload");
  const payload = routedPayload(kind);
  if (!payload) throw new TypeError("Unsupported session message");
  if (payload === "message") readMessage(reader, kind);
  else if (payload === "seq") reader.u64();
  const prefix = body.length - reader.rest().length;
  const fields: [number, Bytes][] = [];
  const { session = 0 } = new FrameReader(body.subarray(prefix), "payload")
    .endMessage((tag, value) => fields.push([tag, value]));
  if (target !== undefined && session) {
    throw new TypeError("Unexpected session route");
  }
  const destination = target ?? 0;
  if (session === destination) return { session, bytes };
  const writer = new FrameWriter();
  writer.messageKind(kind);
  writer.bytes(body.subarray(0, prefix));
  return { session, bytes: writer.finishMessage(fields, destination) };
}

/** Decodes one complete envelope, skipping unsupported kinds and fields. */
export function decodeMessage(bytes: Bytes): RowMessage | UnknownMessage {
  const { kind, body } = readEnvelope(bytes);
  const reader = new FrameReader(body, "payload");
  const message = readMessage(reader, kind);
  if (
    message.kind === "save" || message.kind === "saved" ||
    message.kind === "bundle"
  ) return readAdministration(message, reader);
  let branch: bigint | undefined;
  if (message.kind === "event") {
    let planHash: string | undefined;
    let statement: Bytes | undefined;
    const route = reader.endMessage((tag, value) => {
      if (tag === 6) branch = readBranch(value, branch);
      if (tag === statementTag) statement = readStatement(value, statement);
      if (tag !== eventPlanTag) return;
      if (planHash !== undefined || value.length !== 32) {
        throw new TypeError("Invalid event plan hash");
      }
      planHash = value.toHex();
    });
    return {
      ...message,
      ...route,
      ...(planHash !== undefined && { planHash }),
      ...(branch !== undefined && { branch }),
      ...(statement && { statement }),
    };
  } else if (
    message.kind === "first" || message.kind === "frame" ||
    message.kind === "subscribe"
  ) {
    const refusals: { subId: number; requestId: number; code: "not-found" }[] =
      [];
    let generation: bigint | undefined;
    let page: "public" | "private" | undefined;
    let once: boolean | undefined;
    let rows: boolean | undefined;
    let projection: number[] | undefined;
    let sessionValues: Bytes | undefined;
    let provenance: Bytes | undefined;
    const route = reader.endMessage((tag, value) => {
      if (message.kind === "subscribe" && tag === 6) {
        branch = readBranch(value, branch);
      }
      if (message.kind === "subscribe" && tag === 11) {
        if (
          page || message.view !== 0 || value[0] > 1 ||
          value.length !== 5 ||
          value[1] !== 0x5b || value[2] !== 0x55 || value[3] !== 0x49 ||
          value[4] !== 0x5d
        ) {
          throw new TypeError("Invalid page subscription");
        }
        page = value[0] === 0 ? "public" : "private";
      }
      if (message.kind === "subscribe" && tag === 9) {
        if (rows || value.length !== 1 || value[0] !== 1) {
          throw new TypeError("Invalid row projection flag");
        }
        rows = true;
        return;
      }
      if (message.kind === "subscribe" && tag === 10) {
        if (sessionValues || !value.length) {
          throw new TypeError("Invalid session values");
        }
        sessionValues = value;
        return;
      }
      if (message.kind === "subscribe" && tag === statementTag) {
        provenance = readStatement(value, provenance);
        return;
      }
      if (message.kind === "subscribe" && (tag === 3 || tag === 4)) {
        const field = new FrameReader(value, "payload");
        if (tag === 3) {
          if (once !== undefined) throw new TypeError("Duplicate once flag");
          once = field.bool();
        } else {
          if (projection !== undefined) {
            throw new TypeError("Duplicate projection");
          }
          projection = distinct(field.list(() => field.u32()));
        }
        return field.end();
      }
      if (message.kind === "frame" && tag === 5) {
        if (
          refusals.length || !value.length || value.length % 8 ||
          value.length > 65536 * 8
        ) throw new TypeError("Invalid subscription refusals");
        const field = new FrameReader(value, "payload");
        for (let i = 0; i < value.length; i += 8) {
          refusals.push({
            subId: field.u32(),
            requestId: positive(field.u32()),
            code: "not-found",
          });
        }
        distinct([...message.deltas, ...refusals].map((d) => d.subId));
        return;
      }
      if (tag !== 2) return;
      if (generation !== undefined || value.length !== 8) {
        throw new TypeError("Invalid generation");
      }
      generation = new FrameReader(value, "payload").u64();
    });
    if (message.kind === "subscribe") {
      if (provenance && !sessionValues) {
        throw new TypeError("Provenance without session values");
      }
      if (generation !== undefined && !message.positions) {
        throw new TypeError("Missing generation positions");
      }
      return {
        ...message,
        ...route,
        ...(generation !== undefined && message.positions
          ? { positions: { ...message.positions, generation } }
          : {}),
        ...(branch !== undefined && { branch }),
        ...(page && { page }),
        ...(once ? { once } : {}),
        ...(rows ? { rows } : {}),
        ...(projection ? { projection } : {}),
        ...(sessionValues ? { sessionValues } : {}),
        ...(provenance ? { provenance } : {}),
      };
    }
    if (
      message.kind === "frame" && refusals.length && generation === undefined
    ) {
      return { ...message, ...route, refusals };
    }
    if (generation !== undefined) {
      if (message.kind === "frame") {
        return {
          ...message,
          ...route,
          ...(refusals.length ? { refusals } : {}),
          ...(message.deltas.length ? {} : { generation }),
          deltas: message.deltas.map((d) => ({
            ...d,
            positions: { ...d.positions, generation },
          })),
        };
      }
      if (!message.positions) {
        throw new TypeError("Missing generation positions");
      }
      return {
        ...message,
        ...route,
        positions: { ...message.positions, generation },
      };
    }
    return { ...message, ...route };
  } else if ("hole" in message && "view" in message) {
    let at: ReturnType<typeof editorField> | undefined;
    const route = reader.endMessage((tag, value) => {
      const field = editorField(tag, value);
      if (field.at && at) throw new TypeError("Duplicate editor address");
      if (field.at) at = field;
    });
    return { ...message, ...route, ...at };
  } else if (message.kind !== "unknown") {
    return { ...message, ...reader.endMessage() };
  }
  return message;
}

/** Decodes a message from the client direction. */
export function decodeClientMessage(
  bytes: Bytes,
): ClientMessage {
  const message = decodeMessage(bytes);
  if ("seq" in message) throw new TypeError("Expected a client message");
  return message;
}

// Snapshot importers consume a binary view of the minted names. Derive it
// lazily so it is never part of a stored receipt or a forwarded frame.
function forImporter(outcome: EventOutcome) {
  if (outcome.kind !== "committed") return outcome;
  const item = {
    ...outcome,
    get allocations(): Bytes {
      const writer = new FrameWriter("payload");
      writer.list(outcome.minted, ({ site, ordinal, id }) => {
        writer.bytes(Uint8Array.fromHex(site));
        writer.u64(ordinal);
        writer.bytes(Uint8Array.fromHex(id));
      });
      return writer.finish();
    },
  };
  return Object.defineProperty(item, "allocations", { enumerable: false });
}

type DecodedServerMessage =
  | Exclude<ServerMessage, FrameMessage>
  | (Omit<FrameMessage, "outcomes"> & {
    readonly outcomes: readonly ReturnType<typeof forImporter>[];
  });

/** Decodes a message from the server direction. */
export function decodeServerMessage(
  bytes: Bytes,
): DecodedServerMessage {
  const message = decodeMessage(bytes);
  if (message.kind !== "unknown" && !("seq" in message)) {
    throw new TypeError("Expected a server message");
  }
  // A live replacement changes the rows without completing a request.
  // The host forwards the original `first` bytes to the core for installation.
  if (
    message.kind === "first" && baselineMode.get(bytes) === "live"
  ) {
    return {
      kind: "frame",
      seq: message.seq,
      plans: message.plans,
      identifiers: message.identifiers,
      labels: message.labels,
      deltas: [{
        subId: message.subId,
        positions: message.positions,
        delta: new Uint8Array(),
      }],
      outcomes: [],
    };
  }
  if (message.kind === "frame") {
    return { ...message, outcomes: message.outcomes.map(forImporter) };
  }
  return message;
}

/** Reads the required fields of a recognized kind from its bounded body. */
function readMessage(
  read: FrameReader,
  kind: number,
): RowMessage | UnknownMessage {
  if (isEditorMessage(kind)) return readEditor(read, kind);
  switch (kind) {
    case 0: {
      const subId = read.u32();
      const requestId = positive(read.u32());
      const space = read.identifier();
      const instance = read.identifier(true);
      const view = read.u32();
      const parameters = read.blob();
      const window = windowFields(read);
      const heldPlanHashes = distinct(read.list(() => read.bytes(32).toHex()));
      if (
        heldPlanHashes.some((hash, index) =>
          index > 0 && heldPlanHashes[index - 1]! > hash
        )
      ) {
        throw new TypeError("Unsorted plan hashes");
      }
      const confirmed = optional(read, () => positions(read));
      return {
        kind: "subscribe",
        subId,
        requestId,
        space,
        ...(instance ? { instance } : {}),
        view,
        parameters,
        window,
        heldPlanHashes,
        ...(confirmed === undefined ? {} : { positions: confirmed }),
        includeChanges: read.bool(),
      };
    }
    case 1:
      return {
        kind: "window",
        subId: read.u32(),
        requestId: positive(read.u32()),
        window: windowFields(read),
      };
    case 2:
      return { kind: "unsubscribe", subId: read.u32() };
    case 3: {
      const clientEventId = read.identifier();
      const space = read.identifier();
      const instance = read.identifier();
      const handler = read.u32();
      const createdAtMs = eventTime(read.f64());
      const owningRow = optional(read, () => read.blob());
      const args = read.blob();
      const sessionValues = read.blob();
      const dependencies = distinct(read.list(() => read.identifier()));
      const evidence = optional(read, () => read.blob());
      return {
        kind: "event",
        clientEventId,
        space,
        instance,
        handler,
        createdAtMs,
        ...(owningRow === undefined ? {} : { owningRow }),
        arguments: args,
        sessionValues,
        dependencies,
        ...(evidence === undefined ? {} : { evidence }),
      };
    }
    case 4: {
      const first = {
        kind: "first" as const,
        seq: positive(read.u64()),
        subId: read.u32(),
        requestId: positive(read.u32()),
        positions: positions(read),
        ...dictionaries(read),
        rows: read.blob(),
        supportRows: read.blob(),
      };
      const changes = optional(read, () => read.blob());
      return changes === undefined ? first : { ...first, changes };
    }
    case 5: {
      const seq = positive(read.u64());
      const tables = dictionaries(read);
      const deltas = read.list(() => {
        const subId = read.u32();
        const requestId = read.u32();
        return {
          subId,
          ...(requestId === 0 ? {} : { requestId }),
          positions: positions(read),
          delta: read.blob(),
        };
      });
      const outcomes = read.list(() => readOutcome(read));
      distinct(deltas.map((delta) => delta.subId));
      distinct(outcomes.map((outcome) => outcome.clientEventId));
      return { kind: "frame", seq, ...tables, deltas, outcomes };
    }
    case 6: {
      const seq = positive(read.u64());
      const subId = read.u32();
      const requestId = positive(read.u32());
      const reason = read.u8();
      if ((reason === 2 && subId === 0) || (reason === 3 && subId !== 0)) {
        return {
          kind: "refusal",
          seq,
          subId,
          requestId,
          reason: "refused",
          code: "not-found",
        };
      }
      if (reason === 4) {
        // A later bound has no name in this client.
        const limit = limits[read.u8()];
        const value = read.u64();
        return limit === undefined
          ? { kind: "refusal", seq, subId, requestId, reason: "refused" }
          : {
            kind: "refusal",
            seq,
            subId,
            requestId,
            reason: "refused",
            code: "budget",
            bound: { limit, value },
          };
      }
      if (reason === 5 || reason === 6 || reason === 7) {
        return {
          kind: "refusal",
          seq,
          subId,
          requestId,
          reason: "refused",
          code: reason === 5
            ? "unavailable"
            : reason === 6
            ? "not-supported"
            : "no-view",
        };
      }
      // Each of these belongs to the other kind of request.
      if (reason === 2 || reason === 3) {
        throw new TypeError("Invalid refusal reason");
      }
      if (reason > 1) {
        return {
          kind: "refusal",
          seq,
          subId,
          requestId,
          reason: "refused",
          code: "unknown",
        };
      }
      return reason === 1
        ? {
          kind: "refusal",
          seq,
          subId,
          requestId,
          reason: "busy",
          retryAfterMs: read.u32(),
        }
        : { kind: "refusal", seq, subId, requestId, reason: "refused" };
    }
    case 7:
      return {
        kind: "stream",
        seq: positive(read.u64()),
        subId: read.u32(),
        hole: read.blob(),
        text: read.text(),
      };
    case 8: {
      const requestId = positive(read.u32());
      const space = read.identifier();
      const bundle = readBundle(read);
      const lockMode = lockModes[read.u8()];
      if (!lockMode) throw new TypeError("Invalid lock mode");
      const expectedPlanHash = optional(read, () => read.bytes(32).toHex());
      return {
        kind: "save",
        requestId,
        space,
        bundle,
        lockMode,
        ...(expectedPlanHash && { expectedPlanHash }),
      };
    }
    case 12: {
      const clientEventId = read.identifier();
      const space = read.identifier();
      const instance = optional(read, () => read.identifier());
      return {
        kind: "designateRoot",
        clientEventId,
        space,
        ...(instance && { instance }),
      };
    }
    case 9:
      return {
        kind: "source",
        requestId: positive(read.u32()),
        space: read.identifier(),
        planHash: read.bytes(32).toHex(),
      };
    case 10: {
      const seq = positive(read.u64());
      const requestId = positive(read.u32());
      return {
        kind: "saved",
        seq,
        requestId,
        result: readSaveResult(read, requestId),
      };
    }
    case 11:
      return {
        kind: "bundle",
        seq: positive(read.u64()),
        requestId: positive(read.u32()),
        result: readSourceResult(read),
      };
    default:
      return { kind: "unknown", tag: kind };
  }
}

const OUTCOME = 24;

/** Reply kind for transports that multiplex queries and view deliveries. */
export const SETTLED = 25;

/** Computes the retry scope from the canonical store target (STORE-14). */
export function outcomeTarget(event: {
  instance: string;
  handler: number;
  owningRow?: Bytes;
}): string {
  const w = new FrameWriter("payload");
  writeHash(w, event.instance);
  w.u32(event.handler);
  if (event.owningRow) writeHash(w, event.owningRow.toHex());
  return sha256(w.finish()).toHex();
}

/** Resolves provisional owners the same way as the server admission queue. */
async function retryOwner(event: EventMessage) {
  const bytes = event.owningRow;
  if (!bytes || bytes.length === 32) return bytes;
  const cause = new FrameReader(bytes, "payload");
  if (!event.dependencies.includes(cause.identifier())) {
    throw new TypeError("Unknown allocation cause");
  }
  const site = cause.bytes(32);
  cause.u64();
  cause.end();
  const data = new FrameWriter("payload");
  data.bytes(new TextEncoder().encode("cf-row-identity/v1\0"));
  data.u8(3);
  data.bytes(site);
  data.u8(2);
  data.u8(9);
  const length = new Uint8Array(8);
  new DataView(length.buffer).setBigUint64(0, BigInt(bytes.length));
  data.bytes(length);
  data.bytes(bytes);
  const key = await crypto.subtle.importKey(
    "raw",
    Uint8Array.fromHex(event.instance),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  return new Uint8Array(await crypto.subtle.sign("HMAC", key, data.finish()));
}

/** Keeps literal 32-byte retry IDs separate from digests of browser gesture IDs. */
export async function outcomeQuery(
  requestId: number,
  event: EventMessage,
): Promise<OutcomeQuery> {
  const owningRow = await retryOwner(event);
  const target = outcomeTarget({ ...event, owningRow });
  const id = Uint8Array.fromHex(event.clientEventId);
  if (!id.length || id.length > 65536 || id.toHex() !== event.clientEventId) {
    throw new TypeError("Invalid event ID");
  }
  return {
    kind: "outcome",
    ...(event.session && { session: event.session }),
    requestId,
    space: event.space,
    target: id.length === 32
      ? target
      : sha256(Uint8Array.fromHex(target)).toHex(),
    clientEventId: id.length === 32 ? event.clientEventId : sha256(id).toHex(),
  };
}

/** Writes the correlation ID followed by the required fields in tag order. */
export function queryFields(
  w: FrameWriter,
  { requestId, session }: { requestId: number; session?: number },
  fields: Bytes[],
) {
  const id = new FrameWriter("payload");
  id.u32(positive(requestId));
  return w.finishMessage(
    [id.finish(), ...fields].map((b, i) => [i + 1, b]),
    session,
  );
}

/** Checks every known field once, including fields after unknown extensions. */
export function readQueryFields(
  r: FrameReader,
  count: number,
  optional?: number,
) {
  const fields = new Map<number, Bytes>();
  const route = r.endMessage((tag, bytes) => {
    if (tag !== optional && (tag < 1 || tag > count)) return;
    if (fields.has(tag)) throw new TypeError("Duplicate required field");
    fields.set(tag, bytes);
  });
  if (
    fields.size !==
      count + Number(optional !== undefined && fields.has(optional)) ||
    fields.get(1)?.length !== 4
  ) {
    throw new TypeError("Invalid required fields");
  }
  const requestId = positive(new FrameReader(fields.get(1)!, "payload").u32());
  return { requestId, fields, route };
}

/** Encodes a read that cannot admit or run an event. */
export function encodeOutcomeQuery(query: OutcomeQuery): Bytes {
  const w = new FrameWriter();
  w.messageKind(OUTCOME);
  const fields = [query.space, query.target, query.clientEventId].map((id) => {
    const field = new FrameWriter("payload");
    writeHash(field, id);
    return field.finish();
  });
  return queryFields(w, query, fields);
}

/** Decodes the three fixed-width identifiers of an outcome query. */
export function decodeOutcomeQuery(bytes: Bytes): OutcomeQuery {
  const { kind, body } = readEnvelope(bytes);
  if (kind !== OUTCOME) throw new TypeError("Expected outcome query");
  const { requestId, fields, route } = readQueryFields(
    new FrameReader(body, "payload"),
    4,
  );
  const id = (tag: number) => {
    const value = fields.get(tag)!;
    if (value.length !== 32) throw new TypeError("Invalid outcome ID");
    return value.toHex();
  };
  return {
    ...route,
    kind: "outcome",
    requestId,
    space: id(2),
    target: id(3),
    clientEventId: id(4),
  };
}

/** Encodes a query response using the same receipt as a frame. */
export function encodeSettled(message: Settled): Bytes {
  const w = new FrameWriter();
  w.messageKind(SETTLED);
  w.u64(positive(message.seq));
  const state = new FrameWriter("payload");
  const reply = message.state;
  switch (reply.kind) {
    case "found":
      state.u8(0);
      writeHash(state, reply.outcome.clientEventId);
      writeResponse(state, reply.outcome);
      break;
    case "admitted":
      state.u8(1);
      break;
    case "unknown":
      state.u8(255);
      break;
    case "not-recorded":
      state.u8(2);
      if (BigInt.asIntN(64, reply.trimmedBeforeMs) !== reply.trimmedBeforeMs) {
        throw new RangeError("Invalid retry boundary");
      }
      state.u64(BigInt.asUintN(64, reply.trimmedBeforeMs));
      if (
        reply.journalGapGen !== undefined &&
        (reply.generation === undefined ||
          reply.journalGapGen > reply.generation)
      ) throw new RangeError("Invalid journal gap");
      if (reply.generation !== undefined) {
        const metadata = new FrameWriter("payload");
        metadata.u64(reply.generation);
        if (reply.journalGapGen !== undefined) {
          metadata.u64(reply.journalGapGen);
        }
        return queryFields(w, message, [state.finish(), metadata.finish()]);
      }
      break;
  }
  return queryFields(w, message, [state.finish()]);
}

/** Decodes a settlement, rejecting admission responses inside a receipt. */
export function decodeSettled(bytes: Bytes): Settled {
  const { kind, body } = readEnvelope(bytes);
  if (kind !== SETTLED) throw new TypeError("Expected settled reply");
  const r = new FrameReader(body, "payload");
  const seq = positive(r.u64());
  const { requestId, fields, route } = readQueryFields(r, 2, 3);
  const payload = new FrameReader(fields.get(2)!, "payload");
  let state: SettledState;
  switch (payload.u8()) {
    case 0: {
      const clientEventId = payload.bytes(32).toHex();
      const outcome = readResponse(payload);
      if (outcome.kind === "busy" || outcome.kind === "rejected") {
        throw new TypeError("Expected durable outcome");
      }
      state = outcome.kind === "unknown"
        ? outcome
        : { kind: "found", outcome: { clientEventId, ...outcome } };
      break;
    }
    case 1:
      state = { kind: "admitted" };
      break;
    case 2:
      state = {
        kind: "not-recorded",
        trimmedBeforeMs: BigInt.asIntN(64, payload.u64()),
      };
      break;
    default:
      state = { kind: "unknown" };
      payload.rest();
  }
  payload.end();
  const metadata = fields.get(3);
  if (metadata && state.kind !== "unknown") {
    if (
      state.kind !== "not-recorded" ||
      (metadata.length !== 8 && metadata.length !== 16)
    ) throw new TypeError("Invalid restore metadata");
    const m = new FrameReader(metadata, "payload");
    const generation = m.u64();
    const journalGapGen = metadata.length === 16 ? m.u64() : undefined;
    if (journalGapGen !== undefined && journalGapGen > generation) {
      throw new TypeError("Invalid journal gap");
    }
    state = {
      ...state,
      generation,
      ...(journalGapGen !== undefined && { journalGapGen }),
    };
  }
  return { ...route, kind: "settled", seq, requestId, state };
}

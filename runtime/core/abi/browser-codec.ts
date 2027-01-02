/** Adapts the browser CRAB payloads to the client host and renderer. */

import { readReason } from "../../client/src/protocol/outcome.ts";
import { readBlobRef, UploadedFile } from "../../client/src/protocol/blob.ts";
import { deliveryFragment } from "../../client/src/protocol/binary.ts";
import {
  type Bytes,
  decodeClientMessage,
  FrameReader,
  FrameWriter,
} from "../../client/src/protocol/mod.ts";
import type {
  HostCoreCodec,
  RenderBatch,
  SubmitResult,
} from "../../client/src/host/core-codec.ts";
import type { ValueShape } from "../../client/src/render/ir.ts";
import { changedReview, textLost } from "../../client/src/render/renderer.ts";
import { TrustedValue } from "../../client/src/render/sinks.ts";
import type {
  Attribute,
  Change,
  EventArgument,
  EventBinding,
  Hole,
  InstanceRef,
  ListRef,
  MountParent,
  RenderEvent,
  SinkClass,
  TemplateNode,
} from "../../client/src/render/mod.ts";

// Session messages use the same codec on both sides of the host adapter.
// Only view deliveries are stamped for the browser core.
export {
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
} from "../../client/src/protocol/mod.ts";

function optional<T>(read: FrameReader, parse: () => T): T | undefined {
  return read.bool() ? parse() : undefined;
}

function entries<K, V>(
  read: FrameReader,
  key: () => K,
  value: () => V,
): Map<K, V> {
  const items = read.list(() => [key(), value()] as const);
  const values = new Map(items);
  if (values.size !== items.length) throw new TypeError("Duplicate field");
  return values;
}

function instance(read: FrameReader, depth = 0): InstanceRef {
  if (depth >= 32) throw new RangeError("Instance path too long");
  const tag = read.u8();
  if (tag === 0) return read.u32();
  if (tag === 1) {
    return { instance: instance(read, depth + 1), region: read.u32() };
  }
  throw new TypeError("Invalid instance tag");
}

function writeInstance(
  write: FrameWriter,
  target: InstanceRef,
  depth = 0,
): void {
  if (depth >= 32) throw new RangeError("Instance path too long");
  if (typeof target === "number") {
    write.u8(0);
    write.u32(target);
  } else {
    write.u8(1);
    writeInstance(write, target.instance, depth + 1);
    write.u32(target.region);
  }
}

function listRef(read: FrameReader): ListRef {
  return { instance: instance(read), list: read.u32() };
}

function rowId(read: FrameReader): string {
  return read.bytes(32).toHex();
}

function parent(read: FrameReader): MountParent {
  switch (read.u8()) {
    case 0:
      return { kind: "root", subId: read.u32() };
    case 1:
      return { kind: "list-item", list: listRef(read) };
    case 2:
      return { kind: "slot", instance: instance(read), slot: read.u32() };
    case 3: {
      const owner = instance(read);
      const slot = read.u32();
      const step = { template: read.u32(), row: rowId(read), slot };
      return { kind: "slot", instance: owner, slot, step };
    }
    default:
      throw new TypeError("Invalid parent tag");
  }
}

function value(read: FrameReader, depth = 0): unknown {
  if (depth >= 32) throw new RangeError("Value nesting too deep");
  switch (read.u8()) {
    case 0:
      return undefined;
    case 1:
      return read.bool();
    case 2:
      return BigInt.asIntN(64, read.u64());
    case 3:
      return read.f64();
    case 4:
      return read.text();
    case 5:
      return read.blob();
    case 6:
      return null;
    case 7:
      return read.u32();
    case 8:
      return read.list(() => value(read, depth + 1));
    case 9:
      return Object.fromEntries(
        entries(read, () => read.u32(), () => value(read, depth + 1)),
      );
    case 10:
      return { relation: read.u32(), id: rowId(read) };
    case 11:
      return Object.fromEntries(
        entries(read, () => read.text(), () => value(read, depth + 1)),
      );
    case 12:
      return { tag: read.u32(), payload: value(read, depth + 1) };
    case 13:
      return { coefficient: BigInt.asIntN(64, read.u64()), scale: read.u32() };
    case 14:
    case 15:
      return BigInt.asIntN(64, read.u64());
    case 16:
      return new Map(
        read.list(() => [value(read, depth + 1), value(read, depth + 1)]),
      );
    case 17: {
      const origin = optional(read, () => rowId(read));
      const components = Uint32Array.from(read.list(() => read.u32()));
      return { origin, components: new Float32Array(components.buffer) };
    }
    case 19:
      return new TrustedValue(read.u32(), read.text());
    case 18: {
      const reason =
        ["pending", "syncing", "refused", "error", "obsolete"][read.u8()];
      if (reason === undefined) throw new TypeError("Invalid reason tag");
      return reason;
    }
    case 21: {
      if (read.u8() !== 10) throw new TypeError("Expected a confirmed row");
      return {
        relation: read.u32(),
        id: rowId(read),
        field: read.u32(),
        writable: read.bool(),
      };
    }
    case 22:
      return { handle: rowId(read) };
    case 28: {
      const ref = readBlobRef(read);
      if (read.blob().length) throw new TypeError("Unexpected upload receipt");
      return ref;
    }
    default:
      throw new TypeError("Invalid value tag");
  }
}

function writeValue(write: FrameWriter, value: unknown, depth = 0): void {
  if (depth >= 32) throw new RangeError("Gesture nesting limit");
  if (value === undefined) {
    write.u8(0);
  } else if (typeof value === "boolean") {
    write.u8(1);
    write.bool(value);
  } else if (typeof value === "bigint") {
    if (BigInt.asIntN(64, value) !== value) {
      throw new RangeError("Gesture integer out of range");
    }
    write.u8(2);
    write.u64(BigInt.asUintN(64, value));
  } else if (typeof value === "number") {
    write.u8(3);
    write.f64(value);
  } else if (typeof value === "string") {
    write.u8(4);
    write.text(value);
  } else if (value instanceof Uint8Array) {
    write.u8(5);
    write.blob(new Uint8Array(value));
  } else if (value instanceof Map) {
    const fields: [number, unknown][] = [];
    for (const [field, item] of value) {
      if (
        typeof field !== "number" || !Number.isInteger(field) ||
        field < 0 || field > 0xffff_ffff
      ) {
        throw new RangeError("Invalid gesture record field");
      }
      fields.push([field, item]);
    }
    fields.sort(([a], [b]) => a - b);
    write.u8(9);
    write.list(fields, ([field, item]) => {
      write.u32(field);
      writeValue(write, item, depth + 1);
    });
  } else if (value instanceof UploadedFile) {
    value.write(write);
  } else if (Array.isArray(value)) {
    write.u8(8);
    write.list(value, (item: unknown) => writeValue(write, item, depth + 1));
  } else {
    throw new RangeError("Unsupported gesture value");
  }
}

function change(read: FrameReader): Change {
  const before = () => {
    const key = optional(read, () => rowId(read));
    return key === undefined ? {} : { before: key };
  };
  switch (read.u8()) {
    case 0:
      return {
        kind: "Mount",
        instance: read.u32(),
        templateKey: { planHash: rowId(read), templateId: read.u32() },
        parent: parent(read),
      };
    case 1:
      return { kind: "Unmount", instance: instance(read) };
    case 2:
      return {
        kind: "SetHole",
        instance: instance(read),
        hole: read.u32(),
        value: value(read),
      };
    case 3:
      return {
        kind: "SetRegion",
        instance: instance(read),
        region: read.u32(),
        arm: optional(read, () => read.u32()),
      };
    case 4:
      return {
        kind: "ListInsert",
        list: listRef(read),
        key: rowId(read),
        ...before(),
        item: read.u32(),
      };
    case 5:
      return {
        kind: "ListMove",
        list: listRef(read),
        key: rowId(read),
        ...before(),
      };
    case 6:
      return { kind: "ListRemove", list: listRef(read), key: rowId(read) };
    case 7:
      return {
        kind: "Rekey",
        list: listRef(read),
        from: rowId(read),
        to: rowId(read),
      };
    case 8:
      return {
        kind: "Refused",
        event: optional(read, () => read.identifier()),
        reason: readReason(read).reason,
      };
    case 9:
      return {
        kind: "Minimum",
        instance: instance(read),
        slot: read.u32(),
        text: optional(read, () => read.text()),
      };
    case 11:
      return {
        kind: "Refused",
        event: undefined,
        reason: { class: "handler", detail: read.text() },
      };
    case 12:
      return { kind: "Refused", event: undefined, reason: changedReview };
    case 13:
      return { kind: "Baseline" };
    case 14: {
      const list = listRef(read);
      const reason = optional(read, () => read.u8());
      if (reason !== undefined && reason > 4) {
        throw new TypeError("Invalid list reason");
      }
      return {
        kind: "ListReason",
        list,
        // A pending or a syncing list still loads.
        reason: reason === undefined
          ? undefined
          : reason < 2
          ? "loading"
          : "failed",
      };
    }
    case 15:
      return { kind: "Refused", event: undefined, reason: textLost };
    case 16:
      return { kind: "ViewRefused", subId: read.u32() };
    case 17:
      return { kind: "Ended", subId: read.u32() };
    case 18:
      return { kind: "Unreturned", event: read.identifier() };
    case 19: {
      const event = decodeClientMessage(read.blob());
      if (event.kind !== "event") throw new TypeError("Expected core event");
      return { kind: "Restated", event };
    }
    default:
      throw new TypeError("Invalid render command tag");
  }
}

function attribute(read: FrameReader): Attribute {
  switch (read.u8()) {
    case 0:
      return { kind: "Constant", value: read.u32() };
    case 1:
      return { kind: "Hole", hole: read.u32() };
    case 2:
      return { kind: "Hole", hole: read.u32(), shape: valueShape(read) };
    default:
      throw new TypeError("Invalid attribute tag");
  }
}

function argument(read: FrameReader): EventArgument {
  switch (read.u8()) {
    case 0:
      return { kind: "Column", field: read.u32() };
    case 1:
      return { kind: "Compute", function: read.u32() };
    case 2:
      return { kind: "Handle", name: read.text() };
    case 3:
      return { kind: "Constant", value: read.u32() };
    case 4:
      return { kind: "Payload", name: read.text() };
    default:
      throw new TypeError("Invalid argument tag");
  }
}

function binding(read: FrameReader): EventBinding {
  const tag = read.u8();
  let target: EventBinding["target"];
  switch (tag) {
    case 0:
      target = { kind: "Handler", handler: read.u32() };
      break;
    case 1:
      target = { kind: "VerbRef", reference: undefined };
      break;
    case 2:
      target = { kind: "FieldRef", reference: undefined };
      break;
    case 3:
      target = {
        kind: "Reviewed",
        handler: read.u32(),
        node: read.u32(),
        templateHash: rowId(read),
        discloses: read.list(() => read.u32()),
      };
      break;
    default:
      throw new TypeError("Invalid binding tag");
  }
  const argument_row_type = read.u32();
  const args = entries(read, () => read.u32(), () => argument(read));
  const lookups = read.list(() => ({
    query: read.u32(),
    parameters: entries(read, () => read.u32(), () => argument(read)),
  }));
  const session_reads = new Set(
    read.list(() => ({ relation: read.u32(), field: read.u32() })),
  );
  let prediction: EventBinding["prediction"];
  switch (read.u8()) {
    case 0:
      prediction = { kind: "ConfirmedOnly" };
      break;
    case 1:
      prediction = {
        kind: "Predict",
        holes: new Set(read.list(() => read.u32())),
      };
      break;
    case 2:
      prediction = { kind: "SessionLocal" };
      break;
    default:
      throw new TypeError("Invalid prediction tag");
  }
  return {
    target,
    argument_row_type,
    arguments: args,
    prediction,
    lookups,
    session_reads,
  };
}

function valueShape(read: FrameReader, depth = 0): ValueShape {
  if (depth >= 32) throw new RangeError("Value type too deep");
  return {
    name: read.text(),
    kind: read.text(),
    fields: read.list(() => valueShape(read, depth + 1)),
  };
}

function guestFile(read: FrameReader) {
  return {
    specifier: read.text(),
    path: read.text(),
    hash: rowId(read),
    size: read.u32(),
    type: read.text(),
  };
}

function node(read: FrameReader, depth = 0): TemplateNode {
  if (depth >= 64) throw new RangeError("Template nesting too deep");
  const children = () => read.list(() => node(read, depth + 1));
  const tag = read.u8();
  switch (tag) {
    case 0:
    case 7: {
      const name = read.text();
      const attributes = entries(
        read,
        () => read.text(),
        () => attribute(read),
      );
      const events = entries(read, () => read.text(), () => binding(read));
      return tag === 0
        ? {
          kind: "Element",
          tag: name,
          attributes,
          events,
          children: children(),
        }
        : {
          kind: "Component",
          component: name,
          properties: attributes,
          events,
          children: children(),
        };
    }
    case 1:
      return { kind: "Text", value: read.text() };
    case 2:
      return { kind: "Hole", hole: read.u32() };
    case 3: {
      const selector = read.u32();
      const arms = entries(read, () => read.u32(), () => read.u32());
      const fallback = optional(read, () => read.u32());
      return {
        kind: "Region",
        selector,
        arms,
        ...(fallback === undefined ? {} : { default: fallback }),
      };
    }
    case 10: {
      const view = read.u32();
      const item = read.u32();
      const windowId = read.u32();
      if (!windowId) throw new RangeError("Invalid list window");
      return { kind: "List", view, item, windowId, key: undefined };
    }
    case 5:
      return { kind: "Application", sub_plan: read.u32(), bindings: new Map() };
    case 6:
      return { kind: "Fragment", children: children() };
    case 8:
      return {
        kind: "MemberView",
        member: read.u32(),
        interface: read.u32(),
        view: read.u32(),
      };
    case 9: {
      const version = read.u32();
      const document = guestFile(read);
      const script = guestFile(read);
      const assets = new Map(
        read.list(() => guestFile(read)).map((file) => [file.path, file]),
      );
      const grants = read.list(() => {
        const grant = read.text();
        if (
          grant !== "gamepad" && grant !== "pointer-lock" &&
          grant !== "autoplay"
        ) throw new TypeError("Invalid guest grant");
        return grant;
      });
      const bindings = read.list(() => ({
        kind: read.text(),
        name: read.text(),
        hole: optional(read, () => read.u32()),
        shape: valueShape(read),
      }));
      const events = entries(read, () => read.text(), () => binding(read));
      return {
        kind: "Guest",
        version,
        document,
        script,
        assets,
        grants,
        bindings,
        events,
      };
    }
    default:
      throw new TypeError("Invalid template node tag");
  }
}

function sink(read: FrameReader): SinkClass {
  switch (read.u8()) {
    case 0:
      return { kind: "Text" };
    case 1:
      return { kind: "Attribute" };
    case 2:
      return { kind: "Url" };
    case 3:
      return { kind: "Style" };
    case 4:
      return { kind: "Trusted", policy: read.u32() };
    case 5:
      return { kind: "ComponentProperty", property: read.text() };
    case 6:
      return { kind: "BlobSource" };
    case 7:
      return { kind: "InsideLink" };
    case 8:
      return { kind: "OutsideLink" };
    case 9:
      return { kind: "Title" };
    default:
      throw new TypeError("Invalid sink tag");
  }
}

function hole(read: FrameReader): Hole {
  return { field: read.u32(), ty: read.u32(), sink: sink(read) };
}

/** The first image authenticates only the render batch. Deadlines and
 * presence publications belong to the client that performed the tick. */
export function initialChanges(payload: Bytes): Bytes {
  const reader = new FrameReader(payload, "payload");
  batch(reader);
  return payload.subarray(0, payload.length - reader.rest().length);
}

function batch(read: FrameReader): RenderBatch {
  const templates = read.list(() => {
    const key = { planHash: rowId(read), templateId: read.u32() };
    const view = read.u32();
    const root = node(read);
    const holes = entries(read, () => read.u32(), () => hole(read));
    const constants = entries(read, () => read.u32(), () => value(read));
    for (let left = read.u32(); left > 0; left--) {
      const id = read.u32();
      const hole = holes.get(id);
      if (!hole) throw new TypeError("Unknown hole");
      const cases = new Map(hole.cases).set(read.u32(), read.text());
      holes.set(id, { ...hole, cases });
    }
    return { key, definition: { view, root, holes }, constants };
  });
  return { templates, changes: read.list(() => change(read)) };
}

function rowIdentity(id: unknown): id is string {
  return typeof id === "string" && /^[0-9a-f]{64}$/.test(id);
}

function unsigned(value: unknown): value is number {
  return typeof value === "number" && Number.isInteger(value) && value >= 0 &&
    value <= 0xffffffff;
}

/** Encodes renderer references. The core resolves them against the mount. */
function writeHandle(write: FrameWriter, value: unknown): void {
  if (value && typeof value === "object") {
    if ("handle" in value && rowIdentity(value.handle)) {
      write.u8(22);
      write.bytes(Uint8Array.fromHex(value.handle));
      return;
    }
    if (
      "relation" in value && unsigned(value.relation) && "id" in value &&
      rowIdentity(value.id)
    ) {
      if ("field" in value) {
        if (
          !unsigned(value.field) || !("writable" in value) ||
          typeof value.writable !== "boolean"
        ) {
          write.u8(0);
          return;
        }
        write.u8(21);
        write.u8(10);
        write.u32(value.relation);
        write.bytes(Uint8Array.fromHex(value.id));
        write.u32(value.field);
        write.bool(value.writable);
        return;
      }
      write.u8(10);
      write.u32(value.relation);
      write.bytes(Uint8Array.fromHex(value.id));
      return;
    }
  }
  write.u8(0);
}

function gestures(
  write: FrameWriter,
  values: Readonly<Record<string, unknown>>,
  encode: (write: FrameWriter, value: unknown) => void,
) {
  write.list(Object.entries(values), ([name, value]) => {
    write.text(name);
    encode(write, value);
  });
}

function publications(render: RenderBatch, tail: Bytes): RenderBatch {
  if (!tail.length) return render;
  const r = new FrameReader(tail, "payload");
  const publications = r.list(() => {
    const subId = r.u32();
    const room = {
      space: r.bytes(32).toHex(),
      ownerKind: "instance" as const,
      owner: r.bytes(32).toHex(),
      field: r.u32(),
      channel: r.bool() ? "caret" as const : "field" as const,
    };
    const label = r.blob();
    const value = r.bool() ? r.blob() : undefined;
    const membership = { kind: "present" as const, subId, room };
    return label.length ? { ...membership, label, value } : membership;
  });
  r.end();
  return { ...render, publications };
}

/** Encodes and decodes the browser core's v1 payloads for RowClientHost. */
export const browserCoreCodec: HostCoreCodec = {
  encodeGesture(event: RenderEvent, behind = 0, waited = 0): Bytes {
    const write = new FrameWriter();
    writeInstance(write, event.instance);
    write.u32(event.bindingIndex);
    write.text(event.eventType);
    gestures(write, event.handles, writeHandle);
    gestures(write, event.payload ?? {}, writeValue);
    write.u32(behind);
    write.u32(waited);
    return write.finish();
  },

  encodeLocate(painted): Bytes {
    const write = new FrameWriter();
    write.u64(0xffff_ffff_ffff_fffdn);
    write.list(painted, (instance) => writeInstance(write, instance));
    return write.finish();
  },

  decodeLocate(payload) {
    const read = new FrameReader(payload, "payload");
    const places = read.list(() =>
      optional(read, () => ({
        subId: read.u32(),
        space: read.identifier(),
        instance: read.identifier(true),
        path: read.list(() => ({
          template: read.u32(),
          row: rowId(read),
          slot: read.u32(),
        })),
        planHash: rowId(read),
        view: read.u32(),
        template: read.u32(),
        row: optional(read, () => rowId(read)),
      }))
    );
    read.end();
    return places;
  },

  decodeSubmit(payload: Bytes): SubmitResult {
    const read = new FrameReader(payload, "payload");
    const render = batch(read);
    const outcome = read.u8();
    if (outcome === 0) return publications(render, read.rest());
    if (outcome > 2) throw new TypeError("Invalid gesture outcome");
    const subId = read.u32();
    if (outcome === 2) {
      const wait = {
        subId,
        number: read.u32(),
        id: read.identifier(),
        repeats: read.bool(),
        earlier: read.list(() => read.identifier()),
      };
      return { ...publications(render, read.rest()), wait };
    }
    const event = decodeClientMessage(read.blob());
    if (event.kind !== "event") throw new TypeError("Expected core event");
    const independentOf = read.list(() => read.identifier());
    const unanswered = read.bool();
    return {
      ...publications(render, read.rest()),
      subId,
      event,
      independentOf,
      unanswered,
    };
  },

  decodeChanges(payload: Bytes): RenderBatch {
    const read = new FrameReader(payload, "payload");
    const render = batch(read);
    const tail = read.rest();
    if (!tail.length) return render;
    const deadline = new FrameReader(tail, "payload");
    const time = deadline.u64();
    const deadlineMs = time === 0xffffffffffffffffn
      ? undefined
      : Number(time) * 1000;
    return publications({ ...render, deadlineMs }, deadline.rest());
  },

  encodeDelivery(bytes, ordinal, mode, recovered) {
    return deliveryFragment(
      bytes,
      ({
        live: 0,
        answer: 0x60,
        answerWithMounts: 0x70,
        mountReuse: 0x50,
        replacement: 0x10,
        replay: 0x20,
        windowRefusal: 0x30,
      })[mode],
      ordinal,
      recovered,
    );
  },

  decodeDelivery(payload, ordinal, cancel) {
    const read = new FrameReader(payload, "payload");
    if (read.u64() !== ordinal) {
      throw new Error("Core delivery acknowledgment mismatch");
    }
    const hashes = read.list(() => rowId(read));
    const rest = read.rest();
    if (rest.length) {
      const cancellations = new FrameReader(rest, "payload");
      const ids = cancellations.list(() => cancellations.identifier());
      cancellations.end();
      for (const id of ids) cancel?.(id);
    }
    if (hashes.some((hash, index) => index > 0 && hashes[index - 1]! >= hash)) {
      throw new TypeError("Unsorted or duplicate plan hashes");
    }
    return hashes;
  },
};

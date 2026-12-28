/** Typed control arguments and checked initial UI deliveries used by both clients. */
import {
  encodeMessage,
  type FirstMessage,
  FrameReader,
  FrameWriter,
  type ResultValue,
  spaceArguments,
} from "../../src/protocol/mod.ts";
import { readValue } from "../../src/protocol/outcome.ts";
import { skipPredictionRow } from "../../src/protocol/rows.ts";
import type { RenderEvent } from "../../src/render/mod.ts";
import type { RowDriver } from "../../src/driver/mod.ts";

import { readCoreReply } from "../../src/protocol/binary.ts";
import { bindWasmCore } from "../../src/worker/mod.ts";
import { browserCoreCodec } from "../../../core/abi/browser-codec.ts";

/** Recompute a cold paint using the matching Wasm binary. Preserve the
 * failure stage when an admitted image cannot be mounted by the client.
 */
export async function coldPaint(first: FirstMessage, wasm: WebAssembly.Module) {
  const core = bindWasmCore((await WebAssembly.instantiate(wasm, {})).exports);
  let stage = "deliver";
  try {
    const frame = encodeMessage({ ...first, changes: undefined, seq: 1n });
    browserCoreCodec.decodeDelivery(
      readCoreReply(await core.deliver(frame)),
      1n,
    );
    stage = "tick";
    const bytes = readCoreReply(await core.tick(Date.now()));
    stage = "decode";
    const batch = browserCoreCodec.decodeChanges(bytes);
    return {
      bytes,
      edits: batch.changes.length,
      async submit(event: RenderEvent) {
        const reply = browserCoreCodec.decodeSubmit(
          readCoreReply(
            await core.submit(
              browserCoreCodec.encodeGesture(event),
              Date.now(),
            ),
          ),
        );
        if (!reply.event) {
          throw new Error("Gesture produced no directory event");
        }
        // Each cold core starts with the same event ordinal on this session.
        return {
          ...reply.event,
          clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
        };
      },
    };
  } catch (error) {
    const cause = error instanceof Error && error.cause !== undefined
      ? " (" + String(error.cause) + ")"
      : "";
    return { failure: stage + " " + String(error) + cause };
  }
}

/** Reads the visible edits after any rows supplied for prediction. */
export function visible(bytes: Uint8Array<ArrayBuffer>) {
  const r = new FrameReader(bytes, "payload");
  r.list(() => skipPredictionRow(r));
  const text: string[] = [], rows: string[] = [], refs: string[] = [];
  let count = 0;
  function label() {
    const id = r.u32();
    if (id > count) throw new Error("Missing label");
    if (id === count) {
      r.blob();
      count++;
    }
  }
  function collect(v: ResultValue) {
    if (v.kind === "text") text.push(v.value);
    if (v.kind === "ref") refs.push(v.value);
    if (v.kind === "record") v.fields.forEach(collect);
    if (v.kind === "array") {
      for (const item of v.items) if (item) collect(item);
    }
  }
  r.list(() => {
    r.u32();
    r.u32();
    r.list(() => {
      const tag = r.u8();
      if (tag === 3) return label();
      const id = r.bytes(32).toHex();
      if (tag === 1 || tag === 4) r.u32();
      if (tag === 1) return;
      if (tag !== 2 && tag !== 4) throw new Error("Unexpected initial edit");
      rows.push(id);
      if (r.bool()) label();
      r.list(() => {
        r.u32();
        if (!r.bool()) return;
        r.u8();
        if (r.bool()) collect(readValue(r));
        r.list(label);
        r.list(() => {
          refs.push(r.bytes(32).toHex());
          r.u32();
        });
      });
    });
  });
  r.end();
  return { text, rows, refs };
}

/** A real reference or scalar supplied to a single-argument survey verb. */
export type Argument =
  | { instance: string }
  | { row: string; relation: number }
  | boolean
  | string;

/** Uses the permanent field number and plan hash obtained on this connection. */
export async function invoke(
  driver: RowDriver,
  instance: string,
  name: string,
  arg: Argument,
) {
  const desc = await driver.describe(instance);
  const verb = desc.exports.find((e) => e.name === name);
  if (
    verb?.kind !== "verb" || verb.event.kind !== "record" ||
    verb.event.fields.length !== 1
  ) throw new Error("Missing verb " + name);
  const field = verb.event.fields[0].id;
  let args;
  if (typeof arg === "object") {
    const w = new FrameWriter("payload");
    w.u32(1);
    w.u32(field);
    if ("row" in arg) {
      w.u8(10);
      w.u32(arg.relation);
      w.bytes(Uint8Array.fromHex(arg.row));
    } else {
      await driver.describe(arg.instance);
      w.u8(22);
      w.bytes(Uint8Array.fromHex(arg.instance));
    }
    args = w.finish();
  } else {args = spaceArguments(
      new Map<number, ResultValue>([[
        field,
        typeof arg === "string"
          ? { kind: "text", value: arg }
          : { kind: "bool", value: arg },
      ]]),
    );}
  const result = await driver.call(verb.id, args, {
    instance,
    planHash: desc.planHash,
  });
  return result.kind === "committed"
    ? { kind: result.kind, minted: result.minted }
    : {
      kind: result.kind,
      reason: "reason" in result ? result.reason : undefined,
    };
}

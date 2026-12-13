/** Keeps direct session text copies in the browser core's local overlay. */

import type { HostCoreCodec } from "../host/mod.ts";
import { type EventMessage, FrameReader } from "../protocol/mod.ts";
import type { RenderEvent } from "../render/mod.ts";
import { trackEditReply } from "../render/renderer.ts";

/** Only a single text edit of a confirmed row can be a local refresh. */
function localRefresh(event: EventMessage, fields: [number, number][]) {
  // The reserved refresh handler has no durable invocation or pending prediction.
  // A single CRAB text value needs a count, row tag, relation, row ID,
  // field, text tag and length, followed by its UTF-16 code units.
  if (
    event.handler !== 0xffff_ffff || event.arguments.length !== 0 ||
    event.sessionValues.length < 50
  ) {
    return false;
  }
  const reader = new FrameReader(event.sessionValues, "payload");
  if (reader.u32() !== 1 || reader.u8() !== 10) return false;
  const relation = reader.u32();
  reader.bytes(32);
  const field = reader.u32();
  if (reader.u8() !== 4 || reader.u32() * 2 !== reader.rest().length) {
    return false;
  }
  return fields.some(([r, f]) => r === relation && f === field);
}

/**
 * The core has already applied the edit and overlaid its event captures.
 * A refresh would send the draft back to a server that validates deliveries
 * against session defaults. Keep every computed control and durable event.
 */
export function editorCodec(
  codec: HostCoreCodec,
  instance: string | undefined,
  fields?: [number, number][],
): HostCoreCodec {
  // The host serializes core calls. Only one gesture can await a reply.
  let pending: RenderEvent | undefined;
  return {
    ...codec,
    encodeGesture(gesture) {
      const bytes = codec.encodeGesture(gesture);
      pending = gesture;
      return bytes;
    },
    decodeSubmit(bytes) {
      const result = codec.decodeSubmit(bytes);
      if (pending) trackEditReply(pending, result.changes);
      pending = undefined;
      if (
        instance === undefined || !fields?.length ||
        !result.event || result.event.instance !== instance ||
        !localRefresh(result.event, fields)
      ) return result;
      const { changes, templates, deadlineMs } = result;
      return { changes, templates, deadlineMs };
    },
  };
}

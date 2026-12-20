/**
 * Plain evaluation of the chatbot's TitleGenerator. Each application owns one
 * instance and call site. The prompt contains only the first message's text.
 */

import { createHasher } from "@commonfabric/content-hash";
import { isPlainObject } from "@commonfabric/js-values/types";

import titleRequest from "./title.json" with { type: "json" };

type TextPart = { type: "text"; text: string } | { type: "image" };
type Content = string | readonly TextPart[];
type Class = "public" | "team" | "private";
type Result =
  | { state: "pending" }
  | { state: "ready"; title: string; integrity: "model" }
  | { state: "error"; reason: "ceiling" | "decode" };

type Send = (payload: string, settle: (data: unknown) => void) => void;

/** Frames the small-model binding and compact ModelRequest as in request_digest. */
function digest(payload: string) {
  const encoder = new TextEncoder();
  const parameters = encoder.encode(titleRequest.model);
  const length = new Uint8Array(8);
  new DataView(length.buffer).setBigUint64(0, BigInt(parameters.length));
  const hash = createHasher();
  hash.update(new Uint8Array(32).fill(6));
  hash.update(length);
  hash.update(parameters);
  hash.update(encoder.encode(payload));
  return hash.digest("base64url");
}

/** Shares a repeatable model request across readers of the same response key. */
export function generateObject(send: Send) {
  type Generation = { result: Result };
  const responses = new Map<string, Generation>();
  const current = new Map<string, Generation>();
  let bucket: number | undefined;

  function read(viewer: string) {
    return current.get(viewer)?.result;
  }

  return {
    /** Tracks one subscription through edits and one-second freshness buckets. */
    demand(
      viewer: string,
      label: Class,
      messages: readonly Content[],
      ms: number,
    ) {
      const first = messages[0] ?? "";
      const prompt = typeof first === "string" ? first : first.flatMap(
        (part) => part.type === "text" ? [part.text] : [],
      ).join("\n");
      const payload = JSON.stringify({ ...titleRequest, prompt });
      const id = digest(payload);
      const now = Math.floor(ms / 1000);
      if (bucket !== now) {
        // Readers still subscribed to older generations retain their own results.
        responses.clear();
        bucket = now;
      }
      const key = JSON.stringify([id, label]);
      const existing = responses.get(key);
      if (existing) {
        current.set(viewer, existing);
        return id;
      }
      const generation: Generation = { result: { state: "pending" } };
      responses.set(key, generation);
      current.set(viewer, generation);
      if (label === "private") {
        generation.result = { state: "error", reason: "ceiling" };
      } else {
        send(payload, (data) => {
          if (generation.result.state !== "pending") return;
          const title = isPlainObject(data) && !Object.hasOwn(data, "error") &&
              Object.hasOwn(data, "title") && typeof data.title === "string"
            ? data.title.trim()
            : "";
          generation.result = title && title.split(/\s+/).length <= 3
            ? { state: "ready", title, integrity: "model" }
            : { state: "error", reason: "decode" };
        });
      }
      return id;
    },

    /** Releases a subscription while retaining any reserved generation. */
    close(viewer: string) {
      current.delete(viewer);
    },

    /** Reads only the current key, even when a superseded request settles late. */
    read,

    /** Returns the placeholder while pending and on failure. */
    title(viewer: string) {
      const result = read(viewer);
      return result?.state === "ready" && result.title
        ? result.title
        : "Untitled Chat";
    },
  };
}

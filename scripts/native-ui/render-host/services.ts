/** Negotiated file and guest operations. All external I/O stays native. */

import type { GuestBounds } from "@commonfabric/pattern-language/guest";

import {
  type GuestSession,
  guestSessionWithTransport,
  type SubmitGuest,
} from "../../../runtime/client/src/guest/compiled.ts";
import { createGuestMountFromFiles } from "../../../runtime/client/src/guest/mount.ts";
import { UploadedFile } from "../../../runtime/client/src/protocol/blob.ts";
import type { FileSession } from "../../../runtime/client/src/render/files.ts";
import { browserCoreCodec } from "../../../runtime/core/abi/browser-codec.ts";

/** Each result belongs to one outstanding call in this WebView. */
export interface Result {
  kind: "result";
  id: number;
  status?: "committed" | "refused";
  data?: string;
  space?: string;
  hash?: string;
  mediaType?: string;
  size?: number;
  receipt?: string;
}

/** The native host supplies the limits of its authorized session. */
export interface GuestOptions {
  viewer: string;
  readOnly?: boolean;
  bounds: GuestBounds;
}

/** The render host owns ports and temporary files for one mounted reader. */
export function services(
  send: (message: object) => void,
  fail: () => void,
  hidden: () => boolean,
  allocate: () => number,
) {
  let closed = false;
  const calls = new Map<number, (value?: Result) => void>();
  let guests: GuestSession | undefined;

  function request(
    body: object,
    signal?: AbortSignal,
  ): Promise<Result | undefined> {
    if (closed || signal?.aborted || calls.size >= 128) {
      return Promise.resolve(undefined);
    }
    const id = allocate();
    return new Promise((resolve) => {
      const cancel = () => finish();
      function finish(value?: Result) {
        calls.delete(id);
        signal?.removeEventListener("abort", cancel);
        resolve(value);
      }
      calls.set(id, finish);
      signal?.addEventListener("abort", cancel, { once: true });
      send({ ...body, id });
    });
  }

  const files: FileSession = {
    async read(location, signal) {
      const result = await request({ kind: "file", location }, signal);
      if (result?.data === undefined || !result.mediaType) {
        throw new Error("File refused");
      }
      return new Blob([Uint8Array.fromBase64(result.data)], {
        type: result.mediaType,
      });
    },
    async upload(file, signal) {
      if (signal.aborted || closed || calls.size >= 128) {
        return "Upload refused";
      }
      if (file.size > 4 * 1024 * 1024) return "File is too large.";
      const mediaType = file.type || "application/octet-stream";
      const bytes = await file.arrayBuffer();
      if (signal.aborted || closed) return "Upload refused";
      const data = new Uint8Array(bytes).toBase64();
      const value = await request({ kind: "upload", mediaType, data }, signal);
      if (
        !value?.receipt || !value.hash || !value.space ||
        !/^[a-f0-9]{64}$/.test(value.hash) ||
        !/^[a-f0-9]{64}$/.test(value.space) ||
        value.size !== file.size || value.mediaType !== mediaType
      ) {
        return "Upload refused";
      }
      return new UploadedFile(file.name, {
        kind: "blob",
        hash: value.hash,
        space: value.space,
        size: BigInt(file.size),
        mediaType,
      }, Uint8Array.fromHex(value.receipt));
    },
  };

  const onGuest: SubmitGuest = async (event, signal, frame) => {
    if (!frame || !guests || hidden()) return { kind: "fault" };
    const data = browserCoreCodec.encodeGesture(event).toBase64();
    const result = await request({ kind: "guest", frame, data }, signal);
    if (result?.status === "committed") return { kind: "committed" };
    return { kind: "refused", class: "policy", reason: "Guest call refused" };
  };

  return {
    onGuest,
    files,
    enable({ viewer, bounds, readOnly }: GuestOptions) {
      const policy = document.querySelector<HTMLMetaElement>("meta[http-equiv]")
        ?.content;
      const nonce = policy?.match(/'nonce-([A-Za-z0-9+/_-]{22,}={0,2})'/)?.[1];
      if (!nonce || !viewer || !bounds) {
        throw new Error("Missing guest configuration");
      }
      guests = guestSessionWithTransport(
        viewer,
        fail,
        () => bounds,
        (hash) =>
          createGuestMountFromFiles(hash, async (plan, specifier) => {
            const value = await request({ kind: "asset", plan, specifier });
            if (value?.data === undefined) throw new Error("Asset refused");
            return Uint8Array.fromBase64(value.data);
          }, nonce),
      );
      if (readOnly) {
        guests.allows = (node) =>
          node.version === 1 && !node.grants.length && !node.assets.size &&
          !node.events.size && node.bindings.every((binding) =>
            binding.kind === "input" && binding.shape.kind === "string" &&
            binding.hole !== undefined
          );
      }
    },
    get guests() {
      return guests;
    },
    resolve(message: Result) {
      calls.get(message.id)?.(message);
    },
    close() {
      closed = true;
      guests?.retire();
      for (const cancel of calls.values()) cancel();
    },
  };
}

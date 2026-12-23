/** Session-bound uploads and reference-addressed file display (CLIENT-92). */

import { type BlobRef, UploadedFile } from "../protocol/blob.ts";
import type { DomElement, DomNode } from "./dom.ts";

/** The view coordinates of one cleared file source. */
export interface FileLocation {
  readonly view: number;
  readonly row: string;
  readonly column: number;
  readonly path?: readonly number[];
}

/**
 * How often a read repeats a request that the server could not decide. The
 * server itself waits for the busy input before it answers each one.
 */
const MAX_REPEATS = 5;

/** Waits for `seconds`, or rejects when `signal` aborts. */
function pause(seconds: number, signal: AbortSignal): Promise<void> {
  signal.throwIfAborted();
  const { promise, resolve, reject } = Promise.withResolvers<void>();
  const timer = setTimeout(resolve, seconds * 1000);
  const abort = () => {
    clearTimeout(timer);
    reject(signal.reason);
  };
  signal.addEventListener("abort", abort, { once: true });
  return promise.finally(() => signal.removeEventListener("abort", abort));
}

/** Keeps the bearer token in the authenticated host for one mounted instance. */
export function fileSession(
  base: URL,
  token: string,
  space: string,
  instance: string,
) {
  const origin = base.origin;
  const post = (
    path: string,
    contentType: string,
    body: File | string,
    signal: AbortSignal,
  ) =>
    fetch(new URL(path, origin), {
      method: "POST",
      headers: {
        "Authorization": "Bearer " + token,
        "Content-Type": contentType,
        "X-CF-Space": space,
      },
      cache: "no-store",
      redirect: "error",
      credentials: "omit",
      referrerPolicy: "no-referrer",
      body,
      signal,
    });
  return {
    async upload(file: File, signal: AbortSignal) {
      const type = file.type || "application/octet-stream";
      const response = await post("/api/upload", type, file, signal);
      if (!response.ok) {
        if (response.status === 413) return "File is too large.";
        if (response.status === 403) return "Upload is not permitted.";
        if (response.status === 429) return "Upload quota exceeded.";
        return "Upload refused (" + response.status + ").";
      }
      const { hash, mediaType, size, receipt } = await response.json();
      if (
        typeof hash !== "string" || !/^[a-f0-9]{64}$/.test(hash) ||
        typeof receipt !== "string" || !receipt ||
        size !== file.size || mediaType !== type
      ) {
        throw new TypeError("Invalid upload receipt");
      }
      return new UploadedFile(file.name, {
        kind: "blob",
        space,
        hash,
        mediaType,
        size: BigInt(size),
      }, Uint8Array.fromHex(receipt));
    },
    async read(location: FileLocation, signal: AbortSignal) {
      const body = JSON.stringify({ space, instance, ...location });
      for (let repeats = 0;; repeats++) {
        const response = await post(
          "/api/fetch",
          "application/json",
          body,
          signal,
        );
        if (response.ok) return response.blob();
        await response.body?.cancel();
        if (response.status !== 503 || repeats === MAX_REPEATS) {
          throw new Error("File unavailable");
        }
        // An input of the page cannot be read yet (EFFECT-59). The server
        // names the delay, and a retired source aborts the signal.
        await pause(Number(response.headers.get("Retry-After") ?? 1), signal);
      }
    },
  };
}

/** The renderer receives access to the two operations, never the session token. */
export type FileSession = ReturnType<typeof fileSession>;

/** Converts each completed selection into at most one core gesture. */
export function bindPicker(
  element: DomElement,
  session: FileSession | undefined,
  send: (files: UploadedFile[]) => void,
) {
  const controller = new AbortController();
  const { signal } = controller;
  let busy = false;
  const pick = async (event: Event) => {
    if (
      busy || !Object.is(event.target, element) ||
      !(event instanceof CustomEvent)
    ) return;
    const files: unknown = event.detail?.files;
    if (
      !Array.isArray(files) || !files.length ||
      !files.every((file) => file instanceof File)
    ) return;
    busy = true;
    const errors: string[] = [];
    const accepted: UploadedFile[] = [];
    const display = (progress: string) =>
      Reflect.set(element, "transfer", { progress, errors: [...errors] });
    try {
      for (const [index, file] of files.entries()) {
        if (signal.aborted) return;
        display("Uploading " + (index + 1) + " of " + files.length);
        try {
          const result = session
            ? await session.upload(file, signal)
            : "Uploads unavailable.";
          if (typeof result === "string") {
            errors.push(file.name + " — " + result);
          } else accepted.push(result);
        } catch {
          errors.push(file.name + " — Upload failed.");
        }
      }
      if (!signal.aborted && accepted.length) send(accepted);
    } finally {
      if (!signal.aborted) display("");
      busy = false;
    }
  };
  element.addEventListener("cf-files", pick);
  return () => {
    controller.abort();
    element.removeEventListener("cf-files", pick);
  };
}

/** Clears stale sources and revokes each location when its element is retired. */
export function fileWriter(
  node: DomNode,
  name: string | undefined,
  session: FileSession | undefined,
  locate: () => FileLocation,
) {
  const element = node as DomElement;
  const tag = element.localName;
  const download = tag === "cf-file";
  if (
    name !== "src" || (!download && !["img", "audio", "video"].includes(tag))
  ) {
    return { write: () => false };
  }
  let pending: AbortController | undefined;
  let url: string | undefined;
  const clear = () => {
    pending?.abort();
    if (url) URL.revokeObjectURL(url);
    url = undefined;
    if (download) Reflect.set(element, "downloadUrl", "");
    else element.removeAttribute("src");
  };
  clear();

  async function load(
    ref: Pick<BlobRef, "size" | "mediaType">,
    signal: AbortSignal,
  ) {
    // A list's holes can arrive before ListInsert gives the item its row.
    await Promise.resolve();
    if (signal.aborted || !session) return;
    try {
      const file = await session.read(locate(), signal);
      if (signal.aborted) return;
      if (BigInt(file.size) !== ref.size || file.type !== ref.mediaType) {
        throw new Error("File changed");
      }
      // A download cannot double as a navigable HTML or SVG document.
      const source =
        download || !file.type.startsWith((tag === "img" ? "image" : tag) + "/")
          ? file.slice(0, file.size, "application/octet-stream")
          : file;
      url = URL.createObjectURL(source);
      if (download) Reflect.set(element, "downloadUrl", url);
      else element.setAttribute("src", url);
    } catch {
      if (signal.aborted) return;
      clear();
      if (download) {
        Reflect.set(element, "transfer", {
          progress: "",
          errors: ["File unavailable."],
        });
      }
    }
  }

  return {
    write(value: unknown) {
      clear();
      if (download) Reflect.set(element, "transfer", undefined);
      if (value === undefined) return true;
      if (
        !value || typeof value !== "object" || !("kind" in value) ||
        value.kind !== "blob" || !("size" in value) ||
        typeof value.size !== "bigint" ||
        !("mediaType" in value) || typeof value.mediaType !== "string"
      ) return false;
      pending = new AbortController();
      void load(
        { size: value.size, mediaType: value.mediaType },
        pending.signal,
      );
      return true;
    },
    dispose: clear,
  };
}

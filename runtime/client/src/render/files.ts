/** Session-bound uploads and reference-addressed file display (CLIENT-92). */

import { type BlobRef, UploadedFile } from "../protocol/blob.ts";
import type { DomElement, DomNode } from "./dom.ts";

/**
 * How often a read asks for a file while the server says to ask again. The
 * waits double from one second, so that the read lasts for at least a minute.
 */
const READ_ATTEMPTS = 7;

/** Waits for `ms` milliseconds, or rejects when aborted. */
function delay(ms: number, signal: AbortSignal) {
  return new Promise<void>((resolve, reject) => {
    const stop = () => {
      clearTimeout(timer);
      reject(signal.reason);
    };
    const timer = setTimeout(() => {
      signal.removeEventListener("abort", stop);
      resolve();
    }, ms);
    if (signal.aborted) stop();
    else signal.addEventListener("abort", stop, { once: true });
  });
}

/** The view coordinates of one cleared file source. */
export interface FileLocation {
  readonly view: number;
  readonly row: string;
  readonly column: number;
  readonly path?: readonly number[];

  /** The file there. The server does not know a view that the page computes. */
  readonly file?: Pick<BlobRef, "space" | "hash" | "mediaType">;
}

/** The picture types that the server stores from an address, with extensions. */
const PICTURES = new Map([
  ["image/gif", ".gif"],
  ["image/jpeg", ".jpg"],
  ["image/png", ".png"],
  ["image/webp", ".webp"],
]);

/**
 * Keeps the bearer token in the authenticated host for one mounted instance.
 * Each request, and each repeat of one, carries what `token` returns then. A
 * view can move to a new session, and the server refuses the old one's token.
 * `takesNames` says whether that session's server offers `computed-files`. Only
 * such a server takes the name of a file in a request.
 */
export function fileSession(
  base: URL,
  token: () => string,
  space: string,
  instance: string,
  takesNames: () => boolean,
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
        "Authorization": "Bearer " + token(),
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
  // Checks a receipt before a gesture carries it.
  const received = async (
    response: Response,
    admit: (mediaType: string, size: number) => string | undefined,
  ) => {
    const { hash, mediaType, size, receipt } = await response.json();
    const name = typeof mediaType === "string" && Number.isSafeInteger(size)
      ? admit(mediaType, size)
      : undefined;
    if (
      name === undefined ||
      typeof hash !== "string" || !/^[a-f0-9]{64}$/.test(hash) ||
      typeof receipt !== "string" || !receipt
    ) {
      throw new TypeError("Invalid upload receipt");
    }
    return new UploadedFile(name, {
      kind: "blob",
      space,
      hash,
      mediaType,
      size: BigInt(size),
    }, Uint8Array.fromHex(receipt));
  };
  return {
    async upload(file: File, signal: AbortSignal) {
      const type = file.type || "application/octet-stream";
      const response = await post("/api/upload", type, file, signal);
      if (!response.ok) {
        if (response.status === 413) return "File is too large.";
        if (response.status === 500) {
          return "The server could not store the file.";
        }
        if (response.status === 403) return "Upload is not permitted.";
        if (response.status === 429) return "Upload quota exceeded.";
        return "Upload refused (" + response.status + ").";
      }
      return received(
        response,
        (mediaType, size) =>
          size === file.size && mediaType === type ? file.name : undefined,
      );
    },
    /**
     * Asks the server to store the picture at `address`. The address goes in
     * the body, and the name that the pattern receives says only the type.
     */
    async add(address: string, signal: AbortSignal) {
      // The server takes an ASCII address without a fragment.
      const url = URL.canParse(address) ? new URL(address) : undefined;
      if (!url || !["http:", "https:"].includes(url.protocol)) {
        return "Enter an address that begins with https://.";
      }
      url.hash = "";
      const response = await post(
        "/api/upload/address",
        "application/json",
        JSON.stringify({ address: url.href }),
        signal,
      );
      if (!response.ok) {
        if (response.status === 500) {
          return "The server could not store the file.";
        }
        if (response.status === 403) return "Upload is not permitted.";
        if (response.status === 413) return "The picture is too large.";
        if (response.status === 415) {
          return "The address is not a PNG, JPEG, GIF or WebP picture.";
        }
        if (response.status === 422) return "The address could not be loaded.";
        if (response.status === 429) {
          return "Too many uploads. Try again later.";
        }
        return "Upload refused (" + response.status + ").";
      }
      return received(response, (mediaType, size) => {
        const extension = size > 0 ? PICTURES.get(mediaType) : undefined;
        return extension && "Picture" + extension;
      });
    },
    async read({ file, ...place }: FileLocation, signal: AbortSignal) {
      for (let attempt = 1;; attempt++) {
        const location = takesNames() ? { ...place, file } : place;
        const body = JSON.stringify({ space, instance, ...location });
        const response = await post(
          "/api/fetch",
          "application/json",
          body,
          signal,
        );
        if (response.ok) return response.blob();
        const named = Number(response.headers.get("Retry-After"));
        if (response.status !== 503 || !named || attempt === READ_ATTEMPTS) {
          throw new Error("File unavailable");
        }
        await response.body?.cancel();
        await delay(Math.max(named, 2 ** (attempt - 1)) * 1000, signal);
      }
    },
  };
}

/** The renderer receives access to these operations, never the session token. */
export type FileSession = ReturnType<typeof fileSession>;

/** One file of a gesture, with the words that describe its transfer. */
interface Transfer {
  readonly name: string;
  readonly progress: string;
  load(session: FileSession): Promise<UploadedFile | string>;
}

/**
 * Converts each completed selection, and each picture that the person adds by
 * its address, into at most one core gesture. The address goes from the
 * picker's own field to the session. No event or attribute has it, so the
 * pattern cannot supply it, read it or submit it (CLIENT-92).
 */
export function bindPicker(
  element: Pick<DomElement, "addEventListener" | "removeEventListener">,
  session: FileSession | undefined,
  send: (files: UploadedFile[]) => void,
) {
  const controller = new AbortController();
  const { signal } = controller;
  let busy = false;
  // Returns whether every file was accepted.
  const transfer = async (transfers: readonly Transfer[]) => {
    if (busy || signal.aborted) return false;
    busy = true;
    const errors: string[] = [];
    const accepted: UploadedFile[] = [];
    const display = (progress: string) =>
      Reflect.set(element, "transfer", { progress, errors: [...errors] });
    try {
      for (const { name, progress, load } of transfers) {
        if (signal.aborted) return false;
        display(progress);
        try {
          const result = session ? await load(session) : "Uploads unavailable.";
          if (typeof result === "string") errors.push(name + " — " + result);
          else accepted.push(result);
        } catch {
          errors.push(name + " — Upload failed.");
        }
      }
      if (signal.aborted) return false;
      if (accepted.length) send(accepted);
      return !errors.length;
    } finally {
      if (!signal.aborted) display("");
      busy = false;
    }
  };
  const pick = (event: Event) => {
    if (!Object.is(event.target, element) || !(event instanceof CustomEvent)) {
      return;
    }
    const files: unknown = event.detail?.files;
    if (
      !Array.isArray(files) || !files.length ||
      !files.every((file) => file instanceof File)
    ) return;
    void transfer(files.map((file: File, index) => ({
      name: file.name,
      progress: "Uploading " + (index + 1) + " of " + files.length,
      load: (session) => session.upload(file, signal),
    })));
  };
  element.addEventListener("cf-files", pick);
  if (session) {
    Reflect.set(element, "addPicture", (address: string) =>
      transfer([{
        name: "Picture",
        progress: "Adding the picture",
        load: (session) => session.add(address, signal),
      }]));
  }
  return () => {
    controller.abort();
    element.removeEventListener("cf-files", pick);
    Reflect.set(element, "addPicture", undefined);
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
    { size, ...ref }: Pick<BlobRef, "space" | "hash" | "size" | "mediaType">,
    signal: AbortSignal,
  ) {
    // A list's holes can arrive before ListInsert gives the item its row.
    await Promise.resolve();
    if (signal.aborted || !session) return;
    try {
      const file = await session.read({ ...locate(), file: ref }, signal);
      if (signal.aborted) return;
      if (BigInt(file.size) !== size || file.type !== ref.mediaType) {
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
        !("mediaType" in value) || typeof value.mediaType !== "string" ||
        !("space" in value) || typeof value.space !== "string" ||
        !("hash" in value) || typeof value.hash !== "string"
      ) return false;
      pending = new AbortController();
      const { space, hash, size, mediaType } = value;
      void load({ space, hash, size, mediaType }, pending.signal);
      return true;
    },
    dispose: clear,
  };
}

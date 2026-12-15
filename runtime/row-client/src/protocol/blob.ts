/** The metadata shared by stored values and client upload arguments. */

import type { Bytes, FrameReader, FrameWriter } from "./binary.ts";

/** The owning space scopes the reference. Only the host sees its digest. */
export interface BlobRef {
  readonly kind: "blob";
  readonly space: string;
  readonly hash: string;
  readonly size: bigint;
  readonly mediaType: string;
}

function mediaType(type: string): string {
  if (!/^[\x20-\x7e]{1,255}$/.test(type)) {
    throw new TypeError("Invalid media type");
  }
  return type;
}

/** Reads the common part of a stored reference and an upload argument. */
export function readBlobRef(r: FrameReader): BlobRef {
  return {
    kind: "blob",
    space: r.bytes(32).toHex(),
    hash: r.bytes(32).toHex(),
    size: r.u64(),
    mediaType: mediaType(
      new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(
        r.blob(),
      ),
    ),
  };
}

/** Writes the same metadata under both the storage and gesture tags. */
export function writeBlobRef(w: FrameWriter, ref: BlobRef): void {
  const digest = /^[a-f0-9]{64}$/;
  if (
    !digest.test(ref.space) || !digest.test(ref.hash) ||
    BigInt.asUintN(64, ref.size) !== ref.size
  ) {
    throw new TypeError("Invalid file reference");
  }
  w.bytes(Uint8Array.fromHex(ref.space));
  w.bytes(Uint8Array.fromHex(ref.hash));
  w.u64(ref.size);
  w.blob(new TextEncoder().encode(mediaType(ref.mediaType)));
}

/** A file picked on this device, with its receipt kept outside the DOM. */
export class UploadedFile {
  readonly #name: string;
  readonly #file: BlobRef;
  readonly #receipt: Bytes;

  /** Constructs an instance for one successful upload. */
  constructor(name: string, file: BlobRef, receipt: Bytes) {
    this.#name = name;
    this.#file = file;
    this.#receipt = receipt;
  }

  /** Writes the file and name in the event record's field order. */
  write(w: FrameWriter) {
    w.u8(9);
    w.u32(2);
    w.u32(0);
    w.u8(28);
    writeBlobRef(w, this.#file);
    w.blob(this.#receipt);
    w.u32(1);
    w.u8(4);
    w.text(this.#name);
  }
}

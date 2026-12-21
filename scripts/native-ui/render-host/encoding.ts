/** Supplies the byte conversions used by the renderer in older system WebViews. */

import { decodeBase64, encodeBase64 } from "@std/encoding/base64";
import { decodeHex, encodeHex } from "@std/encoding/hex";

// This document only uses the standard, padded base64 alphabet.
if (!Uint8Array.fromBase64) {
  Object.defineProperty(Uint8Array, "fromBase64", { value: decodeBase64 });
  Object.defineProperty(Uint8Array.prototype, "toBase64", {
    value(this: Uint8Array) {
      return encodeBase64(this);
    },
  });
}
if (!Uint8Array.fromHex) {
  Object.defineProperty(Uint8Array, "fromHex", { value: decodeHex });
  Object.defineProperty(Uint8Array.prototype, "toHex", {
    value(this: Uint8Array) {
      return encodeHex(this);
    },
  });
}

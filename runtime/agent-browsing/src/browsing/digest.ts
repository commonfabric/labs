/** Canonical evidence shared by search releases and stated needs. */
import { encodeHex } from "@std/encoding/hex";

import { sha256 } from "@commonfabric/content-hash";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { utf8SortedKeysOf } from "@commonfabric/text/utf8";

/**
 * SHA-256, as hex, of `value` as canonical JSON. Keys follow UTF-8 byte
 * order, patterns contribute their source, and undefined properties drop out.
 */
export const digestOfValue = (value: unknown): string =>
  encodeHex(sha256(new TextEncoder().encode(canonical(value))));

/** Write keys directly so JSON.stringify cannot reorder integer property names. */
function canonical(value: unknown): string | undefined {
  if (value instanceof RegExp) return JSON.stringify(value.source);
  if (Array.isArray(value)) {
    const items = Array.from(value, (item) => canonical(item) ?? "null");
    return "[" + items.join(",") + "]";
  }
  if (!isObjectNotArray(value)) return JSON.stringify(value);
  const fields: string[] = [];
  for (const key of utf8SortedKeysOf(value)) {
    const member = canonical(value[key]);
    if (member !== undefined) fields.push(JSON.stringify(key) + ":" + member);
  }
  return "{" + fields.join(",") + "}";
}

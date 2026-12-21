/** Canonical evidence shared by search releases and stated needs. */
import { encodeHex } from "@std/encoding/hex";

import { sha256 } from "@commonfabric/content-hash";
import { isObjectNotArray } from "@commonfabric/js-values/types";

/**
 * SHA-256, as hex, of `value` as canonical JSON: keys in order, and nothing
 * for a property that holds `undefined`.
 */
export const digestOfValue = (value: unknown): string =>
  encodeHex(sha256(new TextEncoder().encode(JSON.stringify(canonical(value)))));

/** Helper for {@link digestOfValue}, which orders the keys of every object. */
const canonical = (value: unknown): unknown =>
  Array.isArray(value)
    ? value.map(canonical)
    : isObjectNotArray(value)
    ? Object.fromEntries(
      Object.keys(value).filter((key) => value[key] !== undefined).sort().map((
        key,
      ) => [key, canonical(value[key])]),
    )
    : value instanceof RegExp
    ? value.source
    : value;

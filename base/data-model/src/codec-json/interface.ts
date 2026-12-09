/**
 * The JSON wire format's declarations: the tag its encoded text carries, the
 * intermediate tree type built while walking a value, and the format value a
 * `CodecRegistry` is constructed over.
 *
 * The tree type is not the serialized form -- that is a string -- and the two
 * are easy to conflate. Which of those trees are deep-frozen is a real
 * distinction rather than an incidental one, and it is recorded on the type
 * itself rather than restated here.
 */

import type { WireFormat } from "@/codec-interface/interface.ts";
import { JSON_CODEC } from "@/codec-interface/interface.ts";

/**
 * Tag prefix on the encoded form of a `FabricValue`. The prefix is explicit so
 * as to make it unambiguous whether a given JSON-ish text string is the result
 * of encoding by `JsonCodecEngine` vs. being JSON from some other source. The
 * tag stands for "Fabric Value Json, version 1."
 */
export const ENCODING_PREFIX_TAG = "fvj1:" as const;

/**
 * The most code points a registered symbol's key may have in this format, a
 * hard limit rather than a guarantee (`3-json-encoding.md` Section 3,
 * `Symbol@1`, and Section 12). The encoder declines a symbol whose key is
 * longer, and the decoder refuses a `Symbol@1` state that is.
 */
export const SYMBOL_KEY_LIMIT = 2 ** 10;

/**
 * The most code points a record's key may have in this format, a hard limit
 * rather than a guarantee (`3-json-encoding.md` Section 4 and Section 12). It
 * holds every record the JSON body writes: a plain object, one under `/object`
 * or `/quote`, and a type's state. The encoder declines a value holding a
 * longer key, and the decoder refuses text that writes one.
 */
export const RECORD_KEY_LIMIT = 2 ** 10;

/**
 * JSON-compatible codec value. This is the intermediate tree representation
 * used during encode tree walking -- NOT the final serialized form (which is
 * `string`). Internal to the JSON implementation.
 *
 * Frozenness invariant: every such tree that *enters decoding* is deep-frozen
 * for a frozen decode, and freshly built and shared with nothing for a mutable
 * one. This is enforced at the one construction site that feeds the decode
 * walk, `parseWireText()`, and is what lets `unwrapTag()` / the `/quote` arm
 * hand back extracted sub-trees directly (see their contracts): either way,
 * such a sub-tree already has the frozenness the decode owes its caller. The
 * transient trees built on the *encode* side are not covered by this
 * invariant: they are `JSON.stringify`-ed and discarded by `encode()` and
 * never reach a caller, so the encode walk freezes none of the containers and
 * wraps it builds. A state that a codec hands the walk may be frozen all the
 * same, which is that codec's business.
 */
export type JsonCodecValue =
  | null
  | boolean
  | number
  | string
  | readonly JsonCodecValue[]
  | { readonly [key: string]: JsonCodecValue };

/**
 * The JSON wire format, for a `CodecRegistry` to be built over. Pairs the
 * intermediate tree type with the symbol a `FabricPrimitive` binds its JSON
 * codec under.
 */
export const JSON_FORMAT: WireFormat<JsonCodecValue> = Object.freeze({
  codecSymbol: JSON_CODEC,
});

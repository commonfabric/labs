import { backtickQuote } from "@commonfabric/text/markdown";
import {
  isPlainObject,
  isUnsafeObjectKey,
} from "@commonfabric/js-values/types";

import type { FabricValue } from "@/interface.ts";
import {
  BaseDecodeAct,
  type CodecEngineConfig,
  codePointCountOf,
  isWithinCodePointLimit,
  ProblematicStateError,
} from "@/codec-common";
import type { LiveEnvironment } from "@/codec-interface/interface.ts";
import { CODEC_META_TAGS } from "@/codec-interface/codec-meta-tags.ts";
import { debugStr, toCompactDebugString } from "@/value-debug";
import {
  ENCODING_PREFIX_TAG,
  type JsonCodecValue,
  RECORD_KEY_LIMIT,
} from "./interface.ts";
import { excerptOf } from "./text-scan.ts";
import {
  isEncodedInstance,
  parseWireText,
  seemsLikeEncoded,
} from "./wire-text.ts";

/**
 * One act of decoding this format's JSON text back into `FabricValue`s.
 *
 * The tree this walks comes from a parse, so it cannot be handed a cycle and
 * enters no node: the act's in-progress set is never allocated. What it does
 * police is the boundary between the format's own structure and a payload
 * shaped like it -- the quoting rules, and the explicit runs that stand for
 * array holes.
 */
export class JsonDecodeAct extends BaseDecodeAct<JsonCodecValue, string> {
  readonly #slotLimit: number | undefined;

  /**
   * Constructs an instance. `slotLimit`, when given, bounds the slots the text
   * this act decodes may stand for, as `parseWireText()` counts them.
   */
  constructor(
    config: CodecEngineConfig<JsonCodecValue>,
    env: LiveEnvironment,
    slotLimit?: number,
  ) {
    super(config, env);
    this.#slotLimit = slotLimit;
  }

  /**
   * @inheritDoc
   *
   * Checks the format tag and parses what follows it. A string without the tag
   * is not this format's serialized form at all, which is refused here rather
   * than walked -- and settles against `lenient` like any other malformation
   * off a channel, as does text past this act's slot limit.
   */
  override encodedFromSerializedForm(data: string): JsonCodecValue {
    if (!seemsLikeEncoded(data)) {
      const excerpt = excerptOf(data);
      throw new ProblematicStateError(
        "",
        excerpt,
        `Not a JSON-encoded \`FabricValue\` string: ${backtickQuote(excerpt)}`,
      );
    }

    return parseWireText(
      data.slice(ENCODING_PREFIX_TAG.length),
      this.config.mutable,
      this.#slotLimit,
    );
  }

  /**
   * Decodes a codec-value tree back into `FabricValue`s. See Section 4.5 of
   * `1-fabric-values.md`.
   *
   * Frozen-ness contract: every value this returns is deep-frozen, or built
   * mutable when this act is mutable, whichever arm produced it, the
   * unknown-tag arm's `UnknownValue` included, so callers do not each have to
   * freeze.
   */
  override decodeValue(
    data: JsonCodecValue,
  ): FabricValue {
    const decoded = JsonDecodeAct.#unwrapTag(data);
    if (decoded !== null) {
      const { tag, state: rawState } = decoded;

      // `CODEC_META_TAGS.quote` literal handling (`3-json-encoding.md` Section
      // 6).
      if (tag === CODEC_META_TAGS.quote) {
        // The literal is returned without a walk, so its keys are held to
        // the limit here, at the cost of a walk of the literal alone.
        const overlong = JsonDecodeAct.#overlongKeyIn(rawState);
        if (overlong !== undefined) {
          return this.#reportOverlongKey(tag, overlong.key, overlong.record);
        }

        // TODO(danfuzz): Quote content is returned whole, so a key this
        // implementation reserves is admitted here where the `/object` and
        // plain-object arms below refuse one. `JSON.parse` makes such a key an
        // own property, so it does arrive, and the result cannot be re-encoded:
        // `BaseEncodeAct.assertEncodableKey()` refuses it. A decode through
        // this arm therefore yields a value that does not round-trip.
        //
        // The format accepts any key, so this arm is the one behaving
        // correctly and the refusals elsewhere are the shortfall
        // (`UNSAFE_OBJECT_KEYS` in `@commonfabric/js-values/types`). What is wrong
        // here is only the disagreement: until that set empties, one arm
        // admitting what the others refuse is a round trip that breaks in the
        // middle rather than a refusal a caller can see.
        return rawState;
      }

      // `CODEC_META_TAGS.object` unwrapping (`3-json-encoding.md` Section 6).
      if (tag === CODEC_META_TAGS.object) {
        if (!isPlainObject(rawState)) {
          return this.reportMalformed(
            tag,
            rawState,
            "`/object` state is not an object.",
          );
        }

        const inner = rawState as Record<string, JsonCodecValue>;
        const result: Record<string, FabricValue> = {};
        for (const key in inner) {
          if (!Object.hasOwn(inner, key)) continue;
          // Same reservation as the plain-object arm below: the assignment
          // cannot rebuild these names.
          if (isUnsafeObjectKey(key)) {
            return this.reportReservedKey(key, inner);
          }
          if (!isWithinCodePointLimit(key, RECORD_KEY_LIMIT)) {
            return this.#reportOverlongKey(tag, key, inner);
          }
          result[key] = this.decodeValue(inner[key]!);
        }
        return this.freezeUnlessMutable(result);
      }

      // `/quote` and `/object` returned above, so no codec ever sees their
      // state, and `/quote` contents alone go undecoded.
      return this.decodeTagged(tag, rawState);
    }

    // Primitives pass through.
    //
    // TODO(danfuzz): Refuse the JSON number `-0`, negative zero being written
    // only as `SpecialNumber@1`, and refuse a number a double cannot
    // represent, which `JSON.parse()` has already turned into an infinity by
    // the time it arrives here. The cases `number literal negative zero` and
    // `number literal past the largest double` in
    // `base/data-model/test/fixtures/fvj1-conformance.json` record both.
    if (
      data === null || typeof data === "boolean" ||
      typeof data === "number" || typeof data === "string"
    ) {
      return data;
    }

    if (Array.isArray(data)) {
      return this.#decodeArray(data);
    }

    // `Array.isArray()` above removed the array arm, but TypeScript keeps it
    // in the union; the remaining member is the record.
    return this.#decodePlainObject(
      data as Record<string, JsonCodecValue>,
    );
  }

  /**
   * Arrays: recursively decode elements.
   *
   * One pass. A `/hole` run advances the write index past the indices it
   * stands for, leaving them absent, and the final length is set from that
   * index so that a run in the last position is preserved. Counting the
   * logical length first would mean walking and unwrapping every entry a
   * second time, for a number this pass arrives at anyway.
   *
   * An array whose entries decode unchanged is already the result, with the
   * frozenness this act owes. The first changed entry or hole run allocates a
   * result at the entry count and copies the unchanged prefix. Its final
   * length includes the holes each run stands for.
   *
   * A run's count is validated, wire data being untrusted. Left unchecked it
   * is added to the write index directly, so a string concatenates onto it
   * and a negative or fractional one makes the length assignment throw --
   * failures with no bearing on what went wrong. A run stands for at least
   * one absent index, and anything else is reported instead.
   */
  #decodeArray(
    data: readonly JsonCodecValue[],
  ): FabricValue {
    let result: FabricValue[] | undefined;
    let targetIndex = 0;
    for (let index = 0; index < data.length; index++) {
      const entry = data[index]!;
      const entryDecoded = JsonDecodeAct.#unwrapTag(entry);
      if (
        entryDecoded !== null && entryDecoded.tag === CODEC_META_TAGS.hole
      ) {
        const count = entryDecoded.state;
        if (!JsonDecodeAct.#isHoleCount(count)) {
          return this.reportMalformed(
            CODEC_META_TAGS.hole,
            count,
            debugStr`hole: expected a positive integer count, got $quote${count}`,
          );
        }
        if (result === undefined) {
          result = new Array(data.length);
          for (let prior = 0; prior < index; prior++) {
            result[prior] = data[prior]!;
          }
        }
        targetIndex += count;
      } else {
        const decoded = this.decodeValue(entry);
        if (result === undefined && !Object.is(decoded, entry)) {
          result = new Array(data.length);
          for (let prior = 0; prior < index; prior++) {
            result[prior] = data[prior]!;
          }
        }
        if (result !== undefined) result[targetIndex] = decoded;
        targetIndex++;
      }
    }

    // The total is bounded here rather than each advance being bounded as
    // it happens, because both a single run and the running total can pass
    // what an array may hold, and one check at the end covers both. Beyond
    // that, the assignment below throws `RangeError` from the array
    // machinery, which says nothing about the wire that caused it.
    const MAX_ARRAY_LENGTH = 0xffff_ffff;
    if (targetIndex > MAX_ARRAY_LENGTH) {
      return this.reportMalformed(
        CODEC_META_TAGS.hole,
        data,
        `hole: runs total ${targetIndex} elements, past the ` +
          `${MAX_ARRAY_LENGTH} an array can hold`,
      );
    }

    if (result === undefined) return data;
    result.length = targetIndex;
    return this.freezeUnlessMutable(result);
  }

  /**
   * Plain objects: recursively decode values, copying on the first change
   * and freezing the copy unless mutable. With no change, the parsed object
   * already has the frozenness this act owes. Any `/`-prefixed key is reserved
   * per spec — return `ProblematicValue` on first occurrence rather than
   * silently round-tripping the object. So is a key past
   * {@link RECORD_KEY_LIMIT}, which no text may write; a type's state reaches
   * here as any other record does, unless its codec is terminal.
   */
  #decodePlainObject(
    data: Record<string, JsonCodecValue>,
  ): FabricValue {
    let result: Record<string, FabricValue> | undefined;
    // `for...in` reads the keys off the object's own enumeration cache, where
    // `Object.entries()` would allocate a pair per key of every object
    // decoded.
    for (const key in data) {
      if (!Object.hasOwn(data, key)) continue;
      if (key.startsWith("/")) {
        return this.reportMalformed(
          key.slice(1),
          data,
          `object contains reserved /-prefixed key: "${key}"`,
        );
      }
      // A name this runtime reserves cannot be rebuilt by the assignment
      // below: `__proto__` would repoint the result's prototype instead of
      // becoming a property. Such a record cannot have been written by this
      // implementation, whose write path refuses it, so report it rather than
      // decoding something the bytes do not say.
      //
      // TODO(danfuzz): Decode such a record, the format letting a record
      // carry any key, once every boundary preserves both names: the copy
      // loops rebuild records by assignment, which loses `__proto__`, and
      // other boundaries refuse or drop `constructor`, which assignment
      // copies faithfully. The cases `record with key __proto__` and
      // `record with key constructor` in
      // `base/data-model/test/fixtures/fvj1-conformance.json` record both.
      if (isUnsafeObjectKey(key)) {
        return this.reportReservedKey(key, data);
      }
      if (!isWithinCodePointLimit(key, RECORD_KEY_LIMIT)) {
        return this.#reportOverlongKey("", key, data);
      }
      const value = data[key]!;
      const decoded = this.decodeValue(value);
      if (!Object.is(decoded, value)) (result ??= { ...data })[key] = decoded;
    }
    return result === undefined ? data : this.freezeUnlessMutable(result);
  }

  /**
   * Reports `record`, which holds `key`, a key longer than
   * {@link RECORD_KEY_LIMIT}, settled against leniency like any other
   * malformation (`3-json-encoding.md` Section 4). `tag` is the escape the
   * record arrived under, or the empty string for a bare one.
   *
   * The report carries a rendering of the record rather than the record
   * itself, so that a lenient result is one this format can write: the record
   * is a value, but it has no text.
   *
   * @throws If this act is not lenient.
   */
  #reportOverlongKey(
    tag: string,
    key: string,
    record: JsonCodecValue,
  ): FabricValue {
    return this.reportMalformed(
      tag,
      toCompactDebugString(record, { maxLength: 50 }),
      `record key of ${codePointCountOf(key)} code points, past the limit ` +
        debugStr`of ${RECORD_KEY_LIMIT}: $quote${key}`,
    );
  }

  static {
    Object.freeze(this);
    Object.freeze(this.prototype);
  }

  /**
   * Returns the first key longer than {@link RECORD_KEY_LIMIT} that a record
   * within `literal` holds, with that record, or `undefined` if there is none.
   * `literal` is what a `/quote` holds, where every object is a record.
   *
   * The walk keeps its own stack rather than recursing, so that it reaches as
   * deep as the parse that built `literal` did.
   */
  static #overlongKeyIn(
    literal: JsonCodecValue,
  ): { key: string; record: JsonCodecValue } | undefined {
    const pending: JsonCodecValue[] = [literal];
    while (pending.length > 0) {
      const value = pending.pop()!;
      if (Array.isArray(value)) {
        for (const entry of value) {
          pending.push(entry);
        }
      } else if (value !== null && typeof value === "object") {
        const record = value as Record<string, JsonCodecValue>;
        for (const key in record) {
          if (!Object.hasOwn(record, key)) continue;
          if (!isWithinCodePointLimit(key, RECORD_KEY_LIMIT)) {
            return { key, record };
          }
          pending.push(record[key]!);
        }
      }
    }
    return undefined;
  }

  /**
   * Unwraps a wire representation. Detects single-key objects with `/`-prefixed
   * keys. Returns `{ tag, state }` or `null` if not a tagged value. The
   * returned `state` is extracted directly from `data`, so it has the
   * frozenness `parseWireText()` gave the whole tree.
   *
   * See `3-json-encoding.md` Section 4.
   */
  static #unwrapTag(
    data: JsonCodecValue,
  ): { tag: string; state: JsonCodecValue } | null {
    if (!isPlainObject(data)) {
      return null;
    }

    if (!isEncodedInstance(data)) {
      return null;
    }

    // `isEncodedInstance()` guaranteed a single-property object, so this
    // destructures that one entry.
    const [key, value] = Object.entries(data)[0]!;
    return { tag: key.slice(1), state: value };
  }

  /**
   * Indicates whether `count` is usable as a `/hole` run length: a safe
   * integer of at least one. A run always stands for at least one absent
   * index, so zero is refused along with everything else that is not a count.
   */
  static #isHoleCount(count: JsonCodecValue): count is number {
    // `isSafeInteger()` returns `false` for a non-number, but it cannot be a
    // TypeScript type predicate on `number` since it also returns `false` for
    // plenty of numbers. So, the subsequent cast `as number` is safe by
    // construction but is nonetheless required.
    return Number.isSafeInteger(count) && ((count as number) >= 1);
  }
}

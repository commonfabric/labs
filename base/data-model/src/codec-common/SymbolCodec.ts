import type { Constructor } from "@commonfabric/js-values/types";

import type { FabricValue } from "@/interface.ts";
import { BaseTerminalCodec } from "@/codec-interface/BaseTerminalCodec.ts";
import type { LiveEnvironment } from "@/codec-interface/interface.ts";
import { CODEC_TYPE_TAGS } from "@/codec-interface/codec-type-tags.ts";
import { codePointCountOf } from "./codePointCountOf.ts";

/**
 * Codec for registry-interned symbols, for any format whose encoded type
 * admits a `string`. Encodes the registry key; decodes with `Symbol.for()`.
 *
 * It is generic over the encoded type and lives beside the shared machinery
 * because nothing about it is any one format's business. A symbol's portable
 * content is its registry key, which is a string in every format that has
 * strings, so both the encoding and its refusals are the same wherever it is
 * registered.
 *
 * A format supplies `keyAsEncoded` rather than this class casting a `string`
 * into `Encoded`. That is the one step a type parameter cannot justify from
 * inside -- TypeScript will not prove a `string` assignable to a bare
 * parameter, and no `extends` clause can even exclude the parameter being
 * `never`, `never` being assignable to everything. Handed in from the outside
 * it is checked where it is provable, and a format with no `string` arm cannot
 * supply it.
 *
 * That same fact is why this codec's state type is `Encoded & string` rather
 * than plain `string`. The state type is bounded by `Encoded`, which a bare
 * `string` cannot be shown to satisfy; the intersection is the only spelling
 * that is both a string and provably in the format's domain.
 *
 * **What crosses is internedness**, and that is the whole of the promise: a
 * decoded symbol is interned under the key the encoded one was interned under,
 * which is as interned as a symbol on the far side can be. Whether it is the
 * *same* symbol is a fact about how the two sides are related rather than
 * about this codec: `Symbol.for()` reaches one registry per agent, so two
 * realms sharing an agent agree and a dedicated worker does not, and neither
 * arrangement is something an encoding can promise.
 *
 * Unique symbols (`Symbol(desc)`, where `Symbol.keyFor()` returns `undefined`)
 * have no portable representation -- there is no key to carry -- so
 * `canEncode()` returns `false` for them, which routes them to the registry's
 * "unhandled value" path instead of coercing one into a registry symbol
 * wearing its description.
 *
 * A format may bound a key's length, in code points counted as
 * {@link codePointCountOf} counts them. A symbol whose key is longer is
 * declined the same way, and a state that is longer is refused as one that is
 * not a string is, so that neither end of the wire ever carries such a key.
 *
 * `Symbol` is a non-`new`-able pseudo-constructor, so it is cast to
 * `Constructor` (a "white lie") to seed the class fast-path; `canEncode()`
 * confirms via `typeof`.
 */
export class SymbolCodec<Encoded>
  extends BaseTerminalCodec<Encoded, Encoded & string> {
  /** The value of {@link #keyAsEncoded}, supplied by the registering format. */
  readonly #keyAsEncoded: (key: string) => Encoded & string;

  /** The constructor's `keyLimit`, supplied by the registering format. */
  readonly #keyLimit: number;

  /**
   * Constructs an instance.
   *
   * @param keyAsEncoded - How this format holds a registry key. A format that
   *   has a `string` arm writes `(key) => key`; one that has none cannot write
   *   this at all, which is the point.
   *
   *   The result is `Encoded & string` rather than `Encoded`, so that what is
   *   handed back is still a string. `canDecode()` accepts only a string, and
   *   a format free to wrap the key in something its union also admits could
   *   emit state its own decoder refuses.
   * @param keyLimit - The most code points a key this format carries may
   *   have. A format that sets no bound omits it.
   */
  constructor(
    keyAsEncoded: (key: string) => Encoded & string,
    keyLimit: number = Infinity,
  ) {
    super(CODEC_TYPE_TAGS.Symbol, Symbol as unknown as Constructor);

    this.#keyAsEncoded = keyAsEncoded;
    this.#keyLimit = keyLimit;
  }

  /** @inheritDoc */
  override canEncode(value: FabricValue): boolean {
    if (typeof value !== "symbol") {
      return false;
    }
    const key = Symbol.keyFor(value);
    return (key !== undefined) && this.#isWithinLimit(key);
  }

  /** @inheritDoc */
  encode(value: symbol, _env: LiveEnvironment): Encoded & string {
    // `canEncode()` already verified the symbol has a registry key within the
    // limit.
    return this.#keyAsEncoded(Symbol.keyFor(value)!);
  }

  /** @inheritDoc */
  canDecode(state: Encoded): state is Encoded & string {
    return (typeof state === "string") && this.#isWithinLimit(state);
  }

  /** @inheritDoc */
  decode(
    _typeTag: string,
    state: Encoded & string,
    _env: LiveEnvironment,
  ): FabricValue {
    return Symbol.for(state);
  }

  /** Indicates whether `key` is no longer than this format allows. */
  #isWithinLimit(key: string): boolean {
    // A key has at least half as many code points as code units, and at most
    // as many, so its length alone settles most keys.
    if (key.length <= this.#keyLimit) {
      return true;
    } else if (key.length > 2 * this.#keyLimit) {
      return false;
    }
    return codePointCountOf(key) <= this.#keyLimit;
  }

  static {
    Object.freeze(this);
    Object.freeze(this.prototype);
  }
}

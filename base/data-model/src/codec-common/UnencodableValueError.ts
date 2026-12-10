/**
 * Categorical reason a value was refused for encoding. Each names one kind of
 * content a format cannot carry, independent of the value at hand.
 */
export type UnencodableValueErrorKind =
  /** The value refers to itself, which no encoding can write down. */
  | "cycle"
  /**
   * No codec in the registry claims the value: a `FabricSpecialObject` whose
   * class has none, a unique symbol, a registered symbol whose key is past
   * the format's limit, or something that is no `FabricValue` at all.
   */
  | "no-codec"
  /** A record carries a key this runtime reserves. */
  | "reserved-record-key"
  /** A record carries a key longer than the format allows. */
  | "record-key-too-long"
  /**
   * A codec claims the value's class, but the value's present state is not
   * one the format can write down, such as a key pair holding handles in a
   * format that carries only bytes.
   */
  | "unwritable-state";

/**
 * Error thrown when an encode refuses a value because its format cannot carry
 * that value. The refusal is a property of the value and the format, so
 * encoding the same value with the same format again is refused again: a
 * caller can tell it apart from a transient failure by its class, or by its
 * `name`, which is always `UnencodableValueError`, where the class identity has
 * not survived.
 *
 * The encode-side counterpart of `ProblematicStateError`. What is refused is a
 * local caller's own value rather than data off a channel, so there is no
 * lenient form, and the value is not kept: it may be large, and what it holds
 * is the caller's. {@link #kind} says what was refused, and the message holds
 * the bounded rendering a person reads.
 */
export class UnencodableValueError extends Error {
  /** Value for {@link #kind}. */
  readonly #kind: UnencodableValueErrorKind;

  /**
   * Constructs an instance.
   *
   * @param kind - What kind of content was refused.
   * @param message - What is wrong, for a person to read.
   */
  constructor(kind: UnencodableValueErrorKind, message: string) {
    super(message);

    this.name = "UnencodableValueError";
    this.#kind = kind;
  }

  /**
   * What kind of content was refused. See {@link UnencodableValueErrorKind}.
   */
  get kind(): UnencodableValueErrorKind {
    return this.#kind;
  }

  static {
    Object.freeze(this);
    Object.freeze(this.prototype);
  }
}

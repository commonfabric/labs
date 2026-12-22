/**
 * The clone template methods, and exactly when one may return the instance it
 * was given rather than a new one.
 *
 * Identity comes back only where it is indistinguishable from a fresh copy,
 * which is a narrower condition than it first looks. A shallow clone may
 * return `this` for an already-frozen instance; a deep clone may not, unless
 * the instance is deep-frozen -- a merely-shallowly-frozen one still has a
 * mutable interior, and is the case separating the two rules. Asking for a
 * mutable result allocates regardless of what the original was.
 *
 * The cases count core invocations rather than only comparing results, since
 * producing a correct value and producing it without allocating are different
 * claims and only one of them shows up in the output.
 */

import { expect } from "@std/expect";

import { deepFreeze, FabricInstance, type FabricValue, isDeepFrozen } from "@";
import {
  BaseFabricInstance,
  DEEP_CLONE_CORE,
  DEEP_FREEZE,
  IS_DEEP_FROZEN,
  SHALLOW_UNFROZEN_CLONE,
} from "@/fabric-bases";
import { ProblematicValue, UnknownValue } from "@/codec-common";
import {
  FabricError,
  type FabricInstanceClassesByName,
  FabricLink,
  FabricMap,
  FabricSet,
} from "@/fabric-instances";
import { FABRIC_INSTANCE_EXAMPLE_MAKERS_FOR_TESTING_ONLY } from "@/for-testing-only.ts";
import { describe, it } from "@commonfabric/test-support/test";

/**
 * Minimal `BaseFabricInstance` subclass used to exercise the template-method
 * behavior in isolation, independent of any production concrete subclass.
 * Counts clone-core invocations (`[SHALLOW_UNFROZEN_CLONE]()` and
 * `[DEEP_CLONE_CORE]()`) via a constructor-supplied counter (kept off the
 * instance so freezing doesn't block bookkeeping).
 */
class Probe extends BaseFabricInstance {
  readonly #tag;

  readonly #counter: { calls: number };

  constructor(
    tag: string,
    counter: { calls: number } = { calls: 0 },
  ) {
    super();

    this.#tag = tag;
    this.#counter = counter;
  }

  get counter(): { calls: number } {
    return this.#counter;
  }

  get wireTypeTag(): string {
    return this.#tag;
  }

  [DEEP_FREEZE](
    _subFreeze: (value: FabricValue) => FabricValue,
  ): FabricValue {
    Object.freeze(this);
    return this;
  }

  [IS_DEEP_FROZEN](
    _subIsDeepFrozen: (value: FabricValue) => boolean,
  ): boolean {
    return Object.isFrozen(this);
  }

  [DEEP_CLONE_CORE](_frozen: boolean): Probe {
    this.counter.calls += 1;
    return new Probe(this.#tag, this.counter);
  }

  protected [SHALLOW_UNFROZEN_CLONE](): Probe {
    this.counter.calls += 1;
    return new Probe(this.#tag, this.counter);
  }
}

/**
 * A `Probe` variant carrying a nested mutable record, for the deep-clone
 * cases that need the shallow-frozen / deep-frozen distinction and nested
 * independence (which the payload-less `Probe` cannot express).
 */
class DeepProbe extends BaseFabricInstance {
  readonly #state: { n: number };
  readonly #counter: { calls: number };

  constructor(state: { n: number }, counter = { calls: 0 }) {
    super();

    this.#state = state;
    this.#counter = counter;
  }

  get counter(): { calls: number } {
    return this.#counter;
  }

  get state(): { n: number } {
    return this.#state;
  }

  get wireTypeTag(): string {
    return "DeepProbe@1";
  }

  [DEEP_FREEZE](
    subFreeze: (value: FabricValue) => FabricValue,
  ): FabricValue {
    subFreeze(this.state);
    Object.freeze(this);
    return this;
  }

  [IS_DEEP_FROZEN](
    subIsDeepFrozen: (value: FabricValue) => boolean,
  ): boolean {
    return Object.isFrozen(this) &&
      subIsDeepFrozen(this.state);
  }

  [DEEP_CLONE_CORE](_frozen: boolean): DeepProbe {
    this.counter.calls += 1;
    return new DeepProbe({ ...this.state }, this.counter);
  }

  protected [SHALLOW_UNFROZEN_CLONE](): DeepProbe {
    return new DeepProbe(this.state, this.counter);
  }
}

/**
 * Makers of an instance of a subclass of each concrete instance class, keyed
 * the way `fabricInstanceClassesByName()` keys the classes. Each subclass adds
 * a private field of its own, and seals the instance the way every concrete
 * class does.
 */
const NOTED_SUBCLASS_MAKERS: {
  readonly [Name in keyof FabricInstanceClassesByName]: () =>
    & FabricInstanceClassesByName[Name]["prototype"]
    & { readonly note: string };
} = {
  FabricError: () =>
    new (class NotedError extends FabricError {
      readonly #note = "a note";

      constructor() {
        super({
          type: "Error",
          name: "Error",
          message: "boom",
          stack: undefined,
          cause: undefined,
        });

        if (new.target === NotedError) {
          Object.seal(this);
        }
      }

      get note(): string {
        return this.#note;
      }
    })(),

  FabricLink: () =>
    new (class NotedLink extends FabricLink {
      readonly #note = "a note";

      constructor() {
        super({ id: "of:fid1:aaa" });

        if (new.target === NotedLink) {
          Object.seal(this);
        }
      }

      get note(): string {
        return this.#note;
      }
    })(),

  FabricMap: () =>
    new (class NotedMap extends FabricMap {
      readonly #note = "a note";

      constructor() {
        super(new Map());

        if (new.target === NotedMap) {
          Object.seal(this);
        }
      }

      get note(): string {
        return this.#note;
      }
    })(),

  FabricSet: () =>
    new (class NotedSet extends FabricSet {
      readonly #note = "a note";

      constructor() {
        super(new Set());

        if (new.target === NotedSet) {
          Object.seal(this);
        }
      }

      get note(): string {
        return this.#note;
      }
    })(),

  ProblematicValue: () =>
    new (class NotedProblematicValue extends ProblematicValue {
      readonly #note = "a note";

      constructor() {
        super("Example@1", "state-data", "boom");

        if (new.target === NotedProblematicValue) {
          Object.seal(this);
        }
      }

      get note(): string {
        return this.#note;
      }
    })(),

  UnknownValue: () =>
    new (class NotedUnknownValue extends UnknownValue {
      readonly #note = "a note";

      constructor() {
        super("Example@1", "state-data");

        if (new.target === NotedUnknownValue) {
          Object.seal(this);
        }
      }

      get note(): string {
        return this.#note;
      }
    })(),
};

/**
 * A rogue direct subclass of `FabricInstance` that bypasses
 * `BaseFabricInstance` -- the shape the invariant forbids. Used only to witness
 * `isInstance()`'s enforcement throw; no production class is built this way.
 */
class RogueInstance extends FabricInstance {
  deepClone(_frozen: boolean): FabricInstance {
    throw new Error("not exercised here");
  }

  shallowClone(_frozen: boolean): FabricInstance {
    throw new Error("not exercised here");
  }
}

describe("BaseFabricInstance", () => {
  describe("inheritance", () => {
    it("is a subclass of `FabricInstance`", () => {
      const probe = new Probe("t");
      expect(probe instanceof BaseFabricInstance).toBe(true);
      expect(probe instanceof FabricInstance).toBe(true);
    });
  });

  describe("constructor()", () => {
    for (
      const [name, [make]] of Object.entries(
        FABRIC_INSTANCE_EXAMPLE_MAKERS_FOR_TESTING_ONLY,
      )
    ) {
      describe(`for \`${name}\``, () => {
        it("leaves the instance sealed and non-extensible", () => {
          const instance = make();
          expect(Object.isSealed(instance)).toBe(true);
          expect(Object.isExtensible(instance)).toBe(false);
        });

        it("refuses a new property, whichever way it is added", () => {
          // Every path here is strict-mode, which is what a module is.
          // Sloppy-mode assignment is the one path that fails silently instead
          // of throwing.
          const instance = make() as unknown as Record<string, unknown>;

          expect(() => {
            instance.extra = 42;
          }).toThrow(TypeError);
          expect(() => Object.defineProperty(instance, "extra", { value: 42 }))
            .toThrow(TypeError);
          expect(() => Object.assign(instance, { extra: 42 }))
            .toThrow(TypeError);
          expect(Reflect.set(instance, "extra", 42)).toBe(false);
          expect(Object.getOwnPropertyNames(instance)).toEqual([]);
        });

        it("reports an unfrozen instance as not frozen", () => {
          // Sealing an object that has no own properties would make this
          // `true`, and every thaw would then short-circuit to identity.
          expect(Object.isFrozen(make())).toBe(false);
        });

        it("reports a frozen instance as frozen", () => {
          expect(Object.isFrozen(Object.freeze(make()))).toBe(true);
        });

        it("keeps the instance absent from every structural view", () => {
          const instance = make();
          expect(Object.getOwnPropertyNames(instance)).toEqual([]);
          expect(Object.keys(instance)).toEqual([]);
          expect({ ...instance }).toEqual({});
          expect(JSON.stringify(instance)).toBe("{}");
        });
      });
    }

    for (const [name, make] of Object.entries(NOTED_SUBCLASS_MAKERS)) {
      it(`constructs a subclass of \`${name}\` that adds private fields`, () => {
        // The concrete class seals only an instance of that class itself, so
        // the subclass's private field still has an extensible object to land
        // on. An object that is not extensible refuses a new private field.
        const instance = make();

        expect(instance.note).toBe("a note");
        expect(Object.isFrozen(instance)).toBe(false);
      });
    }
  });

  describe("instance members", () => {
    describe("shallowClone()", () => {
      describe("when `frozen` is `true`", () => {
        it("returns `this` for an already-frozen instance (no clone call)", () => {
          const probe = new Probe("t");
          Object.freeze(probe);

          const result = probe.shallowClone(true);

          expect(result).toBe(probe);
          expect(probe.counter.calls).toBe(0);
        });

        it("returns a new frozen instance for an unfrozen one", () => {
          const probe = new Probe("t");

          const result = probe.shallowClone(true);

          expect(result).not.toBe(probe);
          expect(result instanceof Probe).toBe(true);
          expect((result as Probe).wireTypeTag).toBe("t");
          expect(Object.isFrozen(result)).toBe(true);
          // Original is left unfrozen.
          expect(Object.isFrozen(probe)).toBe(false);
          expect(probe.counter.calls).toBe(1);
        });
      });

      describe("when `frozen` is `false`", () => {
        it("returns a new unfrozen instance from a frozen original", () => {
          const probe = new Probe("t");
          Object.freeze(probe);

          const result = probe.shallowClone(false);

          expect(result).not.toBe(probe);
          expect(result instanceof Probe).toBe(true);
          expect((result as Probe).wireTypeTag).toBe("t");
          expect(Object.isFrozen(result)).toBe(false);
          // The identity-when-frozen optimization is `frozen===true` only;
          // a `frozen===false` call always allocates.
        });

        it("returns a new unfrozen instance from an unfrozen original", () => {
          const probe = new Probe("t");

          const result = probe.shallowClone(false);

          expect(result).not.toBe(probe);
          expect(Object.isFrozen(result)).toBe(false);
          expect(probe.counter.calls).toBe(1);
        });
      });
    });

    describe("deepClone()", () => {
      describe("when `frozen` is `true`", () => {
        it("returns `this` for an already-deep-frozen instance (no core call)", () => {
          const probe = deepFreeze(new DeepProbe({ n: 1 }));

          const result = probe.deepClone(true);

          expect(result).toBe(probe);
          expect(probe.counter.calls).toBe(0);
        });

        it("does NOT identity-return a merely-shallowly-frozen instance", () => {
          // Frozen instance slot, still-mutable nested state: not deep-frozen,
          // so the deep identity gate (`isDeepFrozen`, not `Object.isFrozen`)
          // must allocate rather than alias.
          const probe = new DeepProbe({ n: 1 });
          Object.freeze(probe);

          expect(Object.isFrozen(probe)).toBe(true);
          expect(isDeepFrozen(probe)).toBe(false);
          expect(probe.deepClone(true)).not.toBe(probe);
          expect(probe.counter.calls).toBe(1);
        });

        it("returns a new deep-frozen instance for an unfrozen one", () => {
          const probe = new DeepProbe({ n: 1 });

          const result = probe.deepClone(true);

          expect(result).not.toBe(probe);
          expect(isDeepFrozen(result)).toBe(true);
          // Original is left unfrozen.
          expect(Object.isFrozen(probe)).toBe(false);
          expect(probe.counter.calls).toBe(1);
        });
      });

      describe("when `frozen` is `false`", () => {
        it("returns a fresh mutable clone with independent nested state", () => {
          const probe = new DeepProbe({ n: 1 });

          const result = probe.deepClone(false) as DeepProbe;

          expect(result).not.toBe(probe);
          expect(Object.isFrozen(result)).toBe(false);
          expect(result.state).not.toBe(probe.state);
          result.state.n = 2;
          expect(probe.state.n).toBe(1);
        });

        it("allocates even from a deep-frozen original (identity gate is `frozen===true` only)", () => {
          const probe = deepFreeze(new DeepProbe({ n: 1 }));

          const result = probe.deepClone(false);

          expect(result).not.toBe(probe);
          expect(Object.isFrozen(result)).toBe(false);
          expect(probe.counter.calls).toBe(1);
        });
      });
    });
  });

  describe("static members", () => {
    describe("isInstance()", () => {
      it("is `true` for a `BaseFabricInstance`", () => {
        expect(BaseFabricInstance.isInstance(new Probe("t"))).toBe(true);
      });

      it("is `false` for a `FabricValue` that is not a `BaseFabricInstance`", () => {
        expect(BaseFabricInstance.isInstance(null)).toBe(false);
        expect(BaseFabricInstance.isInstance(42)).toBe(false);
        expect(BaseFabricInstance.isInstance("x")).toBe(false);
        expect(BaseFabricInstance.isInstance({})).toBe(false);
        expect(BaseFabricInstance.isInstance([])).toBe(false);
      });

      it("throws for a `FabricInstance` that is not a `BaseFabricInstance`", () => {
        expect(() => BaseFabricInstance.isInstance(new RogueInstance()))
          .toThrow(
            "Shouldn't happen",
          );
      });
    });
  });
});

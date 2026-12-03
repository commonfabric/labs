import { expect } from "@std/expect";
import { resolveScopeKey, type ScopeKey } from "@commonfabric/memory/v2";
import { describe, it } from "@commonfabric/test-support/test";
import {
  dirtyFanOutForCause,
  fanOutInstances,
  instanceKeyFor,
  newFanOutNodeState,
} from "../../src/scheduler/fan-out.ts";

const alice = { principal: "did:key:alice", sessionId: "alice-1" };
const bob = { principal: "did:key:bob", sessionId: "bob-1" };

/** A second session of Alice's, which sorts ahead of her first. */
const aliceCli = { principal: "did:key:alice", sessionId: "alice-0" };

describe("fan-out", () => {
  describe("fanOutInstances()", () => {
    it("returns one session instance for a session-deep principal named twice by one session", () => {
      const state = newFanOutNodeState();
      state.narrowed = true;
      state.sessionPrincipals.add(alice.principal);

      expect(fanOutInstances(state, [alice, { ...alice }])).toEqual([
        { identity: alice, key: resolveScopeKey("session", alice) },
      ]);
    });

    describe("with a session-demand test", () => {
      // The test accepts every pair but `aliceCli`, as the serving loop's
      // accepts only a pair whose session demands a document at its own
      // scope.

      const countsAtSession = (identity: { sessionId?: string }) =>
        identity.sessionId !== aliceCli.sessionId;

      it("returns no session instance for a pair the test refuses, and one for each pair it accepts", () => {
        const state = newFanOutNodeState();
        state.narrowed = true;
        state.sessionPrincipals.add(alice.principal);

        expect(
          fanOutInstances(state, [aliceCli, alice, bob], countsAtSession),
        ).toEqual([
          { identity: alice, key: resolveScopeKey("session", alice) },
          { identity: bob, key: resolveScopeKey("user", bob) },
        ]);
      });

      it("returns the user instance of a principal named only by a pair the test refuses", () => {
        const state = newFanOutNodeState();
        state.narrowed = true;

        expect(fanOutInstances(state, [aliceCli], countsAtSession)).toEqual([
          { identity: aliceCli, key: resolveScopeKey("user", aliceCli) },
        ]);
      });

      it("returns a probe and a user instance that run as a pair the test accepts", () => {
        const probe = newFanOutNodeState();
        const narrowed = newFanOutNodeState();
        narrowed.narrowed = true;

        expect(fanOutInstances(probe, [aliceCli, alice], countsAtSession))
          .toEqual([{ identity: alice, key: "space" }]);
        expect(fanOutInstances(narrowed, [aliceCli, alice], countsAtSession))
          .toEqual([{ identity: alice, key: resolveScopeKey("user", alice) }]);
        expect(fanOutInstances(probe, [aliceCli, alice])).toEqual([
          { identity: aliceCli, key: "space" },
        ]);
      });
    });
  });

  describe("instanceKeyFor()", () => {
    it("returns `undefined` at session depth for an identity that does not count there", () => {
      const state = newFanOutNodeState();
      state.narrowed = true;
      state.sessionPrincipals.add(alice.principal);

      expect(instanceKeyFor(state, alice, false)).toBeUndefined();
      expect(instanceKeyFor(state, alice, true)).toBe(
        resolveScopeKey("session", alice),
      );
    });

    it("returns the user and space keys whether or not the identity counts at session depth", () => {
      const probe = newFanOutNodeState();
      const narrowed = newFanOutNodeState();
      narrowed.narrowed = true;

      expect(instanceKeyFor(probe, alice, false)).toBe("space");
      expect(instanceKeyFor(narrowed, alice, false)).toBe(
        resolveScopeKey("user", alice),
      );
    });
  });

  describe("dirtyFanOutForCause()", () => {
    // Every instance starts clean, so the instances a cause dirtied are the
    // ones missing from `clean` afterwards.

    /** A node holding a probe instance and a user instance each for Alice
     * (known by principal alone) and Bob, all clean. */
    const cleanNode = () => {
      const state = newFanOutNodeState();
      const sessionless = { principal: alice.principal };
      const instances: [ScopeKey, typeof alice | typeof sessionless][] = [
        ["space", alice],
        [resolveScopeKey("user", sessionless), sessionless],
        [resolveScopeKey("user", bob), bob],
      ];
      for (const [key, identity] of instances) {
        state.instances.set(key, { identity });
        state.clean.add(key);
      }
      return state;
    };

    it("dirties the instance a keyed cause names, for an identity with no session", () => {
      const state = cleanNode();

      dirtyFanOutForCause(state, {
        scope: "user",
        scopeKey: resolveScopeKey("user", alice),
      });

      expect([...state.clean]).toEqual([
        "space",
        resolveScopeKey("user", bob),
      ]);
    });

    it("leaves the probe instance clean for a keyed cause", () => {
      const state = cleanNode();

      dirtyFanOutForCause(state, {
        scope: "user",
        scopeKey: resolveScopeKey("user", bob),
      });

      expect(state.clean.has("space")).toBe(true);
      expect(state.clean.has(resolveScopeKey("user", bob))).toBe(false);
    });

    it("dirties every instance for a cause that names no instance", () => {
      const state = cleanNode();

      dirtyFanOutForCause(state, { scope: "space" });

      expect([...state.clean]).toEqual([]);
    });
  });
});

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { load, steadyTimes } from "./bench-steady-load.ts";

describe("bench-steady-load", () => {
  describe("steadyTimes()", () => {
    const edits = load.editsPerSecond * load.seconds;
    const others = edits * (load.people / load.spaces - 1);
    const traffic = {
      commit_ms: { n: edits, p50: 5, p95: 9, p99: 9, max: 9 },
      peer_ms: { n: others, p50: 6, p95: 9, p99: 9, max: 9 },
      expected_peers: others,
      unmatched: 0,
      refusals: 0,
      pending: 0,
      errors: 0,
      first_error: null,
    };
    const printed = (changes = {}) =>
      JSON.stringify({ setup_errors: 0, traffic: { ...traffic, ...changes } });

    it("returns the times of the edits and of their deliveries", () => {
      const { saved, seen } = steadyTimes(printed());
      expect([saved.p50, seen.p50]).toEqual([5, 6]);
    });

    it("throws when an edit was not saved", () => {
      const commit_ms = { ...traffic.commit_ms, n: edits - 1 };
      expect(() => steadyTimes(printed({ commit_ms })))
        .toThrow(`${edits - 1} of ${edits} edits saved`);
    });

    it("throws when a delivery is missing", () => {
      const peer_ms = { ...traffic.peer_ms, n: others - 1 };
      expect(() => steadyTimes(printed({ peer_ms })))
        .toThrow(`${others - 1} of ${others} deliveries`);
    });

    it("throws when a person's connection failed", () => {
      const failed = { errors: 1, first_error: "Drain deadline" };
      expect(() => steadyTimes(printed(failed))).toThrow("Drain deadline");
    });
  });
});

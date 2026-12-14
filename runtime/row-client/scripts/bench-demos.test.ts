import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";
import {
  aggregate,
  appendHistory,
  compare,
  previous,
  readHistory,
  summarize,
  targetFor,
} from "./bench-stats.ts";

const canWrite = (await Deno.permissions.query({ name: "write" })).state ===
  "granted";

describe("bench-demos", () => {
  describe("summarize()", () => {
    it("uses numeric order and keeps repeated observations", () => {
      expect(summarize([11, 2, 2, 0, 9])).toEqual({ medianMs: 2, p95Ms: 11 });
    });

    it("averages the two middle samples and selects the nearest rank for p95", () => {
      const values = Array.from({ length: 20 }, (_, index) => 20 - index);
      expect(summarize(values)).toEqual({ medianMs: 10.5, p95Ms: 19 });
      expect(summarize([...values, 31])).toEqual({ medianMs: 11, p95Ms: 20 });
    });

    it("returns the sole observation for a single sample", () => {
      expect(summarize([0.125])).toEqual({ medianMs: 0.125, p95Ms: 0.125 });
    });

    it("throws on missing or nonfinite observations", () => {
      expect(() => summarize([])).toThrow();
      expect(() => summarize([1, NaN, 2])).toThrow();
      expect(() => summarize([Infinity])).toThrow();
    });
  });

  describe("aggregate()", () => {
    it("computes independent medians for time, sent bytes and transfers", () => {
      const result = aggregate([
        {
          cold: {
            ms: 12,
            sentBytes: 4,
            payloadBytes: 50,
            http: { jsBytes: 600, wasmBytes: 700, totalInitialBytes: 1400 },
          },
        },
        {
          cold: {
            ms: 8,
            sentBytes: 5,
            payloadBytes: 80,
            http: { jsBytes: 900, wasmBytes: 500, totalInitialBytes: 1500 },
          },
        },
        {
          cold: {
            ms: 15,
            sentBytes: 8,
            payloadBytes: 70,
            http: { jsBytes: 300, wasmBytes: 800, totalInitialBytes: 1200 },
          },
        },
      ]);
      expect(result.cold).toEqual({
        samples: 3,
        medianMs: 12,
        p95Ms: 15,
        sentBytes: 5,
        payloadBytes: 70,
        jsBytes: 600,
        wasmBytes: 700,
        totalInitialBytes: 1400,
      });
    });
  });

  describe("previous()", () => {
    const snapshot = { digest: "a", count: 4222 };
    const full = { schemaVersion: 1, quick: false, snapshot };
    const timing = { medianMs: 20, p95Ms: 35 };

    it("requires both the snapshot digest and row count for Topics", () => {
      const row = {
        ...full,
        server: { "topics.search": timing },
        browser: { "50ms.topics.cold": timing },
      };
      for (const key of ["server.topics.search", "browser.50ms.topics.cold"]) {
        expect(previous([row], key, false, snapshot)).toEqual(timing);
        expect(previous([row], key, false, { ...snapshot, digest: "b" }))
          .toBeUndefined();
        expect(previous([row], key, false, { ...snapshot, count: 42 }))
          .toBeUndefined();
      }
    });

    it("keeps quick and full runs separate", () => {
      const key = "server.home.commit";
      const row = { ...full, server: { "home.commit": timing } };
      expect(previous([row], key, true, snapshot)).toBeUndefined();
      const quick = { ...row, quick: true };
      expect(previous([quick], key, true, snapshot)).toEqual(timing);
      expect(previous([quick], key, false, snapshot)).toBeUndefined();
    });

    it("returns the latest measurement for each RTT across partial runs", () => {
      const slow = { medianMs: 70, p95Ms: 85 };
      const older = { medianMs: 60, p95Ms: 90 };
      const newestFirst = [
        { ...full, browser: { "0ms.home.cold": timing } },
        { ...full, browser: { "50ms.home.cold": slow } },
        {
          ...full,
          browser: { "0ms.home.cold": older, "50ms.home.cold": older },
        },
      ];
      expect(previous(newestFirst, "browser.0ms.home.cold", false, snapshot))
        .toEqual(timing);
      expect(previous(newestFirst, "browser.50ms.home.cold", false, snapshot))
        .toEqual(slow);
    });
  });

  describe("targetFor()", () => {
    it("returns the Module 01 budgets in milliseconds for distinct endpoints", () => {
      const budgets: [string, number, number][] = [
        ["browser.home.cold", 250, 500],
        ["browser.chat.send.local", 1000 / 60, 50],
        ["browser.poll.vote.ack", 100, 200],
        ["browser.note.edit.peer", 100, 250],
        ["server.topics.wake", 15, 40],
        ["server.topics.read", 0.1, 0.4],
        ["server.topics.search", 8, 20],
        ["server.home.commit", 1.5, 4],
      ];
      for (const [key, medianMs, p95Ms] of budgets) {
        expect(targetFor(key)).toEqual({ medianMs, p95Ms });
      }
    });

    it("returns `undefined` for an unrecognized endpoint", () => {
      expect(targetFor("browser.unknown")).toBeUndefined();
    });
  });

  describe("compare()", () => {
    const key = "browser.unknown";
    const timing = (medianMs: number, p95Ms = medianMs) => ({
      medianMs,
      p95Ms,
    });

    it("reports a signed change relative to the previous median", () => {
      const result = compare(key, timing(150), timing(200));
      expect(result.status).toBe("WARN");
      expect(result.deltaMs).toBe(-50);
      expect(result.deltaPct).toBe(-25);
      expect(result.regression).toBe(false);
    });

    it("requires more than 20 ms of change below a 100 ms baseline", () => {
      expect(compare(key, timing(119), timing(99)).regression).toBe(false);
      expect(compare(key, timing(119.1), timing(99)).regression).toBe(true);
    });

    it("uses a strict 15% threshold from a 100 ms baseline onward", () => {
      expect(compare(key, timing(116), timing(100)).regression).toBe(true);
      expect(compare(key, timing(230), timing(200)).regression).toBe(false);
      expect(compare(key, timing(230.1), timing(200)).regression).toBe(true);
    });

    it("flags either target crossing even with a small or unchanged median", () => {
      const read = "server.topics.read";
      const limit = timing(0.1, 0.4);
      expect(compare(read, limit).status).toBe("PASS");
      for (const miss of [timing(0.101, 0.4), timing(0.1, 0.401)]) {
        const result = compare(read, miss, limit);
        expect(result.status).toBe("OVER");
        expect(result.regression).toBe(true);
        expect(compare(read, miss, miss).regression).toBe(false);
      }
    });

    it("marks a first miss without inventing a baseline", () => {
      const first = compare("server.topics.wake", timing(16, 30));
      expect(first.status).toBe("OVER");
      expect(first.deltaMs).toBeUndefined();
      expect(first.deltaPct).toBeUndefined();
      expect(first.regression).toBe(false);
    });
  });

  describe("readHistory()", () => {
    it("returns an empty history for a missing file", async () => {
      expect(await readHistory(crypto.randomUUID() + ".jsonl")).toEqual([]);
    });
  });

  describe("appendHistory()", { ignore: !canWrite }, () => {
    // The standalone benchmark test has write permission for temporary files.

    it("appends one JSON line per run and preserves nested data", async () => {
      const path = await Deno.makeTempFile();
      try {
        const first = { gitSha: "a", server: { wake: { medianMs: 0.05 } } };
        const second = { gitSha: "b", regressions: ["one\ntwo"], rttMs: 50 };
        await appendHistory(path, first);
        await appendHistory(path, second);
        expect(await Deno.readTextFile(path)).toBe(
          JSON.stringify(first) + "\n" + JSON.stringify(second) + "\n",
        );
        expect(await readHistory(path)).toEqual([first, second]);
      } finally {
        await Deno.remove(path);
      }
    });

    it("fails to read a truncated run after a valid run", async () => {
      const path = await Deno.makeTempFile();
      try {
        await appendHistory(path, { gitSha: "a" });
        await Deno.writeTextFile(path, "{", { append: true });
        await expect(readHistory(path)).rejects.toThrow();
      } finally {
        await Deno.remove(path);
      }
    });

    it("preserves the last complete run without a trailing newline", async () => {
      const path = await Deno.makeTempFile();
      try {
        await Deno.writeTextFile(path, '{"gitSha":"a"}');
        await appendHistory(path, { gitSha: "b" });
        expect(await readHistory(path)).toEqual([{ gitSha: "a" }, {
          gitSha: "b",
        }]);
      } finally {
        await Deno.remove(path);
      }
    });

    it("refuses a symbolic link or either name of a hard-linked file", async () => {
      const dir = await Deno.makeTempDir();
      try {
        const path = dir + "/history.jsonl";
        const alias = dir + "/alias.jsonl";
        const hard = dir + "/hard.jsonl";
        await Deno.writeTextFile(path, "{}\n");
        await Deno.symlink(path, alias);
        await expect(appendHistory(alias, {})).rejects.toThrow();
        await Deno.link(path, hard);
        await expect(appendHistory(path, {})).rejects.toThrow();
        await expect(appendHistory(hard, {})).rejects.toThrow();
        expect(await Deno.readTextFile(path)).toBe("{}\n");
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });
});

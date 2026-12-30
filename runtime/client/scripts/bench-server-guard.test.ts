import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import baseline from "../bench/server-timing-baseline.json" with {
  type: "json",
};
import { compareRuns } from "./bench-guard.ts";
import {
  builtPrograms,
  gateARun,
  serverBenchmark,
  steadyRun,
  topicsEngineRun,
} from "./bench-server-guard.ts";

describe("bench-server-guard", () => {
  // The checked-in measurements have the format that the programs print. The
  // `labels` workload has none, so its lines are written here.
  const recorded = (path: string) =>
    Deno.readTextFile(
      new URL("../../core/workloads/" + path, import.meta.url),
    );

  const topicsEngine = () => recorded("topics/figures.release.jsonl");
  const workloads = {
    server: () => recorded("document_control/figures.release.jsonl"),
    fabrichat: () => recorded("fabrichat/figures.release.jsonl"),
    home: () => recorded("home/figures.release.jsonl"),
    labels: () =>
      [10, 100, 1000].map((size) =>
        JSON.stringify({ arm: "rows", operation: "commit", size, median_ms: 8 })
      ).join("\n"),
  };

  describe("topicsEngineRun(), gateARun() and steadyRun()", () => {
    it("return a time for each action of the comparison", async () => {
      const runs = [topicsEngineRun(await topicsEngine())];
      for (const [name, output] of Object.entries(workloads)) {
        runs.push(gateARun(name, await output()));
      }
      const distribution = { n: 1, p50: 5 };
      runs.push(steadyRun({ saved: distribution, seen: distribution }));
      expect(runs.flatMap(({ values }) => Object.keys(values)))
        .toEqual(Object.keys(serverBenchmark(10).actions));
      expect(runs[0].values["search, 100 topics"].ms).toBeGreaterThan(0);
    });
  });

  describe("gateARun()", () => {
    it("takes the time of the arrangement that ships", async () => {
      const output = await workloads.fabrichat();
      const sent = output.trim().split("\n")
        .map((line) => JSON.parse(line))
        .find((record) =>
          record.operation === "send" && record.size === 10000 &&
          record.arm === "rows"
        );
      const { values } = gateARun("fabrichat", output);
      expect(values["send a chat message, 10000 messages"].ms)
        .toBe(sent.median_ms);
    });

    it("throws when an operation is missing", async () => {
      const home = (await workloads.home())
        .replaceAll('"tab_switch"', '"tab"');
      expect(() => gateARun("home", home))
        .toThrow('Expected one figure for "switch tabs in a Home, 100 pieces"');
    });
  });

  describe("builtPrograms()", () => {
    const built = (name: string) =>
      JSON.stringify({ target: { name }, executable: "/target/" + name });
    const library = JSON.stringify({ target: { name: "a" }, executable: null });
    const finished = JSON.stringify({ reason: "build-finished" });

    it("returns the path of each program", () => {
      const messages = [
        library,
        built("gate-a"),
        built("topics-figures"),
        finished,
      ];
      expect(builtPrograms(messages.join("\n") + "\n")).toEqual({
        topicsEngine: "/target/topics-figures",
        gateA: "/target/gate-a",
      });
    });

    it("throws when a program was not built", () => {
      expect(() => builtPrograms([built("gate-a"), finished].join("\n")))
        .toThrow("Cargo built no topics-figures");
    });
  });

  describe("serverBenchmark()", () => {
    it("runs both versions together four times", () => {
      expect(serverBenchmark(10).order).toEqual({ rounds: 4 });
    });

    it("gives each operation in the baseline file its own limit", () => {
      const { limitPercent, actionLimitPercent } = baseline;
      const benchmark = serverBenchmark(limitPercent, actionLimitPercent);
      const run = (ms: number) => ({
        values: Object.fromEntries(
          Object.keys(benchmark.actions).map((action) => [action, { ms }]),
        ),
      });
      const over = (percent: number) =>
        compareRuns(
          benchmark,
          Array(4).fill(run(100)),
          Array(4).fill(run(100 + percent)),
        ).filter(({ measures }) => measures.ms.over)
          .map(({ action }) => action);
      const own = Object.entries(actionLimitPercent);
      expect(own.length).toBeGreaterThan(0);
      const others = Object.keys(benchmark.actions)
        .filter((action) => !(action in actionLimitPercent));
      expect(over(limitPercent - 1)).toEqual([]);
      expect(over(limitPercent + 1)).toEqual(others);
      for (const [action, limit] of own) {
        expect(over(limit - 1)).not.toContain(action);
        expect(over(limit + 1)).toContain(action);
      }
    });
  });
});

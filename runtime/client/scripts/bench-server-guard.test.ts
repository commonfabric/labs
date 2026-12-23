import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  builtPrograms,
  gateARun,
  patternsRun,
  serverBenchmark,
  topicsEngineRun,
} from "./bench-server-guard.ts";

describe("bench-server-guard", () => {
  const baseline = "0".repeat(40);

  // The checked-in measurements have the format that the programs print.
  const recorded = (path: string) =>
    Deno.readTextFile(
      new URL("../../core/workloads/" + path, import.meta.url),
    );

  const topicsEngine = () => recorded("topics/figures.release.jsonl");
  const workloads = {
    server: () => recorded("document_control/figures.release.jsonl"),
    fabrichat: () => recorded("fabrichat/figures.release.jsonl"),
    home: () => recorded("home/figures.release.jsonl"),
  };

  const timing = (medianMs: number) => ({ medianMs, avgMs: 100 });
  const pattern = (entry: string, ms: number) => ({
    entry,
    planHash: "a",
    compile: timing(ms),
    check: timing(ms + 1),
    install: timing(ms + 2),
  });
  const small = pattern("apps/bookmarks/main.tsx", 5);
  const large = pattern("system/fabrichat/main.tsx", 30);

  describe("topicsEngineRun(), gateARun() and patternsRun()", () => {
    it("return a time for each action of the comparison", async () => {
      const runs = [topicsEngineRun(await topicsEngine())];
      for (const [name, output] of Object.entries(workloads)) {
        runs.push(gateARun(name, await output()));
      }
      runs.push(patternsRun(JSON.stringify({ patterns: { small, large } })));
      expect(runs.flatMap(({ values }) => Object.keys(values)))
        .toEqual(Object.keys(serverBenchmark(10, baseline).actions));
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

  describe("patternsRun()", () => {
    it("takes the median of each step", () => {
      const record = JSON.stringify({ patterns: { small, large } });
      expect(
        patternsRun(record)
          .values["install a large pattern, system/fabrichat/main.tsx"],
      ).toEqual({ ms: 32 });
    });

    it("throws when a step is missing", () => {
      const { check: _, ...rest } = large;
      expect(() =>
        patternsRun(JSON.stringify({ patterns: { small, large: rest } }))
      ).toThrow("check");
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
      expect(serverBenchmark(10, baseline).order).toEqual({ rounds: 4 });
    });
  });
});

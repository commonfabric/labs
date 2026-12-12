import { expect } from "@std/expect";
import { dirname, fromFileUrl } from "@std/path";
import { type LaneOptions, runLane } from "@commonfabric/ci/lane";
import { duration } from "@commonfabric/ci/selection/duration";
import { deriveDials } from "@commonfabric/ci/selection/policy";
import { describe, it } from "@commonfabric/test-support/test";
import { LABS, LABS_DIALS } from "./ci-repository.ts";

/** This repository's working tree, found from this file. */
const REPOSITORY = dirname(dirname(fromFileUrl(import.meta.url)));

describe("planning a lane without running it", () => {
  /**
   * Whether lane 2 of the full run succeeds, and what it prints, as
   * `options` asks. Selection is off, but the manifest is read either way
   * for what things cost, so the store is held out the way the no-share case
   * holds it out: otherwise this plans against whatever was published last.
   */
  async function printed(
    options: Partial<LaneOptions>,
  ): Promise<{ ok: boolean; text: string }> {
    const lines: string[] = [];
    const log = console.log;
    console.log = (line: string) => lines.push(line);
    try {
      const ok = await runLane({
        lane: 2,
        of: 5,
        full: true,
        dryRun: true,
        laneCount: false,
        root: REPOSITORY,
        ...options,
      }, {
        repository: LABS,
        manifest: ({ at }) =>
          Promise.resolve({ absent: `no manifest at ${at}: held out here` }),
      });
      return { ok, text: lines.join("\n") };
    } finally {
      console.log = log;
    }
  }

  it("names a plan described already in one line, with its projection", async () => {
    const described = (await printed({ described: true })).text;
    const projected = /Projected: (\S+) of ([^\s,]+)/.exec(
      (await printed({})).text,
    );
    expect(projected).not.toBeNull();
    expect(described).toContain("ci-lane: running lane 2 of 5 as described: ");
    expect(described).toContain("workspace-unit");
    expect(described).toContain(
      `projected at ${projected![1]} of ${projected![2]}, unselected: `,
    );
    expect(described).not.toContain("Lane 2 of 5");
    expect(described).not.toContain("| Suite |");
    expect(described.split("\n")).toHaveLength(1);
  });

  it("plans the full run against the working tree", async () => {
    // What this reaches is the topology and the packing.

    const { ok, text } = await printed({});
    expect(ok).toBe(true);
    expect(text).toContain("Lane 2 of 5");
    // A lane's share of the full run is a real share of real suites,
    // measured against the full run's own budget rather than a pull
    // request's.
    expect(text).toContain("workspace-unit");
    expect(text).toContain(
      `of ${duration(deriveDials(LABS_DIALS).FULL_LANE_BUDGET_SECONDS)}`,
    );
  });
});

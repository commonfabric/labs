import {
  readRegistered,
  readResults,
  type TestRecord,
} from "@commonfabric/test-support/records";
import { removeDirectory } from "@commonfabric/test-support/remove-directory";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import { copy } from "@std/fs/copy";
import { walk } from "@std/fs/walk";
import * as path from "@std/path";
import {
  cargoSuite,
  type CargoSuiteOptions,
  cargoTargets,
} from "../../src/cargo/mod.ts";
import { main as metadataCheck } from "../../src/cargo/metadata.ts";
import { measuringInto } from "../../src/test-topology/suite.ts";

const FIXTURE = path.fromFileUrl(new URL("./fixture/", import.meta.url));

const LIB = "sums/src/lib.rs";
const BIN = "sums/src/main.rs";
const ADDING = "sums/tests/adding.rs";
const WHOLE = "sums/tests/whole.rs";

/** The directories the running test made, which it removes when it ends. */
const made: string[] = [];

/** A copy of the fixture workspace as a repository root of its own. */
async function fixture(): Promise<string> {
  const dir = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "cargo-run-" }),
  );
  made.push(dir);
  const root = path.join(dir, "repository");
  await copy(FIXTURE, root);
  return root;
}

/** What one batch of the fixture's suite does. */
interface Batch {
  status: Deno.CommandStatus;
  stdout: string;
  records: TestRecord[];
  listed: TestRecord[];
  failures: Map<TestRecord, string>;
  registered: Map<string, Set<string>>;
  outcomes: Map<string, string>;
}

/** How a batch of the fixture's suite is asked for. */
interface Asked {
  options?: Partial<CargoSuiteOptions>;
  units?: string[];
  skip?: Record<string, string[]>;
  env?: Record<string, string>;
  measured?: boolean;
}

/** The fixture's suite, built as a repository builds one. */
async function suiteOf(root: string, options: Partial<CargoSuiteOptions>) {
  const targets = await cargoTargets(root, ".");
  return cargoSuite({
    id: "sums",
    needs: ["cargo"],
    workspace: ".",
    targets,
    records: { kind: "unit", scope: "sums" },
    cargoArgs: ["--locked"],
    jobs: 1,
    measured: [{ member: "sums", reachedBy: ["sums/"], units: [LIB] }],
    ...options,
  });
}

/** The command a batch of the fixture's suite runs, and what it runs with. */
async function invocationOf(root: string, asked: Asked) {
  const suite = await suiteOf(root, asked.options ?? {});
  const work = path.dirname(root);
  const requests = (asked.units ?? suite.units).map((unit) => ({
    unit,
    skip: (asked.skip?.[unit] ?? []).map((name) => `${unit}::${name}`),
  }));
  const [invocation] = await suite.command(requests, {
    root,
    outputDir: path.join(work, "output"),
    spoolDir: path.join(work, "spool"),
    ...(asked.measured
      ? {
        coverageDir: path.join(work, "coverage"),
        measuredMembers: new Set(["sums"]),
      }
      : {}),
  });
  if (invocation === undefined) throw new Error("the batch ran nothing");
  const [command, ...args] = invocation.command;
  return new Deno.Command(command!, {
    args,
    cwd: invocation.cwd,
    env: {
      ...invocation.env,
      CF_TEST_RECORDS_DIR: path.join(work, "spool"),
      CF_TEST_ROOT: root,
      CF_TEST_SHUFFLE_SEED: "7",
      ...asked.env,
    },
    stdout: "piped",
    stderr: "piped",
  });
}

/** Runs a batch of the fixture's suite and reads back what it recorded. */
async function runBatch(root: string, asked: Asked = {}): Promise<Batch> {
  const output = await (await invocationOf(root, asked)).output();
  const spool = path.join(path.dirname(root), "spool");
  const results = await readResults(spool, {
    place: () => ({ kind: "unit", scope: "sums", qualifiedByFile: true }),
  });
  return {
    status: output,
    stdout: new TextDecoder().decode(output.stdout),
    records: results.records,
    listed: results.listed,
    failures: results.failures,
    registered: await readRegistered(spool, { qualifiedByFile: true }),
    outcomes: new Map(
      [...results.records, ...results.listed].map((record) => [
        record.test.n,
        record.outcome,
      ]),
    ),
  };
}

/** The lines `file` holds, or none where it is missing. */
async function linesOf(file: string): Promise<string[]> {
  try {
    return (await Deno.readTextFile(file)).trim().split("\n");
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return [];
    throw error;
  }
}

describe("cargo-suite", () => {
  describe("cargoTargets()", () => {
    it("returns every target `cargo test` builds, with what reaches each", async () => {
      const root = path.dirname(FIXTURE);
      const targets = await cargoTargets(root, "fixture");
      const at = (file: string) => `fixture/sums/${file}`;
      expect(
        targets.map(({ sources: _, modules: _m, tested: _t, ...target }) =>
          target
        ),
      ).toEqual([
        {
          unit: at("src/lib.rs"),
          package: "sums",
          kind: "lib",
          name: "sums",
          requiredFeatures: [],
          packageFeatures: {},
          memberFeatures: [],
          harness: true,
        },
        {
          unit: at("src/main.rs"),
          package: "sums",
          kind: "bin",
          name: "sums",
          requiredFeatures: [],
          packageFeatures: {},
          memberFeatures: [],
          harness: true,
        },
        {
          unit: at("tests/adding.rs"),
          package: "sums",
          kind: "test",
          name: "adding",
          requiredFeatures: [],
          packageFeatures: {},
          memberFeatures: [],
          harness: true,
        },
        {
          unit: at("tests/whole.rs"),
          package: "sums",
          kind: "test",
          name: "whole",
          requiredFeatures: [],
          packageFeatures: {},
          memberFeatures: [],
          harness: false,
        },
      ]);

      // The library's modules reach it, and the binary's root, which is a
      // target of its own, does not.
      expect(targets[0]!.sources).toEqual([
        at("src/extra.rs"),
        at("src/lib.rs"),
      ]);
      expect(targets[2]!.sources).toEqual([at("tests/adding.rs")]);
      expect(targets[0]!.modules).toEqual(
        new Map([["", [at("src/lib.rs")]], ["extra", [at("src/extra.rs")]]]),
      );
      expect(targets.map(({ tested }) => tested)).toEqual([
        [at("src/lib.rs")],
        [at("src/main.rs")],
        [at("tests/adding.rs")],
        [],
      ]);
    });

    it("throws where the workspace has no manifest", async () => {
      const root = await Deno.makeTempDir();
      try {
        await expect(cargoTargets(root, ".")).rejects.toThrow(
          "cannot be read as a Cargo manifest",
        );
      } finally {
        await removeDirectory(root);
      }
    });
  });

  describe("the manifest reading", () => {
    it("says what Cargo says of the fixture's packages", async () => {
      // `main()` prints each difference, so a failure here names them.
      expect(await metadataCheck([path.join(path.dirname(FIXTURE), "fixture")]))
        .toBe(0);
    });
  });

  describe("the driver", () => {
    afterEach(async () => {
      for (const dir of made.splice(0)) await removeDirectory(dir);
    });

    it("records each test it runs and each the list or the code skips", async () => {
      const root = await fixture();
      const batch = await runBatch(root, {
        skip: { [LIB]: ["tests::doubles"] },
      });
      expect(batch.status.code).toBe(0);
      expect(Object.fromEntries(batch.outcomes)).toEqual({
        [`${LIB}::tests::adds`]: "pass",
        [`${LIB}::tests::doubles`]: "skip",
        [`${LIB}::tests::fails_when_asked`]: "pass",
        [`${LIB}::tests::reads_its_manifest_directory`]: "pass",
        [`${LIB}::tests::waits_where_asked`]: "pass",
        [`${LIB}::tests::ignored`]: "skip",
        [`${BIN}::tests::runs`]: "pass",
        [`${ADDING}::adds_from_outside`]: "pass",
        [`${WHOLE}::whole`]: "pass",
      });
      expect(batch.listed.map((record) => record.test.n)).toEqual([
        `${LIB}::tests::doubles`,
      ]);
      expect([...batch.registered.get(LIB) ?? []].sort()).toEqual([
        `${LIB}::tests::adds`,
        `${LIB}::tests::doubles`,
        `${LIB}::tests::fails_when_asked`,
        `${LIB}::tests::ignored`,
        `${LIB}::tests::reads_its_manifest_directory`,
        `${LIB}::tests::waits_where_asked`,
      ]);
      expect(batch.stdout).toContain("Test order shuffled with seed 7.");
    });

    it("fails a test that fails and a whole binary that exits with an error", async () => {
      const root = await fixture();
      const batch = await runBatch(root, { env: { SUMS_FAIL: "1" } });
      expect(batch.status.code).toBe(1);
      const failed = batch.records.filter((record) =>
        record.outcome === "fail"
      );
      expect(failed.map((record) => record.test.n).sort()).toEqual([
        `${LIB}::tests::fails_when_asked`,
        `${WHOLE}::whole`,
      ]);
      expect(batch.failures.get(failed[0]!)).toContain("asked to fail");
      expect(batch.outcomes.get(`${LIB}::tests::adds`)).toBe("pass");
    });

    it("runs the tests in the order the seed shuffles them into", async () => {
      const root = await fixture();
      const order = async (seed: string): Promise<string[]> => {
        const log = await Deno.makeTempFile({ dir: path.dirname(root) });
        await runBatch(root, {
          units: [LIB, ADDING],
          env: { CF_TEST_SHUFFLE_SEED: seed, SUMS_LOG: log },
        });
        return await linesOf(log);
      };
      const first = await order("1");
      expect(await order("1")).toEqual(first);
      expect(await order("2")).not.toEqual(first);
      expect([...first].sort()).toEqual([
        "adds",
        "adds_from_outside",
        "doubles",
        "fails_when_asked",
        "reads_its_manifest_directory",
        "waits_where_asked",
      ]);
    });

    it("builds and runs only the targets the batch asks for", async () => {
      const root = await fixture();
      const batch = await runBatch(root, { units: [ADDING] });
      expect([...batch.outcomes.keys()]).toEqual([
        `${ADDING}::adds_from_outside`,
      ]);
      expect([...batch.registered.keys()]).toEqual([ADDING]);
    });

    it("runs the ignored tests where the suite asks for them", async () => {
      const root = await fixture();
      // A target without Rust's test harness has no ignored tests to run.
      const harnessed = (await cargoTargets(root, ".")).filter((target) =>
        target.harness
      );
      const only = await runBatch(root, {
        options: { ignored: "only", targets: harnessed },
        units: [LIB],
      });
      expect(Object.fromEntries(only.outcomes)).toEqual({
        [`${LIB}::tests::ignored`]: "pass",
      });
    });

    it("fails every target of a package that does not build", async () => {
      const root = await fixture();
      await Deno.writeTextFile(
        path.join(root, "sums/src/extra.rs"),
        "nonsense",
      );
      const batch = await runBatch(root, { units: [LIB, ADDING] });
      expect(batch.status.code).toBe(1);
      expect(
        batch.records.map((record) => [record.test.n, record.outcome]).sort(),
      ).toEqual([[LIB, "fail"], [ADDING, "fail"]]);
      // The integration test fails for its library's errors.
      for (const failure of batch.failures.values()) {
        expect(failure).toContain("extra.rs");
      }
      expect(batch.registered.size).toBe(0);
    });

    it("writes the coverage of the measured targets' tests as LCOV over the checkout", async () => {
      const root = await fixture();
      const batch = await runBatch(root, {
        units: [LIB, ADDING],
        measured: true,
      });
      expect(batch.status.code).toBe(0);
      const directory = measuringInto({
        coverageDir: path.join(path.dirname(root), "coverage"),
      }, "sums")!;
      // An instrumented process no measured test started writes its profile
      // outside the checkout too.
      const strays = await Array.fromAsync(
        walk(root, { exts: [".profraw"], skip: [/[\\/]target$/] }),
      );
      expect(strays.map(({ path: file }) => file)).toEqual([]);
      const reports = [];
      for await (const entry of Deno.readDir(directory)) {
        reports.push(await Deno.readTextFile(path.join(directory, entry.name)));
      }
      expect(reports.length).toBe(1);
      const report = reports[0]!;
      const sources = [...report.matchAll(/^SF:(.*)$/gm)].map(([, file]) =>
        file
      );
      // The binary the integration test may start is measured with it, and no
      // test of the set runs its `main`.
      expect(sources.sort()).toEqual([
        "sums/src/extra.rs",
        "sums/src/lib.rs",
        "sums/src/main.rs",
      ]);
      const lib = await Deno.readTextFile(path.join(root, LIB));
      const lineOf = (text: string) =>
        lib.split("\n").findIndex((line) => line.includes(text)) + 1;
      const hits = (line: number) =>
        new RegExp(`^DA:${line},(\\d+)$`, "m").exec(report)?.[1];
      expect(hits(lineOf("a + b"))).not.toBe("0");
      expect(hits(lineOf("a * 3"))).toBe("0");
    });

    it("writes the coverage of a measured target without tests as covering nothing", async () => {
      const root = await fixture();
      const lib = path.join(root, LIB);
      const text = await Deno.readTextFile(lib);
      await Deno.writeTextFile(
        lib,
        text.slice(0, text.indexOf("#[cfg(test)]")),
      );
      const batch = await runBatch(root, { units: [LIB], measured: true });
      expect(batch.status.code).toBe(0);
      const directory = measuringInto({
        coverageDir: path.join(path.dirname(root), "coverage"),
      }, "sums")!;
      const reports = await Array.fromAsync(Deno.readDir(directory));
      expect(reports.length).toBe(1);
      const report = await Deno.readTextFile(
        path.join(directory, reports[0]!.name),
      );
      const line = text.split("\n").findIndex((one) => one.includes("a + b")) +
        1;
      expect(new RegExp(`^DA:${line},(\\d+)$`, "m").exec(report)?.[1])
        .toBe("0");
      expect(report).not.toMatch(/^DA:\d+,[1-9]/m);
    });

    it("stops every test it is running when it is sent a termination signal", async () => {
      const root = await fixture();
      const pipe = path.join(path.dirname(root), "waiting");
      await new Deno.Command("mkfifo", { args: [pipe] }).output();
      const driver = (await invocationOf(root, {
        units: [LIB],
        env: { SUMS_WAIT: pipe },
      })).spawn();
      // Opening the pipe waits for the test to open it, so reading it is
      // what says the test is running. A driver that ends first opens it in
      // the test's place, so that the read ends and the test fails.
      let read = false;
      const exited = driver.output().then(async (output) => {
        if (!read) await Deno.writeTextFile(pipe, "exited\n");
        return output;
      });
      const said = await Deno.readTextFile(pipe);
      read = true;
      expect(said).toBe("waiting\n");
      driver.kill("SIGTERM");
      expect((await exited).code).toBe(143);
      const spool = path.join(path.dirname(root), "spool");
      const results = await readResults(spool, {
        place: () => ({ kind: "unit", scope: "sums", qualifiedByFile: true }),
      });
      expect(results.records.map((record) => record.test.n)).not.toContain(
        `${LIB}::tests::waits_where_asked`,
      );
    });
  });
});

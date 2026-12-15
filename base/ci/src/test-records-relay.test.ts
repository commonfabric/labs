import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  composeCiContext,
  decideRun,
  main,
  memberActorIdsOf,
  parseDecideArgs,
  parseRelayArgs,
  relayArtifacts,
  runFactsOfPayload,
  shouldShipRun,
} from "./test-records-relay.ts";
import type { Json } from "./json.ts";
import { testRepository } from "./test-selection/testing.ts";
import { gunzipToText } from "@commonfabric/test-support/records";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

/** The repository whose records the cases relay. */
const BAKERY = testRepository();
const REPO = BAKERY.name;

const PAYLOAD = {
  workflow_run: {
    id: 987654,
    run_attempt: 2,
    name: "CI",
    event: "pull_request",
    head_sha: "a".repeat(40),
    head_branch: "feature-branch",
    run_started_at: "2026-08-17T20:30:00Z",
    repository: { full_name: "commonfabric/bakery" },
    head_repository: {
      full_name: "commonfabric/bakery",
      owner: { id: 169099394 },
    },
    actor: { login: "octocat", id: 5453321 },
  },
};

/**
 * The lines of the records object a multipart create request carries. The
 * gzip payload sits between the second blank line and the final boundary;
 * both are found in bytes, since character indexes drift on binary content.
 */
async function uploadedLines(bytes: Uint8Array): Promise<string[]> {
  const indexOfBytes = (needle: string, from: number): number => {
    const pattern = new TextEncoder().encode(needle);
    outer: for (let i = from; i <= bytes.length - pattern.length; i++) {
      for (let j = 0; j < pattern.length; j++) {
        if (bytes[i + j] !== pattern[j]) continue outer;
      }
      return i;
    }
    return -1;
  };
  const firstBlank = indexOfBytes("\r\n\r\n", 0);
  const payloadStart = indexOfBytes("\r\n\r\n", firstBlank + 4) + 4;
  let payloadEnd = -1;
  for (let i = bytes.length - 4; i >= 0; i--) {
    if (indexOfBytes("\r\n--", i) === i) {
      payloadEnd = i;
      break;
    }
  }
  const ndjson = await gunzipToText(bytes.slice(payloadStart, payloadEnd));
  return ndjson.trimEnd().split("\n");
}

describe("test-records-relay", () => {
  describe("runFactsOfPayload()", () => {
    it("returns the run facts of a workflow_run payload", () => {
      expect(runFactsOfPayload(PAYLOAD)).toEqual({
        workflowRunId: "987654",
        runAttempt: 2,
        workflow: "CI",
        event: "pull_request",
        headSha: "a".repeat(40),
        headBranch: "feature-branch",
        runStartedAt: "2026-08-17T20:30:00Z",
        fork: false,
        actorId: "5453321",
        headOwnerId: "169099394",
      });
    });

    it("returns fork for a differing head repository, and for a payload without both names", () => {
      const forked = structuredClone(PAYLOAD);
      forked.workflow_run.head_repository.full_name = "attacker/bakery";
      expect(runFactsOfPayload(forked).fork).toBe(true);
      const { head_repository: _, ...bare } = PAYLOAD.workflow_run;
      expect(runFactsOfPayload({ workflow_run: bare }).fork).toBe(true);
    });

    it("throws for a payload with no run facts", () => {
      expect(() => runFactsOfPayload({})).toThrow();
    });

    it("throws for a payload that is not an object", () => {
      expect(() => runFactsOfPayload("CI")).toThrow(
        "the workflow_run payload is missing run facts",
      );
    });

    it("throws for a workflow_run that is not an object", () => {
      expect(() => runFactsOfPayload({ workflow_run: 987654 })).toThrow(
        "the workflow_run payload is missing run facts",
      );
    });
  });

  describe("shouldShipRun()", () => {
    const members = new Set(["5453321", "12029"]);

    it("returns true for a same-repository run whatever the actor", () => {
      const run = runFactsOfPayload(PAYLOAD);
      expect(shouldShipRun(run, members)).toBe(true);
      expect(shouldShipRun(run, new Set<string>())).toBe(true);
    });

    /** The payload of a run of a fork that `owner` owns, started by `actor`. */
    const forkRun = (owner: number | undefined, actor: number | undefined) => {
      const run: { [key: string]: Json } = {
        ...PAYLOAD.workflow_run,
        head_repository: {
          full_name: "someone/bakery",
          ...(owner === undefined ? {} : { owner: { id: owner } }),
        },
      };
      if (actor === undefined) delete run.actor;
      else run.actor = { login: "someone", id: actor };
      return runFactsOfPayload({ workflow_run: run });
    };

    it("returns true for a fork run of a listed member's fork, started by a listed member", () => {
      expect(shouldShipRun(forkRun(5453321, 5453321), members)).toBe(true);
      expect(shouldShipRun(forkRun(5453321, 12029), members)).toBe(true);
    });

    it("returns false for a fork run by an unlisted actor", () => {
      expect(shouldShipRun(forkRun(999999999, 999999999), members)).toBe(
        false,
      );
      expect(shouldShipRun(forkRun(5453321, 999999999), members)).toBe(false);
    });

    it("returns false for a fork run a listed member started on an unlisted account's fork", () => {
      // A member who updates a non-member's pull request branch is the
      // run's actor, but the code the run executed is the fork owner's.
      expect(shouldShipRun(forkRun(999999999, 5453321), members)).toBe(false);
    });

    it("returns false for a fork run with no readable actor or owner, and with an empty list", () => {
      expect(shouldShipRun(forkRun(5453321, undefined), members)).toBe(false);
      expect(shouldShipRun(forkRun(undefined, 5453321), members)).toBe(false);
      // A deleted fork leaves no head repository at all.
      const deleted = runFactsOfPayload({
        workflow_run: { ...PAYLOAD.workflow_run, head_repository: null },
      });
      expect(deleted.fork).toBe(true);
      expect(shouldShipRun(deleted, members)).toBe(false);
      expect(shouldShipRun(forkRun(5453321, 5453321), new Set<string>())).toBe(
        false,
      );
    });
  });

  describe("decideRun()", () => {
    const run = runFactsOfPayload(PAYLOAD);
    const fork = runFactsOfPayload({
      workflow_run: {
        ...PAYLOAD.workflow_run,
        head_repository: { full_name: "fork/bakery", owner: { id: 7 } },
      },
    });

    it("returns ships and the lone artifact's name for a run with one test-records artifact", () => {
      expect(
        decideRun(run, new Set(), [
          "lane-coverage-tests-1",
          "test-records-x-a2",
        ]),
      ).toEqual({ ships: true, lone: "test-records-x-a2" });
    });

    it("returns ships and no lone name for a run with several", () => {
      expect(
        decideRun(run, new Set(), ["test-records-x-a2", "test-records-y-a2"]),
      ).toEqual({ ships: true });
    });

    it("returns no ships for a run with no test-records artifact", () => {
      expect(decideRun(run, new Set(), ["lane-coverage-tests-1"]))
        .toEqual({ ships: false });
      expect(decideRun(run, new Set(), [])).toEqual({ ships: false });
    });

    it("returns no ships for a run whose attempt uploaded none, whatever another did", () => {
      expect(decideRun(run, new Set(), ["test-records-x-a1"]))
        .toEqual({ ships: false });
      expect(decideRun(run, new Set(), ["test-records-x-a3"]))
        .toEqual({ ships: false });
    });

    it("returns no lone name where another attempt's artifact is downloaded too", () => {
      // The download fetches every attempt's, so two directories land.
      expect(
        decideRun(run, new Set(), ["test-records-x-a1", "test-records-x-a2"]),
      ).toEqual({ ships: true });
    });

    it("throws, naming it, for a test-records artifact naming no attempt", () => {
      // Whatever else the run uploaded, and whether or not it ships: no
      // relay can date such an artifact, so the decision fails rather than
      // start a job holding the credential only for it to fail.
      for (
        const names of [
          ["test-records-x"],
          ["test-records-y-a2", "test-records-x"],
        ]
      ) {
        expect(() => decideRun(run, new Set(), names)).toThrow(
          "test-records-x names no attempt",
        );
        expect(() => decideRun(fork, new Set(), names)).toThrow(
          "test-records-x names no attempt",
        );
      }
    });

    it("returns no ships, and no name, for a run the member gate refuses", () => {
      expect(decideRun(fork, new Set(["5453321"]), ["test-records-x-a2"]))
        .toEqual({ ships: false });
      expect(
        decideRun(fork, new Set(["5453321", "7"]), ["test-records-x-a2"]),
      ).toEqual({ ships: true, lone: "test-records-x-a2" });
    });
  });

  describe("composeCiContext()", () => {
    it("takes run identity from the payload and machine facts from the artifact", () => {
      const context = composeCiContext(
        REPO,
        runFactsOfPayload(PAYLOAD),
        {
          job: "Test (3/8)",
          shard: "3/8",
          commit: "b".repeat(40),
          os: "linux",
          arch: "x86_64",
          denoVersion: "2.9.4",
        },
        "test-records-test-3",
      );
      expect(context.commit).toBe("b".repeat(40));
      expect(context.ci?.job).toBe("Test (3/8)");
      expect(context.ci?.runAttempt).toBe(2);
      expect(context.ci?.shard).toBe("3/8");
      expect(context.ci?.headCommit).toBe("a".repeat(40));
      expect(context.branch).toBe("feature-branch");
      expect(context.startedAt).toBe("2026-08-17T20:30:00Z");
      expect(context.env).toBe("ci");
      expect(context.dirty).toBe(false);
      expect(context.ci?.event).toBe("pull_request");
      expect(context.ci?.fork).toBe(false);
    });

    it("carries the seed the job shuffled by, and none it did not report", () => {
      const seeded = composeCiContext(
        REPO,
        runFactsOfPayload(PAYLOAD),
        { shuffleSeed: 20260922 },
        "test-records-check",
      );
      expect(seeded.shuffleSeed).toBe(20260922);
      const unseeded = composeCiContext(
        REPO,
        runFactsOfPayload(PAYLOAD),
        {},
        "test-records-check",
      );
      expect(Object.hasOwn(unseeded, "shuffleSeed")).toBe(false);
    });

    it("falls back to the artifact name when job.json is missing", () => {
      const context = composeCiContext(
        REPO,
        runFactsOfPayload(PAYLOAD),
        {},
        "test-records-check",
      );
      expect(context.ci?.job).toBe("test-records-check");
      expect(context.commit).toBe("a".repeat(40));
      expect(context.os).toBe("unknown");
    });

    it("records no head commit for a push run", () => {
      const push = structuredClone(PAYLOAD);
      push.workflow_run.event = "push";
      const context = composeCiContext(
        REPO,
        runFactsOfPayload(push),
        {},
        "test-records-check",
      );
      expect(context.ci?.headCommit).toBeUndefined();
    });
  });

  describe("relayArtifacts()", () => {
    let dir: string;

    beforeEach(async () => {
      dir = await Deno.makeTempDir({ prefix: "test-records-relay-" });
    });

    afterEach(async () => {
      await Deno.remove(dir, { recursive: true }).catch(() => {});
    });

    it("ships one deterministic object per artifact directory", async () => {
      const artifact = join(dir, "test-records-check-a2");
      await Deno.mkdir(artifact);
      await Deno.writeTextFile(
        join(artifact, "job.json"),
        JSON.stringify({
          job: "Check",
          commit: "b".repeat(40),
          os: "linux",
          arch: "x86_64",
          denoVersion: "2.9.4",
          shuffleSeed: 20260922,
        }),
      );
      await Deno.writeTextFile(
        join(artifact, "records.ndjson"),
        '{"line":"record","test":{"k":"gate","s":"repo","n":"check-docs"},' +
          '"outcome":"pass","durationMs":1500}\n' +
          "not a record\n",
      );

      const requests: { url: string; body: Uint8Array }[] = [];
      const failed = await relayArtifacts({
        artifactsDir: dir,
        repository: BAKERY,
        run: runFactsOfPayload(PAYLOAD),
        token: "token-1",
        fetch: ((input: URL | RequestInfo, init?: RequestInit) => {
          requests.push({
            url: String(input),
            body: init?.body as Uint8Array,
          });
          return Promise.resolve(new Response("{}", { status: 200 }));
        }) as typeof fetch,
      });

      expect(failed).toEqual([]);
      expect(requests.length).toBe(1);
      const bytes = requests[0]!.body;
      const bodyText = new TextDecoder("utf-8", { fatal: false }).decode(
        bytes,
      );
      expect(bodyText).toContain(
        '"name":"bakery/test-records/submissions/ci/v1/2026/08/17/' +
          'run-987654-test-records-check-a2.ndjson"',
      );
      const lines = await uploadedLines(bytes);
      expect(lines.length).toBe(2);
      const context = JSON.parse(lines[0]!);
      expect(context.line).toBe("context");
      expect(context.ci.job).toBe("Check");
      expect(context.shuffleSeed).toBe(20260922);
      expect(JSON.parse(lines[1]!).test.n).toBe("check-docs");
    });

    it("ships only its own attempt's artifacts, named by that attempt's start", async () => {
      for (
        const name of [
          "test-records-check-a1",
          "test-records-check-a2",
          "test-records-check-a12",
        ]
      ) {
        await Deno.mkdir(join(dir, name));
        await Deno.writeTextFile(join(dir, name, "records.ndjson"), "");
      }
      const names: string[] = [];
      const failed = await relayArtifacts({
        artifactsDir: dir,
        repository: BAKERY,
        run: runFactsOfPayload(PAYLOAD),
        token: "t",
        fetch: ((_input: URL | RequestInfo, init?: RequestInit) => {
          const body = new TextDecoder("utf-8", { fatal: false }).decode(
            init?.body as Uint8Array,
          );
          names.push(body.match(/"name":"([^"]+)"/)![1]!);
          return Promise.resolve(new Response("{}", { status: 200 }));
        }) as typeof fetch,
      });
      expect(failed).toEqual([]);
      expect(names).toEqual([
        "bakery/test-records/submissions/ci/v1/2026/08/17/" +
        "run-987654-test-records-check-a2.ndjson",
      ]);
    });

    it("fails each file outside an artifact directory, and still ships the artifacts beside it", async () => {
      // A lone artifact downloaded into the directory itself leaves its
      // files at the top, with no name to ship them under.
      await Deno.writeTextFile(join(dir, "records.ndjson"), "");
      await Deno.writeTextFile(join(dir, "job.json"), "{}");
      await Deno.mkdir(join(dir, "test-records-check-a2"));
      await Deno.writeTextFile(
        join(dir, "test-records-check-a2", "records.ndjson"),
        "",
      );
      const names: string[] = [];
      const errors: string[] = [];
      const error = console.error;
      console.error = (line: string) => errors.push(line);
      let failed: string[];
      try {
        failed = await relayArtifacts({
          artifactsDir: dir,
          repository: BAKERY,
          run: runFactsOfPayload(PAYLOAD),
          token: "t",
          fetch: ((_input: URL | RequestInfo, init?: RequestInit) => {
            const body = new TextDecoder("utf-8", { fatal: false }).decode(
              init?.body as Uint8Array,
            );
            names.push(body.match(/"name":"([^"]+)"/)![1]!);
            return Promise.resolve(new Response("{}", { status: 200 }));
          }) as typeof fetch,
        });
      } finally {
        console.error = error;
      }
      expect(failed.sort()).toEqual(["job.json", "records.ndjson"]);
      expect(names).toEqual([
        "bakery/test-records/submissions/ci/v1/2026/08/17/" +
        "run-987654-test-records-check-a2.ndjson",
      ]);
      expect(errors.sort()).toEqual([
        "test records: job.json lies outside every artifact directory",
        "test records: records.ndjson lies outside every artifact directory",
      ]);
    });

    it("ships an artifact whose job facts are not an object", async () => {
      await Deno.mkdir(join(dir, "test-records-check-a2"));
      await Deno.writeTextFile(
        join(dir, "test-records-check-a2", "job.json"),
        "null",
      );
      await Deno.writeTextFile(
        join(dir, "test-records-check-a2", "records.ndjson"),
        "",
      );
      const names: string[] = [];
      const warned: string[] = [];
      const warn = console.warn;
      console.warn = (line: string) => warned.push(line);
      let failed: string[];
      try {
        failed = await relayArtifacts({
          artifactsDir: dir,
          repository: BAKERY,
          run: runFactsOfPayload(PAYLOAD),
          token: "t",
          fetch: ((_input: URL | RequestInfo, init?: RequestInit) => {
            const body = new TextDecoder("utf-8", { fatal: false }).decode(
              init?.body as Uint8Array,
            );
            names.push(body.match(/"name":"([^"]+)"/)![1]!);
            return Promise.resolve(new Response("{}", { status: 200 }));
          }) as typeof fetch,
        });
      } finally {
        console.warn = warn;
      }
      expect(failed).toEqual([]);
      expect(names).toEqual([
        "bakery/test-records/submissions/ci/v1/2026/08/17/" +
        "run-987654-test-records-check-a2.ndjson",
      ]);
      expect(warned).toEqual([]);
    });

    it("fails an artifact whose name carries no attempt", async () => {
      await Deno.mkdir(join(dir, "test-records-check"));
      await Deno.writeTextFile(
        join(dir, "test-records-check", "records.ndjson"),
        "",
      );
      const failed = await relayArtifacts({
        artifactsDir: dir,
        repository: BAKERY,
        run: runFactsOfPayload(PAYLOAD),
        token: "t",
        fetch: () => {
          throw new Error("nothing must ship");
        },
      });
      expect(failed).toEqual(["test-records-check"]);
    });

    it("returns the names of artifacts whose create failed", async () => {
      await Deno.mkdir(join(dir, "test-records-bad-a2"));
      await Deno.writeTextFile(
        join(dir, "test-records-bad-a2", "records.ndjson"),
        "",
      );
      const failed = await relayArtifacts({
        artifactsDir: dir,
        repository: BAKERY,
        run: runFactsOfPayload(PAYLOAD),
        token: "t",
        fetch: (() =>
          Promise.resolve(
            new Response("denied", { status: 403 }),
          )) as typeof fetch,
      });
      expect(failed).toEqual(["test-records-bad-a2"]);
    });

    it("fails an artifact with no records file rather than ship it empty", async () => {
      await Deno.mkdir(join(dir, "test-records-truncated-a2"));
      let fetched = 0;
      const failed = await relayArtifacts({
        artifactsDir: dir,
        repository: BAKERY,
        run: runFactsOfPayload(PAYLOAD),
        token: "t",
        fetch: (() => {
          fetched++;
          return Promise.resolve(new Response("{}", { status: 200 }));
        }) as typeof fetch,
      });
      expect(failed).toEqual(["test-records-truncated-a2"]);
      expect(fetched).toBe(0);
    });

    it("treats an existing object as shipped", async () => {
      await Deno.mkdir(join(dir, "test-records-dup-a2"));
      await Deno.writeTextFile(
        join(dir, "test-records-dup-a2", "records.ndjson"),
        "",
      );
      const failed = await relayArtifacts({
        artifactsDir: dir,
        repository: BAKERY,
        run: runFactsOfPayload(PAYLOAD),
        token: "t",
        fetch: (() =>
          Promise.resolve(
            new Response("precondition", { status: 412 }),
          )) as typeof fetch,
      });
      expect(failed).toEqual([]);
    });
  });

  describe("parseRelayArgs()", () => {
    it("returns the directories of a full command line", () => {
      expect(parseRelayArgs(["--artifacts", "d", "--run-json", "r.json"]))
        .toEqual({ artifactsDir: "d", runJson: "r.json" });
      expect(parseRelayArgs(["--artifacts", "d"]))
        .toEqual({ artifactsDir: "d" });
    });

    it("returns undefined for malformed command lines", () => {
      expect(parseRelayArgs([])).toBeUndefined();
      expect(parseRelayArgs(["--artifacts"])).toBeUndefined();
      expect(parseRelayArgs(["--mystery", "x"])).toBeUndefined();
      expect(parseRelayArgs(["--run-json", "r.json"])).toBeUndefined();
      expect(parseRelayArgs(["--decide", "p", "--listing", "n"]))
        .toBeUndefined();
    });
  });

  describe("parseDecideArgs()", () => {
    it("returns the payload and the listing", () => {
      expect(parseDecideArgs(["--decide", "p.json", "--listing", "names"]))
        .toEqual({ payload: "p.json", listing: "names" });
    });

    it("returns undefined for any other command line", () => {
      expect(parseDecideArgs([])).toBeUndefined();
      expect(parseDecideArgs(["--decide", "p.json"])).toBeUndefined();
      expect(parseDecideArgs(["--decide", "p.json", "--listing"]))
        .toBeUndefined();
      expect(parseDecideArgs(["--listing", "names"])).toBeUndefined();
      expect(parseDecideArgs(["--artifacts", "d"])).toBeUndefined();
      expect(
        parseDecideArgs([
          "--decide",
          "p",
          "--listing",
          "n",
          "--artifacts",
          "d",
        ]),
      ).toBeUndefined();
    });
  });

  describe("memberActorIdsOf()", () => {
    it("splits, trims, and drops empty entries", () => {
      const ids = memberActorIdsOf((name) =>
        name === "TEST_RECORDS_MEMBER_ACTOR_IDS" ? " 1, 22 ,,333 " : undefined
      );
      expect([...ids].sort()).toEqual(["1", "22", "333"]);
      expect(memberActorIdsOf(() => undefined).size).toBe(0);
    });
  });

  describe("main()", () => {
    let dir: string;

    beforeEach(async () => {
      dir = await Deno.makeTempDir({ prefix: "test-records-relay-run-" });
    });

    afterEach(async () => {
      await Deno.remove(dir, { recursive: true }).catch(() => {});
    });

    async function writePayload(payload: unknown): Promise<string> {
      const path = join(dir, "payload.json");
      await Deno.writeTextFile(path, JSON.stringify(payload));
      return path;
    }

    /** An artifact directory holding one artifact of the attempt. */
    async function writeArtifacts(name: string, records = true) {
      const artifacts = join(dir, "artifacts");
      await Deno.mkdir(join(artifacts, name), { recursive: true });
      if (records) {
        await Deno.writeTextFile(join(artifacts, name, "records.ndjson"), "");
      }
      return artifacts;
    }

    it("relays the artifacts the command line names for the payload it names", async () => {
      const artifacts = await writeArtifacts("test-records-check-a2");
      const urls: string[] = [];
      const code = await main(
        ["--artifacts", artifacts, "--run-json", await writePayload(PAYLOAD)],
        {
          repository: BAKERY,
          env: (name) =>
            name === "TEST_RECORDS_GCS_TOKEN" ? "token-1" : undefined,
          fetch: ((input: URL | RequestInfo) => {
            urls.push(String(input));
            return Promise.resolve(new Response("{}", { status: 200 }));
          }) as typeof fetch,
        },
      );
      expect(code).toBe(0);
      expect(urls.length).toBe(1);
    });

    it("creates objects in the repository's records area, under contexts naming the repository", async () => {
      const artifacts = await writeArtifacts("test-records-check-a2");
      const requests: { url: string; body: Uint8Array }[] = [];
      const code = await main(
        ["--artifacts", artifacts, "--run-json", await writePayload(PAYLOAD)],
        {
          repository: testRepository({ name: "commonfabric/pantry" }),
          env: (name) =>
            name === "TEST_RECORDS_GCS_TOKEN" ? "token-1" : undefined,
          fetch: ((input: URL | RequestInfo, init?: RequestInit) => {
            requests.push({
              url: String(input),
              body: init?.body as Uint8Array,
            });
            return Promise.resolve(new Response("{}", { status: 200 }));
          }) as typeof fetch,
        },
      );
      expect(code).toBe(0);
      expect(requests.length).toBe(1);
      const { url, body } = requests[0]!;
      const name = new TextDecoder("utf-8", { fatal: false }).decode(body)
        .match(/"name":"([^"]+)"/)![1]!;
      const lines = await uploadedLines(body);
      expect(url).toContain("/b/cf-ci-metadata/o?");
      expect(name).toMatch(/^pantry\/test-records\/submissions\/ci\//);
      expect(JSON.parse(lines[0]!).repo).toBe("commonfabric/pantry");
      expect(name).not.toContain("bakery/test-records");
      expect(lines.join("\n")).not.toContain(BAKERY.name);
    });

    it("ships nothing for a fork run by an unlisted actor", async () => {
      const forkPayload = structuredClone(PAYLOAD);
      forkPayload.workflow_run.head_repository.full_name = "fork/bakery";
      forkPayload.workflow_run.actor = { login: "someone", id: 999 };
      const code = await main(
        [
          "--artifacts",
          join(dir, "absent"),
          "--run-json",
          await writePayload(forkPayload),
        ],
        {
          repository: BAKERY,
          env: (name) =>
            name === "TEST_RECORDS_MEMBER_ACTOR_IDS" ? "1,2" : undefined,
          fetch: () => {
            throw new Error("nothing must ship");
          },
        },
      );
      expect(code).toBe(0);
    });

    describe("deciding", () => {
      /** What `--decide` printed over `payload` and `listing`, and its status. */
      async function decided(
        payload: string,
        listing: string,
      ): Promise<{ code: number; printed: string[] }> {
        const names = join(dir, "names");
        await Deno.writeTextFile(names, listing);
        const printed: string[] = [];
        const code = await main(["--decide", payload, "--listing", names], {
          repository: BAKERY,
          // Whatever token the environment held, the decision reads none.
          env: (name) =>
            name === "TEST_RECORDS_GCS_TOKEN"
              ? (() => {
                throw new Error("a decision read the store token");
              })()
              : undefined,
          fetch: () => {
            throw new Error("a decision reached the store");
          },
          print: (line) => printed.push(line),
        });
        return { code, printed };
      }

      it("prints ships, the attempt, and the lone artifact's name for the workflow's output", async () => {
        expect(
          await decided(
            await writePayload(PAYLOAD),
            "lane-coverage-tests-1\ntest-records-check-a2\n",
          ),
        ).toEqual({
          code: 0,
          printed: ["ships=true", "attempt=2", "lone=test-records-check-a2"],
        });
      });

      it("prints the attempt its payload describes, which the relay ships", async () => {
        // The relay job ships the attempt printed here rather than asking
        // for the run's latest again, which a later attempt can change.
        const later = structuredClone(PAYLOAD);
        later.workflow_run.run_attempt = 3;
        expect(
          (await decided(await writePayload(later), "test-records-check-a3\n"))
            .printed,
        ).toEqual(["ships=true", "attempt=3", "lone=test-records-check-a3"]);
      });

      it("prints that an attempt which uploaded nothing ships nothing", async () => {
        // Attempt 1's artifact is attempt 1's relay's, so attempt 2 has no
        // reason to ask for the store's credential.
        expect(
          await decided(await writePayload(PAYLOAD), "test-records-check-a1\n"),
        ).toEqual({ code: 0, printed: ["ships=false", "attempt=2"] });
      });

      it("prints that a refused fork run ships nothing", async () => {
        const forkPayload = structuredClone(PAYLOAD);
        forkPayload.workflow_run.head_repository.full_name = "fork/bakery";
        expect(
          await decided(
            await writePayload(forkPayload),
            "test-records-check-a2\ntest-records-other-a2\n",
          ),
        ).toEqual({ code: 0, printed: ["ships=false", "attempt=2"] });
      });

      it("throws for a payload or a listing it cannot read", async () => {
        const unreadable = join(dir, "unreadable.json");
        await Deno.writeTextFile(unreadable, "{ not json");
        await expect(decided(unreadable, "test-records-check-a2\n"))
          .rejects.toThrow(SyntaxError);
        await expect(decided(join(dir, "absent.json"), "")).rejects.toThrow(
          Deno.errors.NotFound,
        );
        await expect(decided(await writePayload({ workflow_run: {} }), ""))
          .rejects.toThrow("missing run facts");
        await expect(
          main(
            [
              "--decide",
              await writePayload(PAYLOAD),
              "--listing",
              join(dir, "absent"),
            ],
            { repository: BAKERY, env: () => undefined },
          ),
        ).rejects.toThrow(Deno.errors.NotFound);
      });

      it("throws, printing nothing, for a listing naming an artifact with no attempt", async () => {
        // The job holding the credential never starts for an artifact it
        // could only fail on; the decision fails, naming it, instead.
        const names = join(dir, "names");
        await Deno.writeTextFile(
          names,
          "test-records-check-a2\ntest-records-x",
        );
        const printed: string[] = [];
        await expect(
          main(["--decide", await writePayload(PAYLOAD), "--listing", names], {
            repository: BAKERY,
            env: () => undefined,
            print: (line) => printed.push(line),
          }),
        ).rejects.toThrow("test-records-x names no attempt");
        expect(printed).toEqual([]);
      });
    });

    it("returns one when an artifact fails to ship", async () => {
      const artifacts = await writeArtifacts(
        "test-records-truncated-a2",
        false,
      );
      const code = await main(
        ["--artifacts", artifacts, "--run-json", await writePayload(PAYLOAD)],
        {
          repository: BAKERY,
          env: (name) =>
            name === "TEST_RECORDS_GCS_TOKEN" ? "token-1" : undefined,
        },
      );
      expect(code).toBe(1);
    });

    it("throws without a payload or a token", async () => {
      await expect(main(["--artifacts", dir], {
        repository: BAKERY,
        env: () => undefined,
      })).rejects.toThrow("no event payload");
      await expect(
        main(
          ["--artifacts", dir, "--run-json", await writePayload(PAYLOAD)],
          { repository: BAKERY, env: () => undefined },
        ),
      ).rejects.toThrow("TEST_RECORDS_GCS_TOKEN");
    });

    it("returns 2 and prints the usage for a command line that names no artifacts", async () => {
      const errors: string[] = [];
      const error = console.error;
      console.error = (line: string) => errors.push(line);
      let code: number;
      try {
        code = await main(["--run-json", "payload.json"], {
          repository: BAKERY,
          env: () => undefined,
          fetch: () => {
            throw new Error("nothing must ship");
          },
        });
      } finally {
        console.error = error;
      }
      expect(code).toBe(2);
      expect(errors).toEqual([
        "usage: records-relay --artifacts <dir> [--run-json <file>]\n" +
        "       records-relay --decide <payload> --listing <file>",
      ]);
    });
  });
});

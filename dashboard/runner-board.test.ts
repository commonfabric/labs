import { expect } from "@std/expect";
import {
  abbreviateHashes,
  type Board,
  boardTokens,
  type Box,
  boxOffline,
  boxRunning,
  boxOutOfService,
  buildBoard,
  compareTuples,
  copySteadiness,
  type ControllerReport,
  isSystemLabel,
  type LargerRunner,
  MISSING_PLACE_MS,
  MOST_PLACES,
  newSteadiness,
  type Pool,
  poolTitle,
  type Runner,
  runTitle,
  steadyBoard,
  type Token,
} from "./runner-board.ts";
import type { ActiveJob, RecentKind } from "./runner-jobs.ts";
import { describe, it } from "@commonfabric/test-support/test";
import { controllerReport } from "./test/runner-controller.ts";

const SHA = "0123456789abcdef0123456789abcdef01234567";
const MAC = ["self-hosted", "macOS", "ARM64", "ci-mac-01", "cf-mac"];
const AUTOSCALED = ["self-hosted", "Linux", "X64", "linux-autoscale", "cf-build"];
const AUTOSCALED_POOL = "labelled cf-build, linux-autoscale";
const LARGE: LargerRunner = {
  owner: "acme",
  name: "ubuntu-24.04-32-core",
  maximum: 4,
  cores: 32,
  memory: 128,
};
const LARGE_POOL = "larger acme/ubuntu-24.04-32-core";
const MAC_POOL = "machines ci-mac-01";

/** Job `id` of run 100 of `acme/labs`, queued for nothing, but for `fields`. */
function job(id: number, fields: Partial<ActiveJob> = {}): ActiveJob {
  return {
    id,
    runId: 100,
    attempt: 1,
    owner: "acme",
    repository: "labs",
    workflow: "CI",
    branch: "main",
    sha: SHA,
    name: `job ${id}`,
    running: false,
    since: null,
    labels: [],
    runner: null,
    runnerGroup: null,
    url: `https://github.com/acme/labs/actions/runs/100/job/${id}`,
    ...fields,
  };
}

/** Job `id`, running on self-hosted runner `runner`. */
function running(id: number, runner: string, fields: Partial<ActiveJob> = {}): ActiveJob {
  return job(id, {
    running: true,
    runner,
    runnerGroup: "Default",
    labels: ["self-hosted", "cf-mac"],
    ...fields,
  });
}

/** Job `id`, running on one of GitHub's runners with `labels`. */
function hosted(id: number, labels: string[], fields: Partial<ActiveJob> = {}): ActiveJob {
  return job(id, {
    running: true,
    runner: `GitHub Actions ${1001438680 + id}`,
    runnerGroup: "GitHub Actions",
    labels,
    ...fields,
  });
}

function runner(name: string, labels: readonly string[], online = true, owner = "acme"): Runner {
  return { owner, name, labels, online, outOfService: false };
}

/** The runners `ci-mac-01-1` to `ci-mac-01-3` of the machine `ci-mac-01`. */
function macRunners(online = true): Runner[] {
  return [1, 2, 3].map((n) => runner(`ci-mac-01-${n}`, MAC, online));
}

/** Two autoscaled runners online, and one offline. */
function autoscaledRunners(): Runner[] {
  return [
    runner("linux-autoscale-x7k2-9f3a", AUTOSCALED),
    runner("linux-autoscale-p4m8-2c1d", AUTOSCALED),
    runner("linux-autoscale-q9z1-7b6e", AUTOSCALED, false),
  ];
}

function board(
  jobs: readonly ActiveJob[],
  listed: readonly Runner[] = [],
  larger: readonly LargerRunner[] = [],
  maximums: Readonly<Record<string, number>> = {},
  fleets: Readonly<Record<string, ControllerReport>> = {},
): Board {
  return buildBoard(jobs, listed, larger, maximums, () => undefined, [], fleets);
}

/** Returns the ID of the pool of `board` that holds job `id`, running or queued. */
function poolHolding(board: Board, id: number): string | undefined {
  return board.pools.find((pool) =>
    pool.queue.some((token) => token.id === id) ||
    pool.boxes.some((box) => box.jobs.some((token) => token.id === id) || box.slots?.some((slot) => slot.job?.id === id))
  )?.id;
}

function poolOf(board: Board, id: string): Pool {
  const pool = board.pools.find((candidate) => candidate.id === id);
  if (pool === undefined) {
    throw new Error(`No pool ${id} among ${board.pools.map((p) => p.id).join("; ")}`);
  }
  return pool;
}

function boxOf(board: Board, pool: string, id: string): Box {
  const box = poolOf(board, pool).boxes.find((candidate) => candidate.id === id);
  if (box === undefined) throw new Error(`No box ${id} in pool ${pool}`);
  return box;
}

function poolIds(board: Board): string[] {
  return board.pools.map((pool) => pool.id);
}

/** The ID of the job in each slot of `box`, or `null` for an empty one. */
function slotJobs(box: Box): (number | null)[] | null {
  return box.slots?.map((slot) => slot.job?.id ?? null) ?? null;
}

function queueIds(pool: Pool): number[] {
  return pool.queue.map((token) => token.id);
}

function token(fields: Partial<Token> = {}): Token {
  return {
    id: 1,
    job: "build",
    repository: "labs",
    workflow: "CI",
    branch: "main",
    pullRequest: null,
    commit: "0123456",
    runId: "100",
    running: true,
    since: null,
    labels: [],
    runner: null,
    url: "https://github.com/acme/labs/actions/runs/100/job/1",
    runUrl: "https://github.com/acme/labs/actions/runs/100",
    ...fields,
  };
}

describe("runner-board", () => {
  describe("compareTuples()", () => {
    it("returns the order of the first elements that differ", () => {
      expect(compareTuples([1, "b"], [1, "a"])).toBe(1);
      expect(compareTuples([1, "z"], [2, "a"])).toBe(-1);
      expect(compareTuples(["a", Infinity], ["a", 3])).toBe(1);
    });

    it("returns 0 for equal tuples", () => {
      expect(compareTuples([1, "a"], [1, "a"])).toBe(0);
    });

    it("sorts a tuple before a longer one it starts", () => {
      expect(compareTuples([1], [1, "a"])).toBeLessThan(0);
      expect(compareTuples([1, "a"], [1])).toBeGreaterThan(0);
    });
  });

  describe("abbreviateHashes()", () => {
    it("cuts each full commit hash to seven digits", () => {
      const sha256 = `${SHA}${SHA.slice(0, 24)}`;
      expect(abbreviateHashes(`build ${SHA} and ${SHA}`)).toBe("build 0123456 and 0123456");
      expect(abbreviateHashes(`build ${sha256}`)).toBe("build 0123456");
      expect(abbreviateHashes(`build ${sha256.slice(1)}`)).toBe(`build ${sha256.slice(1)}`);
    });

    it("leaves alone what is not a whole hash", () => {
      const short = SHA.slice(1);
      expect(abbreviateHashes(short)).toBe(short);
      expect(abbreviateHashes(SHA.toUpperCase())).toBe(SHA.toUpperCase());
      expect(abbreviateHashes(`x${SHA}`)).toBe(`x${SHA}`);
    });
  });

  describe("runTitle()", () => {
    it("names a run by its pull request when it has one", () => {
      expect(runTitle(token({ pullRequest: 12 }))).toBe("labs PR #12 · CI @ 0123456");
    });

    it("names a run by its branch, its hashes cut short, when it has no pull request", () => {
      expect(runTitle(token())).toBe("labs · CI on main @ 0123456");
      expect(runTitle(token({ branch: `backport-${SHA}` }))).toBe(
        "labs · CI on backport-0123456 @ 0123456",
      );
    });

    it("leaves out the commit when it is not known", () => {
      expect(runTitle(token({ commit: "" }))).toBe("labs · CI on main");
    });
  });

  describe("poolTitle()", () => {
    it("returns the name of a single machine, and nothing for none", () => {
      expect(poolTitle(["ci-mac-01"])).toBe("ci-mac-01");
      expect(poolTitle([])).toBe("");
    });

    it("returns what the machines' names start with, without the numbers that tell them apart", () => {
      expect(poolTitle(["ci-mac-01", "ci-mac-02", "ci-mac-10"])).toBe("ci-mac");
    });

    it("returns every name when the names share no start but numbers", () => {
      expect(poolTitle(["alpha", "beta"])).toBe("alpha, beta");
      expect(poolTitle(["01", "02"])).toBe("01, 02");
    });
  });

  describe("buildBoard()", () => {
    describe("machines", () => {
      it("gives a machine a box with a slot for each of its runners", () => {
        const built = board([], macRunners());

        expect(built.pools).toEqual([{
          id: MAC_POOL,
          kind: 0,
          title: "ci-mac-01",
          detail: "self-hosted macOS ARM64 · cf-mac",
          capacity: null,
          shared: [],
          fleet: null,
          boxes: [{
            id: "ci-mac-01",
            title: "ci-mac-01",
            slots: [1, 2, 3].map((n) => ({
              id: `acme/ci-mac-01-${n}`,
              name: `ci-mac-01-${n}`,
              machine: `ci-mac-01-${n}`,
              label: `${n}`,
              online: true,
              outOfService: false,
              job: null,
              place: false,
              occupant: null,
              since: null,
            })),
            jobs: [],
            idle: [],
            booting: [],
            other: [],
            requested: 0,
          }],
          queue: [],
        }]);
      });

      it("orders slots by number, then by name", () => {
        const built = board(
          [],
          ["b", "10", "a", "2"].map((label) => runner(`ci-mac-01-${label}`, MAC)),
        );

        expect(boxOf(built, MAC_POOL, "ci-mac-01").slots?.map((slot) => slot.label))
          .toEqual(["2", "10", "a", "b"]);
      });

      it("marks the slot of an offline runner offline", () => {
        const built = board([], [runner("ci-mac-01-1", MAC, false), runner("ci-mac-01-2", MAC)]);

        expect(boxOf(built, MAC_POOL, "ci-mac-01").slots?.map((slot) => slot.online))
          .toEqual([false, true]);
      });

      it("keeps a machine whose runners are out of service in its pool, its slots marked, and counts none offline", () => {
        const second = ["self-hosted", "macOS", "ci-mac-02", "cf-mac"];
        const out = (name: string, online: boolean) => ({ ...runner(name, second, online), outOfService: true });
        const built = board([running(7, "ci-mac-02-1", { labels: ["self-hosted", "cf-mac"] })], [
          ...macRunners(),
          out("ci-mac-02-1", true),
          out("ci-mac-02-2", false),
          runner("ci-mac-02-3", second, false),
        ]);

        const box = boxOf(built, "machines ci-mac-01, ci-mac-02", "ci-mac-02");
        expect(box.slots?.map((slot) => [slot.label, slot.online, slot.outOfService])).toEqual([
          ["1", true, true],
          ["2", false, true],
          ["3", false, false],
        ]);
        expect(slotJobs(box)).toEqual([7, null, null]);
        expect([boxOutOfService(box), boxOffline(box)]).toEqual([2, 1]);
        const first = boxOf(built, "machines ci-mac-01, ci-mac-02", "ci-mac-01");
        expect([boxOutOfService(first), boxOffline(first)]).toEqual([0, 0]);
      });

      it("puts a running job in its runner's slot", () => {
        const built = board([running(7, "ci-mac-01-2")], macRunners());

        expect(slotJobs(boxOf(built, MAC_POOL, "ci-mac-01"))).toEqual([null, 7, null]);
        expect(boxOf(built, MAC_POOL, "ci-mac-01").jobs).toEqual([]);
      });

      it("puts the second of two jobs that say they run on one runner beside the slots", () => {
        const built = board(
          [running(8, "ci-mac-01-2"), running(7, "ci-mac-01-2")],
          macRunners(),
        );

        const box = boxOf(built, MAC_POOL, "ci-mac-01");
        expect(slotJobs(box)).toEqual([null, 7, null]);
        expect(box.jobs.map((token) => token.id)).toEqual([8]);
      });

      it("names a slot whose runner is named after its machine by the runner's name", () => {
        const built = board([], [runner("builder", ["self-hosted", "builder", "docs"])]);

        expect(built.pools.map((pool) => pool.kind)).toEqual([0]);
        expect(boxOf(built, "machines builder", "builder").slots?.map((slot) => slot.label))
          .toEqual(["builder"]);
      });

      it("takes the longest label a runner is named after as its machine", () => {
        const built = board([], [runner("build-a", ["self-hosted", "build", "build-a", "docs"])]);

        expect(poolIds(built)).toEqual(["machines build-a"]);
      });

      it("pools a runner named after its only distinctive label by its labels, not as a machine", () => {
        const built = board([], [runner("ci-mac-01-1", ["self-hosted", "macOS", "ci-mac-01"])]);

        expect(built.pools.map((pool) => [pool.id, pool.kind])).toEqual([
          ["labelled ci-mac-01", 1],
        ]);
      });

      it("pools machines that share a role, and keeps apart those that do not", () => {
        const second = ["self-hosted", "macOS", "ARM64", "ci-mac-02", "cf-mac"];
        const linux = ["self-hosted", "Linux", "X64", "ci-linux-01", "cf-linux"];
        const built = board([], [
          ...macRunners(),
          runner("ci-mac-02-1", second),
          runner("ci-linux-01-1", linux),
        ]);

        expect(built.pools.map((pool) => [pool.id, pool.title])).toEqual([
          ["machines ci-linux-01", "ci-linux-01"],
          ["machines ci-mac-01, ci-mac-02", "ci-mac"],
        ]);
        expect(poolOf(built, "machines ci-mac-01, ci-mac-02").boxes.map((box) => box.id))
          .toEqual(["ci-mac-01", "ci-mac-02"]);
      });

      it("pools every machine that shares a role with any machine of a pool", () => {
        const machine = (name: string, roles: string[]) =>
          runner(`${name}-1`, ["self-hosted", name, ...roles]);
        const apart = board([], [machine("box-a", ["red"]), machine("box-b", ["blue"])]);
        const joined = board([], [
          machine("box-a", ["red"]),
          machine("box-b", ["blue"]),
          machine("box-c", ["red", "blue"]),
        ]);

        expect(poolIds(apart)).toEqual(["machines box-a", "machines box-b"]);
        expect(joined.pools.map((pool) => [pool.id, pool.title, pool.detail])).toEqual([
          ["machines box-a, box-b, box-c", "box", "self-hosted · blue, red"],
        ]);
      });

      it("gives a machine that a running job names, unlisted, a slot holding the job", () => {
        const labels = ["self-hosted", "macOS", "ARM64", "ci-mac-02", "cf-mac"];
        const built = board([running(7, "ci-mac-02-1", { labels })], macRunners());

        const pool = "machines ci-mac-01, ci-mac-02";
        expect(slotJobs(boxOf(built, pool, "ci-mac-02"))).toEqual([7]);
        expect(boxOf(built, pool, "ci-mac-02").slots?.[0].online).toBe(true);
      });

      it("tells apart runners of the same name of two owners", () => {
        const built = board(
          [running(7, "ci-mac-01-1", { owner: "other" })],
          [runner("ci-mac-01-1", MAC), runner("ci-mac-01-1", MAC, true, "other")],
        );

        const slots = boxOf(built, MAC_POOL, "ci-mac-01").slots ?? [];
        expect(slots.map((slot) => [slot.id, slot.job?.id ?? null])).toEqual([
          ["acme/ci-mac-01-1", null],
          ["other/ci-mac-01-1", 7],
        ]);
      });
    });

    describe("runners that come and go", () => {
      it("pools autoscaled runners by their labels, counting those online and idle", () => {
        const built = board(
          [running(7, "linux-autoscale-x7k2-9f3a", { labels: ["self-hosted", "cf-build"] })],
          autoscaledRunners(),
        );

        expect(built.pools.map(({ id, kind, title, detail }) => ({ id, kind, title, detail })))
          .toEqual([{
            id: AUTOSCALED_POOL,
            kind: 1,
            title: "cf-build, linux-autoscale",
            detail: "self-hosted Linux X64",
          }]);
        const box = boxOf(built, AUTOSCALED_POOL, "cf-build, linux-autoscale");
        expect(box.title).toBe("");
        expect(box.slots).toBeNull();
        expect(box.jobs.map((token) => token.id)).toEqual([7]);
        expect(box.idle).toEqual(["linux-autoscale-p4m8-2c1d"]);
      });

      it("counts no runner out of service idle", () => {
        const built = board([], [
          runner("linux-autoscale-x7k2-9f3a", AUTOSCALED),
          { ...runner("linux-autoscale-p4m8-2c1d", AUTOSCALED), outOfService: true },
        ]);

        expect(boxOf(built, AUTOSCALED_POOL, "cf-build, linux-autoscale").idle).toEqual(["linux-autoscale-x7k2-9f3a"]);
      });

      it("counts every online runner of a pool with no jobs idle", () => {
        const built = board([], autoscaledRunners());

        expect(boxOf(built, AUTOSCALED_POOL, "cf-build, linux-autoscale").idle)
          .toEqual(["linux-autoscale-x7k2-9f3a", "linux-autoscale-p4m8-2c1d"]);
      });

      it("pools a runner that a running job names, unlisted, by the labels the job asked for", () => {
        const built = board(
          [running(7, "gpu-vm-1234-abcd", { labels: ["self-hosted", "Linux", "gpu"] })],
        );

        expect(built.pools.map(({ id, title, detail }) => [id, title, detail])).toEqual([
          ["labelled gpu", "gpu", "self-hosted Linux"],
        ]);
        const box = boxOf(built, "labelled gpu", "gpu");
        expect(box.jobs.map((token) => token.id)).toEqual([7]);
        expect(box.idle).toEqual([]);
      });

      it("pools the runner of a job that asked for a runner group by that group", () => {
        const built = board([running(7, "labs-runner-77", { labels: [], runnerGroup: "labs" })]);

        expect(built.pools.map(({ id, title }) => [id, title])).toEqual([
          ["labelled runner group labs", "runner group labs"],
        ]);
      });

      it("calls the pool of a runner with no labels `unlabelled`", () => {
        const built = board([running(7, "mystery", { labels: [], runnerGroup: null })]);

        expect(built.pools.map(({ kind, title }) => [kind, title])).toEqual([[1, "unlabelled"]]);
      });

      it("pools a running self-hosted job that does not yet say its runner by its labels", () => {
        const built = board(
          [running(7, "", { runner: null, runnerGroup: null, labels: ["self-hosted", "gpu"] })],
        );

        expect(boxOf(built, "labelled gpu", "gpu").jobs.map((token) => token.id)).toEqual([7]);
      });
    });

    describe("larger runners", () => {
      it("gives a larger runner a pool of its own, with its jobs, and keeps it with none", () => {
        const built = board(
          [
            running(7, "ubuntu-24.04-32-core-1001427100", {
              runnerGroup: "Default Larger Runners",
              labels: ["ubuntu-24.04-32-core"],
            }),
          ],
          [],
          [LARGE],
        );

        const pool = poolOf(built, LARGE_POOL);
        expect([pool.kind, pool.title, pool.detail, pool.capacity]).toEqual([
          2,
          "ubuntu-24.04-32-core",
          "GitHub-hosted · 32 cores, 128 GB",
          4,
        ]);
        expect(pool.boxes.map(({ id, title, slots }) => ({ id, title, slots })))
          .toEqual([{ id: "ubuntu-24.04-32-core", title: "", slots: null }]);
        expect(pool.boxes[0].jobs.map((token) => token.id)).toEqual([7]);
        expect(poolIds(board([], [], [LARGE]))).toEqual([LARGE_POOL]);
      });

      it("finds a job's larger runner by its runner's name, the longest name that fits", () => {
        const smaller = { ...LARGE, name: "ubuntu-24.04", cores: null, memory: null };
        const exact = board(
          [running(7, "ubuntu-24.04", { runnerGroup: "Default Larger Runners", labels: ["big"] })],
          [],
          [LARGE, smaller],
        );
        const longest = board(
          [running(7, "ubuntu-24.04-32-core-1", { runnerGroup: null, labels: ["big"] })],
          [],
          [smaller, LARGE],
        );

        expect(poolHolding(exact, 7)).toBe("larger acme/ubuntu-24.04");
        expect(poolOf(exact, "larger acme/ubuntu-24.04").detail).toBe("GitHub-hosted");
        expect(poolHolding(longest, 7)).toBe(LARGE_POOL);
      });

      it("does not take a job of another owner, or one asking for a self-hosted runner, to be on a larger runner", () => {
        const theirs = { ...LARGE, owner: "other" };
        const elsewhere = board(
          [
            running(7, "ubuntu-24.04-32-core-1", {
              runnerGroup: "Default Larger Runners",
              labels: ["ubuntu-24.04-32-core"],
            }),
          ],
          [],
          [theirs],
        );
        const selfHosted = board(
          [
            running(8, "ubuntu-24.04-32-core-1", {
              labels: ["self-hosted", "ubuntu-24.04-32-core"],
            }),
          ],
          [],
          [LARGE],
        );

        expect(poolHolding(elsewhere, 7)).toBe("labelled ubuntu-24.04-32-core");
        expect(poolHolding(selfHosted, 8)).toBe("labelled ubuntu-24.04-32-core");
      });
    });

    describe("GitHub-hosted runners", () => {
      it("gives GitHub's runners one pool, with a box for each set of labels, in order of their titles, whatever their case", () => {
        const built = board([
          hosted(1, ["ubuntu-latest"]),
          hosted(2, ["macos-latest"], { runnerGroup: null }),
          job(3, { running: true, labels: ["Windows-Latest"] }),
          job(4, { running: true }),
        ]);

        const pool = poolOf(built, "github-hosted");
        expect([pool.kind, pool.title, pool.detail]).toEqual([
          3,
          "GitHub-hosted",
          "a fresh runner for each job",
        ]);
        expect(pool.boxes.map((box) => [box.id, box.title, box.jobs.map((token) => token.id)]))
          .toEqual([
            ["any runner", "any runner", [4]],
            ["macos-latest", "macos-latest", [2]],
            ["ubuntu-latest", "ubuntu-latest", [1]],
            ["windows-latest", "Windows-Latest", [3]],
          ]);
        expect(poolIds(built)).toEqual(["github-hosted"]);
      });

      it("puts jobs asking for the same labels, however written, in one box", () => {
        const built = board([hosted(1, ["ubuntu-latest"]), hosted(2, ["Ubuntu-Latest"])]);

        expect(poolOf(built, "github-hosted").boxes.map((box) => box.jobs.length)).toEqual([2]);
      });

      it("puts jobs asking for the same set of labels, in any order, case, or repetition, in one box titled with them sorted", () => {
        const built = board([
          hosted(1, ["ubuntu-latest", "gpu"]),
          hosted(2, ["GPU", "ubuntu-latest"]),
          job(3, { labels: ["ubuntu-latest", "Ubuntu-Latest", "gpu"] }),
          hosted(4, ["ubuntu-latest"]),
        ]);

        const pool = poolOf(built, "github-hosted");
        expect(pool.boxes.map((box) => [box.id, box.title, box.jobs.map((token) => token.id)]))
          .toEqual([
            ["gpu, ubuntu-latest", "gpu, ubuntu-latest", [1, 2]],
            ["ubuntu-latest", "ubuntu-latest", [4]],
          ]);
        expect(queueIds(pool)).toEqual([3]);
      });

      it("takes a running job on a runner named after GitHub's group to be on one of GitHub's unless it asked for a self-hosted runner", () => {
        const named = { runner: "GitHub Actions 1001438681", runnerGroup: null };
        const githubs = board([job(1, { running: true, labels: ["gpu"], ...named })]);
        const selfHosted = board([
          job(1, { running: true, labels: ["self-hosted", "gpu"], ...named }),
        ]);
        const grouped = board([
          job(1, {
            running: true,
            labels: ["self-hosted", "gpu"],
            ...named,
            runnerGroup: "GitHub Actions",
          }),
        ]);

        expect(poolIds(githubs)).toEqual(["github-hosted"]);
        expect(poolIds(selfHosted)).toEqual(["labelled gpu"]);
        expect(boxOf(selfHosted, "labelled gpu", "gpu").jobs.map((token) => token.id)).toEqual([1]);
        expect(poolIds(grouped)).toEqual(["github-hosted"]);
      });

      it("takes a running job that says no runner and asks for none self-hosted to be on one of GitHub's", () => {
        const githubs = board([job(1, { running: true, labels: ["ubuntu-latest"] })]);
        const selfHosted = board([job(1, { running: true, labels: ["self-hosted"] })]);

        expect(poolIds(githubs)).toEqual(["github-hosted"]);
        expect(poolIds(selfHosted)).toEqual(["labelled "]);
      });
    });

    describe("queued jobs", () => {
      it("queues a job in the pool of a runner with every label it asks for, however written", () => {
        const built = board(
          [job(1, { labels: ["Self-Hosted", "MACOS", "CF-MAC"] })],
          [...autoscaledRunners(), ...macRunners()],
        );

        expect(queueIds(poolOf(built, MAC_POOL))).toEqual([1]);
        expect(queueIds(poolOf(built, AUTOSCALED_POOL))).toEqual([]);
      });

      it("queues a job for an online runner before an offline one, or for an offline one when none is online", () => {
        const vm = (online: boolean) =>
          runner("mac-vm-ab12-cd34", ["self-hosted", "macOS", "cf-mac", "ephemeral"], online);
        const queued = [job(1, { labels: ["self-hosted", "cf-mac"] })];
        const online = board(queued, [...macRunners(false), vm(true)]);
        const offline = board(queued, [...macRunners(false), vm(false)]);

        expect(queueIds(poolOf(online, "labelled cf-mac, ephemeral"))).toEqual([1]);
        expect(queueIds(poolOf(online, MAC_POOL))).toEqual([]);
        expect(queueIds(poolOf(offline, MAC_POOL))).toEqual([1]);
      });

      it("queues a job for a runner in service before one out of service, or for one out of service when none is in service", () => {
        const vm = (outOfService: boolean) => ({
          ...runner("mac-vm-ab12-cd34", ["self-hosted", "macOS", "cf-mac", "ephemeral"]),
          outOfService,
        });
        const out = macRunners().map((mac) => ({ ...mac, outOfService: true }));
        const queued = [job(1, { labels: ["self-hosted", "cf-mac"] })];
        const serving = board(queued, [...out, vm(false)]);
        const outOfService = board(queued, [...out, vm(true)]);

        expect(queueIds(poolOf(serving, "labelled cf-mac, ephemeral"))).toEqual([1]);
        expect(queueIds(poolOf(serving, MAC_POOL))).toEqual([]);
        expect(queueIds(poolOf(outOfService, MAC_POOL))).toEqual([1]);
      });

      it("queues a job naming a larger runner in that runner's pool", () => {
        const built = board([job(1, { labels: ["ubuntu-24.04-32-core"] })], macRunners(), [LARGE]);

        expect(queueIds(poolOf(built, LARGE_POOL))).toEqual([1]);
        expect(poolOf(built, LARGE_POOL).boxes[0].jobs).toEqual([]);
      });

      it("queues a job asking for a self-hosted runner no runner can be in a pool made for it", () => {
        const built = board([job(1, { labels: ["self-hosted", "gpu"] })], macRunners());

        const pool = poolOf(built, "labelled gpu");
        expect([pool.kind, pool.title, queueIds(pool)]).toEqual([1, "gpu", [1]]);
      });

      it("queues a job in the pool of runners with its labels, if there is one, else for GitHub's", () => {
        const withPool = board([
          job(1, { labels: ["gpu"] }),
          job(2, { running: true, labels: ["self-hosted", "gpu"] }),
        ]);
        const without = board([job(1, { labels: ["gpu"] })]);

        expect(queueIds(poolOf(withPool, "labelled gpu"))).toEqual([1]);
        expect(poolIds(without)).toEqual(["github-hosted"]);
        expect(queueIds(poolOf(without, "github-hosted"))).toEqual([1]);
        expect(boxOf(without, "github-hosted", "gpu").jobs).toEqual([]);
      });

      it("queues a job asking for no labels for GitHub's runners", () => {
        const built = board([job(1)], macRunners());

        expect(queueIds(poolOf(built, "github-hosted"))).toEqual([1]);
        expect(poolOf(built, "github-hosted").boxes.map((box) => box.title)).toEqual([
          "any runner",
        ]);
        expect(queueIds(poolOf(built, MAC_POOL))).toEqual([]);
      });

      it("queues a job asking for a runner group and no labels in that group's pool, where its running jobs run", () => {
        const group = "labelled runner group labs";
        const alone = board([job(1, { runnerGroup: "labs" })], macRunners());
        const beside = board([
          job(1, { runnerGroup: "labs" }),
          running(2, "labs-runner-77", { labels: [], runnerGroup: "labs" }),
        ]);

        expect(alone.pools.map((pool) => [pool.id, pool.kind, pool.title, queueIds(pool)])).toEqual(
          [
            [MAC_POOL, 0, "ci-mac-01", []],
            [group, 1, "runner group labs", [1]],
          ],
        );
        expect(poolIds(beside)).toEqual([group]);
        expect(queueIds(poolOf(beside, group))).toEqual([1]);
        expect(poolOf(beside, group).boxes[0].jobs.map((token) => token.id)).toEqual([2]);
      });

      it("queues a job asking for labels by its labels, whatever runner group it names", () => {
        const built = board([job(1, { labels: ["ubuntu-latest"], runnerGroup: "labs" })]);

        expect(poolIds(built)).toEqual(["github-hosted"]);
        expect(queueIds(poolOf(built, "github-hosted"))).toEqual([1]);
      });

      it("orders a queue and a box's jobs the oldest first, those of no known age last", () => {
        const labels = ["ubuntu-latest"];
        const built = board([
          job(1, { since: 300, labels }),
          job(2, { since: null, labels }),
          job(3, { since: 100, labels }),
          job(4, { since: 100, labels }),
          hosted(5, labels, { since: 50 }),
          hosted(6, labels, { since: 20 }),
        ]);

        const pool = poolOf(built, "github-hosted");
        expect(queueIds(pool)).toEqual([3, 4, 1, 2]);
        expect(pool.boxes[0].jobs.map((token) => token.id)).toEqual([6, 5]);
      });
    });

    describe("runners the settings name", () => {
      it("shows every larger runner GitHub lists, and every pool `maximums` names, with no jobs", () => {
        const built = board([], [], [LARGE], { "cf-spot": 300, "GitHub-hosted": 500, "macos-*": 50 });

        expect(built.pools.map((pool) => [pool.id, pool.title, pool.capacity])).toEqual([
          ["labelled cf-spot", "cf-spot", 300],
          [LARGE_POOL, LARGE.name, 4],
        ]);
        expect(board([]).pools).toEqual([]);
      });

      it("shows a pool `maximums` names once, with the labels of the runners GitHub lists for it", () => {
        const built = board([], autoscaledRunners(), [LARGE], { "cf-build, linux-autoscale": 3, [LARGE.name]: 9 });

        expect(built.pools.map((pool) => [pool.id, pool.detail])).toEqual([
          [AUTOSCALED_POOL, "self-hosted Linux X64"],
          [LARGE_POOL, "GitHub-hosted · 32 cores, 128 GB"],
        ]);
      });
    });

    describe("runners the settings name, and jobs", () => {
      it("queues a job asking for the labels of a pool `maximums` names in that pool, though none of its runners exists", () => {
        const built = board([job(1, { labels: ["cf-spot"] })], [], [], { "cf-spot": 300 });

        expect(poolHolding(built, 1)).toBe("labelled cf-spot");
        expect(poolHolding(board([job(1, { labels: ["cf-spot"] })]), 1)).toBe("github-hosted");
      });

      it("makes no pool of runners that come and go for a name in `maximums` that a pool of machines or a larger runner has", () => {
        const built = board([], macRunners(), [LARGE], { "ci-mac-01": 3, [LARGE.name]: 9, "cf-spot": 300 });

        expect(built.pools.map((pool) => pool.id)).toEqual([MAC_POOL, "labelled cf-spot", LARGE_POOL]);
      });

      it("lists the pools by the kind of their runners, then by title, whatever its case", () => {
        const built = board(
          [hosted(1, ["ubuntu-latest"])],
          [...macRunners(), runner("x-1", ["self-hosted", "Bravo", "shared"]), runner("y-1", ["self-hosted", "alpha", "shared"])],
          [LARGE],
          { "cf-spot": 300 },
        );

        expect(built.pools.map((pool) => pool.title)).toEqual([
          "ci-mac-01",
          "alpha, shared",
          "Bravo, shared",
          "cf-spot",
          "ubuntu-24.04-32-core",
          "GitHub-hosted",
        ]);
      });

      it("lists the machines of a pool by name, whatever its case", () => {
        const machines = (first: string, second: string) =>
          board([], [
            runner(`${first}-1`, ["self-hosted", first, "ci-shared"]),
            runner(`${second}-1`, ["self-hosted", second, "ci-shared"]),
          ]).pools[0].boxes.map((box) => box.title);

        expect(machines("Mac-b", "mac-a")).toEqual(["mac-a", "Mac-b"]);
        expect(machines("mac-a", "Mac-b")).toEqual(["mac-a", "Mac-b"]);
      });

      it("queues a job that runners of two pools of one kind can take in the pool whose title sorts first, whatever its case", () => {
        const runners = (first: string, second: string) => [
          runner("x-1", ["self-hosted", first, "shared"]),
          runner("y-1", ["self-hosted", second, "shared"]),
        ];
        const queued = job(1, { labels: ["self-hosted", "shared"] });

        expect(poolHolding(board([queued], runners("Bravo", "alpha")), 1)).toBe("labelled alpha, shared");
        expect(poolHolding(board([queued], runners("alpha", "Bravo")), 1)).toBe("labelled alpha, shared");
        expect(poolHolding(board([queued], runners("Alpha", "bravo")), 1)).toBe("labelled alpha, shared");
      });
    });

    describe("kinds of job that ran lately", () => {
      /** A kind of job of `acme` asking for `labels`, the last of which was in `runnerGroup`. */
      const kind = (labels: string[], runnerGroup: string | null): RecentKind => ({
        owner: "acme",
        labels,
        runnerGroup,
        at: 0,
      });
      const lately = (recent: RecentKind[], listed: Runner[] = [], larger: LargerRunner[] = []) =>
        buildBoard([], listed, larger, {}, () => undefined, recent);

      it("keeps an empty box of GitHub's runners for a kind that ran on them, or waited for them", () => {
        const built = lately([kind(["ubuntu-latest"], "GitHub Actions"), kind(["macos-26"], null)]);

        expect(poolOf(built, "github-hosted").boxes.map((box) => [box.id, box.jobs.length])).toEqual([
          ["macos-26", 0],
          ["ubuntu-latest", 0],
        ]);
        expect(lately([]).pools).toEqual([]);
      });

      it("keeps nothing for a kind of self-hosted runners, whatever runners GitHub lists", () => {
        const recent = [kind(AUTOSCALED, "cf-build"), kind(["self-hosted", "macOS", "cf-mac"], "cf-mac"), kind([], "builders")];

        expect(lately(recent).pools).toEqual([]);
        expect(lately(recent, macRunners()).pools.map((pool) => pool.id)).toEqual([MAC_POOL]);
      });

      it("keeps nothing for a kind whose larger runner is no longer listed, and no box of GitHub's for one a larger runner takes", () => {
        const ran = kind([LARGE.name], "cf-hosted");

        expect(lately([ran]).pools).toEqual([]);
        expect(lately([ran, kind([LARGE.name], null)], [], [LARGE]).pools.map((pool) => pool.id)).toEqual([LARGE_POOL]);
      });
    });

    describe("maximums", () => {
      const autoscaled = (maximums: Record<string, number>) =>
        poolOf(board([], autoscaledRunners(), [], maximums), AUTOSCALED_POOL).capacity;
      const large = (maximum: number | null, maximums: Record<string, number>) =>
        poolOf(
          board([job(1, { labels: [LARGE.name] })], [], [{ ...LARGE, maximum }], maximums),
          LARGE_POOL,
        ).capacity;

      it("gives a pool the maximum named by its title, in any case, and other pools none", () => {
        expect(autoscaled({ "CF-Build, linux-autoscale": 300 })).toBe(300);
        expect(autoscaled({ "cf-build": 300 })).toBeNull();
        expect(autoscaled({})).toBeNull();
      });

      it("gives GitHub's runners one maximum for every set of labels", () => {
        const built = board([hosted(1, ["ubuntu-latest"]), hosted(2, ["big"])], [], [], {
          "GitHub-hosted": 500,
        });

        const pool = poolOf(built, "github-hosted");
        expect(pool.boxes.length).toBe(2);
        expect([pool.capacity, pool.shared]).toEqual([500, []]);
      });

      it("gives GitHub's runners, and no others, the maximums named by the start of labels", () => {
        const built = board([hosted(1, ["ubuntu-latest"])], autoscaledRunners(), [], { "macOS-*": 50 });

        expect(poolOf(built, "github-hosted").shared).toEqual([{ prefix: "macos-", capacity: 50 }]);
        expect(poolOf(built, "github-hosted").capacity).toBeNull();
        expect(poolOf(built, AUTOSCALED_POOL).shared).toEqual([]);
      });

      it("prefers the maximum GitHub gives for a larger runner, where it gives one", () => {
        expect(large(4, { [LARGE.name]: 9 })).toBe(4);
        expect(large(null, { [LARGE.name]: 9 })).toBe(9);
        expect(large(null, {})).toBeNull();
      });

      it("gives machines none, whose runners are known", () => {
        const built = board([], macRunners(), [], { "ci-mac-01": 9 });

        expect(poolOf(built, MAC_POOL).capacity).toBeNull();
      });

      it("takes a title that names a property of every object for no maximum", () => {
        const built = board([job(1, { labels: ["self-hosted", "constructor"] })]);

        expect(poolOf(built, "labelled constructor").capacity).toBeNull();
      });

      it("adds no pool for the maximum of GitHub's own runners, or of those whose labels start a given way", () => {
        expect(board([], [], [], { "GitHub-hosted": 500, "macos-*": 50 }).pools).toEqual([]);
      });
    });

    describe("tokens and runs", () => {
      it("makes a token of each job with its run's pull request and hashes cut short", () => {
        const built = buildBoard(
          [
            hosted(1, ["ubuntu-latest"], {
              name: `test ${SHA}`,
              workflow: `CI ${SHA}`,
              branch: `backport-${SHA}`,
              since: 1000,
            }),
          ],
          [],
          [],
          {},
          (runId) => runId === 100 ? 12 : undefined,
        );

        expect(boxOf(built, "github-hosted", "ubuntu-latest").jobs).toEqual([{
          id: 1,
          job: "test 0123456",
          repository: "labs",
          workflow: "CI 0123456",
          branch: `backport-${SHA}`,
          pullRequest: 12,
          commit: "0123456",
          runId: "100",
          running: true,
          since: 1000,
          labels: ["ubuntu-latest"],
          runner: "GitHub Actions 1001438681",
          url: "https://github.com/acme/labs/actions/runs/100/job/1",
          runUrl: "https://github.com/acme/labs/actions/runs/100",
        }]);
      });

      it("gives each token its run's page, from its owner, repository, and run, whatever its job's page", () => {
        const built = board([
          job(1, { url: "https://github.com/acme/labs/runs/9001?check_suite_focus=true" }),
          hosted(2, ["ubuntu-latest"], { owner: "other", repository: "tools", runId: 200 }),
          job(3, { repository: "docs", runId: 300, labels: ["ubuntu-latest"] }),
        ]);

        expect(
          boardTokens(built).map((token) => [token.id, token.runUrl]).sort(),
        ).toEqual([
          [1, "https://github.com/acme/labs/actions/runs/100"],
          [2, "https://github.com/other/tools/actions/runs/200"],
          [3, "https://github.com/acme/docs/actions/runs/300"],
        ]);
      });

      it("gives a token of a run with no pull request `null`", () => {
        const built = board([job(1, { runId: 200 })]);

        expect(poolOf(built, "github-hosted").queue[0].pullRequest).toBeNull();
      });

      it("lists the runs on the board, those with the most jobs first, then by ID", () => {
        const built = board([
          job(1, { runId: 200 }),
          hosted(2, ["ubuntu-latest"], { runId: 100 }),
          running(3, "ci-mac-01-1", { runId: 100 }),
          job(4, { runId: 50, labels: ["self-hosted", "cf-mac"] }),
          job(5, { runId: 50 }),
        ], macRunners());

        expect(built.runs).toEqual([
          { id: "100", title: "labs · CI on main @ 0123456", url: "https://github.com/acme/labs/actions/runs/100", jobs: 2 },
          { id: "50", title: "labs · CI on main @ 0123456", url: "https://github.com/acme/labs/actions/runs/50", jobs: 2 },
          { id: "200", title: "labs · CI on main @ 0123456", url: "https://github.com/acme/labs/actions/runs/200", jobs: 1 },
        ]);
      });
    });
  });

  describe("boardTokens()", () => {
    it("returns every token, queued, in slots, and beside them", () => {
      const built = board([
        job(1, { labels: ["self-hosted", "cf-mac"] }),
        running(2, "ci-mac-01-1"),
        running(3, "ci-mac-01-1"),
        hosted(4, ["ubuntu-latest"]),
      ], macRunners());

      expect(boardTokens(built).map((token) => token.id).sort()).toEqual([1, 2, 3, 4]);
    });
  });

  describe("isSystemLabel()", () => {
    it("picks out the labels GitHub gives a self-hosted runner for its system, however written", () => {
      expect(["self-hosted", "macOS", "ARM64", "Linux", "X64", "windows", "arm"].filter(isSystemLabel))
        .toHaveLength(7);
      expect(["cf-mac", "ci-mac-02", "linux-autoscale", "macos-latest"].filter(isSystemLabel)).toEqual([]);
    });
  });

  describe("boxRunning()", () => {
    it("returns how many jobs run in slots and beside them", () => {
      const built = board(
        [running(2, "ci-mac-01-1"), running(3, "ci-mac-01-1"), running(4, "ci-mac-01-3")],
        macRunners(),
      );

      expect(boxRunning(boxOf(built, MAC_POOL, "ci-mac-01"))).toBe(3);
      expect(boxRunning(boxOf(board([], macRunners()), MAC_POOL, "ci-mac-01"))).toBe(0);
    });

    it("returns how many jobs run in a box with no slots", () => {
      const built = board([hosted(1, ["ubuntu-latest"]), hosted(2, ["ubuntu-latest"])]);

      expect(boxRunning(boxOf(built, "github-hosted", "ubuntu-latest"))).toBe(2);
    });
  });

  describe("boxOffline()", () => {
    it("returns how many of a box's runners are offline", () => {
      const built = board([], [runner("ci-mac-01-1", MAC, false), ...macRunners().slice(1)]);

      expect(boxOffline(boxOf(built, MAC_POOL, "ci-mac-01"))).toBe(1);
      expect(boxOffline(boxOf(board([], macRunners()), MAC_POOL, "ci-mac-01"))).toBe(0);
    });

    it("returns 0 for a box with no slots", () => {
      const built = board([], autoscaledRunners());

      expect(boxOffline(boxOf(built, AUTOSCALED_POOL, "cf-build, linux-autoscale"))).toBe(0);
    });
  });

  describe("MOST_PLACES", () => {
    it("is 512", () => {
      expect(MOST_PLACES).toBe(512);
    });
  });

  describe("newSteadiness()", () => {
    it("returns a memory of nothing", () => {
      const memory = newSteadiness();

      expect(memory.places.size).toBe(0);
      expect(memory.requested.size).toBe(0);
      expect(memory.counts.size).toBe(0);
    });
  });

  describe("buildBoard() given what a fleet's controller reported", () => {
    const BOX = "cf-build, linux-autoscale";

    it("gives the report to the pool it names, however written, and to no other", () => {
      const fleet = controllerReport({ idleVms: ["a"], bootingVms: [], requested: 0 });
      const listed = [...autoscaledRunners(), ...macRunners()];

      const built = board([], listed, [], {}, { "CF-Build, Linux-Autoscale": fleet });

      expect(built.pools.map((pool) => [pool.id, pool.fleet])).toEqual([[MAC_POOL, null], [AUTOSCALED_POOL, fleet]]);
      expect(board([], listed, [], {}, { "cf-other": fleet }).pools.map((pool) => pool.fleet)).toEqual([null, null]);
    });

    it("gives the pool's box the machines idle, booting and other, and the VMs requested, that the controller names", () => {
      const fleet = controllerReport({ idleVms: ["a", "b"], bootingVms: ["c"], otherVms: ["d", "e"], requested: 3 });

      const box = boxOf(board([], autoscaledRunners(), [], {}, { [BOX]: fleet }), AUTOSCALED_POOL, BOX);

      expect([box.idle, box.booting, box.other, box.requested]).toEqual([["a", "b"], ["c"], ["d", "e"], 3]);
    });

    it("counts a machine running a job as busy, whatever the controller said of it", () => {
      const [first, second] = autoscaledRunners().map((runner) => runner.name);
      const fleet = controllerReport({
        idleVms: [first, "a"],
        bootingVms: [second, "a", "b"],
        otherVms: [first, "a", "b", "c"],
        requested: 0,
      });
      const jobs = [first, second].map((name, k) => running(k + 1, name, { labels: ["self-hosted", "cf-build"] }));

      const box = boxOf(board(jobs, autoscaledRunners(), [], {}, { [BOX]: fleet }), AUTOSCALED_POOL, BOX);

      expect([box.idle, box.booting, box.other]).toEqual([["a"], ["b"], ["c"]]);
    });

    it("gives the box the idle runners GitHub lists, and no machines booting, other or requested, when the controller names none", () => {
      const fleet = controllerReport({ idleVms: null, bootingVms: null, otherVms: null, requested: 3 });

      const box = boxOf(board([], autoscaledRunners(), [], {}, { [BOX]: fleet }), AUTOSCALED_POOL, BOX);

      expect([box.idle, box.booting, box.other, box.requested])
        .toEqual([autoscaledRunners().slice(0, 2).map((runner) => runner.name), [], [], null]);
    });
  });

  describe("steadyBoard()", () => {
    const BOX = "cf-build, linux-autoscale";
    const [first, second, third] = autoscaledRunners().map((runner) => runner.name);
    const on = (id: number, name: string) =>
      running(id, name, { labels: ["self-hosted", "cf-build"] });
    const steadied = (jobs: ActiveJob[], memory = newSteadiness()) =>
      boxOf(steadyBoard(board(jobs, autoscaledRunners()), memory), AUTOSCALED_POOL, BOX);

    it("gives each job in a box that is not a machine's a numbered place", () => {
      const box = steadied([on(1, first), on(2, second)]);

      expect(box.slots).toEqual([1, 2].map((id, place) => ({
        id: `${AUTOSCALED_POOL}\n${BOX}#${place}`,
        name: [first, second][place],
        machine: [first, second][place],
        label: "",
        online: true,
        outOfService: false,
        job: expect.objectContaining({ id }),
        place: true,
        occupant: null,
        since: null,
      })));
      expect(box.jobs).toEqual([]);
    });

    it("gives each idle runner of a box whose capacity is not known a place, and leaves one with no machine without places", () => {
      const offline = autoscaledRunners().map((listed) => ({ ...listed, online: false }));

      expect(steadied([]).slots?.map((slot) => [slot.occupant, slot.name]))
        .toEqual([["runner", first], ["runner", second]]);
      expect(boxOf(steadyBoard(board([], offline), newSteadiness()), AUTOSCALED_POOL, BOX).slots).toBeNull();
    });

    it("changes a copy of its memory without changing the memory it was copied from", () => {
      const remembering = () => {
        const memory = newSteadiness();
        steadied([on(1, first), on(2, second)], memory);
        return memory;
      };
      const withThird = [on(2, second), on(3, third)];

      const memory = remembering();
      expect(slotJobs(steadied(withThird, copySteadiness(memory)))).toEqual([null, 2, 3]);
      expect(slotJobs(steadied([], memory))).toEqual([null, null]);

      const changed = remembering();
      steadied(withThird, changed);
      expect(slotJobs(steadied([], changed))).toEqual([null, null, null]);
    });

    it("keeps a job's place when another leaves, and gives the empty place to the next job", () => {
      const memory = newSteadiness();
      steadied([on(1, first), on(2, second)], memory);

      expect(slotJobs(steadied([on(2, second)], memory))).toEqual([null, 2]);
      expect(slotJobs(steadied([on(2, second), on(3, first)], memory))).toEqual([3, 2]);
      expect(slotJobs(steadied([on(2, second), on(3, first), on(4, third)], memory)))
        .toEqual([3, 2, 4]);
      expect(slotJobs(steadied([], memory))).toEqual([null, null, null]);
    });

    describe("the machines in a box of places", () => {
      // What holds each place of the box, of six, given `jobs` and the
      // controller's report `fleet`, or none, after what `memory` remembers:
      // a job's ID, `runner`, `vm`, `finishing` or `unknown` and the machine's name,
      // `requested`, or `null`.
      const occupants = (jobs: ActiveJob[], fleet?: Partial<ControllerReport>, memory = newSteadiness()) => {
        const fleets: Record<string, ControllerReport> = fleet === undefined
          ? {}
          : { [BOX]: controllerReport({ at: 1, idleVms: [], bootingVms: [], requested: 0, ...fleet }) };
        const built = board(jobs, autoscaledRunners(), [], { [BOX]: 6 }, fleets);
        return boxOf(steadyBoard(built, memory), AUTOSCALED_POOL, BOX).slots?.map((slot) =>
          slot.job?.id ?? (slot.occupant === null || slot.occupant === "requested" ? slot.occupant : `${slot.occupant} ${slot.name}`)
        );
      };

      it("puts each idle runner GitHub lists in a place of its own when the dashboard is connected to no controller", () => {
        expect(occupants([on(1, first)])).toEqual([1, `runner ${second}`, null, null, null, null]);
      });

      it("puts each idle runner and VM booting the controller names in a place of its own", () => {
        expect(occupants([on(1, first)], { idleVms: ["a", "b"], bootingVms: ["c"] }))
          .toEqual([1, "runner a", "runner b", "vm c", null, null]);
      });

      it("keeps each machine in its place as it goes from booting to idle to running a job, and empties it when it goes", () => {
        const memory = newSteadiness();
        expect(occupants([], { bootingVms: [first, "b"] }, memory)).toEqual([`vm ${first}`, "vm b", null, null, null, null]);
        expect(occupants([], { idleVms: ["b"], bootingVms: [first] }, memory))
          .toEqual([`vm ${first}`, "runner b", null, null, null, null]);
        expect(occupants([on(5, first)], { idleVms: ["b"] }, memory)).toEqual([5, "runner b", null, null, null, null]);
        expect(occupants([], { idleVms: ["b"] }, memory)).toEqual([null, "runner b", null, null, null, null]);
      });

      it("keeps a VM whose job has ended in its place, finishing, until the controller no longer names it", () => {
        const memory = newSteadiness();
        expect(occupants([on(5, first)], { idleVms: ["b"], otherVms: [first] }, memory))
          .toEqual([5, "runner b", null, null, null, null]);
        expect(occupants([], { idleVms: ["b"], otherVms: [first] }, memory))
          .toEqual([`finishing ${first}`, "runner b", null, null, null, null]);
        expect(occupants([], { at: 2, idleVms: ["b"], otherVms: [first] }, memory))
          .toEqual([`finishing ${first}`, "runner b", null, null, null, null]);
        // The next pass deletes it, and asks for a VM, which takes its place.
        expect(occupants([], { at: 2, idleVms: ["b"], otherVms: [], requested: 1 }, memory))
          .toEqual(["requested", "runner b", null, null, null, null]);
      });

      it("says since when each machine has done what its place shows: as the controller says, and for a VM finishing, as the page saw its job end", () => {
        const memory = newSteadiness();
        const entered = {
          [first]: { at: 0, earlier: false },
          b: { at: 1, earlier: true },
          c: { at: 1, earlier: false },
          d: { at: 1, earlier: false },
        };
        const fleet = controllerReport({ at: 1, idleVms: ["b"], bootingVms: ["c"], otherVms: [first, "d"], entered, requested: 1 });
        // What each place holds, and since when, given `jobs`, and when the
        // page saw the job of each machine `freed` names end.
        const sinces = (jobs: ActiveJob[], freed: Readonly<Record<string, number>> = {}) => {
          const built = buildBoard(jobs, autoscaledRunners(), [], { [BOX]: 6 }, () => undefined, [], { [BOX]: fleet }, (runner) => freed[runner]);
          return boxOf(steadyBoard(built, memory), AUTOSCALED_POOL, BOX).slots?.map((slot) => [slot.occupant, slot.since]);
        };
        const rest = [["runner", entered.b], ["vm", entered.c], ["unknown", entered.d], ["requested", null], [null, null]];

        expect(sinces([on(5, first)], { [first]: 10 })).toEqual([[null, null], ...rest]);
        expect(sinces([], { [first]: 20, d: 20 })).toEqual([["finishing", { at: 20, earlier: false }], ...rest]);
        // A VM finishing whose job's end the page did not see shows no time.
        expect(sinces([])).toEqual([["finishing", null], ...rest]);
        // Connected to no controller, the board knows of no times.
        expect(boxOf(
          steadyBoard(board([], autoscaledRunners(), [], { [BOX]: 6 }, {}), newSteadiness()),
          AUTOSCALED_POOL,
          BOX,
        ).slots?.map((slot) => slot.since)).toEqual([null, null, null, null, null, null]);
      });

      it("shows a VM the controller names as neither idle nor booting as unknown, not finishing, until the board shows it running a job", () => {
        const memory = newSteadiness();
        // The controller counts `first` busy before the board has its job.
        expect(occupants([], { idleVms: ["b"], otherVms: [first] }, memory))
          .toEqual(["runner b", `unknown ${first}`, null, null, null, null]);
        expect(occupants([on(5, first)], { idleVms: ["b"], otherVms: [first] }, memory))
          .toEqual(["runner b", 5, null, null, null, null]);
        expect(occupants([], { idleVms: ["b"], otherVms: [first] }, memory))
          .toEqual(["runner b", `finishing ${first}`, null, null, null, null]);
        // A page that opens after the job ended never saw it.
        expect(occupants([], { idleVms: ["b"], otherVms: [first] }))
          .toEqual(["runner b", `unknown ${first}`, null, null, null, null]);
      });

      it("lets a job running on a machine it cannot name stand for one of the other VMs, one not shown running a job first", () => {
        const unnamed = running(9, "", { runner: null, labels: ["self-hosted", "cf-build", "linux-autoscale"] });
        const memory = newSteadiness();
        occupants([on(5, first)], { otherVms: [first, "d"] }, memory);
        expect(occupants([unnamed], { otherVms: [first, "d"] }, memory))
          .toEqual([`finishing ${first}`, 9, null, null, null, null]);
      });

      it("forgets that a VM ran a job once the controller no longer names it, so a VM of the same name made later is unknown", () => {
        const memory = newSteadiness();
        occupants([on(5, first)], { otherVms: [first] }, memory);
        occupants([], { at: 2, otherVms: [] }, memory);

        expect(occupants([], { at: 3, otherVms: [first] }, memory))
          .toEqual([`unknown ${first}`, null, null, null, null, null]);
      });

      it("remembers no more VMs that ran jobs, while the board is shown without the controller's report, than keep places", () => {
        const memory = newSteadiness();
        occupants([], { otherVms: [] }, memory);
        for (let k = 0; k < 20; k++) {
          occupants([running(k, `vm-${k}`, { labels: ["self-hosted", "cf-build", "linux-autoscale"] })], undefined, memory);
          occupants([], undefined, memory);
        }

        expect(memory.ran.size).toBeLessThanOrEqual(memory.places.size);
      });

      it("keeps a VM finishing while the board is shown without the controller's report", () => {
        const memory = newSteadiness();
        occupants([on(5, first)], { otherVms: [first] }, memory);
        occupants([], undefined, memory);

        expect(occupants([], { at: 2, otherVms: [first] }, memory))
          .toEqual([`finishing ${first}`, null, null, null, null, null]);
      });

      it("keeps no place for a machine missing from the board when the controller names its other VMs", () => {
        const memory = newSteadiness();
        occupants([], { idleVms: [first, "b"], otherVms: [] }, memory);

        expect(occupants([], { at: 2, idleVms: ["b"], bootingVms: ["c"], otherVms: [] }, memory))
          .toEqual(["vm c", "runner b", null, null, null, null]);
      });

      it("keeps the place of a machine missing from one board while the place stays empty", () => {
        const memory = newSteadiness();
        occupants([], { idleVms: [first, "b"], requested: 1 }, memory);
        // The controller counts `first` busy before the board has its job.
        // `c`, the VM that was requested, takes the place it held.
        expect(occupants([], { at: 2, idleVms: ["b"], bootingVms: ["c"], requested: 0 }, memory))
          .toEqual([null, "runner b", "vm c", null, null, null]);
        expect(occupants([on(5, first)], { at: 2, idleVms: ["b"], bootingVms: ["c"], requested: 0 }, memory))
          .toEqual([5, "runner b", "vm c", null, null, null]);
      });

      it("gives a machine missing from the board's place to another only when no other empty place is left", () => {
        const memory = newSteadiness();
        const box = (fleet: Partial<ControllerReport>) =>
          steadyBoard(board([], autoscaledRunners(), [], { [BOX]: 2 }, { [BOX]: controllerReport({ at: 1, idleVms: [], bootingVms: [], requested: 0, ...fleet }) }), memory);
        box({ idleVms: ["a", "b"] });
        box({ idleVms: ["b"] });
        const names = (fleet: Partial<ControllerReport>) =>
          boxOf(box(fleet), AUTOSCALED_POOL, BOX).slots?.map((slot) => slot.occupant === null ? null : slot.name);
        expect(names({ idleVms: ["b", "c"] })).toEqual(["c", "b"]);
        expect(names({ idleVms: ["a", "b", "c"] })).toEqual(["c", "b", "a"]);
      });

      it("lets a machine missing from the board keep its place only for `MISSING_PLACE_MS` of the controller's passes", () => {
        const memory = newSteadiness();
        occupants([], { idleVms: ["a", "b"] }, memory);
        occupants([], { idleVms: ["b"] }, memory);

        expect(occupants([], { at: MISSING_PLACE_MS, idleVms: ["b"], bootingVms: ["c"] }, memory))
          .toEqual([null, "runner b", "vm c", null, null, null]);
        expect(occupants([], { at: 1 + MISSING_PLACE_MS, idleVms: ["b"], bootingVms: ["c", "d"] }, memory))
          .toEqual(["vm d", "runner b", "vm c", null, null, null]);
      });

      it("gives a place a VM requested held only to a machine the controller names, not to a busy one the board learns of late", () => {
        const memory = newSteadiness();
        occupants([], { bootingVms: ["a"], requested: 2 }, memory);

        expect(occupants([on(9, first)], { bootingVms: ["a"], requested: 2 }, memory))
          .toEqual(["vm a", "requested", "requested", 9, null, null]);
        expect(occupants([on(9, first)], { at: 2, bootingVms: ["a", "b"], requested: 1 }, memory))
          .toEqual(["vm a", "vm b", "requested", 9, null, null]);
      });

      for (const otherVms of [null, []]) {
        it(`keeps every place while the dashboard is not connected to a controller that ${otherVms === null ? "does not name" : "names"} its other VMs, and the places of VMs requested empty`, () => {
          const memory = newSteadiness();
          const steady = (fleet?: Partial<ControllerReport>) => {
            const fleets: Record<string, ControllerReport> = fleet === undefined
              ? {}
              : { [BOX]: controllerReport({ idleVms: [], bootingVms: [], otherVms, requested: 0, ...fleet }) };
            const slots = boxOf(steadyBoard(board([], [], [], { [BOX]: 6 }, fleets), memory), AUTOSCALED_POOL, BOX).slots;
            return slots?.map((slot) =>
              slot.occupant === "runner" || slot.occupant === "vm" ? `${slot.occupant} ${slot.name}` : slot.occupant
            );
          };
          steady({ at: 1, idleVms: ["a"], bootingVms: ["b", "c"] });
          // The place `c` leaves is kept for it unless the controller names its
          // other VMs, so that `c` is gone and the VM requested takes it.
          const after = otherVms === null ? [null, "requested"] : ["requested", null];
          expect(steady({ at: 2, idleVms: ["a"], bootingVms: ["b"], requested: 1 }))
            .toEqual(["runner a", "vm b", ...after, null, null]);

          expect(steady()).toEqual([null, null, null, null, null, null]);
          expect(steady({ at: 3, idleVms: ["a", "b"], requested: 1 }))
            .toEqual(["runner a", "runner b", ...after, null, null]);
        });
      }

      it("keeps a machine's place as it goes from idle to running a job, and names it there", () => {
        const memory = newSteadiness();
        occupants([], { idleVms: ["x", first] }, memory);
        const built = board([on(7, first)], autoscaledRunners(), [], { [BOX]: 6 }, {
          [BOX]: controllerReport({ idleVms: ["x", first], bootingVms: [], requested: 0 }),
        });
        const slots = boxOf(steadyBoard(built, memory), AUTOSCALED_POOL, BOX).slots ?? [];

        expect(slots.slice(0, 2).map((slot) => [slot.job?.id ?? null, slot.occupant, slot.name]))
          .toEqual([[null, "runner", "x"], [7, null, first]]);
      });

      it("gives a machine new to the box the first place a VM requested held, and never moves a VM requested", () => {
        const memory = newSteadiness();
        expect(occupants([], { requested: 3 }, memory)).toEqual(["requested", "requested", "requested", null, null, null]);
        expect(occupants([], { at: 2, bootingVms: ["a"], requested: 2 }, memory))
          .toEqual(["vm a", "requested", "requested", null, null, null]);
        expect(occupants([], { at: 3, bootingVms: ["a", "b"], requested: 3 }, memory))
          .toEqual(["vm a", "vm b", "requested", "requested", "requested", null]);
        expect(occupants([], { at: 4, bootingVms: ["b"], requested: 1 }, memory))
          .toEqual([null, "vm b", "requested", null, null, null]);
      });

      it("puts more VMs requested in the first empty places no missing machine keeps, and fewer by emptying the last of them", () => {
        const memory = newSteadiness();
        occupants([], { idleVms: ["a", "b", "c"] }, memory);
        expect(occupants([], { at: 2, idleVms: ["b"], requested: 3 }, memory))
          .toEqual([null, "runner b", null, "requested", "requested", "requested"]);
        expect(occupants([], { at: 3, idleVms: ["b"], requested: 1 }, memory))
          .toEqual([null, "runner b", null, "requested", null, null]);
      });

      it("gives a place of its own to a job running on a machine not known, and to a second job said to run on one machine", () => {
        const memory = newSteadiness();
        const unknown = running(3, "", { labels: ["self-hosted", "cf-build", "linux-autoscale"], runner: null, runnerGroup: null });
        expect(occupants([on(1, first), on(2, first), unknown], { idleVms: [second] }, memory))
          .toEqual([1, 2, 3, `runner ${second}`, null, null]);
        expect(occupants([on(2, first), unknown], { idleVms: [second] }, memory))
          .toEqual([2, null, 3, `runner ${second}`, null, null]);
      });

      it("gives a place a VM requested held to a VM the controller names when it does not say how many it requested", () => {
        const memory = newSteadiness();
        occupants([], { bootingVms: ["a"], requested: 2 }, memory);

        expect(occupants([], { at: 2, bootingVms: ["a", "b"], requested: null }, memory))
          .toEqual(["vm a", "vm b", null, null, null, null]);
      });

      it("puts VMs requested only in empty places, however many the controller asks for", () => {
        expect(occupants([on(1, first)], { requested: 4_000_000_000 }))
          .toEqual([1, "requested", "requested", "requested", "requested", "requested"]);
      });

      it("gives a place a VM requested held to no idle runner GitHub lists while the controller is not connected", () => {
        const memory = newSteadiness();
        const listed = (names: string[]) => names.map((name) => ({ owner: "acme", name, labels: autoscaledRunners()[0].labels, online: true, outOfService: false }));
        const steady = (runners: string[], fleet?: Partial<ControllerReport>) => {
          const fleets: Record<string, ControllerReport> = fleet === undefined
            ? {}
            : { [BOX]: controllerReport({ idleVms: [], bootingVms: [], requested: 0, ...fleet }) };
          const slots = boxOf(steadyBoard(board([], listed(runners), [], { [BOX]: 6 }, fleets), memory), AUTOSCALED_POOL, BOX).slots;
          return slots?.map((slot) =>
            slot.occupant === "runner" || slot.occupant === "vm" ? `${slot.occupant} ${slot.name}` : slot.occupant
          );
        };
        steady([], { at: 1, idleVms: ["a"], requested: 1 });

        expect(steady(["a", "b"])).toEqual(["runner a", null, "runner b", null, null, null]);
        expect(steady(["a", "b"], { at: 2, idleVms: ["a", "b"], requested: 1 }))
          .toEqual(["runner a", "requested", "runner b", null, null, null]);
      });

      it("gives the box more places when its machines need them", () => {
        const names = Array.from({ length: 8 }, (_, k) => `vm-${k}`);

        expect(occupants([], { idleVms: names })).toEqual(names.map((name) => `runner ${name}`));
      });
    });

    it("leaves a machine's box as it is", () => {
      const built = board([running(7, "ci-mac-01-2")], macRunners());

      const steady = steadyBoard(built, newSteadiness());
      expect(steady.pools).toEqual(built.pools);
    });

    it("keeps the queues of the pools on the board", () => {
      const built = board([job(1), job(2, { labels: ["self-hosted", "cf-mac"] })], macRunners());

      const steady = steadyBoard(built, newSteadiness());
      expect(queueIds(poolOf(steady, "github-hosted"))).toEqual([1]);
      expect(queueIds(poolOf(steady, MAC_POOL))).toEqual([2]);
    });

    it("gives a box of autoscaled runners a place for each job its pool can run, when that is known", () => {
      const known = (jobs: ActiveJob[]) =>
        boxOf(
          steadyBoard(board(jobs, autoscaledRunners(), [], { [BOX]: 3 }), newSteadiness()),
          AUTOSCALED_POOL,
          BOX,
        );

      expect(slotJobs(known([]))).toEqual([null, null, null]);
      expect(slotJobs(known([on(1, first)]))).toEqual([1, null, null]);
    });

    it("gives a box of GitHub's own runners, which share a maximum, as many places as it has needed", () => {
      const built = board([hosted(1, ["ubuntu-latest"]), hosted(2, ["macos-latest"])], [], [], {
        "GitHub-hosted": 4,
        "macos-*": 2,
      });

      const boxes = poolOf(steadyBoard(built, newSteadiness()), "github-hosted").boxes;
      expect(boxes.map(slotJobs)).toEqual([[2], [1]]);
    });

    describe("a box of known capacity", () => {
      const large = (ids: number[], maximum: number | null = 4) =>
        board(
          ids.map((id) =>
            running(id, `ubuntu-24.04-32-core-${id}`, { labels: [], runnerGroup: null })
          ),
          [],
          [{ ...LARGE, maximum }],
        );

      it("has a place for each job it can run at once", () => {
        const box = boxOf(
          steadyBoard(large([1]), newSteadiness()),
          LARGE_POOL,
          "ubuntu-24.04-32-core",
        );

        expect(slotJobs(box)).toEqual([1, null, null, null]);
      });

      it("gets a place more for each job it runs beyond that, and keeps it, so that no job moves", () => {
        const box = boxOf(
          steadyBoard(large([1, 2, 3, 4, 5]), newSteadiness()),
          LARGE_POOL,
          "ubuntu-24.04-32-core",
        );

        expect(slotJobs(box)).toEqual([1, 2, 3, 4, 5]);
        expect(box.jobs).toEqual([]);

        const memory = newSteadiness();
        steadyBoard(large([1, 2, 3, 4, 5, 6]), memory);
        expect(slotJobs(boxOf(steadyBoard(large([2, 3, 4, 5]), memory), LARGE_POOL, LARGE.name)))
          .toEqual([null, 2, 3, 4, 5, null]);
      });

      it("keeps the places it has needed, and no others, when it can run fewer", () => {
        const memory = newSteadiness();
        steadyBoard(large([1, 2, 3]), memory);

        const box = boxOf(steadyBoard(large([3], 2), memory), LARGE_POOL, "ubuntu-24.04-32-core");
        expect(slotJobs(box)).toEqual([null, null, 3]);
      });

      it("grows with its jobs when the pools before it leave fewer of `MOST_PLACES` than it can run, and leaves them to others", () => {
        const onLarger = (id: number, name: string) => running(id, `${name}-${id}`, { labels: [], runnerGroup: null });
        const counts = (maximum: number) =>
          steadyBoard(
            board(
              [on(1, first), onLarger(2, "big"), onLarger(3, "small")],
              [],
              [{ ...LARGE, name: "big", maximum }, { ...LARGE, name: "small", maximum: 2 }],
              { "cf-build": MOST_PLACES - 4 },
            ),
            newSteadiness(),
          ).pools.map((pool) => pool.boxes[0].slots?.length);

        expect(counts(4)).toEqual([MOST_PLACES - 4, 4, 1]);
        expect(counts(2)).toEqual([MOST_PLACES - 4, 2, 2]);
        expect(counts(5)).toEqual([MOST_PLACES - 4, 1, 2]);
      });

      it("grows with its jobs when it can run more than `MOST_PLACES` at once, or does not say", () => {
        const many = boxOf(
          steadyBoard(large([1], MOST_PLACES + 1), newSteadiness()),
          LARGE_POOL,
          "ubuntu-24.04-32-core",
        );
        const unknown = boxOf(
          steadyBoard(large([1, 2], null), newSteadiness()),
          LARGE_POOL,
          "ubuntu-24.04-32-core",
        );

        expect(slotJobs(many)).toEqual([1]);
        expect(slotJobs(unknown)).toEqual([1, 2]);
      });
    });

    describe("pools and boxes that leave the board", () => {
      it("shows only the pools the board has, and puts a pool in its place when it comes back", () => {
        const memory = newSteadiness();
        steadyBoard(
          board([running(7, "ci-mac-01-2"), hosted(8, ["ubuntu-latest"])], macRunners()),
          memory,
        );

        expect(poolIds(steadyBoard(board([hosted(9, ["ubuntu-latest"])]), memory))).toEqual(["github-hosted"]);
        expect(poolIds(steadyBoard(board([hosted(9, ["ubuntu-latest"])], macRunners()), memory)))
          .toEqual([MAC_POOL, "github-hosted"]);
      });

      it("keeps the places of a box the board still has, and forgets those of one it no longer has", () => {
        const many = Array.from({ length: 120 }, (_, n) => hosted(n + 1, ["ubuntu-latest"]));
        const macs = [201, 202, 203].map((id) => hosted(id, ["macos-latest"]));
        const back = board([hosted(300, ["ubuntu-latest"]), macs[1]]);
        const shown = (recent: RecentKind[]) => {
          const memory = newSteadiness();
          steadyBoard(board([...many, ...macs]), memory);
          steadyBoard(buildBoard([macs[1]], [], [], {}, () => undefined, recent), memory);
          return steadyBoard(back, memory);
        };

        const forgotten = shown([]);
        expect(slotJobs(boxOf(forgotten, "github-hosted", "ubuntu-latest"))).toEqual([300]);
        expect(slotJobs(boxOf(forgotten, "github-hosted", "macos-latest"))).toEqual([null, 202, null]);
        const kept = shown([{ owner: "acme", labels: ["ubuntu-latest"], runnerGroup: "GitHub Actions", at: 0 }]);
        expect(boxOf(kept, "github-hosted", "ubuntu-latest").slots?.length).toBe(120);
      });

      it("keeps the pools and boxes in the board's order, whatever order it first showed them in", () => {
        const memory = newSteadiness();
        steadyBoard(board([hosted(1, ["ubuntu-latest"])]), memory);
        const later = board([hosted(1, ["ubuntu-latest"]), hosted(2, ["macos-latest"])], macRunners());
        const steadied = steadyBoard(later, memory);

        expect(poolIds(steadied)).toEqual([MAC_POOL, "github-hosted"]);
        expect(steadied.pools[1].boxes.map((box) => box.id)).toEqual(["macos-latest", "ubuntu-latest"]);
        expect(steadied).toEqual(steadyBoard(later, newSteadiness()));
      });
    });
  });
});

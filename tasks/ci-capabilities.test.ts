import { expect } from "@std/expect";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { describe, it } from "@commonfabric/test-support/test";
import {
  CACHE_DIR,
  CAPABILITIES,
  type Capability,
  type CapabilityId,
  COMPILE_CACHE_FILE,
  type ExecOptions,
  openCapabilities,
  resolveCapabilities,
  run,
  spawn,
  type SpawnedProcess,
  takeGithubToken,
} from "./ci-capabilities.ts";

/** A capability exporting `env`, built on `needs`. */
function stub(
  id: CapabilityId,
  env: Record<string, string>,
  needs?: readonly CapabilityId[],
): Capability {
  return {
    id,
    description: `a capability exporting ${Object.keys(env).join(", ")}`,
    ...(needs === undefined ? {} : { needs }),
    open: () => Promise.resolve({ env, close: () => Promise.resolve() }),
  };
}

/**
 * Runs `body` with each named variable set as given, `undefined` meaning
 * unset, and puts back what the environment held before. Every name a
 * case depends on is named here rather than left to the ambient
 * environment, since a token a developer exported is exactly what these
 * read. The names are written out rather than taken from the source,
 * because what a lane is handed a token in has to be what a workflow
 * writes.
 */
function withEnv(
  values: Record<string, string | undefined>,
  body: () => void,
): void {
  const before = new Map(
    Object.keys(values).map((name) => [name, Deno.env.get(name)]),
  );
  for (const [name, value] of Object.entries(values)) {
    if (value === undefined) Deno.env.delete(name);
    else Deno.env.set(name, value);
  }
  try {
    body();
  } finally {
    for (const [name, value] of before) {
      if (value === undefined) Deno.env.delete(name);
      else Deno.env.set(name, value);
    }
  }
}

describe("ci capabilities", () => {
  it("opens what a capability is built on before the capability", () => {
    const order = resolveCapabilities(["cf"]);
    expect(order.indexOf("deno")).toBeLessThan(order.indexOf("cf"));
  });

  it("opens each capability once however many suites asked for it", () => {
    const order = resolveCapabilities(["cf", "cf", "cf", "deno"]);
    expect(order.length).toBe(new Set(order).size);
    expect(order.filter((id) => id === "deno").length).toBe(1);
  });

  it("comes to the same order whatever order the requests arrived in", () => {
    const one = resolveCapabilities(["browser", "cf", "jq", "cf"]);
    const other = resolveCapabilities(["cf", "jq", "cf", "browser"]);
    expect(one).toEqual(other);
  });

  it("refuses a capability nothing declares", () => {
    expect(() => resolveCapabilities(["invented" as CapabilityId])).toThrow(
      "no such capability",
    );
  });

  it("declares only capabilities that are built on declared ones", () => {
    for (const capability of CAPABILITIES.values()) {
      for (const need of capability.needs ?? []) {
        expect(
          [capability.id, CAPABILITIES.has(need)],
        ).toEqual([capability.id, true]);
      }
    }
  });

  it("holds one capability for every name a suite may ask for", () => {
    // The registry is keyed by each entry's own identifier, so comparing
    // the two says nothing. What can go wrong is a name added to the
    // type and not to the registry, or the other way round, and a suite
    // asking for one that is not there fails the lane before it starts.
    expect([...CAPABILITIES.keys()].toSorted()).toEqual([
      "browser",
      "cf",
      "compile-cache",
      "deno",
      "fuse",
      "git-history",
      "github-api",
      "jq",
    ]);
  });

  it("hands the token to the suites that asked and to no others", async () => {
    const opened = await openCapabilities(["github-api", "jq"], {
      root: Deno.cwd(),
      dryRun: false,
      workDir: "/nonexistent",
      exec: () => Promise.resolve(""),
      githubToken: "a-token",
    });
    // Under both names, because the two consumers read different ones:
    // `gh` reads `GH_TOKEN`, and `check-action-pins` reads
    // `GITHUB_TOKEN` first.
    expect(opened.envFor(["github-api"])).toEqual({
      GITHUB_TOKEN: "a-token",
      GH_TOKEN: "a-token",
    });
    expect(opened.envFor(["jq"])).toEqual({});
    await opened.close();
  });

  it("exports nothing where the lane was handed no token", async () => {
    const opened = await openCapabilities(["github-api"], {
      root: Deno.cwd(),
      dryRun: false,
      workDir: "/nonexistent",
      exec: () => Promise.resolve(""),
    });
    expect(opened.envFor(["github-api"])).toEqual({});
    await opened.close();
  });

  it("takes the token out of this process under either name", () => {
    // A token under a name this left behind would be inherited by every
    // child of the lane, and `check-action-pins` would pass on it, so
    // nothing downstream would report the hole.
    withEnv({ GITHUB_TOKEN: "a-token", GH_TOKEN: "another-token" }, () => {
      expect(takeGithubToken()).toBe("a-token");
      expect(Deno.env.get("GITHUB_TOKEN")).toBeUndefined();
      expect(Deno.env.get("GH_TOKEN")).toBeUndefined();
      expect(takeGithubToken()).toBeUndefined();
    });
  });

  it("takes a token handed under the second name alone", () => {
    withEnv({ GITHUB_TOKEN: undefined, GH_TOKEN: "a-token" }, () => {
      expect(takeGithubToken()).toBe("a-token");
      expect(Deno.env.get("GH_TOKEN")).toBeUndefined();
    });
  });

  it("reads an empty token as no token", () => {
    // An unset Actions variable interpolates as an empty string.
    withEnv({ GITHUB_TOKEN: "", GH_TOKEN: "" }, () => {
      expect(takeGithubToken()).toBeUndefined();
      expect(Deno.env.get("GITHUB_TOKEN")).toBeUndefined();
      expect(Deno.env.get("GH_TOKEN")).toBeUndefined();
    });
  });

  it("closes what it opened when a later capability fails", async () => {
    const closed: string[] = [];
    const registry = new Map(CAPABILITIES);
    registry.set("cf", {
      id: "cf",
      description: "a capability that closes when told",
      open: () =>
        Promise.resolve({
          env: {},
          close: () => {
            closed.push("cf");
            return Promise.resolve();
          },
        }),
    });
    registry.set("jq", {
      id: "jq",
      description: "a capability that cannot open",
      // Ordered after `cf` by the alphabetical walk, so `cf` is already
      // open when this one fails.
      open: () => Promise.reject(new Error("no jq here")),
    });
    await expect(
      openCapabilities(["cf", "jq"], {
        root: Deno.cwd(),
        dryRun: true,
        workDir: "/nonexistent",
      }, registry),
    ).rejects.toThrow("no jq here");
    expect(closed).toEqual(["cf"]);
  });

  it("names both failures when an earlier capability fails to close after a later one fails to open", async () => {
    // The failure to open is the answer the caller asked for, and the
    // failure to close is still a failure the caller has to be told about.
    const registry = new Map(CAPABILITIES);
    registry.set("cf", {
      id: "cf",
      description: "a capability that cannot be closed",
      open: () =>
        Promise.resolve({
          env: {},
          close: () => Promise.reject(new Error("stuck")),
        }),
    });
    registry.set("jq", {
      id: "jq",
      description: "a capability that cannot open",
      open: () => Promise.reject(new Error("no jq here")),
    });
    const refused = openCapabilities(["cf", "jq"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    await expect(refused).rejects.toThrow(
      "no jq here\ncf failed to close: stuck",
    );
  });

  it("keeps what it caches where the workflow's one cache step looks", () => {
    // The lane's own working directory is made fresh every run, so
    // anything kept there would be rebuilt every time however well the
    // cache step worked. The workflow carries one fixed step over one
    // directory, so everything a lane wants restored sits inside it.
    expect(CACHE_DIR).toBe(".ci-cache");
    for (const kept of [COMPILE_CACHE_FILE]) {
      expect([kept, kept.startsWith(`${CACHE_DIR}/`)]).toEqual([kept, true]);
    }
  });

  it("says what every capability would export without opening one", async () => {
    // A dry run is the plan a lane prints when it has no machine to run
    // on, so every capability has to answer without touching anything.
    const opened = await openCapabilities([...CAPABILITIES.keys()], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    });
    expect(opened.timings.length).toBe(CAPABILITIES.size);
    const every = opened.envFor([...CAPABILITIES.keys()]);
    expect(every.CF_LABS_ROOT).toBe(Deno.cwd());
    expect(every.PATH?.startsWith(`${Deno.cwd()}/bin`)).toBe(true);
    expect(every.CF_COMPILE_CACHE_FILE).toBe(
      `${Deno.cwd()}/${COMPILE_CACHE_FILE}`,
    );
    await opened.close();
  });

  it("gives a suite what the capabilities under its own export too", async () => {
    // A suite names one capability, and the batch runs with what
    // everything under that one exports as well.
    const registry = new Map<CapabilityId, Capability>([
      ["deno", stub("deno", { UNDERNEATH: "yes" })],
      ["cf", stub("cf", { NAMED: "yes" }, ["deno"])],
    ]);
    const opened = await openCapabilities(["cf"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    try {
      expect(opened.envFor(["cf"])).toEqual({
        UNDERNEATH: "yes",
        NAMED: "yes",
      });
    } finally {
      await opened.close();
    }
  });

  it("closes what it opened, in the reverse of the opening order", async () => {
    const closed: string[] = [];
    const registry = new Map(CAPABILITIES);
    for (const id of ["deno", "jq", "cf"] as const) {
      registry.set(id, {
        // The real one's dependencies are kept, because what is being
        // checked is the order those put the openings in.
        ...CAPABILITIES.get(id)!,
        description: "a capability that says when it closes",
        open: () =>
          Promise.resolve({
            env: {},
            close: () => {
              closed.push(id);
              return Promise.resolve();
            },
          }),
      });
    }
    const opened = await openCapabilities(["cf", "jq"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    await opened.close();
    // Opened deno, cf, jq; closed in reverse.
    expect(closed).toEqual(["jq", "cf", "deno"]);
  });

  it("keeps going when one capability cannot be closed", async () => {
    // A capability that throws on the way out must not strand the ones
    // after it: the lane is finishing either way.
    const closed: string[] = [];
    const registry = new Map(CAPABILITIES);
    registry.set("deno", {
      ...CAPABILITIES.get("deno")!,
      description: "a capability that closes when told",
      open: () =>
        Promise.resolve({
          env: {},
          close: () => {
            closed.push("deno");
            return Promise.resolve();
          },
        }),
    });
    registry.set("jq", {
      ...CAPABILITIES.get("jq")!,
      // Built on the one above, so that one is still open behind it when
      // this one refuses to close.
      needs: ["deno"],
      description: "a capability that cannot be closed",
      open: () =>
        Promise.resolve({
          env: {},
          close: () => Promise.reject(new Error("stuck")),
        }),
    });
    const opened = await openCapabilities(["jq"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    // The failure still reaches the caller, once the rest are closed.
    await expect(opened.close()).rejects.toThrow("jq failed to close: stuck");
    expect(closed).toEqual(["deno"]);
  });

  it("runs a real command, and carries its output into the failure", async () => {
    // The default runner, which is what a lane uses. Setup that
    // half-worked is worse than setup that did not, so a command that
    // fails throws with what it said rather than being read as success.
    const repo = await Deno.makeTempDir({ prefix: "capability-git-" });
    await new Deno.Command("git", { args: ["init", "-q"], cwd: repo }).output();
    const opened = await openCapabilities(["git-history"], {
      root: repo,
      dryRun: false,
      workDir: repo,
    });
    await opened.close();

    // The same runner against a repository that is not one.
    const empty = await Deno.makeTempDir({ prefix: "capability-nogit-" });
    await expect(
      openCapabilities(["git-history"], {
        root: empty,
        dryRun: false,
        workDir: empty,
      }),
    ).rejects.toThrow("git rev-parse");
    await Deno.remove(repo, { recursive: true });
    await Deno.remove(empty, { recursive: true });
  });
});

describe("run()", () => {
  it("returns once a command writing to the job's log exits, whatever it left running", async () => {
    // A process left holding the command's output is what would hold a call
    // that reads that output to its end. The process is still there to kill
    // only if this returned without waiting for it.
    const dir = await Deno.makeTempDir({ prefix: "run-" });
    try {
      const pidFile = `${dir}/pid`;
      expect(
        await run(
          "sh",
          ["-c", 'sleep 30 & echo $! > "$1"', "sh", pidFile],
          { inheritOutput: true },
        ),
      ).toBe("");
      Deno.kill(Number(await Deno.readTextFile(pidFile)), "SIGKILL");
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });

  it("throws naming the exit code of a command writing to the job's log", async () => {
    await expect(
      run("sh", ["-c", "exit 124"], { inheritOutput: true }),
    ).rejects.toThrow("sh -c exit 124 exited 124");
  });
});

describe("spawn()", () => {
  it("returns the running process's standard output and its exit status", async () => {
    const dir = await Deno.makeTempDir({ prefix: "spawn-" });
    try {
      const child = spawn(
        "sh",
        ["-c", 'read line; echo "$PWD $GREETING [$line]"; echo no >&2; exit 3'],
        { cwd: dir, env: { GREETING: "hello" } },
      );
      const [output, status] = await Promise.all([
        new Response(child.stdout).text(),
        child.status,
      ]);
      // Standard input is closed, so `read` sees nothing, and what went to
      // standard error is nowhere in the output.
      expect(output).toBe(`${await Deno.realPath(dir)} hello []\n`);
      expect(status.code).toBe(3);
    } finally {
      await Deno.remove(dir, { recursive: true });
    }
  });
});

describe("opening what it can", () => {
  /** Opens `requested` with `jq` refusing, noting what opened and closed. */
  async function withJqRefusing(requested: CapabilityId[]) {
    const events: string[] = [];
    const opening = (id: CapabilityId, needs?: CapabilityId[]): Capability => ({
      id,
      description: `the capability ${id}`,
      ...(needs === undefined ? {} : { needs }),
      open: () => {
        events.push(`opened ${id}`);
        return Promise.resolve({
          env: { [id]: "1" },
          close: () => {
            events.push(`closed ${id}`);
            return Promise.resolve();
          },
        });
      },
    });
    const registry = new Map<CapabilityId, Capability>([
      ["cf", opening("cf")],
      ["fuse", opening("fuse", ["jq"])],
      ["jq", {
        id: "jq",
        description: "a capability that cannot open",
        open: () => Promise.reject(new Error("no jq here")),
      }],
      ["deno", opening("deno")],
    ]);
    const said: string[] = [];
    const opened = await openCapabilities(
      requested,
      {
        root: Deno.cwd(),
        dryRun: true,
        workDir: "/nonexistent",
        report: (line) => said.push(line),
      },
      registry,
      { partial: true },
    );
    return { opened, events, said };
  }

  it("opens what comes after one that fails, and says why that one did not open", async () => {
    const { opened, events, said } = await withJqRefusing(["jq", "deno", "cf"]);
    expect(events).toEqual(["opened cf", "opened deno"]);
    expect(said).toContain("ci-lane: could not open jq: no jq here");
    expect(opened.timings.map(({ capability }) => capability)).toEqual([
      "cf",
      "deno",
    ]);
    expect(said.some((line) => line.includes("opened jq"))).toBe(false);
    await opened.close();
  });

  it("refuses what is built on one that fails, without trying to open it", async () => {
    const { opened, events } = await withJqRefusing(["fuse", "cf"]);
    expect(events).toEqual(["opened cf"]);
    expect(opened.refusalsFor(["fuse"])).toEqual([
      { capability: "jq", why: "no jq here" },
      {
        capability: "fuse",
        why: "it is built on jq, which did not open",
      },
    ]);
    await opened.close();
  });

  it("returns no refusals for what opened, and closes what opened", async () => {
    const { opened, events } = await withJqRefusing(["jq", "cf"]);
    expect(opened.refusalsFor(["cf"])).toEqual([]);
    expect(opened.envFor(["cf"])).toEqual({ cf: "1" });
    await opened.close();
    expect(events).toEqual(["opened cf", "closed cf"]);
  });
});

describe("opening a capability on a machine that answers", () => {
  /**
   * What a capability asked the machine, what it was told, and the signals
   * the processes it started were sent.
   *
   * Each command is given the first answer whose key the command line
   * contains. A command a capability runs to completion returns that
   * answer, and fails where the answer starts with `!`. A process a
   * capability starts writes the answer to its standard output. One that
   * wrote `LISTENING` runs until it is sent a signal and then exits with
   * code 0. Any other has already exited with code 1.
   */
  function machine(answers: Record<string, string> = {}) {
    const asked: string[] = [];
    const given: Array<ExecOptions | undefined> = [];
    const signaled: Deno.Signal[] = [];
    const ask = (
      command: string,
      args: readonly string[],
      options?: ExecOptions,
    ): string => {
      const line = [command, ...args].join(" ");
      asked.push(line);
      given.push(options);
      return Object.entries(answers).find(([match]) => line.includes(match))
        ?.[1] ?? "";
    };
    const exec = (
      command: string,
      args: readonly string[],
      options?: ExecOptions,
    ): Promise<string> => {
      const answer = ask(command, args, options);
      return answer.startsWith("!")
        ? Promise.reject(new Error(answer.slice(1)))
        : Promise.resolve(answer);
    };
    const spawn = (
      command: string,
      args: readonly string[],
      options?: ExecOptions,
    ): SpawnedProcess => {
      const answer = ask(command, args, options);
      const exit = Promise.withResolvers<Deno.CommandStatus>();
      let exited = !answer;
      if (exited) exit.resolve({ success: false, code: 1, signal: null });
      return {
        stdout: ReadableStream.from([new TextEncoder().encode(answer)]),
        status: exit.promise,
        kill: (signal) => {
          if (exited) throw new TypeError("the process has already exited");
          exited = true;
          signaled.push(signal);
          exit.resolve({ success: true, code: 0, signal: null });
        },
      };
    };
    return { asked, given, signaled, exec, spawn };
  }

  async function open(
    id: CapabilityId,
    m: ReturnType<typeof machine>,
  ) {
    const root = await Deno.makeTempDir({ prefix: "capability-" });
    try {
      const opened = await openCapabilities([id], {
        root,
        dryRun: false,
        workDir: root,
        exec: m.exec,
        spawn: m.spawn,
      }, CAPABILITIES);
      await opened.close();
      return { opened, root };
    } finally {
      await Deno.remove(root, { recursive: true }).catch(() => {});
    }
  }

  /**
   * What opening `id` on machine `m` said, with the commands the machine
   * ran interleaved, and each measured time put as `N`.
   */
  async function narrate(id: CapabilityId, m: ReturnType<typeof machine>) {
    const said: string[] = [];
    const root = await Deno.makeTempDir({ prefix: "capability-" });
    try {
      const opened = await openCapabilities([id], {
        root,
        dryRun: false,
        workDir: root,
        exec: (command, args, options) => {
          said.push(`ran ${[command, ...args].join(" ")}`);
          return m.exec(command, args, options);
        },
        report: (line) => said.push(line.replace(/ in \d+\.\ds$/, " in Ns")),
      });
      await opened.close();
    } catch (error) {
      said.push(`threw ${describeFailure(error)}`);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
    return said;
  }

  it("says what it is about to open and run before it does", async () => {
    // A command that never finishes leaves only what was said before it
    // in the log, so each line has to come ahead of the work it names.
    const bounded = "sudo timeout --kill-after=30 300 apt-get";
    const install = `${bounded} install -y --no-install-recommends ` +
      "pkg-config gcc libfuse3-dev fuse3";
    expect(await narrate("fuse", machine({ "command -v gcc": "!absent" })))
      .toEqual([
        "ci-lane: opening fuse: the FUSE headers and tools the CLI's " +
        "mount suite needs",
        "ci-lane: running sh -c command -v gcc",
        "ran sh -c command -v gcc",
        "ci-lane: running sh -c command -v fusermount3",
        "ran sh -c command -v fusermount3",
        "ci-lane: running pkg-config --exists fuse3",
        "ran pkg-config --exists fuse3",
        `ci-lane: running ${bounded} update`,
        `ran ${bounded} update`,
        `ci-lane: running ${install}`,
        `ran ${install}`,
        "ci-lane: running sudo chmod 666 /dev/fuse",
        "ran sudo chmod 666 /dev/fuse",
        "ci-lane: opened fuse in Ns",
      ]);
  });

  it("does not say a capability opened when its setup failed", async () => {
    // The last line before a stall is the step that stalled, so a step
    // that did not finish must not be followed by a line saying it did.
    const m = machine({ "command -v gcc": "!absent", "update": "!offline" });
    expect(await narrate("fuse", m)).toEqual([
      "ci-lane: opening fuse: the FUSE headers and tools the CLI's " +
      "mount suite needs",
      "ci-lane: running sh -c command -v gcc",
      "ran sh -c command -v gcc",
      "ci-lane: running sh -c command -v fusermount3",
      "ran sh -c command -v fusermount3",
      "ci-lane: running pkg-config --exists fuse3",
      "ran pkg-config --exists fuse3",
      "ci-lane: running sudo timeout --kill-after=30 300 apt-get update",
      "ran sudo timeout --kill-after=30 300 apt-get update",
      "threw could not install pkg-config, gcc, libfuse3-dev, fuse3: " +
      "`apt-get update` failed or took more than 300s, and what it said is " +
      "in the log above: offline",
    ]);
  });

  it("gives `apt-get` the job's log to write to, and nothing else it runs", async () => {
    const m = machine({ "command -v gcc": "!absent" });
    const root = await Deno.makeTempDir({ prefix: "capability-" });
    try {
      const opened = await openCapabilities(["fuse"], {
        root,
        dryRun: false,
        workDir: root,
        exec: m.exec,
      });
      await opened.close();
    } finally {
      await Deno.remove(root, { recursive: true });
    }
    const showing = m.asked.filter((_, i) => m.given[i]?.inheritOutput);
    expect(showing).toEqual([
      "sudo timeout --kill-after=30 300 apt-get update",
      "sudo timeout --kill-after=30 300 apt-get install -y " +
      "--no-install-recommends pkg-config gcc libfuse3-dev fuse3",
    ]);
  });

  it("installs the FUSE packages only where one is missing", async () => {
    // Every probe answering means the packages are already there, and
    // an install that runs anyway costs the lane fifteen seconds it did
    // not need to spend.
    const present = machine();
    await open("fuse", present);
    expect(present.asked.some((line) => line.includes("apt-get install")))
      .toBe(false);
    expect(present.asked.some((line) => line.includes("chmod 666 /dev/fuse")))
      .toBe(true);

    // The runner image carries the FUSE runtime and not its development
    // files, so `fusermount3` answers while the headers are absent.
    const headers = machine({
      "pkg-config --exists fuse3": "!no such package",
    });
    await open("fuse", headers);
    expect(headers.asked.some((line) => line.includes("libfuse3-dev")))
      .toBe(true);

    // The unmount runs `fusermount3`, which the development files do not
    // carry, so the runtime package gets a probe of its own.
    const runtime = machine({ "command -v fusermount3": "!not found" });
    await open("fuse", runtime);
    expect(runtime.asked.some((line) => line.includes("apt-get install")))
      .toBe(true);

    const missing = machine({ "command -v gcc": "!not found" });
    await open("fuse", missing);
    expect(missing.asked.some((line) => line.includes("apt-get update")))
      .toBe(true);
    expect(
      missing.asked.some((line) => line.includes("libfuse3-dev")),
    ).toBe(true);
  });

  it("says what a machine lacks of what each runner-preparing capability provides, and nothing where it has it", async () => {
    const missing = (
      id: CapabilityId,
      m: ReturnType<typeof machine>,
      os: typeof Deno.build.os = "linux",
    ) =>
      CAPABILITIES.get(id)?.missing?.({ root: Deno.cwd(), exec: m.exec }, os);
    expect(await missing("jq", machine())).toBeUndefined();
    expect(await missing("jq", machine({ "command -v jq": "!absent" })))
      .toBe("jq is not on the path");
    expect(await missing("fuse", machine())).toBeUndefined();
    expect(await missing("fuse", machine({ "libfuse3": "!absent" })))
      .toBe("libfuse3 is not where the FUSE bindings look for it");
    expect(await missing("fuse", machine({ "fusermount3": "!absent" })))
      .toBe("fusermount3 is not on the path");
    expect(await missing("fuse", machine({ "/dev/fuse": "!closed" })))
      .toBe("/dev/fuse is not open to this user");
    expect(await missing("fuse", machine(), "darwin")).toBeUndefined();
    expect(
      await missing("fuse", machine({ "libfuse": "!absent" }), "darwin"),
    ).toBe("neither FUSE-T nor macFUSE is installed");
    expect(await missing("browser", machine())).toBeUndefined();
    expect(await missing("browser", machine({ "apparmor": "!restricted" })))
      .toMatch(/AppArmor restricts/);
    expect(
      await missing("git-history", machine({ "is-shallow": "true\n" })),
    ).toBe("the checkout is shallow");
    expect(
      await missing("git-history", machine({ "is-shallow": "false\n" })),
    ).toBeUndefined();
  });

  it("changes nothing on the machine when asking what it lacks", async () => {
    for (const answer of ["", "!absent"]) {
      const m = machine({
        "command -v": answer,
        "test ": answer,
        "for at": answer,
        "is-shallow": answer === "" ? "true\n" : "false\n",
      });
      for (const capability of CAPABILITIES.values()) {
        for (const os of ["linux", "darwin"] as const) {
          await capability.missing?.({ root: Deno.cwd(), exec: m.exec }, os);
        }
      }
      expect(
        m.asked.filter((line) => /sudo|apt-get|tee|chmod|fetch/.test(line)),
      ).toEqual([]);
      expect(m.asked.length).toBeGreaterThan(0);
    }
  });

  it("unshallows a checkout only where it is shallow", async () => {
    const shallow = machine({ "is-shallow-repository": "true\n" });
    await open("git-history", shallow);
    expect(shallow.asked.some((line) => line.includes("fetch --unshallow")))
      .toBe(true);

    const whole = machine({ "is-shallow-repository": "false\n" });
    await open("git-history", whole);
    expect(whole.asked.some((line) => line.includes("fetch --unshallow")))
      .toBe(false);
  });

  it("relaxes the namespace only on an image that restricts it", async () => {
    // A capability that insisted on the knob would fail every lane on a
    // machine that never restricted the namespace in the first place,
    // and one that never looked would leave the browser unable to start
    // where it did.
    const restricted = machine();
    await open("browser", restricted);
    expect(restricted.asked.some((line) => line.includes("sudo tee")))
      .toBe(true);

    const unrestricted = machine({
      "test -e /proc/sys/kernel/apparmor": "!no such file",
    });
    await open("browser", unrestricted);
    expect(unrestricted.asked.some((line) => line.includes("sudo tee")))
      .toBe(false);
  });
});

describe("a registry that cannot be opened in any order", () => {
  it("refuses a capability built on itself", () => {
    // A cycle has no order to open in, and the walk would otherwise
    // recur until the stack ran out rather than saying what is wrong.
    const registry = new Map(CAPABILITIES);
    registry.set("jq", {
      ...CAPABILITIES.get("jq")!,
      needs: ["cf"],
    });
    registry.set("cf", {
      ...CAPABILITIES.get("cf")!,
      needs: ["jq"],
    });
    expect(() => resolveCapabilities(["jq"], registry)).toThrow(
      "built on itself",
    );
  });
});

describe("the compile cache a lane hands the pattern suites", () => {
  it("makes the directory the workflow's cache step restores into", async () => {
    // The compiler is pointed at a file, and it cannot write one into a
    // directory that is not there — so a cache that was never restored
    // has to become an empty one rather than a failure.
    const root = await Deno.makeTempDir({ prefix: "compile-cache-" });
    try {
      const opened = await openCapabilities(["compile-cache"], {
        root,
        dryRun: false,
        workDir: root,
      });
      expect(opened.envFor(["compile-cache"]).CF_COMPILE_CACHE_FILE).toBe(
        `${root}/${COMPILE_CACHE_FILE}`,
      );
      expect((await Deno.stat(`${root}/${CACHE_DIR}/compile`)).isDirectory)
        .toBe(true);
      await opened.close();
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  });
});

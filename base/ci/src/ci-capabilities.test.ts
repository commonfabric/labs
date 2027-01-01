import { expect } from "@std/expect";
import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { describe, it } from "@commonfabric/test-support/test";
import {
  type Capability,
  COMMON_CAPABILITIES,
  type ExecOptions,
  exitOf,
  logTail,
  openCapabilities,
  resolveCapabilities,
  run,
  spawn,
  spawnOf,
  takeGithubToken,
} from "./ci-capabilities.ts";
import { clipped } from "./step-summary.ts";

/** The capabilities any repository can register, by name. */
const COMMON: ReadonlyMap<string, Capability> = new Map(
  COMMON_CAPABILITIES.map((capability) => [capability.id, capability]),
);

/** A capability exporting `env`, built on `needs`. */
function stub(
  id: string,
  env: Record<string, string>,
  needs?: readonly string[],
): Capability {
  return {
    id,
    description: `a capability exporting ${Object.keys(env).join(", ")}`,
    ...(needs === undefined ? {} : { needs }),
    open: () => Promise.resolve({ env, close: () => Promise.resolve() }),
  };
}

/**
 * A capability built on `needs` that adds its own name to `closed` as it
 * closes.
 */
function closing(
  id: string,
  closed: string[],
  needs?: readonly string[],
): Capability {
  return {
    ...stub(id, {}, needs),
    open: () =>
      Promise.resolve({
        env: {},
        close: () => {
          closed.push(id);
          return Promise.resolve();
        },
      }),
  };
}

/** A capability that rejects with `message` when it is opened. */
function refusing(id: string, message: string): Capability {
  return {
    id,
    description: "a capability that cannot open",
    open: () => Promise.reject(new Error(message)),
  };
}

/**
 * Stubs where `app` and `cli` are built on `deno`, and `browser` and `jq`
 * on nothing. `app` and `browser` sort ahead of `deno`, so only the needs
 * put `deno` first.
 */
const LAYERED: ReadonlyMap<string, Capability> = new Map([
  ["app", stub("app", {}, ["deno"])],
  ["browser", stub("browser", {})],
  ["cli", stub("cli", {}, ["deno"])],
  ["deno", stub("deno", {})],
  ["jq", stub("jq", {})],
]);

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
    expect(resolveCapabilities(["app"], LAYERED)).toEqual(["deno", "app"]);
  });

  it("opens each capability once however many suites asked for it", () => {
    expect(resolveCapabilities(["app", "cli", "app", "deno"], LAYERED))
      .toEqual(["deno", "app", "cli"]);
  });

  it("comes to the same order whatever order the requests arrived in", () => {
    const one = resolveCapabilities(["browser", "cli", "jq", "app"], LAYERED);
    const other = resolveCapabilities(["app", "jq", "cli", "browser"], LAYERED);
    expect(one).toEqual(other);
  });

  it("refuses a capability nothing declares", () => {
    expect(() => resolveCapabilities(["invented"], COMMON)).toThrow(
      "no such capability",
    );
  });

  it("hands the token to the suites that asked and to no others", async () => {
    const opened = await openCapabilities(["github-api", "jq"], {
      root: Deno.cwd(),
      dryRun: false,
      workDir: "/nonexistent",
      exec: () => Promise.resolve(""),
      githubToken: "a-token",
    }, COMMON);
    // Under both names, because consumers read different ones: `gh`
    // reads `GH_TOKEN`, and GitHub's own tooling reads `GITHUB_TOKEN`.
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
    }, COMMON);
    expect(opened.envFor(["github-api"])).toEqual({});
    await opened.close();
  });

  it("takes the token out of this process under either name", () => {
    // A token under a name this left behind would be inherited by every
    // child of the lane, and a suite that asks GitHub something would
    // pass on it without declaring it, so nothing downstream would report
    // the hole.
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
    const registry = new Map([
      ["cli", closing("cli", closed)],
      // Ordered after `cli` by the alphabetical walk, so `cli` is already
      // open when this one fails.
      ["jq", refusing("jq", "no jq here")],
    ]);
    await expect(
      openCapabilities(["cli", "jq"], {
        root: Deno.cwd(),
        dryRun: true,
        workDir: "/nonexistent",
      }, registry),
    ).rejects.toThrow("no jq here");
    expect(closed).toEqual(["cli"]);
  });

  it("names both failures when an earlier capability fails to close after a later one fails to open", async () => {
    // The failure to open is the answer the caller asked for, and the
    // failure to close is still a failure the caller has to be told about.
    const registry = new Map<string, Capability>([
      ["cli", {
        id: "cli",
        description: "a capability that cannot be closed",
        open: () =>
          Promise.resolve({
            env: {},
            close: () => Promise.reject(new Error("stuck")),
          }),
      }],
      ["jq", refusing("jq", "no jq here")],
    ]);
    const refused = openCapabilities(["cli", "jq"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    await expect(refused).rejects.toThrow(
      "no jq here\ncli failed to close: stuck",
    );
  });

  it("gives a suite the addresses its own server is listening on", async () => {
    // Two capabilities may each export the address their own server is
    // listening on under one name, as a lane holding a server on each of
    // two arms does.
    const registry = new Map([
      ["server", stub("server", { API_URL: "http://default.test" })],
      [
        "server-opposite",
        stub("server-opposite", { API_URL: "http://opposite.test" }),
      ],
    ]);
    const opened = await openCapabilities(
      ["server", "server-opposite"],
      { root: Deno.cwd(), dryRun: true, workDir: "/nonexistent" },
      registry,
    );
    try {
      expect(opened.envFor(["server"]).API_URL).toBe("http://default.test");
      expect(opened.envFor(["server-opposite"]).API_URL)
        .toBe("http://opposite.test");
    } finally {
      await opened.close();
    }
  });

  it("gives a suite every directory the capabilities it needs add to the path", async () => {
    const inherited = Deno.env.get("PATH") ?? "";
    const registry = new Map([
      ["tools", stub("tools", { PATH: `/tools/bin:${inherited}` })],
      ["more", stub("more", { PATH: `/more/bin:${inherited}`, MORE: "1" })],
    ]);
    const opened = await openCapabilities(
      ["tools", "more"],
      { root: Deno.cwd(), dryRun: true, workDir: "/nonexistent" },
      registry,
    );
    try {
      const both = opened.envFor(["tools", "more"]);
      expect(both.MORE).toBe("1");
      const [first, second, ...rest] = both.PATH!.split(":");
      expect([first, second].sort()).toEqual(["/more/bin", "/tools/bin"]);
      // The lane's own path follows, each directory of it once.
      const once = [
        ...new Set(inherited.split(":").filter((one) => one !== "")),
      ];
      expect(rest).toEqual(once);
      expect(opened.envFor(["more"]).PATH).toBe(
        ["/more/bin", ...once].join(":"),
      );
    } finally {
      await opened.close();
    }
  });

  it("puts a capability's own directory first though the lane's path holds it", async () => {
    const inherited = Deno.env.get("PATH") ?? "";
    // The last directory of the lane's path, which only a capability that
    // put it first would move ahead of the rest.
    const onPath = inherited.split(":").at(-1)!;
    const registry = new Map([
      ["tools", stub("tools", { PATH: `/tools/bin:${inherited}` })],
      ["again", stub("again", { PATH: `${onPath}:${inherited}` })],
    ]);
    const opened = await openCapabilities(
      ["tools", "again"],
      { root: Deno.cwd(), dryRun: true, workDir: "/nonexistent" },
      registry,
    );
    try {
      const paths = opened.envFor(["tools", "again"]).PATH!.split(":");
      expect(paths.slice(0, 2).sort()).toEqual(["/tools/bin", onPath].sort());
      expect(paths.filter((one) => one === onPath)).toEqual([onPath]);
    } finally {
      await opened.close();
    }
  });

  it("gives a suite what the capabilities under its own export too", async () => {
    // A suite names one capability, and the batch runs with what
    // everything under that one exports as well.
    const registry = new Map([
      ["deno", stub("deno", { UNDERNEATH: "yes" })],
      ["cli", stub("cli", { NAMED: "yes" }, ["deno"])],
    ]);
    const opened = await openCapabilities(["cli"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    try {
      expect(opened.envFor(["cli"])).toEqual({
        UNDERNEATH: "yes",
        NAMED: "yes",
      });
    } finally {
      await opened.close();
    }
  });

  it("closes what it opened, in the reverse of the opening order", async () => {
    const closed: string[] = [];
    const registry = new Map([
      ["deno", closing("deno", closed)],
      ["jq", closing("jq", closed)],
      ["cli", closing("cli", closed, ["deno"])],
    ]);
    const opened = await openCapabilities(["cli", "jq"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    await opened.close();
    // Opened deno, cli, jq; closed in reverse.
    expect(closed).toEqual(["jq", "cli", "deno"]);
  });

  it("keeps going when one capability cannot be closed", async () => {
    // A capability that throws on the way out must not strand the ones
    // after it: the lane is finishing either way.
    const closed: string[] = [];
    const registry = new Map<string, Capability>([
      ["deno", closing("deno", closed)],
      ["jq", {
        id: "jq",
        // Built on the one above, so that one is still open behind it when
        // this one refuses to close.
        needs: ["deno"],
        description: "a capability that cannot be closed",
        open: () =>
          Promise.resolve({
            env: {},
            close: () => Promise.reject(new Error("stuck")),
          }),
      }],
    ]);
    const opened = await openCapabilities(["jq"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    // The failure still reaches the caller, once the rest are closed.
    await expect(opened.close()).rejects.toThrow("jq failed to close: stuck");
    expect(closed).toEqual(["deno"]);
  });

  it("says which opened capabilities made the coverage under them incomparable, in the order they opened", async () => {
    // A lane writes these beside its coverage, and a figure read from it
    // is kept out of the trend, so one that said nothing must not appear.
    const saying = (id: string, why: string): Capability => ({
      ...stub(id, {}),
      open: () =>
        Promise.resolve({
          env: {},
          incomparable: why,
          close: () => Promise.resolve(),
        }),
    });
    const registry = new Map([
      ["cache", saying("cache", "cold")],
      ["cli", stub("cli", {})],
      ["deno", saying("deno", "stale")],
    ]);
    const opened = await openCapabilities(["deno", "cli", "cache"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    await opened.close();
    expect(opened.incomparable).toEqual([
      { capability: "cache", why: "cold" },
      { capability: "deno", why: "stale" },
    ]);

    const quiet = await openCapabilities(["cli"], {
      root: Deno.cwd(),
      dryRun: true,
      workDir: "/nonexistent",
    }, registry);
    await quiet.close();
    expect(quiet.incomparable).toEqual([]);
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
    }, COMMON);
    await opened.close();

    // The same runner against a repository that is not one.
    const empty = await Deno.makeTempDir({ prefix: "capability-nogit-" });
    await expect(
      openCapabilities(["git-history"], {
        root: empty,
        dryRun: false,
        workDir: empty,
      }, COMMON),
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

describe("spawnOf()", () => {
  const context = { root: "/", dryRun: false, workDir: "/none" };

  it("reports a command and starts it with the context's own starter", () => {
    const reported: string[] = [];
    const started: unknown[] = [];
    const process = {
      stdout: new ReadableStream<Uint8Array>(),
      status: Promise.resolve({ success: true, code: 0, signal: null }),
      kill: () => {},
    };
    const start = spawnOf({
      ...context,
      report: (line) => reported.push(line),
      spawn: (...asked) => {
        started.push(asked);
        return process;
      },
    });
    expect(start("serve", ["--port", "0"], { cwd: "/srv" })).toBe(process);
    expect(started).toEqual([["serve", ["--port", "0"], { cwd: "/srv" }]]);
    expect(reported).toEqual(["ci-lane: starting serve --port 0"]);
  });

  it("starts a process of the machine where the context names no starter", async () => {
    const process = spawnOf(context)("sh", ["-c", "echo started"]);
    expect(await new Response(process.stdout).text()).toBe("started\n");
    expect((await process.status).success).toBe(true);
  });
});

describe("exitOf()", () => {
  it("says which signal killed a process, or the code it exited with", () => {
    expect(exitOf({ success: false, code: 143, signal: "SIGTERM" }))
      .toBe("was killed by SIGTERM");
    expect(exitOf({ success: false, code: 143, signal: null }))
      .toBe("exited with code 143");
  });
});

describe("opening what it can", () => {
  /** Opens `requested` with `jq` refusing, noting what opened and closed. */
  async function withJqRefusing(requested: string[]) {
    const events: string[] = [];
    const opening = (id: string, needs?: string[]): Capability => ({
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
    const registry = new Map([
      ["cli", opening("cli")],
      ["filter", opening("filter", ["jq"])],
      ["jq", refusing("jq", "no jq here")],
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
    const { opened, events, said } = await withJqRefusing([
      "jq",
      "deno",
      "cli",
    ]);
    expect(events).toEqual(["opened cli", "opened deno"]);
    expect(said).toContain("ci-lane: could not open jq: no jq here");
    expect(opened.timings.map(({ capability }) => capability)).toEqual([
      "cli",
      "deno",
    ]);
    expect(said.some((line) => line.includes("opened jq"))).toBe(false);
    await opened.close();
  });

  it("refuses what is built on one that fails, without trying to open it", async () => {
    const { opened, events } = await withJqRefusing(["filter", "cli"]);
    expect(events).toEqual(["opened cli"]);
    expect(opened.refusalsFor(["filter"])).toEqual([
      { capability: "jq", why: "no jq here" },
      {
        capability: "filter",
        why: "it is built on jq, which did not open",
      },
    ]);
    await opened.close();
  });

  it("returns no refusals for what opened, and closes what opened", async () => {
    const { opened, events } = await withJqRefusing(["jq", "cli"]);
    expect(opened.refusalsFor(["cli"])).toEqual([]);
    expect(opened.envFor(["cli"])).toEqual({ cli: "1" });
    await opened.close();
    expect(events).toEqual(["opened cli", "closed cli"]);
  });
});

describe("opening a capability on a machine that answers", () => {
  /**
   * What a capability asked the machine, and what it was given with each
   * command. Each command is given the first answer whose key the command
   * line contains, and fails where the answer starts with `!`.
   */
  function machine(answers: Record<string, string> = {}) {
    const asked: string[] = [];
    const given: Array<ExecOptions | undefined> = [];
    const exec = (
      command: string,
      args: readonly string[],
      options?: ExecOptions,
    ): Promise<string> => {
      const line = [command, ...args].join(" ");
      asked.push(line);
      given.push(options);
      const answer =
        Object.entries(answers).find(([match]) => line.includes(match))?.[1] ??
          "";
      return answer.startsWith("!")
        ? Promise.reject(new Error(answer.slice(1)))
        : Promise.resolve(answer);
    };
    return { asked, given, exec };
  }

  /** Opens the common capability `id` on machine `m`, and closes it. */
  async function open(id: string, m: ReturnType<typeof machine>) {
    const root = await Deno.makeTempDir({ prefix: "capability-" });
    try {
      const opened = await openCapabilities([id], {
        root,
        dryRun: false,
        workDir: root,
        exec: m.exec,
      }, COMMON);
      await opened.close();
    } finally {
      await Deno.remove(root, { recursive: true });
    }
  }

  /**
   * What opening `id` on machine `m` said, with the commands the machine
   * ran interleaved, and each measured time put as `N`.
   */
  async function narrate(id: string, m: ReturnType<typeof machine>) {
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
      }, COMMON);
      await opened.close();
    } catch (error) {
      said.push(`threw ${describeFailure(error)}`);
    } finally {
      await Deno.remove(root, { recursive: true });
    }
    return said;
  }

  /** The bounded `apt-get` every install runs. */
  const APT_GET = "sudo timeout --kill-after=30 300 apt-get";

  /** What `jq` says as it begins to open. */
  const OPENING_JQ = "ci-lane: opening jq: jq, the command-line JSON processor";

  it("says what it is about to open and run before it does", async () => {
    // A command that never finishes leaves only what was said before it
    // in the log, so each line has to come ahead of the work it names.
    const install = `${APT_GET} install -y --no-install-recommends jq`;
    expect(await narrate("jq", machine({ "command -v jq": "!absent" })))
      .toEqual([
        OPENING_JQ,
        "ci-lane: running sh -c command -v jq",
        "ran sh -c command -v jq",
        `ci-lane: running ${APT_GET} update`,
        `ran ${APT_GET} update`,
        `ci-lane: running ${install}`,
        `ran ${install}`,
        "ci-lane: opened jq in Ns",
      ]);
  });

  it("does not say a capability opened when its setup failed", async () => {
    // The last line before a stall is the step that stalled, so a step
    // that did not finish must not be followed by a line saying it did.
    const m = machine({ "command -v jq": "!absent", "update": "!offline" });
    expect(await narrate("jq", m)).toEqual([
      OPENING_JQ,
      "ci-lane: running sh -c command -v jq",
      "ran sh -c command -v jq",
      `ci-lane: running ${APT_GET} update`,
      `ran ${APT_GET} update`,
      "threw could not install jq: `apt-get update` failed or took more " +
      "than 300s, and what it said is in the log above: offline",
    ]);
  });

  it("gives `apt-get` the job's log to write to, and nothing else it runs", async () => {
    const m = machine({ "command -v jq": "!absent" });
    await open("jq", m);
    expect(m.asked[0]).toBe("sh -c command -v jq");
    const showing = m.asked.filter((_, i) => m.given[i]?.inheritOutput);
    expect(showing).toEqual([
      `${APT_GET} update`,
      `${APT_GET} install -y --no-install-recommends jq`,
    ]);
  });

  it("says what a machine lacks of what each runner-preparing capability provides, and nothing where it has it", async () => {
    const missing = (id: string, m: ReturnType<typeof machine>) =>
      COMMON.get(id)?.missing?.({ root: Deno.cwd(), exec: m.exec }, "linux");
    expect(await missing("jq", machine())).toBeUndefined();
    expect(await missing("jq", machine({ "command -v jq": "!absent" })))
      .toBe("jq is not on the path");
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
        "is-shallow": answer === "" ? "true\n" : "false\n",
      });
      for (const capability of COMMON_CAPABILITIES) {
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
    const restricted = machine({ "$(cat /proc/sys/kernel": "!restricted" });
    await open("browser", restricted);
    expect(restricted.asked.some((line) => line.includes("sudo tee")))
      .toBe(true);

    const unrestricted = machine();
    await open("browser", unrestricted);
    expect(unrestricted.asked.some((line) => line.includes("sudo tee")))
      .toBe(false);
  });
});

describe("a registry that cannot be opened in any order", () => {
  it("refuses a capability built on itself", () => {
    // A cycle has no order to open in, and the walk would otherwise
    // recur until the stack ran out rather than saying what is wrong.
    const registry = new Map([
      ["jq", stub("jq", {}, ["cli"])],
      ["cli", stub("cli", {}, ["jq"])],
    ]);
    expect(() => resolveCapabilities(["jq"], registry)).toThrow(
      "built on itself",
    );
  });
});

describe("logTail()", () => {
  it("clips a line of the log too long for a job's log", async () => {
    const long = "x".repeat(1024 * 1024);
    const tail = await logTail("log", () => Promise.resolve(`a\n${long}\n`));
    const lines = tail.split("\n");
    expect(lines.slice(0, 2)).toEqual(["  last 2 of 2 line(s)", "a"]);
    expect(lines[2]).toBe(clipped(long));
    expect(lines[2]!.length).toBeLessThan(1100);
  });
});

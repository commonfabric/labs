import { expect } from "@std/expect";
import { join } from "@std/path";

import type { HarnessTranscriptMessage } from "@commonfabric/cf-harness/contracts/transcript";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import {
  answerReply,
  scriptedJob,
  toolReply,
} from "../fixtures/scripted-job.ts";
import { browserChild, delegatedBrowse } from "./fixtures/delegated-browse.ts";
import type { HarnessJobResult } from "../../src/harness-job.ts";
import { startLocalJobs } from "../../src/local-jobs/service.ts";

/** A profile file with one read-only profile. */
const PROFILES = {
  read: {
    tools: ["loom_search"],
    maxModelTurns: 4,
    taskRole: "direct-command",
    retry: "never",
  },
};

describe("startLocalJobs()", () => {
  let dir: string;

  beforeEach(async () => {
    dir = await Deno.makeTempDir({ prefix: "local-jobs-service-" });
    await Deno.writeTextFile(
      join(dir, "profiles.json"),
      JSON.stringify(PROFILES),
    );
  });

  afterEach(async () => {
    await Deno.remove(dir, { recursive: true });
  });

  /** Helper for tests, which starts the service with jobs that complete. */
  const start = (storePath?: string) => {
    const reported: string[] = [];
    const service = startLocalJobs(
      {
        socketPath: join(dir, "jobs.sock"),
        profilesPath: join(dir, "profiles.json"),
        ...(storePath !== undefined ? { storePath } : {}),
        maxConcurrent: 1,
        workRoot: join(dir, "runs"),
      },
      (message) => reported.push(message),
      {
        runJob: (): Promise<HarnessJobResult> =>
          Promise.resolve({
            outcome: "completed",
            structuredResult: { answer: "yes" },
            handleTable: {} as never,
          }),
      },
    );
    return { service, reported };
  };

  /** Helper for tests, which calls the socket with the token beside it. */
  const call = async (path: string, init: RequestInit = {}) => {
    const token = await Deno.readTextFile(join(dir, "jobs.sock.token"));
    const client = Deno.createHttpClient({
      proxy: { transport: "unix", path: join(dir, "jobs.sock") },
    } as never);
    try {
      const response = await fetch(`http://runner${path}`, {
        ...init,
        headers: { authorization: `Bearer ${token}` },
        client,
      } as never);
      return { status: response.status, body: await response.json() };
    } finally {
      client.close();
    }
  };

  it("continues a real harness job through the API and delivers a steer in the shared workspace", async () => {
    const entered = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    const script = scriptedJob(async (_request, index) => {
      if (index === 0) {
        return toolReply("write_file", {
          path: "/workspace/conversation.txt",
          content: "remembered file",
        });
      }
      if (index === 1) return answerReply("first");
      if (index === 2) {
        entered.resolve();
        await release.promise;
        return toolReply("read_file", { path: "/workspace/conversation.txt" });
      }
      if (index === 4) {
        return toolReply("read_file", { path: "/workspace/conversation.txt" });
      }
      return answerReply("follow-up with steer");
    });
    await Deno.writeTextFile(
      join(dir, "profiles.json"),
      JSON.stringify({
        read: { ...PROFILES.read, tools: ["write_file", "read_file"] },
      }),
    );
    const running = await startLocalJobs(
      {
        socketPath: join(dir, "jobs.sock"),
        profilesPath: join(dir, "profiles.json"),
        maxConcurrent: 2,
        workRoot: join(dir, "runs"),
        model: "scripted",
      },
      () => {},
      { harnessDeps: script.deps },
    );
    const post = (path: string, body: unknown) =>
      call(path, { method: "POST", body: JSON.stringify(body) });
    const finished = async (id: string) => {
      const token = await Deno.readTextFile(join(dir, "jobs.sock.token"));
      const client = Deno.createHttpClient(
        { proxy: { transport: "unix", path: join(dir, "jobs.sock") } } as never,
      );
      try {
        const response = await fetch(
          `http://runner/jobs/${id}/events`,
          { headers: { authorization: `Bearer ${token}` }, client } as never,
        );
        expect(await response.text()).toContain('"state":"completed"');
        return (await call(`/jobs/${id}`)).body.job;
      } finally {
        client.close();
      }
    };
    try {
      const initial = await post("/jobs", {
        caller: "test",
        profile: "read",
        idempotencyKey: "first",
        task: "Write a file",
        resultSchema: {
          type: "object",
          properties: { answer: { type: "string" } },
          required: ["answer"],
        },
      });
      expect(initial.status).toBe(201);
      const first = await finished(initial.body.job.id);
      const follow = await post(`/jobs/${first.id}/messages`, {
        caller: "test",
        idempotencyKey: "follow",
        message: "Read that file",
        instructions: "New framing",
      });
      expect(follow.status).toBe(201);
      expect(follow.body.message.delivery).toBe("follow-up");
      const done = finished(follow.body.job.id);
      await Promise.race([
        entered.promise,
        done.then(() => {
          throw new Error("Follow-up ended before its first model request");
        }),
      ]);
      const steer = await post(`/jobs/${first.id}/messages`, {
        caller: "test",
        idempotencyKey: "steer",
        message: "Use this steer",
      });
      expect(steer.status).toBe(201);
      release.resolve();
      const next = await done;
      expect(next).toMatchObject({
        continues: first.id,
        openedBy: { key: "follow", delivery: "follow-up" },
        result: { answer: "follow-up with steer" },
      });
      expect(next.messages).toContainEqual(
        expect.objectContaining({
          key: "steer",
          delivery: "delivered",
          turn: 2,
        }),
      );
      expect(script.workspaces).toEqual([
        join(dir, "runs", first.id, "workspace"),
        join(dir, "runs", first.id, "workspace"),
      ]);
      expect(script.requests[3].transcript).toContainEqual({
        role: "user",
        content: "Use this steer",
      });
      expect(
        script.requests[3].transcript.filter((m) =>
          m.role === "tool" && m.toolName === "read_file"
        ).at(-1)?.content,
      ).toContain("remembered file");
      expect(
        script.requests[2].transcript.find((m) => m.role === "system")?.content,
      ).toContain("New framing");
      expect(
        await Deno.readTextFile(join(script.workspaces[0], "conversation.txt")),
      ).toBe("remembered file");
      expect(next.report.runRef).toContain(join(next.id, "artifacts"));
      const third = await post(`/jobs/${first.id}/messages`, {
        caller: "test",
        idempotencyKey: "third",
        message: "Read that file again",
      });
      expect(third.status).toBe(201);
      expect((await finished(third.body.job.id)).continues).toBe(next.id);
      expect(script.workspaces[2]).toBe(script.workspaces[0]);
      expect(
        script.requests[5].transcript.filter((m) =>
          m.role === "tool" && m.toolName === "read_file"
        ).at(-1)?.content,
      ).toContain("remembered file");
    } finally {
      release.resolve();
      await running.stop();
    }
  });

  it("serves the API on a private socket with a private token and store", async () => {
    const { service, reported } = start();
    const running = await service;
    try {
      for (
        const name of [
          "jobs.sock",
          "jobs.sock.token",
          "jobs.sqlite",
          "jobs.sqlite-wal",
          "jobs.sqlite-shm",
        ]
      ) {
        expect((await Deno.stat(join(dir, name))).mode! & 0o777).toBe(0o600);
      }
      expect((await call("/health")).body).toMatchObject({
        ok: true,
        lanes: { local: true, fabric: false },
      });
      const health = (await call("/health")).body;
      expect(health.readiness.local).toMatchObject({
        state: "up",
        reason: null,
      });
      expect(health.readiness.fabric).toMatchObject({ state: "starting" });
      expect(health.profileFile).toBe(join(dir, "profiles.json"));
      expect(health.storePath).toBe(join(dir, "jobs.sqlite"));
      expect(health.labsCommit).toBeNull();
      expect(health.routes).toContainEqual({
        method: "GET",
        path: "/jobs/:id/browser/stream",
      });
      expect(health.routes).toContainEqual({
        method: "POST",
        path: "/jobs/:id/browser/result",
      });
      expect(health.routes).toContainEqual({
        method: "POST",
        path: "/jobs/:id/browser/detach",
      });
      expect(health.routes).toContainEqual({
        method: "POST",
        path: "/wants/:id/changed",
      });
      expect(health.routes).toContainEqual({
        method: "POST",
        path: "/wants/delivered",
      });
      const again = (await call("/health")).body;
      expect(again.readiness).toEqual(health.readiness);
      running.setFabricLane(true);
      expect((await call("/health")).body.lanes.fabric).toBe(true);
      running.setFabricReadiness({ state: "refused", reason: "No queue" });
      const refused = (await call("/health")).body;
      expect(refused.lanes.fabric).toBe(false);
      expect(refused.readiness.fabric).toMatchObject({
        state: "refused",
        reason: "No queue",
      });
      running.setFabricReadiness({
        state: "down",
        reason: "Queue scan failed",
      });
      expect((await call("/health")).body.readiness.fabric.state).toBe("down");
      running.setFabricLane(false);
      expect((await call("/health")).body.readiness.fabric.reason).toBe(
        "The Fabric lane stopped",
      );
      expect(reported.join("\n")).toContain(
        "serving local jobs on " + join(dir, "jobs.sock"),
      );
    } finally {
      await running.stop();
    }
  });

  it("runs an enqueued job to its end", async () => {
    const running = await start().service;
    try {
      const { status, body } = await call("/jobs", {
        method: "POST",
        body: JSON.stringify({
          caller: "test",
          profile: "read",
          idempotencyKey: "k",
          task: "Is it raining?",
          resultSchema: { type: "object" },
        }),
      });
      expect(status).toBe(201);
      const events = await (async () => {
        const token = await Deno.readTextFile(join(dir, "jobs.sock.token"));
        const client = Deno.createHttpClient({
          proxy: { transport: "unix", path: join(dir, "jobs.sock") },
        } as never);
        try {
          const response = await fetch(
            `http://runner/jobs/${body.job.id}/events`,
            { headers: { authorization: `Bearer ${token}` }, client } as never,
          );
          return await response.text();
        } finally {
          client.close();
        }
      })();
      expect(events).toContain('"state":"completed"');
      expect((await call(`/jobs/${body.job.id}`)).body.job.result).toEqual({
        answer: "yes",
      });
    } finally {
      await running.stop();
    }
  });

  it("removes the socket and token when it stops, and replaces a socket file left behind", async () => {
    const listener = Deno.listen({
      transport: "unix",
      path: join(dir, "old.sock"),
    });
    await Deno.rename(join(dir, "old.sock"), join(dir, "jobs.sock"));
    listener.close();
    const running = await start(join(dir, "store.sqlite")).service;
    await running.stop();

    for (const name of ["jobs.sock", "jobs.sock.token"]) {
      await expect(Deno.stat(join(dir, name))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    }
    expect((await Deno.stat(join(dir, "store.sqlite"))).isFile).toBe(true);
  });

  it("refuses a second service without replacing the first token or listener", async () => {
    const first = await start().service;
    let second: Awaited<ReturnType<typeof startLocalJobs>> | undefined;
    try {
      const token = await Deno.readTextFile(first.tokenPath);
      await expect((async () => {
        second = await start().service;
      })()).rejects.toThrow();
      expect(await Deno.readTextFile(first.tokenPath)).toBe(token);
      expect((await call("/health")).status).toBe(200);
    } finally {
      await second?.stop();
      await first.stop();
    }
  });

  it("rolls back a startup failure and releases ownership for another start", async () => {
    await expect(startLocalJobs({
      socketPath: join(dir, "jobs.sock"),
      profilesPath: join(dir, "profiles.json"),
      maxConcurrent: 1,
      workRoot: join(dir, "runs"),
    }, () => {
      throw new Error("report failed");
    })).rejects.toThrow("report failed");
    for (const name of ["jobs.sock", "jobs.sock.token"]) {
      await expect(Deno.stat(join(dir, name))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    }
    const next = await start().service;
    await next.stop();
  });

  it("starts when a socket file left behind is gone before it can be probed", async () => {
    const socketPath = join(dir, "jobs.sock");
    const listener = Deno.listen({
      transport: "unix",
      path: join(dir, "old.sock"),
    });
    await Deno.rename(join(dir, "old.sock"), socketPath);
    listener.close();
    const probed: string[] = [];

    const running = await startLocalJobs(
      {
        socketPath,
        profilesPath: join(dir, "profiles.json"),
        maxConcurrent: 1,
        workRoot: join(dir, "runs"),
      },
      () => {},
      {
        connect: async (options) => {
          probed.push(options.path);
          await Deno.remove(options.path);
          return await Deno.connect(options);
        },
      },
    );
    try {
      expect(probed).toEqual([socketPath]);
      expect((await Deno.lstat(socketPath)).isSocket).toBe(true);
      expect((await call("/health")).status).toBe(200);
    } finally {
      await running.stop();
    }
  });

  it("admits only one concurrent starter reclaiming a stale socket", async () => {
    const listener = Deno.listen({
      transport: "unix",
      path: join(dir, "old.sock"),
    });
    await Deno.rename(join(dir, "old.sock"), join(dir, "jobs.sock"));
    listener.close();
    const results = await Promise.allSettled([
      start().service,
      start().service,
    ]);
    try {
      expect(results.filter((result) => result.status === "fulfilled"))
        .toHaveLength(1);
      expect(results.filter((result) => result.status === "rejected"))
        .toHaveLength(1);
      expect((await call("/health")).status).toBe(200);
    } finally {
      for (const result of results) {
        if (result.status === "fulfilled") await result.value.stop();
      }
    }
  });

  it("refuses a different socket sharing an active store", async () => {
    const first = await start().service;
    let second: Awaited<ReturnType<typeof startLocalJobs>> | undefined;
    try {
      await expect((async () => {
        second = await startLocalJobs({
          socketPath: join(dir, "other.sock"),
          storePath: join(dir, "jobs.sqlite"),
          profilesPath: join(dir, "profiles.json"),
          maxConcurrent: 1,
          workRoot: join(dir, "runs"),
        }, () => {});
      })()).rejects.toThrow("already owned");
      expect((await call("/health")).status).toBe(200);
    } finally {
      await second?.stop();
      await first.stop();
    }
  });

  it("refuses requests before initialization and rolls back a socket chmod failure", async () => {
    const entered = Promise.withResolvers<void>();
    const finish = Promise.withResolvers<void>();
    const startup = startLocalJobs(
      {
        socketPath: join(dir, "jobs.sock"),
        profilesPath: join(dir, "profiles.json"),
        maxConcurrent: 1,
        workRoot: join(dir, "runs"),
      },
      () => {},
      {
        chmod: async () => {
          entered.resolve();
          await finish.promise;
          throw new Error("chmod failed");
        },
      },
    );
    const rejected = expect(startup).rejects.toThrow("chmod failed");
    await entered.promise;
    try {
      const starting = await call("/health");
      expect(starting.status).toBe(503);
      expect(starting.body.lanes.local).toBe(false);
      expect(starting.body.readiness.local.state).toBe("starting");
      expect(
        (await call("/jobs", {
          method: "POST",
          body: JSON.stringify({
            caller: "test",
            profile: "read",
            idempotencyKey: "early",
            task: "t",
            resultSchema: true,
          }),
        })).status,
      ).toBe(503);
      // What the command host says of a want is taken while the runner starts.
      expect(
        (await call("/wants/want_1/changed", {
          method: "POST",
          body: JSON.stringify({
            person: "did:key:zPerson",
            live: false,
            grant: null,
          }),
        })).status,
      ).toBe(200);
      expect(
        (await call("/wants/delivered", { method: "POST", body: "{}" })).status,
      ).toBe(200);
    } finally {
      finish.resolve();
      await rejected;
    }
    for (const name of ["jobs.sock", "jobs.sock.token"]) {
      await expect(Deno.stat(join(dir, name))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    }
    const next = await start().service;
    await next.stop();
  });

  it("replaces a token a stopped runner left behind with a whole new one, leaving no other file of its writing", async () => {
    const tokenPath = join(dir, "jobs.sock.token");
    await Deno.writeTextFile(tokenPath, "stale");

    const service = await start().service;
    try {
      const token = await Deno.readTextFile(tokenPath);
      const names = [];
      for await (const { name } of Deno.readDir(dir)) names.push(name);

      expect(token).not.toBe("stale");
      expect(token.length).toBeGreaterThan(0);
      expect(names.filter((name) => name.startsWith("jobs.sock.token")))
        .toEqual(["jobs.sock.token"]);
    } finally {
      await service.stop();
    }
  });

  for (const kind of ["directory", "dangling symlink"] as const) {
    it(`preserves a pre-existing token ${kind} when token writing fails`, async () => {
      const tokenPath = join(dir, "jobs.sock.token");
      const target = join(dir, "missing", "token");
      if (kind === "directory") await Deno.mkdir(tokenPath);
      else await Deno.symlink(target, tokenPath);
      await expect(start().service).rejects.toThrow();
      const stat = await Deno.lstat(tokenPath);
      if (kind === "directory") expect(stat.isDirectory).toBe(true);
      else {
        expect(stat.isSymlink).toBe(true);
        expect(await Deno.readLink(tokenPath)).toBe(target);
      }
      await Deno.remove(tokenPath);
      const next = await start().service;
      await next.stop();
    });
  }

  it("refuses a socket a listener still answers on, leaving the listener serving", async () => {
    const listener = Deno.listen({
      transport: "unix",
      path: join(dir, "jobs.sock"),
    });
    try {
      await expect(start().service).rejects.toThrow(
        `A listener already owns the local jobs socket: ${
          join(dir, "jobs.sock")
        }`,
      );
      const client = await Deno.connect({
        transport: "unix",
        path: join(dir, "jobs.sock"),
      });
      client.close();
      await expect(Deno.stat(join(dir, "jobs.sock.token"))).rejects.toThrow(
        Deno.errors.NotFound,
      );
    } finally {
      listener.close();
    }
  });

  it("refuses a socket left behind that it may not connect to, leaving it in place", async () => {
    // A socket path longer than a socket address holds can be renamed to but
    // not connected to, whatever the caller's privileges. The refusal comes
    // before the store is created.

    const deep = join(dir, "d".repeat(120));
    await Deno.mkdir(deep);
    const socketPath = join(deep, "jobs.sock");
    const listener = Deno.listen({
      transport: "unix",
      path: join(dir, "old.sock"),
    });
    await Deno.rename(join(dir, "old.sock"), socketPath);
    listener.close();

    await expect(startLocalJobs(
      {
        socketPath,
        profilesPath: join(dir, "profiles.json"),
        maxConcurrent: 1,
        workRoot: join(dir, "runs"),
      },
      () => {},
    )).rejects.toThrow();
    expect((await Deno.lstat(socketPath)).isSocket).toBe(true);
    await expect(Deno.stat(join(deep, "jobs.sqlite"))).rejects.toThrow(
      Deno.errors.NotFound,
    );
  });

  it("finishes stopping when a step fails, then throws every failure together", async () => {
    // A non-empty directory where the token was cannot be removed.
    const running = await start().service;
    await Deno.remove(running.tokenPath);
    await Deno.mkdir(join(running.tokenPath, "inside"), { recursive: true });

    const error = await running.stop().then(
      () => undefined,
      (thrown: unknown) => thrown,
    );

    expect(error).toBeInstanceOf(AggregateError);
    expect(error).toMatchObject({
      message: "Local jobs cleanup failed",
      errors: [expect.anything()],
    });
    await expect(Deno.stat(join(dir, "jobs.sock"))).rejects.toThrow(
      Deno.errors.NotFound,
    );
    await Deno.remove(running.tokenPath, { recursive: true });
    const next = await start().service;
    await next.stop();
  });

  it("throws a startup failure rather than the failure of rolling it back", async () => {
    const tokenPath = join(dir, "jobs.sock.token");
    const startup = startLocalJobs(
      {
        socketPath: join(dir, "jobs.sock"),
        profilesPath: join(dir, "profiles.json"),
        maxConcurrent: 1,
        workRoot: join(dir, "runs"),
      },
      () => {},
      {
        chmod: async () => {
          await Deno.remove(tokenPath);
          await Deno.mkdir(join(tokenPath, "inside"), { recursive: true });
          throw new Error("chmod failed");
        },
      },
    );

    await expect(startup).rejects.toThrow("chmod failed");
    await expect(Deno.stat(join(dir, "jobs.sock"))).rejects.toThrow(
      Deno.errors.NotFound,
    );
    expect((await Deno.stat(tokenPath)).isDirectory).toBe(true);
  });

  it("throws when something other than a socket file stands at the socket path", async () => {
    await Deno.mkdir(join(dir, "jobs.sock", "inside"), { recursive: true });

    await expect(start().service).rejects.toThrow(
      `The local jobs socket path is occupied: ${join(dir, "jobs.sock")}`,
    );
  });

  it("throws when the profile file cannot be read", async () => {
    await Deno.writeTextFile(join(dir, "profiles.json"), "{");

    await expect(start().service).rejects.toThrow();
  });
  for (
    const [browserHost, sessions] of [
      [{}, false],
      [{ sessions: true }, true],
    ] as const
  ) {
    it(
      `${
        sessions ? "lets" : "does not let"
      } a job browse in sessions when its host ${
        sessions ? "keeps them" : "says nothing of them"
      }, and reads its consent only then`,
      async () => {
        await Deno.writeTextFile(
          join(dir, "browse.json"),
          JSON.stringify({ browse: { ...PROFILES.read, browserHost: true } }),
        );
        const ran = Promise.withResolvers<readonly string[]>();
        const running = await startLocalJobs(
          {
            socketPath: join(dir, "jobs.sock"),
            profilesPath: join(dir, "browse.json"),
            maxConcurrent: 1,
            workRoot: join(dir, "runs"),
          },
          () => {},
          {
            runJob: (spec): Promise<HarnessJobResult> => {
              ran.resolve(spec.tools);
              return Promise.resolve({ outcome: "cancelled" });
            },
          },
        );
        const client = Deno.createHttpClient({
          proxy: { transport: "unix", path: join(dir, "jobs.sock") },
        } as never);
        try {
          const token = await Deno.readTextFile(join(dir, "jobs.sock.token"));
          const post = async (path: string, body: Record<string, unknown>) =>
            await fetch(`http://runner${path}`, {
              method: "POST",
              headers: { authorization: `Bearer ${token}` },
              body: JSON.stringify({ caller: "test", ...body }),
              client,
            } as never);
          const { job } = await (await post("/jobs", {
            profile: "browse",
            idempotencyKey: "browse-1",
            task: "Find the opening hours online.",
            context: { directCommand: { person: "did:key:zPerson" } },
            browserHost,
          })).json();
          const malformed = await post(`/jobs/${job.id}/messages`, {
            idempotencyKey: "message-1",
            message: "And tomorrow?",
            context: { directCommand: "anything" },
          });
          await malformed.body?.cancel();

          // A context that nobody reads is not malformed.
          expect(malformed.status === 400).toBe(sessions);

          expect((await ran.promise).includes("start_browsing")).toBe(
            sessions,
          );
          expect((await ran.promise).includes("delegate_task")).toBe(!sessions);
        } finally {
          client.close();
          await running.stop();
        }
      },
    );
  }

  it("hosts a job's browser end to end: a client on the socket answers each operation, acknowledges a withdrawal, and is told the job closed", async () => {
    await Deno.writeTextFile(
      join(dir, "browse.json"),
      JSON.stringify({
        browse: { ...PROFILES.read, browserHost: true },
      }),
    );
    /** What the client saw and did, in order. */
    const log: string[] = [];
    let clickAnswer: unknown;
    let clickDelivered = () => {};
    const delivered = new Promise<void>((resolve) => clickDelivered = resolve);
    const running = await startLocalJobs(
      {
        socketPath: join(dir, "jobs.sock"),
        profilesPath: join(dir, "browse.json"),
        maxConcurrent: 1,
        workRoot: join(dir, "runs"),
      },
      () => {},
      {
        // The job's run, scripted: it browses through the host it was
        // handed, under the tools and profiles the lane gave it.
        runJob: async (spec, options): Promise<HarnessJobResult> => {
          const host = options.browserHost!;

          log.push(`run ${spec.tools.join(",")} ${spec.subagentProfiles}`);
          await options.onEvent?.(delegatedBrowse()[0]);
          const transcript: HarnessTranscriptMessage[] = [];
          const step = async (action: string) => {
            const message: HarnessTranscriptMessage = {
              role: "assistant",
              content: "",
              toolCalls: [{
                id: action,
                type: "function",
                function: {
                  name: "browser",
                  arguments: JSON.stringify({ action }),
                },
              }],
            };
            transcript.push(message);
            await options.onEvent?.({
              message,
              transcript: [...transcript],
              subagent: browserChild,
            });
          };
          await step("open");
          const opened = await host.perform({
            operation: {
              action: "open",
              url: "https://example.com",
            },
          }, options.signal);
          await step("snapshot");
          const snapshot = await host.perform({
            operation: {
              action: "snapshot",
              interactive: true,
            },
          }, options.signal);
          const abort = new AbortController();
          await step("click");
          const click = host.perform(
            { operation: { action: "click", ref: "@e1" } },
            abort.signal,
          ).catch((error) => `rejected: ${error.message}`);
          await delivered;
          abort.abort(new Error("the run moved on"));
          // The withdrawn call rejects at once; the host's answer to it is
          // the acknowledgment the next operation waits on.
          clickAnswer = await click;
          await step("get");
          const title = await host.perform(
            { operation: { action: "get", kind: "title" } },
            options.signal,
          );
          return {
            outcome: "completed",
            structuredResult: { opened, snapshot, title },
            handleTable: {} as never,
          };
        },
      },
    );
    const token = await Deno.readTextFile(join(dir, "jobs.sock.token"));
    const client = Deno.createHttpClient({
      proxy: { transport: "unix", path: join(dir, "jobs.sock") },
    } as never);
    const request = (path: string, init: RequestInit = {}) =>
      fetch(`http://runner${path}`, {
        ...init,
        headers: { authorization: `Bearer ${token}` },
        client,
      } as never);
    let cancelStream = async () => {};
    try {
      const enqueued = await (await request("/jobs", {
        method: "POST",
        body: JSON.stringify({
          caller: "test",
          profile: "browse",
          idempotencyKey: "browse-1",
          task: "Find the opening hours.",
          resultSchema: { type: "object" },
          browserHost: {},
        }),
      })).json();
      const id = enqueued.job.id;
      const answer = async (operationId: string, result: unknown) => {
        const response = await request(`/jobs/${id}/browser/result`, {
          method: "POST",
          body: JSON.stringify({ id: operationId, result }),
        });
        log.push(`posted ${operationId} ${response.status}`);
      };
      const page = { url: "https://example.com/", title: "Example" };

      // The fake host: reads the stream and answers as the Weaver would.
      const stream = await request(`/jobs/${id}/browser/stream`);
      const lines = stream.body!.pipeThrough(new TextDecoderStream())
        .getReader();
      cancelStream = () => lines.cancel();
      let buffer = "";
      read: for (;;) {
        const { value, done } = await lines.read();
        if (done) break;
        buffer += value;
        let end: number;
        while ((end = buffer.indexOf("\n\n")) >= 0) {
          const frame = buffer.slice(0, end);
          buffer = buffer.slice(end + 2);
          const event = /^event: (.*)$/m.exec(frame)?.[1];
          if (event === undefined) continue;
          const data = JSON.parse(/^data: (.*)$/m.exec(frame)![1]);
          log.push(
            `${event}${data.id !== undefined ? ` ${data.id}` : ""}${
              data.operation !== undefined ? ` ${data.operation.action}` : ""
            }`,
          );
          if (event === "close") break read;
          if (event === "request") {
            const snapshot = await (await request(`/jobs/${id}`)).json();
            expect(snapshot.job.step).toMatchObject({
              tool: "browser",
              action: data.operation.action,
              child: {
                profile: "browser",
                childRunId: browserChild.childRunId,
                depth: 1,
              },
            });
          }
          if (event === "withdraw") {
            await answer(data.id, { status: "failed", message: "withdrawn" });
          } else if (data.operation.action === "click") {
            clickDelivered();
          } else {
            await answer(data.id, {
              status: "ok",
              page,
              ...(data.operation.action === "snapshot"
                ? { text: '- heading "Hours" [ref=e1]' }
                : {}),
            });
          }
        }
      }

      expect(log).toEqual([
        "run loom_search,delegate_task browser",
        "request 1 open",
        "posted 1 200",
        "request 2 snapshot",
        "posted 2 200",
        "request 3 click",
        "withdraw 3",
        "posted 3 200",
        "request 4 get",
        "posted 4 200",
        "close",
      ]);
      expect(clickAnswer).toBe("rejected: the run moved on");
      const events = await (await request(`/jobs/${id}/events`)).text();
      expect(events).toContain('"state":"completed"');
      const steps = events.split("\n").filter((line) =>
        line.startsWith("data: ")
      ).map((line) => JSON.parse(line.slice(6))).filter((event) =>
        typeof event.tool === "string"
      );
      expect(steps.map((event) => event.action)).toEqual([
        undefined,
        "open",
        "snapshot",
        "click",
        "get",
      ]);
      const { job } = await (await request(`/jobs/${id}`)).json();
      expect(job.result).toEqual({
        opened: { status: "ok", page },
        snapshot: { status: "ok", page, text: '- heading "Hours" [ref=e1]' },
        title: { status: "ok", page },
      });
      expect(job.browser).toMatchObject({ state: "closed", outstanding: 0 });
    } finally {
      clickDelivered();
      await cancelStream();
      client.close();
      await running.stop();
    }
  });
});

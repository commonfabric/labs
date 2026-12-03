import { expect } from "@std/expect";
import { basename, join } from "@std/path";

import { readHarnessRunArtifacts } from "@commonfabric/cf-harness/artifacts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import type { HarnessJobOptions, HarnessJobSpec } from "../src/harness-job.ts";
import { canContinueBrowsingRun, runHarnessJob } from "../src/harness-job.ts";
import { LOCAL_JOB_BROWSING_TOOLS } from "../src/local-jobs/lane.ts";
import {
  answerReply,
  scriptedJob,
  toolReply,
} from "./fixtures/scripted-job.ts";

/** A run's recorded state. */
type HarnessRunState = Awaited<
  ReturnType<typeof readHarnessRunArtifacts>
>["runState"];

const spec: HarnessJobSpec = {
  task: "First task",
  taskRole: "direct-command",
  instructions: "Original instructions",
  resultSchema: {
    type: "object",
    properties: { answer: { type: "string" } },
    required: ["answer"],
  },
  tools: ["write_file", "read_file"],
  model: "scripted",
  maxModelTurns: 4,
};

describe("harness-job continuation", () => {
  let root: string;
  beforeEach(async () => {
    root = await Deno.makeTempDir();
  });
  afterEach(async () => {
    await Deno.remove(root, { recursive: true });
  });

  const run = (
    jobSpec: HarnessJobSpec,
    script: ReturnType<typeof scriptedJob>,
    id = "first",
    options: Partial<HarnessJobOptions> = {},
  ) =>
    runHarnessJob(jobSpec, {
      runRoot: join(root, id),
      signal: new AbortController().signal,
      harnessDeps: script.deps,
      ...options,
    });

  it("delivers a turn 2 steer after the tool result and returns the later submission", async () => {
    const script = scriptedJob((_request, index) =>
      answerReply(index === 0 ? "first" : "later")
    );
    let taken = false;
    const result = await run(spec, script, "first", {
      takeMessages: (turn) => {
        if (turn !== 2 || taken) return [];
        taken = true;
        return ["Use the later answer"];
      },
    });
    expect(result).toMatchObject({
      outcome: "completed",
      structuredResult: { answer: "later" },
    });
    const history = script.requests[1].transcript;
    const steer = history.findIndex((m) =>
      m.role === "user" && m.content === "Use the later answer"
    );
    expect(history[steer - 1]).toMatchObject({
      role: "tool",
      toolName: "submit_result",
    });
    const artifacts = await readHarnessRunArtifacts(result.report!.runRef!);
    expect(artifacts.transcript).toContainEqual({
      role: "user",
      content: "Use the later answer",
    });
  });

  for (const instructions of [undefined, ""]) {
    it(`${instructions === undefined ? "inherits predecessor instructions when omitted" : "clears predecessor instructions when explicitly empty"} in a follow-up spec`, async () => {
      const first = await run(spec, scriptedJob(() => answerReply("first")));
      expect(first.outcome).toBe("completed");
      const script = scriptedJob(() => answerReply("next"));
      const next = await run(
        {
          ...spec,
          task: "Follow-up task",
          instructions,
          continueFrom: { runRoot: first.report!.runRef! },
        },
        script,
        "second",
      );
      expect(next.outcome).toBe("completed");
      const system = script.requests[0].transcript.find((m) =>
        m.role === "system"
      )!.content;
      expect(system.includes(spec.instructions!)).toBe(
        instructions === undefined,
      );
      const recorded = await readHarnessRunArtifacts(next.report!.runRef!);
      expect(recorded.runState.systemPromptInputs?.systemPrompt).toBe(
        instructions ?? spec.instructions,
      );
    });
  }

  it("continues a file-delivered opening task with an inline follow-up", async () => {
    const workspace = join(root, "conversation");
    const job = { ...spec, taskDelivery: "file" as const };
    const first = await run(
      job,
      scriptedJob(() => answerReply("first")),
      "first",
      { workspace },
    );
    expect(first.outcome).toBe("completed");
    const script = scriptedJob(() => answerReply("next"));

    const next = await run(
      {
        ...job,
        task: "Use the previous edits",
        continueFrom: { runRoot: first.report!.runRef! },
      },
      script,
      "second",
      { workspace },
    );

    expect(next.outcome).toBe("completed");
    expect(await Deno.readTextFile(join(workspace, ".job-task"))).toBe(
      spec.task,
    );
    expect(script.requests[0].transcript).toEqual(expect.arrayContaining([
      expect.objectContaining({
        role: "user",
        content: "Use the previous edits",
      }),
    ]));
  });

  for (const replace of [false, true]) {
    it(`continues history with its own result file and ${replace ? "replaced" : "inherited"} instructions`, async () => {
      const firstScript = scriptedJob(() => answerReply("first"));
      const first = await run(spec, firstScript);
      expect(first.outcome).toBe("completed");
      const prior = await readHarnessRunArtifacts(first.report!.runRef!);
      const priorPath = prior.runState.structuredResult!.path;
      const before = await Deno.readTextFile(priorPath);
      const script = scriptedJob(() => answerReply("next"));
      const next = await run(
        {
          ...spec,
          task: "Follow-up task",
          instructions: replace
            ? "Replacement instructions"
            : spec.instructions,
          continueFrom: { runRoot: first.report!.runRef! },
          taskTags: ["find"],
          taskDomains: [],
        },
        script,
        "second",
      );
      expect(next).toMatchObject({
        outcome: "completed",
        structuredResult: { answer: "next" },
      });
      const history = script.requests[0].transcript;
      expect(
        history.filter((m) => m.role === "user" && !m.turnLocal).map((m) =>
          m.content
        ),
      )
        .toEqual(expect.arrayContaining(["First task", "Follow-up task"]));
      const firstTask = history.findIndex((m) =>
        m.role === "user" && m.content === "First task"
      );
      const nextTask = history.findIndex((m) =>
        m.role === "user" && m.content === "Follow-up task"
      );
      expect(firstTask).toBeLessThan(nextTask);
      expect(history).toContainEqual(
        expect.objectContaining({ role: "tool", toolName: "submit_result" }),
      );
      const system = history.find((m) => m.role === "system")!.content;
      expect(system).toContain(
        "You are cf-harness, an autonomous agent harness for Common Fabric work.",
      );
      expect(system).toContain(
        replace ? "Replacement instructions" : "Original instructions",
      );
      if (replace) expect(system).not.toContain("Original instructions");
      const nextArtifacts = await readHarnessRunArtifacts(next.report!.runRef!);
      expect(nextArtifacts.runState.structuredResult!.path).not.toBe(priorPath);
      expect(basename(nextArtifacts.runState.structuredResult!.path)).toContain(
        "second",
      );
      expect(system).not.toContain(basename(priorPath));
      expect(await Deno.readTextFile(priorPath)).toBe(before);
      expect(next.report?.usage?.totalTokens).toBe(12);
      expect(
        await Deno.readTextFile(nextArtifacts.runState.structuredResult!.path),
      )
        .toBe(JSON.stringify({ answer: "next" }, null, 2) + "\n");
    });
  }

  for (
    const [pinned, outcome] of [
      ["openai-compatible-gateway", "completed"],
      ["openai-codex", "failed"],
    ] as const
  ) {
    it(
      `${
        outcome === "completed" ? "continues" : "refuses before any model call"
      } a follow-up naming ${pinned} after a run recorded on openai-compatible-gateway`,
      async () => {
        const first = await run(spec, scriptedJob(() => answerReply("first")));
        expect(first.outcome).toBe("completed");
        const script = scriptedJob(() => answerReply("next"));
        // A gateway setting would refuse `openai-codex` before the recorded
        // run is read.
        const { CF_HARNESS_GATEWAY_AUTH_MODE: _authMode, ...env } = script.deps
          .env!;
        const next = await run(
          {
            ...spec,
            task: "Follow-up task",
            continueFrom: { runRoot: first.report!.runRef! },
            modelProvider: pinned,
          },
          script,
          "second",
          {
            harnessDeps: {
              ...script.deps,
              env: pinned === "openai-codex"
                ? env
                : { ...env, CF_HARNESS_GATEWAY_AUTH_MODE: "none" },
            },
          },
        );
        if (outcome === "completed") {
          expect(next).toMatchObject({ outcome, recordedRun: true });
          expect(script.requests).toHaveLength(1);
        } else {
          expect(next).toEqual({
            outcome,
            recordedRun: false,
            errorCode: "PROVIDER_FAILURE",
            errorDetail:
              "continue provider mismatch: run uses openai-compatible-gateway, requested openai-codex",
          });
          expect(script.requests).toHaveLength(0);
        }
      },
    );
  }

  it("reports a completed run as recorded", async () => {
    const result = await run(spec, scriptedJob(() => answerReply("done")));
    expect(result).toMatchObject({ outcome: "completed", recordedRun: true });
    expect((await readHarnessRunArtifacts(result.report!.runRef!)).transcript)
      .toBeDefined();
  });

  it("reports a run cancelled after a complete turn as recorded", async () => {
    const abort = new AbortController();
    const script = scriptedJob((_request, index) => {
      if (index === 0) {
        return toolReply("write_file", {
          path: "/workspace/saved.txt",
          content: "saved",
        });
      }
      abort.abort();
      throw new Error("cancelled model request");
    });
    const result = await run(spec, script, "first", { signal: abort.signal });
    expect(result).toMatchObject({ outcome: "cancelled", recordedRun: true });
    expect(
      await Deno.readTextFile(join(root, "first", "workspace", "saved.txt")),
    ).toBe("saved");
  });

  it("reports a run failed before a complete checkpoint as unrecorded", async () => {
    const script = scriptedJob(() => {
      throw new Error("first model call failed");
    });
    const result = await run(spec, script);
    expect(result).toMatchObject({ outcome: "failed", recordedRun: false });
  });

  for (const completedTurn of [false, true]) {
    it(`reports ${completedTurn ? "a prior checkpoint" : "no checkpoint"} when cancellation leaves an unpaired call`, async () => {
      const abort = new AbortController();
      const script = scriptedJob((_request, index) =>
        toolReply("write_file", {
          path: `/workspace/turn-${index}.txt`,
          content: "saved",
        })
      );
      let turns = 0;
      const result = await run(spec, script, "first", {
        signal: abort.signal,
        onEvent: (event) => {
          if (
            event.message.role === "assistant" &&
            ++turns === (completedTurn ? 2 : 1)
          ) abort.abort();
        },
      });
      expect(result).toMatchObject({
        outcome: "cancelled",
        recordedRun: completedTurn,
      });
      if (completedTurn) {
        const nextScript = scriptedJob(() => answerReply("continued"));
        const next = await run(
          {
            ...spec,
            task: "Continue interrupted task",
            continueFrom: { runRoot: result.report!.runRef! },
          },
          nextScript,
          "second",
          {
            workspace: join(root, "first", "workspace"),
          },
        );
        expect(next).toMatchObject({ outcome: "completed", recordedRun: true });
        const history = nextScript.requests[0].transcript;
        expect(history.filter((m) => m.role === "assistant")).toHaveLength(1);
        expect(
          history.filter((m) => m.role === "user" && !m.turnLocal).at(-2)
            ?.content,
        )
          .toContain("interrupted");
        expect(history.filter((m) => m.role === "user").at(-1)?.content).toBe(
          "Continue interrupted task",
        );
      }
    });
  }

  describe("canContinueBrowsingRun()", () => {
    const task = { person: "did:key:zPerson", browsingScope: "want-1" };

    /** Records a run that browsed, whose state `change` rewrites. */
    const recorded = async (
      change: (state: HarnessRunState) => HarnessRunState = (state) => state,
      script = scriptedJob(() => ({ role: "assistant", content: "Done." })),
    ): Promise<string> => {
      const result = await run(
        {
          task: "Buy me blue socks.",
          taskRole: "direct-command",
          tools: [...LOCAL_JOB_BROWSING_TOOLS],
          commands: {
            url: "http://127.0.0.1:8080",
            actor: "agent:agent-runner",
            runId: "job-1",
          },
          model: "scripted",
          maxModelTurns: 4,
        },
        script,
        crypto.randomUUID(),
        {
          browserHost: { perform: () => Promise.reject(new Error("unused")) },
          browsing: { authorizedBy: "intent_1", ...task },
        },
      );
      const runRef = result.report!.runRef!;
      const { runState, runStatePath } = await readHarnessRunArtifacts(runRef);
      await Deno.writeTextFile(runStatePath, JSON.stringify(change(runState)));
      return runRef;
    };

    it("is asked of a run that the harness gave every browsing tool", async () => {
      const script = scriptedJob(() => ({
        role: "assistant",
        content: "Done.",
      }));
      await recorded(undefined, script);

      const offered = script.requests[0].tools.map((tool) => tool.toolId);
      expect(offered).toEqual(
        expect.arrayContaining([...LOCAL_JOB_BROWSING_TOOLS]),
      );
      expect(offered).not.toContain("submit_result");
    });

    it("returns `true` for a run that browsed for the same person in the same scope", async () => {
      expect(await canContinueBrowsingRun(await recorded(), task)).toBe(true);
    });

    it("returns `false` for another person or scope, for one whose transcript is unlabeled, and for no run", async () => {
      const runRef = await recorded();

      expect(
        await canContinueBrowsingRun(runRef, {
          ...task,
          person: "did:key:zSomeoneElse",
        }),
      ).toBe(false);
      expect(
        await canContinueBrowsingRun(runRef, {
          ...task,
          browsingScope: "want-2",
        }),
      ).toBe(false);
      expect(
        await canContinueBrowsingRun(
          await recorded(({ cfcModelContext: _, ...state }) => state),
          task,
        ),
      ).toBe(false);
      expect(await canContinueBrowsingRun(join(root, "none"), task))
        .toBe(false);
    });
  });
});

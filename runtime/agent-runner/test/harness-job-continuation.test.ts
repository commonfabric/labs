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
import { recordedRunBrowsed, runHarnessJob } from "../src/harness-job.ts";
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

  it("continues a follow-up under its conversation's prompt label, labelled or not, and refuses one under another before any model call", async () => {
    const OWNER = "https://cfc.test/atom/owner";
    const cases = [
      { first: [OWNER], next: [OWNER], continues: true },
      { first: undefined, next: undefined, continues: true },
      { first: [OWNER], next: [], continues: false },
      { first: undefined, next: [OWNER], continues: false },
      { first: [OWNER], next: undefined, continues: false },
    ];
    for (
      const [i, { first: firstLabel, next: nextLabel, continues }] of cases
        .entries()
    ) {
      const first = await run(
        { ...spec, promptConfidentiality: firstLabel },
        scriptedJob(() => answerReply("first")),
        `first-${i}`,
      );
      expect(first.outcome).toBe("completed");
      const script = scriptedJob(() => answerReply("next"));
      const next = await run(
        {
          ...spec,
          task: "Follow-up task",
          promptConfidentiality: nextLabel,
          continueFrom: { runRoot: first.report!.runRef! },
        },
        script,
        `second-${i}`,
      );
      expect(next.outcome).toBe(continues ? "completed" : "failed");
      expect(script.requests.length > 0).toBe(continues);
      if (continues) {
        const recorded = await readHarnessRunArtifacts(next.report!.runRef!);
        expect(recorded.runState.runManifest?.cfc?.promptConfidentiality)
          .toEqual(firstLabel);
      } else {
        expect(next).toMatchObject({
          errorDetail: expect.stringContaining("prompt label mismatch"),
        });
      }
    }
  });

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
      expect(next.report?.usage?.totalTokens).toBe(12);
      // Each job removes its result file once it has read it.
      for (
        const path of [priorPath, nextArtifacts.runState.structuredResult!.path]
      ) {
        await expect(Deno.stat(path)).rejects.toThrow(Deno.errors.NotFound);
      }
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

  it("writes no file that holds a card number the person wrote or the model repeated, while its model reads the instructions as written, and a follow-up goes on from the described record", async () => {
    const card = "4111 1111 1111 1111";
    const described = "[the payment card number the person wrote, ending 1111]";
    const workspace = join(root, "conversation");
    const job: HarnessJobSpec = {
      ...spec,
      task: `pay with ${card}`,
      instructions: `the person's card is ${card}`,
      taskDelivery: "file",
    };
    const filesHolding = async (text: string): Promise<string[]> => {
      const found: string[] = [];
      const visit = async (directory: string) => {
        for await (const entry of Deno.readDir(directory)) {
          const path = join(directory, entry.name);
          if (entry.isDirectory) await visit(path);
          else if ((await Deno.readTextFile(path)).includes(text)) {
            found.push(path.slice(root.length + 1));
          }
        }
      };
      await visit(root);
      return found.sort();
    };
    const firstScript = scriptedJob(() => answerReply(`paid with ${card}`));
    const first = await run(job, firstScript, "first", { workspace });
    const nextScript = scriptedJob(() => answerReply("done"));
    const next = await run(
      {
        ...job,
        task: "now pay",
        instructions: undefined,
        continueFrom: { runRoot: first.report!.runRef! },
      },
      nextScript,
      "second",
      { workspace },
    );
    const seenBy = (script: ReturnType<typeof scriptedJob>) =>
      JSON.stringify(script.requests[0].transcript);

    expect(first).toMatchObject({
      outcome: "completed",
      structuredResult: { answer: `paid with ${card}` },
    });
    expect(next.outcome).toBe("completed");
    expect(seenBy(firstScript)).toContain(`the person's card is ${card}`);
    expect(seenBy(nextScript)).toContain(`the person's card is ${described}`);
    expect(seenBy(nextScript)).not.toContain(card);
    expect(await Deno.readTextFile(join(workspace, ".job-task"))).toBe(
      `pay with ${described}`,
    );
    expect(await filesHolding(card)).toEqual([]);
    expect(await filesHolding(`paid with ${described}`)).toEqual(
      expect.arrayContaining([expect.stringMatching(/transcript\.json$/)]),
    );
  });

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

  describe("recordedRunBrowsed()", () => {
    /** Records a run, whose state `change` rewrites. */
    const recorded = async (
      change: (state: HarnessRunState) => HarnessRunState = (state) => state,
    ): Promise<string> => {
      const result = await run(
        spec,
        scriptedJob(() => answerReply("first")),
        crypto.randomUUID(),
      );
      const runRef = result.report!.runRef!;
      const { runState, runStatePath } = await readHarnessRunArtifacts(runRef);
      await Deno.writeTextFile(runStatePath, JSON.stringify(change(runState)));
      return runRef;
    };

    it("returns `true` for a run that browsed in sessions as its job's own main agent", async () => {
      expect(
        await recordedRunBrowsed(
          await recorded((state) => ({
            ...state,
            browses: { person: "did:key:zPerson", browsingScope: "want-1" },
          })),
        ),
      ).toBe(true);
    });

    it("returns `false` for a run that did not, and for no run", async () => {
      expect(await recordedRunBrowsed(await recorded())).toBe(false);
      expect(await recordedRunBrowsed(join(root, "none"))).toBe(false);
    });

    it("throws for a run whose state cannot be read", async () => {
      const runRef = await recorded();
      const { runStatePath } = await readHarnessRunArtifacts(runRef);
      await Deno.writeTextFile(runStatePath, "{");

      await expect(recordedRunBrowsed(runRef)).rejects.toThrow(SyntaxError);
    });
  });
});

import { expect } from "@std/expect";

import {
  ClaudeAgentSdkDriver,
  type ClaudeSdkAdapter,
} from "../../src/drivers/claude-agent-sdk.ts";
import { describe, it } from "@commonfabric/test-support/test";

const SESSION_ID = "44444444-4444-4444-8444-444444444444";
const CWD = "/work/labs";

const ASSISTANT = {
  type: "assistant",
  uuid: "assistant-1",
  session_id: SESSION_ID,
  message: { role: "assistant", content: [{ type: "text", text: "working" }] },
  parent_tool_use_id: null,
};
const SUCCESS = {
  type: "result",
  subtype: "success",
  is_error: false,
  uuid: "result-success",
  session_id: SESSION_ID,
};
const FAILURE = {
  type: "result",
  subtype: "error_max_turns",
  is_error: true,
  uuid: "result-failure",
  session_id: SESSION_ID,
  errors: ["too many turns"],
};

interface UserMessage {
  uuid: string;
  message: { content: Array<{ text: string }> };
}

/** What a scripted query does with the input the driver gives it. */
type Script = (
  read: () => Promise<UserMessage | undefined>,
  interrupted: Promise<void>,
) => AsyncGenerator<unknown, void>;

/** The message Claude emits when it takes up `message`. */
function replay(message: UserMessage | undefined): unknown {
  return { ...message, session_id: SESSION_ID, isReplay: true };
}

function text(message: UserMessage | undefined): string | undefined {
  return message?.message.content[0].text;
}

/** A driver over an SDK whose query runs `script`. */
function setup(script: Script) {
  const prompts: unknown[] = [];
  const options: Array<Record<string, unknown> | undefined> = [];
  const interrupted = Promise.withResolvers<void>();
  const sdk = {
    listSessions: () => Promise.resolve([]),
    getSessionInfo: (id: string) =>
      Promise.resolve(
        id === SESSION_ID
          ? { sessionId: id, summary: "Task", cwd: CWD, lastModified: 2_000 }
          : undefined,
      ),
    getSessionMessages: () => Promise.resolve([]),
    renameSession: () => Promise.resolve(),
    query: (
      params: { prompt: unknown; options?: Record<string, unknown> },
    ) => {
      prompts.push(params.prompt);
      options.push(params.options);
      const input = typeof params.prompt === "string"
        ? undefined
        : (params.prompt as AsyncIterable<UserMessage>)[Symbol.asyncIterator]();
      const read = async () => (await input?.next())?.value ?? undefined;
      return Object.assign(script(read, interrupted.promise), {
        interrupt: () => {
          interrupted.resolve();
          return Promise.resolve();
        },
        setPermissionMode: () => Promise.resolve(),
        setModel: () => Promise.resolve(),
        close: () => undefined,
      });
    },
  } as unknown as ClaudeSdkAdapter;
  const driver = new ClaudeAgentSdkDriver(
    { id: "claude:labs", driver: "claude-agent-sdk", enabled: true, cwd: CWD },
    sdk,
  );
  return { driver, prompts, options };
}

describe("ClaudeAgentSdkDriver", () => {
  describe("instance members", () => {
    describe("source", () => {
      it("reports that input can reach a running prompt", () => {
        const f = setup(async function* () {});
        expect(f.driver.source.capabilities.midTurnInput).toBe(true);
      });
    });

    describe("sendInput()", () => {
      it("gives the input to the running query as a further user message, and the prompt resolves with the turn that took it up", async () => {
        const taken: Array<string | undefined> = [];
        let ended = false;
        const f = setup(async function* (read) {
          const first = await read();
          taken.push(text(first));
          yield replay(first);
          yield ASSISTANT;
          const second = await read();
          taken.push(text(second));
          yield replay(second);
          yield SUCCESS;
          ended = await read() === undefined;
        });
        const sent: unknown[] = [];
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
          onEvent: (event) => {
            if (event.native !== ASSISTANT) return;
            sent.push(f.driver.sendInput(SESSION_ID, { text: "and stop" }));
          },
        });
        expect(await Promise.all(sent)).toEqual([{ status: "succeeded" }]);
        expect(taken).toEqual(["go", "and stop"]);
        expect(ended).toBe(true);
        expect(result.status).toBe("succeeded");
        expect(f.options[0]?.extraArgs).toEqual({
          "replay-user-messages": null,
        });
      });

      it("gives input to a query that was already waiting for its next user message", async () => {
        const waiting = Promise.withResolvers<void>();
        const taken: Array<string | undefined> = [];
        const f = setup(async function* (read) {
          const first = await read();
          taken.push(text(first));
          yield replay(first);
          const next = read();
          waiting.resolve();
          const second = await next;
          taken.push(text(second));
          yield replay(second);
          yield SUCCESS;
          await read();
        });
        const running = f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
        });
        await waiting.promise;
        const sent = await f.driver.sendInput(SESSION_ID, { text: "more" });
        const result = await running;
        expect(sent).toEqual({ status: "succeeded" });
        expect(taken).toEqual(["go", "more"]);
        expect(result.status).toBe("succeeded");
      });

      it("keeps the prompt running past a result that precedes the turn taking the input up, and resolves with the later result", async () => {
        const f = setup(async function* (read) {
          yield replay(await read());
          yield ASSISTANT;
          yield SUCCESS;
          yield replay(await read());
          yield FAILURE;
          await read();
        });
        const natives: unknown[] = [];
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
          onEvent: (event) => {
            natives.push(event.native);
            if (event.native !== ASSISTANT) return;
            f.driver.sendInput(SESSION_ID, { text: "more" });
          },
        });
        expect(natives.filter((native) => native === SUCCESS).length).toBe(1);
        expect(natives.at(-1)).toBe(FAILURE);
        expect(result.status).toBe("failed");
        expect(result.error?.code).toBe("claude-error_max_turns");
      });

      it("keeps the prompt running past a result that follows a replay of a message it did not send, and resolves with the result after its own input is taken up", async () => {
        const taken: Array<string | undefined> = [];
        const f = setup(async function* (read) {
          yield replay(await read());
          yield ASSISTANT;
          yield { type: "user", uuid: "sent-by-another", isReplay: true };
          yield SUCCESS;
          const second = await read();
          taken.push(text(second));
          yield replay(second);
          yield FAILURE;
          await read();
        });
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
          onEvent: (event) => {
            if (event.native !== ASSISTANT) return;
            f.driver.sendInput(SESSION_ID, { text: "more" });
          },
        });
        expect(taken).toEqual(["more"]);
        expect(result.status).toBe("failed");
      });

      it("resolves with the first result of a query that replays only messages it did not send", async () => {
        const f = setup(async function* (read) {
          await read();
          yield { type: "user", uuid: "minted-by-claude", isReplay: true };
          yield SUCCESS;
          await read();
        });
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
        });
        expect(result.status).toBe("succeeded");
      });

      it("resolves with the first result of a query that replays no user message", async () => {
        const f = setup(async function* (read) {
          await read();
          yield ASSISTANT;
          yield SUCCESS;
          await read();
        });
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
        });
        expect(result.status).toBe("succeeded");
      });

      it("returns `unsupported` for a prompt started without `acceptInput`, which runs as a plain string query", async () => {
        const f = setup(async function* () {
          yield ASSISTANT;
          yield SUCCESS;
        });
        const sent: unknown[] = [];
        await f.driver.prompt(SESSION_ID, { text: "go" }, {
          onEvent: (event) => {
            if (event.native !== ASSISTANT) return;
            sent.push(f.driver.sendInput(SESSION_ID, { text: "more" }));
          },
        });
        expect((await Promise.all(sent) as Array<{ status: string }>)[0].status)
          .toBe("unsupported");
        expect(f.prompts).toEqual(["go"]);
        expect(f.options[0]?.extraArgs).toBe(undefined);
      });

      it("returns `unsupported` once the prompt that accepted input has resolved", async () => {
        const f = setup(async function* (read) {
          yield replay(await read());
          yield SUCCESS;
          await read();
        });
        await f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
        });
        const sent = await f.driver.sendInput(SESSION_ID, { text: "late" });
        expect(sent.status).toBe("unsupported");
      });

      it("returns `unsupported` after `stop()`, which ends the query's input without the query taking the input still queued, and reports the prompt's outcome as unknown", async () => {
        const taken: Array<string | undefined> = [];
        const f = setup(async function* (read) {
          yield replay(await read());
          yield ASSISTANT;
          taken.push(text(await read()));
          taken.push(text(await read()));
        });
        const sent: Array<Promise<{ status: string }>> = [];
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
          onEvent: (event) => {
            if (event.native !== ASSISTANT) return;
            sent.push(f.driver.sendInput(SESSION_ID, { text: "queued" }));
            sent.push(
              f.driver.stop().then(() =>
                f.driver.sendInput(SESSION_ID, { text: "too late" })
              ),
            );
          },
        });
        expect((await Promise.all(sent)).map((answer) => answer.status))
          .toEqual(["succeeded", "unsupported"]);
        expect(taken).toEqual([undefined, undefined]);
        expect(result.status).toBe("unknown");
      });

      it("returns `unsupported` after `cancel()`, which ends the query's input without the cancelled prompt taking more", async () => {
        const taken: Array<string | undefined> = [];
        const f = setup(async function* (read, interrupted) {
          yield replay(await read());
          yield ASSISTANT;
          await interrupted;
          yield FAILURE;
          taken.push(text(await read()));
        });
        const sent: Array<Promise<unknown>> = [];
        const result = await f.driver.prompt(SESSION_ID, { text: "go" }, {
          acceptInput: true,
          onEvent: (event) => {
            if (event.native !== ASSISTANT) return;
            sent.push(
              f.driver.cancel(SESSION_ID).then(() =>
                f.driver.sendInput(SESSION_ID, { text: "too late" })
              ),
            );
          },
        });
        expect((await Promise.all(sent) as Array<{ status: string }>)[0].status)
          .toBe("unsupported");
        expect(taken).toEqual([undefined]);
        expect(result.status).toBe("failed");
      });
    });
  });
});

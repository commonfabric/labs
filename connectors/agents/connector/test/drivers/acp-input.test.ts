import { expect } from "@std/expect";
import type {
  PromptRequest,
  PromptResponse,
  SessionNotification,
} from "@agentclientprotocol/sdk";

import { AcpDriver, type AcpTransport } from "../../src/drivers/acp.ts";
import { describe, it } from "@commonfabric/test-support/test";

/**
 * A started driver over a transport that lists the session `session-1`,
 * creates the session `minted`, and leaves each `session/prompt` open until
 * the test settles it through `prompts`, in the order they were sent. After
 * `disconnect()`, the transport throws at a `session/prompt` instead of
 * returning, as one does that has stopped. `concurrent` is the source's
 * `acpConcurrentPrompts`.
 */
async function setup(concurrent?: boolean) {
  const prompts: Array<
    PromiseWithResolvers<PromptResponse> & { text: string }
  > = [];
  let notify: (notification: SessionNotification) => void = () => {};
  let broken = false;
  const transport = {
    setSessionUpdateSink(sink: (notification: SessionNotification) => void) {
      notify = sink;
    },
    initialize: () =>
      Promise.resolve({
        protocolVersion: 1,
        agentCapabilities: {
          loadSession: true,
          sessionCapabilities: { list: {}, resume: {} },
        },
      }),
    listSessions: () =>
      Promise.resolve({
        sessions: [{ sessionId: "session-1", cwd: "/work/labs" }],
      }),
    loadSession: () => Promise.resolve({}),
    newSession: () => Promise.resolve({ sessionId: "minted" }),
    resumeSession: () => Promise.resolve({}),
    prompt(params: PromptRequest) {
      if (broken) throw new Error("ACP transport is not initialized");
      const block = params.prompt[0];
      const sent = {
        ...Promise.withResolvers<PromptResponse>(),
        text: block.type === "text" ? block.text : "",
      };
      prompts.push(sent);
      return sent.promise;
    },
    stop: () => Promise.resolve(),
  } as unknown as AcpTransport;
  const driver = new AcpDriver(
    {
      id: "acp:fake",
      driver: "acp",
      enabled: true,
      command: ["fake"],
      cwd: "/work/labs",
      ...(concurrent === undefined ? {} : { acpConcurrentPrompts: concurrent }),
    },
    transport,
  );
  await driver.start();
  await driver.listSessions();
  /**
   * Runs the prompt `go` in the session, and resolves, once that prompt has
   * been sent, with the prompt's own promise as `running`. `onLive` receives
   * the message ID of each event.
   */
  const start = async (onLive?: (id: string | undefined) => void) => {
    const sent = Promise.withResolvers<void>();
    const running = driver.prompt("session-1", { text: "go" }, {
      onCancellationReady: sent.resolve,
      ...(onLive ? { onEvent: (event) => onLive(event.message?.id) } : {}),
    });
    await sent.promise;
    return { running };
  };
  return {
    driver,
    prompts,
    start,
    disconnect() {
      broken = true;
    },
    notify: (value: SessionNotification) => notify(value),
  };
}

describe("AcpDriver", () => {
  describe("instance members", () => {
    describe("start()", () => {
      it("reports input to a running prompt only for a source that sets `acpConcurrentPrompts`", async () => {
        expect((await setup()).driver.source.capabilities.midTurnInput).toBe(
          undefined,
        );
        expect((await setup(false)).driver.source.capabilities.midTurnInput)
          .toBe(undefined);
        expect((await setup(true)).driver.source.capabilities.midTurnInput)
          .toBe(true);
      });
    });

    describe("sendInput()", () => {
      it("returns `unsupported` and sends the agent nothing for a source that does not set `acpConcurrentPrompts`", async () => {
        const f = await setup();
        const { running } = await f.start();
        const result = await f.driver.sendInput("session-1", { text: "more" });
        expect(result.status).toBe("unsupported");
        expect(f.prompts.map((prompt) => prompt.text)).toEqual(["go"]);
        f.prompts[0].resolve({ stopReason: "end_turn" });
        await running;
      });

      it("returns `unsupported` and sends the agent nothing for a session with no running prompt", async () => {
        const f = await setup(true);
        const result = await f.driver.sendInput("session-1", { text: "more" });
        expect(result.status).toBe("unsupported");
        expect(f.prompts).toEqual([]);
      });

      it("sends the input as a second `session/prompt`, and the command ends with that prompt's stop reason when the agent answers the first as soon as it has the second", async () => {
        const f = await setup(true);
        let settled = false;
        const { running } = await f.start();
        running.then(() => {
          settled = true;
        });
        expect(await f.driver.sendInput("session-1", { text: "more" })).toEqual(
          {
            status: "succeeded",
          },
        );
        expect(f.prompts.map((prompt) => prompt.text)).toEqual(["go", "more"]);
        f.prompts[0].resolve({ stopReason: "end_turn" });
        await f.prompts[0].promise;
        expect(settled).toBe(false);
        f.prompts[1].resolve({ stopReason: "max_tokens" });
        expect((await running).result).toEqual({ stopReason: "max_tokens" });
      });

      it("ends the command with the input's stop reason when the agent answers that prompt first", async () => {
        const f = await setup(true);
        const { running } = await f.start();
        await f.driver.sendInput("session-1", { text: "more" });
        f.prompts[1].resolve({ stopReason: "max_tokens" });
        f.prompts[0].resolve({ stopReason: "end_turn" });
        expect((await running).result).toEqual({ stopReason: "max_tokens" });
      });

      it("takes input for a session it started under the agent's session ID and under the ID the start named", async () => {
        const f = await setup(true);
        const sent = Promise.withResolvers<void>();
        const running = f.driver.startSession("chosen-id", { text: "go" }, {
          onCancellationReady: sent.resolve,
        });
        await sent.promise;
        await f.driver.sendInput("chosen-id", { text: "more" });
        await f.driver.sendInput("minted", { text: "again" });
        expect(f.prompts.map((prompt) => prompt.text)).toEqual([
          "go",
          "more",
          "again",
        ]);
        for (const prompt of f.prompts) {
          prompt.resolve({ stopReason: "end_turn" });
        }
        expect((await running).affectedSession).toBe("minted");
      });

      it("reports the command's outcome as unknown when the agent refuses the input's prompt", async () => {
        const f = await setup(true);
        const { running } = await f.start();
        await f.driver.sendInput("session-1", { text: "more" });
        f.prompts[0].resolve({ stopReason: "end_turn" });
        f.prompts[1].reject(new Error("a prompt is already running"));
        const result = await running;
        expect(result.status).toBe("unknown");
        expect(result.error?.code).toBe("prompt-outcome-unknown");
      });

      it("returns an unknown outcome, and adds nothing to what `readSession()` returns, when the transport throws instead of sending the input", async () => {
        const f = await setup(true);
        const { running } = await f.start(() => {});
        f.disconnect();
        const result = await f.driver.sendInput("session-1", { text: "more" });
        expect(result.status).toBe("unknown");
        expect(result.error?.code).toBe("prompt-outcome-unknown");
        const snapshot = await f.driver.readSession("session-1");
        expect(
          snapshot.normalizedMessages.map((message) => message.textPreview),
        )
          .toEqual(["go"]);
        f.prompts[0].resolve({ stopReason: "end_turn" });
        await running;
      });

      it("adds the input to what `readSession()` returns of the session, at the position the next live event follows", async () => {
        const f = await setup(true);
        const live: Array<string | undefined> = [];
        const { running } = await f.start((id) => live.push(id));
        await f.driver.sendInput("session-1", { text: "more" });
        f.notify({
          sessionId: "session-1",
          update: {
            sessionUpdate: "agent_message_chunk",
            content: { type: "text", text: "steered" },
          },
        });
        const snapshot = await f.driver.readSession("session-1");
        expect(
          snapshot.normalizedMessages.map((message) => [
            message.id,
            message.role,
            message.textPreview,
          ]),
        ).toEqual([
          ["update-0", "user", "go"],
          ["update-1", "user", "more"],
          ["update-2", "assistant", "steered"],
        ]);
        expect(live).toEqual(["update-2"]);
        f.prompts[0].resolve({ stopReason: "end_turn" });
        f.prompts[1].resolve({ stopReason: "end_turn" });
        await running;
      });
    });
  });
});

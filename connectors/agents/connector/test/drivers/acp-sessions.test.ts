import { expect } from "@std/expect";
import type {
  LoadSessionResponse,
  PromptResponse,
  SessionNotification,
} from "@agentclientprotocol/sdk";

import { AcpDriver, type AcpTransport } from "../../src/drivers/acp.ts";
import type {
  NativeSessionSnapshot,
  PermissionRequest,
  SessionSummary,
} from "../../src/types.ts";
import { describe, it } from "@commonfabric/test-support/test";

/**
 * An ACP agent that advertises `session/list` and `session/load` only when
 * started with `--list` and `--load`, and implements neither. It speaks only
 * when spoken to. The text of a prompt selects what its turn does:
 *
 * - `ask permission`: asks to run a tool, and ends the turn once answered,
 *   after a message naming the answer.
 * - `wait`: stays open until `session/cancel`.
 * - anything else: sends one message naming the text, the session's working
 *   directory and mode, and its count of MCP servers, and ends the turn.
 *
 * Started with `--unauthenticated`, it refuses `session/new` as Antigravity
 * documents it does without cached credentials. Started with `--close`, it
 * advertises `session/close` and forgets a session it is asked to close. It
 * numbers a new session one past those it holds.
 */
const FAKE_ACP_AGENT = String.raw`#!/usr/bin/env python3
import json, sys

flags = set(sys.argv[1:])
sessions = {}
modes = {}
pending = None

def send(message):
    print(json.dumps(dict(message, jsonrpc="2.0")), flush=True)

def say(session, text):
    send({"method": "session/update", "params": {"sessionId": session, "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": text}}}})

for line in sys.stdin:
    message = json.loads(line)
    method = message.get("method")
    params = message.get("params") or {}
    if method is None:
        if message.get("id") == "permission" and pending is not None:
            outcome = message["result"]["outcome"]
            say(pending[1], "permission " + outcome.get("optionId", outcome["outcome"]))
            send({"id": pending[0], "result": {"stopReason": "end_turn"}})
            pending = None
        continue
    if method == "session/cancel":
        if pending is not None:
            send({"id": pending[0], "result": {"stopReason": "cancelled"}})
            pending = None
        continue
    if "id" not in message:
        continue
    error = None
    result = {}
    if method == "initialize":
        capabilities = {"sessionCapabilities": {}}
        if "--list" in flags:
            capabilities["sessionCapabilities"]["list"] = {}
        if "--load" in flags:
            capabilities["loadSession"] = True
        if "--close" in flags:
            capabilities["sessionCapabilities"]["close"] = {}
        result = {"protocolVersion": 1, "agentCapabilities": capabilities, "agentInfo": {"name": "fake-agent", "version": "9"}}
    elif method == "session/new":
        if "--unauthenticated" in flags:
            error = {"code": -32000, "message": "Authentication required"}
        else:
            session = "agent-session-" + str(len(sessions) + 1)
            sessions[session] = params
            result = {"sessionId": session, "modes": {"currentModeId": "default", "availableModes": [{"id": "default", "name": "Default"}, {"id": "plan", "name": "Plan"}]}}
    elif method == "session/close":
        del sessions[params["sessionId"]]
    elif method == "session/set_mode":
        modes[params["sessionId"]] = params["modeId"]
    elif method == "session/prompt":
        session = params["sessionId"]
        text = params["prompt"][0]["text"]
        if session not in sessions:
            error = {"code": -32002, "message": "Session not found: " + session}
        elif text == "ask permission":
            pending = (message["id"], session)
            send({"id": "permission", "method": "session/request_permission", "params": {"sessionId": session, "toolCall": {"toolCallId": "tool-1", "title": "Run ls", "kind": "execute", "rawInput": {"command": "ls"}}, "options": [{"optionId": "yes", "name": "Allow", "kind": "allow_once"}, {"optionId": "no", "name": "Deny", "kind": "reject_once"}]}})
            continue
        elif text == "wait":
            pending = (message["id"], session)
            continue
        else:
            say(session, "%s in %s, mode %s, %d MCP servers" % (text, sessions[session]["cwd"], modes.get(session, "default"), len(sessions[session]["mcpServers"])))
            result = {"stopReason": "end_turn"}
    else:
        error = {"code": -32601, "message": "Method not found: " + method}
    if error is not None:
        send({"id": message["id"], "error": error})
    else:
        send({"id": message["id"], "result": result})
`;

/**
 * Starts a driver over the agent, run with `flags`. `SOURCE` as `cwd` gives
 * the source a working directory, which `cwd` of the result names.
 */
async function startAgent(flags: string[] = [], source?: typeof SOURCE) {
  const dir = await Deno.realPath(
    await Deno.makeTempDir({ prefix: "fake-acp-agent-" }),
  );
  const cwd = source ? dir : undefined;
  const agent = `${dir}/agent`;
  await Deno.writeTextFile(agent, FAKE_ACP_AGENT);
  await Deno.chmod(agent, 0o755);
  const driver = new AcpDriver({
    id: "acp:fake-agent",
    driver: "acp",
    enabled: true,
    command: [agent, ...flags],
    ...(cwd ? { cwd } : {}),
  });
  const stop = async () => {
    await driver.stop();
    await Deno.remove(dir, { recursive: true });
  };
  try {
    await driver.start();
  } catch (error) {
    await stop();
    throw error;
  }
  return { driver, stop, cwd: dir };
}

const SOURCE = "source-directory";

/** The text of each message `driver` reads back of the session `named`. */
async function transcript(driver: AcpDriver, named: string) {
  const snapshot = await driver.readSession(named);
  return snapshot.normalizedMessages.map((message) => message.textPreview);
}

describe("AcpDriver", () => {
  describe("instance members", () => {
    describe("start()", () => {
      it("starts over an agent that lists and loads no sessions, reporting no inventory, no reads, and that it starts sessions", async () => {
        const f = await startAgent();
        try {
          const capabilities = f.driver.source.capabilities;
          expect(capabilities.inventory).toBe(false);
          expect(capabilities.read).toBe(false);
          expect(capabilities.startSession).toBe(true);
          expect(capabilities.prompt).toBe(true);
          expect(f.driver.source.version).toBe("9");
          expect(await f.driver.listSessions()).toEqual({ sessions: [] });
        } finally {
          await f.stop();
        }
      });

      it("reports only the operation the agent advertises when it advertises one of listing and loading", async () => {
        for (
          const [flag, inventory, read] of [
            ["--list", true, false],
            ["--load", false, true],
          ] as const
        ) {
          const f = await startAgent([flag]);
          try {
            expect(f.driver.source.capabilities.inventory).toBe(inventory);
            expect(f.driver.source.capabilities.read).toBe(read);
          } finally {
            await f.stop();
          }
        }
      });
    });

    describe("startSession()", () => {
      it("creates a session in the start's directory with no MCP servers, runs the first prompt in it, and names the agent's session ID, directory, and title in `result` and the ID in `affectedSession`", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const result = await f.driver.startSession("chosen-id", {
            text: "hello",
            cwd: "/work/start",
            title: "Greeting",
          });
          expect(result).toEqual({
            status: "succeeded",
            result: {
              stopReason: "end_turn",
              nativeSessionId: "agent-session-1",
              cwd: "/work/start",
              title: "Greeting",
            },
            affectedSession: "agent-session-1",
          });
          expect(await transcript(f.driver, "agent-session-1")).toEqual([
            "hello",
            "hello in /work/start, mode default, 0 MCP servers",
          ]);
        } finally {
          await f.stop();
        }
      });

      it("uses the source's directory when the start names none", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-id", { text: "hello" });
          expect((await transcript(f.driver, "chosen-id"))[1]).toContain(
            `in ${f.cwd},`,
          );
        } finally {
          await f.stop();
        }
      });

      it("sets a mode the new session offers before the first prompt", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-id", {
            text: "hello",
            mode: "plan",
          });
          expect((await transcript(f.driver, "chosen-id"))[1]).toContain(
            "mode plan,",
          );
          expect(f.driver.source.capabilities.modes).toEqual([
            "default",
            "plan",
          ]);
        } finally {
          await f.stop();
        }
      });

      it("returns `unsupported` without prompting for a mode the new session does not offer, and neither names nor lists the session it created", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const result = await f.driver.startSession("chosen-id", {
            text: "hello",
            mode: "yolo",
          });
          expect(result.status).toBe("unsupported");
          expect(result.affectedSession).toBe(null);
          expect((await f.driver.listSessions()).sessions).toEqual([]);
        } finally {
          await f.stop();
        }
      });

      it("closes the session it created, in an agent that closes sessions, when the session does not offer the start's mode or refuses it", async () => {
        const calls: string[] = [];
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({
              protocolVersion: 1,
              agentCapabilities: { sessionCapabilities: { close: {} } },
            }),
          newSession: () =>
            Promise.resolve({
              sessionId: `minted-${calls.length}`,
              modes: {
                currentModeId: "default",
                availableModes: [{ id: "plan", name: "Plan" }],
              },
            }),
          setSessionMode: () => Promise.reject(new Error("not now")),
          closeSession: ({ sessionId }: { sessionId: string }) => {
            calls.push(`close ${sessionId}`);
            return Promise.resolve({});
          },
          prompt: () => {
            calls.push("prompt");
            return Promise.resolve({ stopReason: "end_turn" });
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
          },
          transport,
        );
        await driver.start();
        const unoffered = await driver.startSession("chosen-1", {
          text: "hello",
          mode: "yolo",
        });
        const refused = await driver.startSession("chosen-2", {
          text: "hello",
          mode: "plan",
        });
        expect(unoffered.status).toBe("unsupported");
        expect(refused.error?.code).toBe("set-mode-failed");
        expect(refused.affectedSession).toBe(null);
        expect(calls).toEqual(["close minted-0", "close minted-1"]);
        expect((await driver.listSessions()).sessions).toEqual([]);
      });

      it("has an agent process that closes sessions forget the session created for a mode it does not offer, so the next start is that agent's first session", async () => {
        const f = await startAgent(["--close"], SOURCE);
        try {
          const refused = await f.driver.startSession("chosen-1", {
            text: "hello",
            mode: "missing",
          });
          const started = await f.driver.startSession("chosen-2", {
            text: "hello",
          });
          expect([refused.status, refused.affectedSession]).toEqual([
            "unsupported",
            null,
          ]);
          expect(started.affectedSession).toBe("agent-session-1");
        } finally {
          await f.stop();
        }
      });

      it("returns a `session-new-failed` failure carrying the text of a refusal that is not an error object", async () => {
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({ protocolVersion: 1, agentCapabilities: {} }),
          newSession: () => Promise.reject("agent went away"),
          stop: () => Promise.resolve(),
        } as unknown as AcpTransport;
        const driver = new AcpDriver(
          {
            id: "acp:fake",
            driver: "acp",
            enabled: true,
            command: ["fake"],
            cwd: "/work/labs",
          },
          transport,
        );
        await driver.start();
        const result = await driver.startSession("chosen-id", {
          text: "hello",
        });
        expect(result.error).toEqual({
          code: "session-new-failed",
          message: "agent went away",
          retryable: false,
        });
      });

      it("returns a `session-new-failed` failure carrying the agent's message and code when the agent refuses to create a session", async () => {
        const f = await startAgent(["--unauthenticated"], SOURCE);
        try {
          const result = await f.driver.startSession("chosen-id", {
            text: "hello",
          });
          expect(result.status).toBe("failed");
          expect(result.error?.code).toBe("session-new-failed");
          expect(result.error?.message).toBe(
            "Authentication required (code -32000)",
          );
          expect(result.affectedSession).toBe(null);
          expect(await f.driver.listSessions()).toEqual({ sessions: [] });
        } finally {
          await f.stop();
        }
      });

      it("returns `unsupported` without creating a session when neither the start nor the source names a directory", async () => {
        const f = await startAgent();
        try {
          const result = await f.driver.startSession("chosen-id", {
            text: "hello",
          });
          expect(result.status).toBe("unsupported");
          expect(await f.driver.listSessions()).toEqual({ sessions: [] });
        } finally {
          await f.stop();
        }
      });

      it("returns `unsupported` without creating a session for a surface other than headless", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const result = await f.driver.startSession("chosen-id", {
            text: "hello",
            surface: "desktop",
          });
          expect(result.status).toBe("unsupported");
          expect(await f.driver.listSessions()).toEqual({ sessions: [] });
        } finally {
          await f.stop();
        }
      });

      it("gives the agent's permission request to `onPermissionRequest` and answers with the option chosen", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const requests: PermissionRequest[] = [];
          const result = await f.driver.startSession("chosen-id", {
            text: "ask permission",
          }, {
            onPermissionRequest: (request) => {
              requests.push(request);
              return Promise.resolve({ outcome: "deny" });
            },
          });
          expect(result.status).toBe("succeeded");
          expect(requests.map((request) => ({
            id: request.id,
            nativeSessionId: request.nativeSessionId,
            tool: request.tool,
            title: request.title,
            input: request.input,
            options: request.options,
          }))).toEqual([{
            id: "tool-1",
            nativeSessionId: "agent-session-1",
            tool: "execute",
            title: "Run ls",
            input: { command: "ls" },
            options: [
              { id: "yes", label: "Allow", kind: "allow-once" },
              { id: "no", label: "Deny", kind: "deny-once" },
            ],
          }]);
          expect(await transcript(f.driver, "chosen-id")).toEqual([
            "ask permission",
            "permission no",
          ]);
        } finally {
          await f.stop();
        }
      });

      it("names the created session, without closing it, in the unknown outcome of a start whose first prompt the agent does not answer", async () => {
        const calls: string[] = [];
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({
              protocolVersion: 1,
              agentCapabilities: { sessionCapabilities: { close: {} } },
            }),
          newSession: () => Promise.resolve({ sessionId: "minted" }),
          closeSession: () => {
            calls.push("close");
            return Promise.resolve({});
          },
          prompt: () => Promise.reject(new Error("connection lost")),
          stop: () => Promise.resolve(),
        } as unknown as AcpTransport;
        const driver = new AcpDriver(
          {
            id: "acp:fake",
            driver: "acp",
            enabled: true,
            command: ["fake"],
            cwd: "/work/labs",
          },
          transport,
        );
        await driver.start();
        const result = await driver.startSession("chosen-id", {
          text: "hello",
        });
        expect([result.status, result.affectedSession]).toEqual([
          "unknown",
          "minted",
        ]);
        expect(result.result).toEqual({
          nativeSessionId: "minted",
          cwd: "/work/labs",
          title: null,
        });
        expect(calls).toEqual([]);
        expect(
          (await driver.listSessions()).sessions.map((summary) =>
            summary.nativeSessionId
          ),
        ).toEqual(["minted"]);
      });

      it("names the created session in `result` when the first prompt is cancelled", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const cancelled: Array<Promise<unknown>> = [];
          const result = await f.driver.startSession("chosen-id", {
            text: "wait",
          }, {
            onCancellationReady: () => {
              cancelled.push(f.driver.cancel("chosen-id"));
            },
          });
          await Promise.all(cancelled);
          expect(result.status).toBe("failed");
          expect(result.result).toEqual({
            stopReason: "cancelled",
            nativeSessionId: "agent-session-1",
            cwd: f.cwd,
            title: null,
          });
        } finally {
          await f.stop();
        }
      });

      it("refuses, without creating a session, a start whose ID an earlier start of this driver named", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-id", { text: "hello" });
          const result = await f.driver.startSession("chosen-id", {
            text: "again",
          });
          expect(result.status).toBe("failed");
          expect(result.error?.code).toBe("acp-session-exists");
          expect(result.result).toEqual({ nativeSessionId: "agent-session-1" });
          expect(result.affectedSession).toBeUndefined();
          expect(
            (await f.driver.listSessions()).sessions.map((summary) =>
              summary.nativeSessionId
            ),
          ).toEqual(["agent-session-1"]);
        } finally {
          await f.stop();
        }
      });

      it("refuses a start whose ID names a start still creating its session", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const [first, second] = await Promise.all([
            f.driver.startSession("chosen-id", { text: "hello" }),
            f.driver.startSession("chosen-id", { text: "again" }),
          ]);
          expect(first.status).toBe("succeeded");
          expect(second.error?.code).toBe("acp-session-exists");
          expect(second.result).toBeUndefined();
        } finally {
          await f.stop();
        }
      });

      it("refuses a start whose ID is the agent's ID of a session the driver holds", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-id", { text: "hello" });
          const result = await f.driver.startSession("agent-session-1", {
            text: "again",
          });
          expect(result.error?.code).toBe("acp-session-exists");
        } finally {
          await f.stop();
        }
      });

      it("starts a second session under a fresh ID, and again under the ID of a start that created none", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-1", { text: "hello" });
          const fresh = await f.driver.startSession("chosen-2", {
            text: "hello",
          });
          expect([fresh.status, fresh.affectedSession]).toEqual([
            "succeeded",
            "agent-session-2",
          ]);
          const unoffered = await f.driver.startSession("chosen-3", {
            text: "hello",
            mode: "absent",
          });
          expect(unoffered.status).toBe("unsupported");
          const retried = await f.driver.startSession("chosen-3", {
            text: "hello",
          });
          expect(retried.status).toBe("succeeded");
        } finally {
          await f.stop();
        }
      });
    });

    describe("cancel()", () => {
      it("cancels a start's running prompt under the ID the start named", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const cancelled: Array<Promise<unknown>> = [];
          const result = await f.driver.startSession("chosen-id", {
            text: "wait",
          }, {
            onCancellationReady: () => {
              cancelled.push(f.driver.cancel("chosen-id"));
            },
          });
          expect(await Promise.all(cancelled)).toEqual([{
            status: "succeeded",
          }]);
          expect(result.status).toBe("failed");
          expect(result.error?.code).toBe("cancelled");
        } finally {
          await f.stop();
        }
      });
    });

    describe("stop()", () => {
      it("settles a start whose prompt is running with an unknown outcome", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const stopped: Array<Promise<void>> = [];
          const result = await f.driver.startSession("chosen-id", {
            text: "wait",
          }, {
            onCancellationReady: () => {
              stopped.push(f.driver.stop());
            },
          });
          await Promise.all(stopped);
          expect(result.status).toBe("unknown");
          expect(result.error?.code).toBe("prompt-outcome-unknown");
        } finally {
          await f.stop();
        }
      });

      it("aborts the signal of a permission request still undecided, and settles its start with an unknown outcome", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const aborted: boolean[] = [];
          const result = await f.driver.startSession("chosen-id", {
            text: "ask permission",
          }, {
            onPermissionRequest: (_request, signal) => {
              signal.addEventListener("abort", () => {
                aborted.push(signal.aborted);
              });
              const stopped = f.driver.stop();
              return new Promise((_resolve, reject) => {
                stopped.then(() => reject(signal.reason));
              });
            },
          });
          expect(aborted).toEqual([true]);
          expect(result.status).toBe("unknown");
        } finally {
          await f.stop();
        }
      });

      it("releases the ID of a start still creating its session, which then keeps nothing, so a driver started again can start under that ID", async () => {
        let answerFirst = (_: { sessionId: string }) => {};
        let created = 0;
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({ protocolVersion: 1, agentCapabilities: {} }),
          newSession: () => {
            created++;
            return created === 1
              ? new Promise((resolve) => answerFirst = resolve)
              : Promise.resolve({ sessionId: "after-restart" });
          },
          prompt: () => Promise.resolve({ stopReason: "end_turn" }),
          stop: () => Promise.resolve(),
        } as unknown as AcpTransport;
        const driver = new AcpDriver(
          {
            id: "acp:fake",
            driver: "acp",
            enabled: true,
            command: ["fake"],
            cwd: "/work/labs",
          },
          transport,
        );
        await driver.start();
        const before = driver.startSession("chosen-id", { text: "hello" });
        await driver.stop();
        await driver.start();
        const after = await driver.startSession("chosen-id", {
          text: "hello",
        });
        expect([after.status, after.affectedSession]).toEqual([
          "succeeded",
          "after-restart",
        ]);
        answerFirst({ sessionId: "before-restart" });
        const late = await before;
        expect([late.status, late.error?.code, late.affectedSession]).toEqual(
          ["failed", "driver-stopped", null],
        );
        expect(
          (await driver.listSessions()).sessions.map((summary) =>
            summary.nativeSessionId
          ),
        ).toEqual(["after-restart"]);
      });

      it("forgets the sessions the driver started, so a driver started again lists none and does not prompt them", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const started = await f.driver.startSession("chosen-1", {
            text: "hello",
          });
          await f.driver.stop();
          await f.driver.start();
          expect((await f.driver.listSessions()).sessions).toEqual([]);
          expect(
            (await f.driver.prompt(started.affectedSession as string, {
              text: "again",
            })).status,
          ).toBe("unsupported");
        } finally {
          await f.stop();
        }
      });
    });

    describe("listSessions()", () => {
      it("lists the sessions the driver started, each under the agent's ID with the start's ID, title, and directory, for an agent that lists none", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-1", {
            text: "hello",
            title: "First",
          });
          await f.driver.startSession("chosen-2", {
            text: "hello",
            cwd: "/work/other",
          });
          const page = await f.driver.listSessions();
          expect(
            page.sessions.map((summary: SessionSummary) => ({
              nativeSessionId: summary.nativeSessionId,
              startedAs: summary.startedAs,
              title: summary.title,
              cwd: summary.cwd,
            })),
          ).toEqual([
            {
              nativeSessionId: "agent-session-1",
              startedAs: "chosen-1",
              title: "First",
              cwd: f.cwd,
            },
            {
              nativeSessionId: "agent-session-2",
              startedAs: "chosen-2",
              title: null,
              cwd: "/work/other",
            },
          ]);
          expect(page.nextCursor).toBe(undefined);
        } finally {
          await f.stop();
        }
      });

      it("adds a started session the agent's inventory omits to the inventory's last page only", async () => {
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({
              protocolVersion: 1,
              agentCapabilities: { sessionCapabilities: { list: {} } },
            }),
          newSession: () => Promise.resolve({ sessionId: "minted" }),
          listSessions: ({ cursor }: { cursor?: string | null }) =>
            Promise.resolve(
              cursor
                ? { sessions: [{ sessionId: "second", cwd: "/work/labs" }] }
                : {
                  sessions: [{ sessionId: "first", cwd: "/work/labs" }],
                  nextCursor: "more",
                },
            ),
          prompt: () => Promise.resolve({ stopReason: "end_turn" }),
          stop: () => Promise.resolve(),
        } as unknown as AcpTransport;
        const driver = new AcpDriver(
          {
            id: "acp:fake",
            driver: "acp",
            enabled: true,
            command: ["fake"],
            cwd: "/work/labs",
          },
          transport,
        );
        await driver.start();
        await driver.startSession("chosen-id", { text: "hello" });
        const first = await driver.listSessions();
        const last = await driver.listSessions(first.nextCursor);
        expect([first, last].map((page) =>
          page.sessions.map((summary) => [
            summary.nativeSessionId,
            summary.startedAs,
          ])
        )).toEqual([
          [["first", undefined]],
          [["second", undefined], ["minted", "chosen-id"]],
        ]);
      });
    });

    describe("prompt()", () => {
      it("prompts a session the driver started without loading or resuming it, for an agent that does neither", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-id", { text: "hello" });
          const result = await f.driver.prompt("agent-session-1", {
            text: "again",
          });
          expect(result).toEqual({
            status: "succeeded",
            result: { stopReason: "end_turn" },
          });
          expect((await transcript(f.driver, "agent-session-1")).slice(2))
            .toEqual([
              "again",
              `again in ${f.cwd}, mode default, 0 MCP servers`,
            ]);
        } finally {
          await f.stop();
        }
      });

      it("prompts a session the driver started when given the ID its start named", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-id", { text: "hello" });
          const result = await f.driver.prompt("chosen-id", { text: "again" });
          expect(result.status).toBe("succeeded");
          expect((await transcript(f.driver, "agent-session-1")).slice(2))
            .toEqual([
              "again",
              `again in ${f.cwd}, mode default, 0 MCP servers`,
            ]);
        } finally {
          await f.stop();
        }
      });

      it("returns `unsupported` for a session the driver did not start, for an agent that lists none", async () => {
        const f = await startAgent([], SOURCE);
        try {
          const result = await f.driver.prompt("agent-session-1", {
            text: "hello",
          });
          expect(result.status).toBe("unsupported");
        } finally {
          await f.stop();
        }
      });

      it("returns `unsupported` without asking the agent for a listed session the agent can neither resume nor load", async () => {
        const calls: string[] = [];
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({
              protocolVersion: 1,
              agentCapabilities: { sessionCapabilities: { list: {} } },
            }),
          listSessions: () =>
            Promise.resolve({
              sessions: [{ sessionId: "listed", cwd: "/work/labs" }],
            }),
          loadSession: () => {
            calls.push("load");
            return Promise.resolve({});
          },
          resumeSession: () => {
            calls.push("resume");
            return Promise.resolve({});
          },
          prompt: () => {
            calls.push("prompt");
            return Promise.resolve({ stopReason: "end_turn" });
          },
          stop: () => Promise.resolve(),
        } as unknown as AcpTransport;
        const driver = new AcpDriver(
          { id: "acp:fake", driver: "acp", enabled: true, command: ["fake"] },
          transport,
        );
        await driver.start();
        await driver.listSessions();
        const result = await driver.prompt("listed", { text: "hello" });
        expect(result.status).toBe("unsupported");
        expect(calls).toEqual([]);
      });

      it("prompts a started session the agent's inventory omits, without loading or resuming it, for an agent that lists and loads", async () => {
        const calls: string[] = [];
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({
              protocolVersion: 1,
              agentCapabilities: {
                loadSession: true,
                sessionCapabilities: { list: {}, resume: {} },
              },
            }),
          newSession: () => Promise.resolve({ sessionId: "minted" }),
          listSessions: () => Promise.resolve({ sessions: [] }),
          loadSession: () => {
            calls.push("load");
            return Promise.resolve({});
          },
          resumeSession: () => {
            calls.push("resume");
            return Promise.resolve({});
          },
          prompt: () => {
            calls.push("prompt");
            return Promise.resolve({ stopReason: "end_turn" });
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
          },
          transport,
        );
        await driver.start();
        await driver.startSession("chosen-id", { text: "hello" });
        await driver.listSessions();
        const result = await driver.prompt("minted", { text: "again" });
        expect(result.status).toBe("succeeded");
        expect(calls).toEqual(["prompt", "prompt"]);
      });

      it("sends the prompt of a started session only once a load of that session has ended", async () => {
        const calls: string[] = [];
        const load = Promise.withResolvers<LoadSessionResponse>();
        const loading = Promise.withResolvers<void>();
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({
              protocolVersion: 1,
              agentCapabilities: { loadSession: true },
            }),
          newSession: () => Promise.resolve({ sessionId: "minted" }),
          loadSession: () => {
            calls.push("load");
            loading.resolve();
            return load.promise;
          },
          prompt: () => {
            calls.push("prompt");
            return Promise.resolve({ stopReason: "end_turn" });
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
          },
          transport,
        );
        await driver.start();
        await driver.startSession("chosen-id", { text: "hello" });
        const read = driver.readSession("minted");
        await loading.promise;
        const prompted = driver.prompt("minted", { text: "again" });
        calls.push("loaded");
        load.resolve({});
        await Promise.all([read, prompted]);
        expect(calls).toEqual(["prompt", "load", "loaded", "prompt"]);
      });
    });

    describe("readSession()", () => {
      it("reads, of several sessions the driver started, the one whose start named the ID given", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-1", { text: "first" });
          await f.driver.startSession("chosen-2", { text: "second" });
          expect((await transcript(f.driver, "chosen-2"))[0]).toBe("second");
          expect((await transcript(f.driver, "chosen-1"))[0]).toBe("first");
        } finally {
          await f.stop();
        }
      });

      it("returns each prompt and the updates that answered it for a started session of an agent that loads none", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-id", { text: "hello" });
          await f.driver.prompt("agent-session-1", { text: "again" });
          const snapshot = await f.driver.readSession("agent-session-1");
          expect(snapshot.complete).toBe(true);
          expect(snapshot.summary.startedAs).toBe("chosen-id");
          expect(
            snapshot.normalizedMessages.map((message) => [
              message.id,
              message.role,
              message.textPreview,
            ]),
          ).toEqual([
            ["update-0", "user", "hello"],
            [
              "update-1",
              "assistant",
              `hello in ${f.cwd}, mode default, 0 MCP servers`,
            ],
            ["update-2", "user", "again"],
            [
              "update-3",
              "assistant",
              `again in ${f.cwd}, mode default, 0 MCP servers`,
            ],
          ]);
          expect(snapshot.revision).toBe(
            (await f.driver.listSessions()).sessions[0].updatedAt ?? undefined,
          );
        } finally {
          await f.stop();
        }
      });

      it("returns what the driver holds of a started session whose prompt is running, without loading it, for an agent that loads", async () => {
        const calls: string[] = [];
        let notify: (notification: SessionNotification) => void = () => {};
        const prompt = Promise.withResolvers<PromptResponse>();
        const transport = {
          setSessionUpdateSink: (
            sink: (notification: SessionNotification) => void,
          ) => {
            notify = sink;
          },
          initialize: () =>
            Promise.resolve({
              protocolVersion: 1,
              agentCapabilities: { loadSession: true },
            }),
          newSession: () => Promise.resolve({ sessionId: "minted" }),
          loadSession: () => {
            calls.push("load");
            return Promise.resolve({});
          },
          prompt: () => {
            calls.push("prompt");
            notify({
              sessionId: "minted",
              update: {
                sessionUpdate: "agent_message_chunk",
                content: { type: "text", text: "so far" },
              },
            });
            return prompt.promise;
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
          },
          transport,
        );
        await driver.start();
        const read: NativeSessionSnapshot[] = [];
        await driver.startSession("chosen-id", { text: "hello" }, {
          onSessionActive: async () => {
            read.push(await driver.readSession("minted"));
            prompt.resolve({ stopReason: "end_turn" });
          },
        });
        expect(calls).toEqual(["prompt"]);
        expect(read[0].complete).toBe(true);
        expect(
          read[0].normalizedMessages.map((message) => [
            message.role,
            message.textPreview,
          ]),
        ).toEqual([["user", "hello"], ["assistant", "so far"]]);
      });

      it("returns the listed summary with no events and `complete: false` for a session the agent lists and cannot load", async () => {
        const transport = {
          setSessionUpdateSink: () => {},
          initialize: () =>
            Promise.resolve({
              protocolVersion: 1,
              agentCapabilities: { sessionCapabilities: { list: {} } },
            }),
          listSessions: () =>
            Promise.resolve({
              sessions: [{ sessionId: "listed", cwd: "/work/labs" }],
            }),
          stop: () => Promise.resolve(),
        } as unknown as AcpTransport;
        const driver = new AcpDriver(
          { id: "acp:fake", driver: "acp", enabled: true, command: ["fake"] },
          transport,
        );
        await driver.start();
        const listed = (await driver.listSessions()).sessions[0];
        const snapshot = await driver.readSession("listed");
        expect(snapshot.summary).toEqual(listed);
        expect(snapshot.events).toEqual([]);
        expect(snapshot.normalizedMessages).toEqual([]);
        expect(snapshot.complete).toBe(false);
      });

      it("returns a started session under the ID its start named, as under the agent's", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await f.driver.startSession("chosen-id", { text: "hello" });
          const named = await f.driver.readSession("chosen-id");
          expect(named.summary.nativeSessionId).toBe("agent-session-1");
          expect(named.summary.startedAs).toBe("chosen-id");
          expect(named).toEqual(await f.driver.readSession("agent-session-1"));
        } finally {
          await f.stop();
        }
      });

      it("rejects for a session the driver did not start, for an agent that loads none", async () => {
        const f = await startAgent([], SOURCE);
        try {
          await expect(f.driver.readSession("agent-session-1")).rejects
            .toThrow("cannot load sessions");
        } finally {
          await f.stop();
        }
      });
    });
  });
});

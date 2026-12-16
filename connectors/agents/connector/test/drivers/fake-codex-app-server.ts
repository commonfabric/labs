import { CodexAppServerDriver } from "../../src/drivers/codex-app-server.ts";

/**
 * A Codex App Server stand-in that speaks only when spoken to, so a test
 * observes it without waiting on time. The text of a `turn/start` selects what
 * the turn does:
 *
 * - `stream`: emits a started, streamed, and completed agent message, a
 *   notification for another thread, and completes.
 * - `stream early`: as `stream`, but announces the turn and an item of an
 *   earlier turn of the thread before it answers `turn/start`.
 * - `approve command`, `approve amended command`, `approve patch`, `ask user`:
 *   sends that server request, then an agent message delta, and completes the
 *   turn only once the request is answered, reporting the answer as
 *   `params.answer` of `turn/completed` (status `interrupted` for `cancel`).
 * - `steer me`: stays open until a `turn/steer`, then echoes the steering
 *   input as a user message and completes.
 * - `refuse steer`: stays open, and answers a `turn/steer` with an error.
 * - `die on steer`: stays open, and exits at a `turn/steer` without answering.
 * - `report limits`: announces the account's limits and completes.
 * - `report limits early`: as `report limits`, but announces the turn and the
 *   limits before it answers `turn/start`.
 *
 * A `turn/interrupt` completes an open turn as `interrupted`. One that arrives
 * while a server request is unanswered reports `params.answer` as
 * `unanswered`, and the turn ignores the answer that follows.
 */
const FAKE_CODEX_APP_SERVER = String.raw`#!/usr/bin/env python3
import json, sys

def send(message):
    print(json.dumps(message), flush=True)

RATE_LIMITS = {
    "limitId": "codex",
    "limitName": None,
    "primary": {"usedPercent": 42, "windowDurationMins": 300, "resetsAt": 1800000000},
    "secondary": {"usedPercent": 7.5, "windowDurationMins": 10080, "resetsAt": 1800500000},
    "planType": "pro",
}
AGENT_ITEM = {"id": "item-agent", "type": "agentMessage", "text": "hello there"}
turn = None
turns = 0
asked = None
refuse = False
die = False

def complete(status, extra=None):
    global turn, asked
    thread, turn_id = turn
    params = {"threadId": thread, "turn": {"id": turn_id, "status": status}}
    params.update(extra or {})
    turn = None
    asked = None
    send({"method": "turn/completed", "params": params})

for line in sys.stdin:
    message = json.loads(line)
    method = message.get("method")
    params = message.get("params") or {}
    if method is None:
        if asked is not None and message.get("id") == asked:
            answer = message["result"] if "result" in message else {"error": message["error"]}
            cancelled = isinstance(answer, dict) and answer.get("decision") == "cancel"
            complete("interrupted" if cancelled else "completed", {"answer": answer})
        continue
    if "id" not in message:
        continue
    result = {}
    after = []
    if method == "thread/read":
        result = {"thread": {"id": params["threadId"], "turns": [{"id": "turn-1", "items": [AGENT_ITEM]}]}}
    elif method == "account/rateLimits/read":
        if "--limits-refused" in sys.argv:
            send({"id": message["id"], "error": {"code": -32600, "message": "no account"}})
            continue
        result = {"rateLimits": None if "--no-limits" in sys.argv else RATE_LIMITS, "rateLimitsByLimitId": None}
    elif method == "turn/start":
        thread = params["threadId"]
        text = params["input"][0]["text"]
        turns += 1
        turn_id = "turn-" + str(turns)
        turn = (thread, turn_id)
        refuse = text == "refuse steer"
        die = text == "die on steer"
        result = {"turn": {"id": turn_id}}
        scope = {"threadId": thread, "turnId": turn_id}
        started = {"method": "turn/started", "params": {"threadId": thread, "turn": {"id": turn_id, "status": "inProgress"}}}
        if text == "report limits early":
            send(started)
            send({"method": "account/rateLimits/updated", "params": {"rateLimits": RATE_LIMITS}})
            after.append("complete")
        elif text == "stream early":
            send(started)
            send({"method": "item/completed", "params": {"threadId": thread, "turnId": "turn-0", "item": {"id": "item-stale", "type": "agentMessage", "text": "earlier"}}})
        else:
            after.append(started)
        if text in ("stream", "stream early"):
            after.append({"method": "item/started", "params": dict(scope, item={"id": "item-agent", "type": "agentMessage", "text": ""})})
            after.append({"method": "item/agentMessage/delta", "params": dict(scope, itemId="item-agent", delta="hello")})
            after.append({"method": "item/started", "params": {"threadId": "other-thread", "turnId": "turn-9", "item": {"id": "item-other", "type": "agentMessage", "text": "elsewhere"}}})
            after.append({"method": "item/completed", "params": dict(scope, item=AGENT_ITEM)})
            after.append("complete")
        elif text == "stream fragments":
            after.append({"method": "item/started", "params": dict(scope, item={"type": "agentMessage", "text": ""})})
            after.append({"method": "item/agentMessage/delta", "params": dict(scope, delta="hello")})
            after.append({"method": "mcpServer/startupStatus/updated", "params": {"name": "docs", "status": "ready"}})
            after.append("complete")
        elif text == "report limits":
            after.append({"method": "account/rateLimits/updated", "params": {"rateLimits": RATE_LIMITS}})
            after.append("complete")
        elif text == "approve command":
            asked = 900
            after.append({"method": "item/started", "params": dict(scope, item={"id": "item-command", "type": "commandExecution", "command": "rm -rf build", "cwd": "/tmp/project"})})
            after.append({"id": 900, "method": "item/commandExecution/requestApproval", "params": dict(scope, itemId="item-command", reason="writes outside the sandbox", command="rm -rf build", cwd="/tmp/project")})
            after.append({"method": "item/agentMessage/delta", "params": dict(scope, itemId="item-agent", delta="waiting")})
        elif text == "approve amended command":
            asked = 903
            after.append({"id": 903, "method": "item/commandExecution/requestApproval", "params": dict(scope, itemId="item-command", approvalId="approval-7", command="rm -rf build", cwd="/tmp/project", availableDecisions=["accept", {"acceptWithExecpolicyAmendment": {"execpolicy_amendment": ["rm"]}}, "cancel"])})
        elif text == "approve patch":
            asked = 901
            after.append({"method": "item/started", "params": dict(scope, item={"id": "item-patch", "type": "fileChange", "changes": [{"path": "a.txt", "diff": "+x"}]})})
            after.append({"id": 901, "method": "item/fileChange/requestApproval", "params": dict(scope, itemId="item-patch", reason="edits a file")})
        elif text == "ask user":
            asked = 902
            after.append({"id": 902, "method": "item/tool/requestUserInput", "params": dict(scope, itemId="item-ask", questions=[])})
    elif method == "turn/steer" and die:
        sys.exit(0)
    elif method == "turn/steer":
        if turn is None or params.get("expectedTurnId") != turn[1] or refuse:
            send({"id": message["id"], "error": {"code": -32600, "message": "no active turn to steer"}})
            continue
        result = {"turnId": turn[1]}
        after.append({"method": "item/completed", "params": {"threadId": turn[0], "turnId": turn[1], "item": {"id": "item-steer", "type": "userMessage", "content": params["input"]}}})
        after.append("complete")
    elif method == "turn/interrupt":
        if turn is not None:
            after.append("interrupt" if asked is None else "interrupt unanswered")
    send({"id": message["id"], "result": result})
    for item in after:
        if item == "complete":
            complete("completed")
        elif item == "interrupt":
            complete("interrupted")
        elif item == "interrupt unanswered":
            complete("interrupted", {"answer": "unanswered"})
        else:
            send(item)
`;

/**
 * Starts a driver over the stand-in server, run with `flags`; `stop()` ends
 * the server.
 */
export async function startFakeCodexDriver(flags: string[] = []): Promise<
  { driver: CodexAppServerDriver; stop: () => Promise<void> }
> {
  const dir = await Deno.makeTempDir({ prefix: "fake-codex-app-server-" });
  const server = `${dir}/codex`;
  await Deno.writeTextFile(server, FAKE_CODEX_APP_SERVER);
  await Deno.chmod(server, 0o755);
  const driver = new CodexAppServerDriver({
    id: "codex:fake",
    driver: "codex-app-server",
    enabled: true,
    command: [server, ...flags],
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
  return { driver, stop };
}

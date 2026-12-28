import { expect } from "@std/expect";
import { join } from "@std/path";

import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { Board } from "./board.ts";
import { Connection } from "./connection.ts";
import { CfFailure, Session } from "./session.ts";

/**
 * Stands in for cf with a connection. It answers by the view a request names,
 * and records what it is sent.
 */
const CONNECTED = `#!/bin/sh
while read -r line; do
  printf '%s\\n' "$line" >> "$CF_LABS_ROOT/sent"
  id=\${line##*\\"id\\":}
  id=\${id%%[,\\}]*}
  case $line in
    *cancel*) ;;
    *connect*) echo '{"id":'$id',"reply":{"status":"connected"}}' ;;
    *call*) echo '{"id":'$id',"reply":{"status":"committed"}}' ;;
    */lost*) echo '{"status":"unreachable","message":"Connection reset"}' ;;
    */missing*) echo '{"id":'$id',"reply":{"status":"not-found"}}' ;;
    *)
      echo '{"id":'$id',"reply":{"status":"first"}}'
      echo '{"id":'$id',"reply":{"status":"delta"}}'
      ;;
  esac
done
`;

/** Stands in for cf still waiting for a server, when it reads no input. */
const CONNECTING = `#!/bin/sh
exec tail -f /dev/null
`;

/**
 * Stands in for cf when it ends. It answers one request once it reads no more
 * input, and keeps its output open until something is written to `end`.
 */
const ENDING = `#!/bin/sh
read -r line
exec 0<&-
mkfifo "$CF_LABS_ROOT/end"
echo '{"id":1,"reply":{"status":"first"}}'
read -r line < "$CF_LABS_ROOT/end"
`;

describe("Session", () => {
  let root: string;
  let board: Board;

  beforeEach(async () => {
    root = await Deno.realPath(await Deno.makeTempDir());
    board = {
      address: "cf://localhost/did:peer:example/cfrow1:0",
      viewer: "did:key:alice",
      env: { CF_LABS_ROOT: root },
      scope: "Alice",
      path: join(root, "board"),
    };
  });

  afterEach(async () => {
    await Deno.remove(root, { recursive: true });
  });

  /** Opens a session on a checkout whose built cf is `program`. */
  async function open(program: string) {
    const core = join(root, "runtime/core");
    await Deno.mkdir(join(core, "cf"), { recursive: true });
    await Deno.mkdir(join(core, "target/debug"), { recursive: true });
    await Deno.mkdir(join(root, "patterns/system"), { recursive: true });
    await Deno.writeTextFile(join(core, "cf/Cargo.toml"), "");
    const binary = join(core, "target/debug/cf");
    await Deno.writeTextFile(binary, program, { mode: 0o755 });
    return new Session(board);
  }

  it("gives each request its own replies, and cancels a follow left early", async () => {
    const session = await open(CONNECTED);
    const got: string[] = [];
    const following = (async () => {
      for await (const reply of session.follow("activity")) {
        got.push(reply.status);
        if (got.length === 2) return;
      }
    })();
    expect(await session.read("detail", 7)).toEqual({ status: "first" });
    await following;
    expect(got).toEqual(["first", "delta"]);
    await expect(session.read("missing")).rejects.toThrow(
      "cf request failed (not-found)",
    );
    await session[Symbol.asyncDispose]();
    const sent = (await Deno.readTextFile(join(root, "sent"))).trim()
      .split("\n").map((line) => JSON.parse(line));
    expect(sent.map(({ op, id }) => [op, id])).toEqual(
      expect.arrayContaining([["follow", 1], ["read", 2], ["cancel", 1]]),
    );
  });

  it("sends each write once cf says it has a connection", async () => {
    const session = await open(CONNECTED);
    const connection = new Connection(() => session, () => {});
    for (const event of ["a", "b"]) {
      expect(await connection.request({ op: "call", event }))
        .toEqual({ status: "committed" });
    }
    await connection[Symbol.asyncDispose]();
    const sent = (await Deno.readTextFile(join(root, "sent"))).trim()
      .split("\n").map((line) => JSON.parse(line).op);
    expect(sent).toEqual(["connect", "call", "connect", "call"]);
  });

  it("sends a write on a new session when the last one was lost unnoticed", async () => {
    const sessions = [await open(CONNECTED), new Session(board)];
    const lost = sessions[0];
    const connection = new Connection(() => sessions.shift()!, () => {});
    await connection.request({ op: "call", event: "a" });
    await expect(lost.read("lost")).rejects.toThrow("Connection reset");
    expect(await connection.request({ op: "call", event: "b" }))
      .toEqual({ status: "committed" });
    await connection[Symbol.asyncDispose]();
  });

  it("ends every request, and refuses new ones, once cf loses its connection", async () => {
    const session = await open(CONNECTED);
    await session.read("detail");
    const lost = await session.read("lost").catch((error) => error);
    expect(lost).toBeInstanceOf(CfFailure);
    expect(lost.message).toBe(
      "Cannot reach the board's server (Connection reset).",
    );
    await expect(session.read("detail")).rejects.toBe(lost);
    await session[Symbol.asyncDispose]();
  });

  it("gives the reason cf ended when a request can no longer be written", async () => {
    const session = await open(ENDING);
    await session.read("detail");
    const refused = session.read("detail").catch((error) => error);
    await Deno.writeTextFile(join(root, "end"), "\n");
    const error = await refused;
    expect(error).toBeInstanceOf(CfFailure);
    expect(error.message).toBe(
      "Cannot reach the board's server (The cf session ended).",
    );
    await session[Symbol.asyncDispose]();
  });

  it("closes without waiting for cf to connect", async () => {
    const session = await open(CONNECTING);
    const ended = expect(session.read("detail")).rejects.toThrow(
      "Cannot reach the board's server (The cf session ended).",
    );
    await session[Symbol.asyncDispose]();
    await ended;
  });
});

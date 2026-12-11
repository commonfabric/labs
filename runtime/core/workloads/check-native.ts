// Runs workload meaning checks against the built native evaluator.

import { assert, assertEquals } from "@std/assert";
import {
  type Actor,
  checkFabriChat,
  checkHome,
  checkLunchPoll,
  checkTopics,
  RefusedWorkloadEvent,
  type Workload,
  type WorkloadSession,
} from "./meaning.ts";

type Row = Record<string, unknown>;

type NativeReply = {
  ok: true;
  view: Row;
  patches: { table: string; key: string; row: Row | null }[];
} | {
  ok: false;
  error: { code: string; message: string };
};

async function open(
  executable: string,
  server: string,
  workload: Workload,
): Promise<WorkloadSession> {
  const printed = await new Deno.Command(server, {
    args: ["--print-compiled-plan", workload],
  }).output();
  assert(printed.success, new TextDecoder().decode(printed.stderr));
  const plan: unknown = JSON.parse(new TextDecoder().decode(printed.stdout));
  const snapshot = new Map<string, Map<string, Row>>();

  async function execute(request: Row) {
    const child = new Deno.Command(executable, {
      stdin: "piped",
      stdout: "piped",
    }).spawn();
    const output = child.output();
    const stdin = child.stdin.getWriter();
    try {
      await stdin.write(
        new TextEncoder().encode(
          JSON.stringify({
            plan,
            // The shared meaning cases exercise one voting day.
            time: Date.UTC(2026, 11, 10, 12),
            snapshot: Object.fromEntries(
              [...snapshot].map((
                [name, rows],
              ) => [name, Object.fromEntries(rows)]),
            ),
            ...request,
          }) + "\n",
        ),
      );
    } finally {
      await stdin.close();
    }
    const result = await output;
    assertEquals(result.code, 0);
    const reply: NativeReply = JSON.parse(
      new TextDecoder().decode(result.stdout),
    );
    if (!reply.ok) {
      const { code, message } = reply.error;
      if (code === "refused") throw new RefusedWorkloadEvent(message);
      throw new Error(`${code}: ${message}`);
    }
    for (const { table, key, row } of reply.patches) {
      let rows = snapshot.get(table);
      if (!rows) {
        rows = new Map();
        snapshot.set(table, rows);
      }
      if (row === null) rows.delete(key);
      else rows.set(key, row);
    }
    return reply.view;
  }

  await execute({
    op: "initialize",
    actor: { id: "fixture-owner", role: "owner" },
  });
  const actor = (id: Actor) => ({
    id,
    role: id === "reader" ? "reader" : "writer",
  });
  return {
    read: (id) => execute({ op: "read", actor: actor(id) }),
    event: (id, event, args, eventId = crypto.randomUUID()) =>
      execute({ op: "event", actor: actor(id), event, args, id: eventId }),
  };
}

if (import.meta.main) {
  const [executable, server] = Deno.args;
  assert(
    executable && server && Deno.args.length === 2,
    "Pass the native engine and server executables",
  );
  const cases = [
    ["lunch_poll", checkLunchPoll],
    ["fabrichat", checkFabriChat],
    ["home", checkHome],
    ["topics", checkTopics],
  ] as const;
  for (const [workload, check] of cases) {
    await check(await open(executable, server, workload));
    console.log(`${workload}: meaning checks passed`);
  }
}

/** Measures an authorized, one-shot Memory v2 graph walk over two relations. */

import { Identity } from "@commonfabric/identity";
import type { GraphQuery, Operation } from "@commonfabric/memory/v2";
import { SessionRegistry } from "@commonfabric/memory/v2/server";

import { createSigilLinkFromParsedLink } from "../../src/link-utils.ts";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "../../src/storage/v2-emulate.ts";
import { type ControlRow, summarize } from "./report.ts";

const WIDTH = 1_000;
const ROOT = "of:control-root";
const selector: GraphQuery["roots"][number]["selector"] = {
  path: [],
  schema: {
    type: "array",
    items: {
      type: "object",
      properties: { next: { type: "number" } },
    },
  },
};

export async function graphWalk(
  store: URL,
  historyRows: number,
  samples: number,
): Promise<ControlRow> {
  const identity = await Identity.generate();
  const sessions = new SessionRegistry();
  const server = newLoopbackServer({ store, sessions, aclMode: "enforce" });
  const storage = EmulatedStorageManager.connectTo(server, { as: identity });
  try {
    const space = await storage.createSpace({ [identity.did()]: "OWNER" });
    const sessionId = crypto.randomUUID();
    // Only fixture admission is in process. The measured API checks the
    // current ACL for this principal on every read.
    sessions.open(space, { sessionId }, 0, undefined, identity.did());
    const link = (id: `of:${string}`) =>
      createSigilLinkFromParsedLink({
        space,
        id,
        path: [],
      });
    const row = (
      id: string,
      value: Parameters<typeof server.writeDocument>[2],
    ): Operation => ({
      op: "set",
      id,
      value: { value },
    });
    let seq = 0;
    const write = async (operations: Operation[]) => {
      const localSeq = ++seq;
      const reply = await server.transact({
        type: "transact",
        requestId: `setup-${localSeq}`,
        space,
        sessionId,
        commit: { localSeq, operations, reads: { confirmed: [], pending: [] } },
      });
      if (!reply.ok) {
        throw new Error(`Graph fixture write failed: ${reply.error?.message}`);
      }
      return reply.ok.seq;
    };
    for (let i = 0; i < historyRows; i += 500) {
      await write(Array.from(
        { length: Math.min(500, historyRows - i) },
        (_, j) => {
          const index = i + j;
          switch (index % 3) {
            case 0:
              return row(`of:leaf-background-${index}`, index);
            case 1:
              return row(`of:middle-background-${index}`, {
                next: link(`of:leaf-background-${index - 1}`),
              });
            default:
              return row(`of:history-${index}`, { audit: index });
          }
        },
      ));
    }
    const middle = Array.from(
      { length: WIDTH },
      (_, i) => `of:middle-${i}` as const,
    );
    const leaf = Array.from(
      { length: WIDTH },
      (_, i) => `of:leaf-${i}` as const,
    );
    await write(middle.map((id, i) => row(id, { next: link(leaf[i]) })));
    await write(leaf.map((id, i) => row(id, i)));
    await write([row(ROOT, middle.map(link))]);

    let returnedEntities = 0;
    const sample = async (newValue: number) => {
      const atSeq = await write([row(leaf[0], newValue)]);
      const request = {
        type: "graph.query" as const,
        space,
        sessionId,
        requestId: `walk-${atSeq}`,
        query: { atSeq, roots: [{ id: ROOT, selector }] },
      };
      const start = performance.now();
      const reply = await server.graphQuery(request);
      const elapsed = performance.now() - start;
      if (!reply.ok) {
        throw new Error(`Graph walk failed: ${reply.error?.message}`);
      }
      const { entities } = reply.ok;
      const actual = new Map(
        entities.map((entity) => [entity.id, entity.document]),
      );
      if (
        entities.length !== 2 * WIDTH + 1 || !actual.get(ROOT) ||
        !middle.every((id) => actual.get(id)) ||
        !leaf.every((id, i) =>
          actual.get(id)?.value === (i === 0 ? newValue : i)
        )
      ) {
        throw new Error(
          "Graph response did not reach the expected rows over both hops",
        );
      }
      returnedEntities += entities.length;
      return elapsed;
    };
    await sample(-1);
    returnedEntities = 0;
    const times: number[] = [];
    for (let i = 0; i < samples; i++) times.push(await sample(WIDTH + i));
    return {
      target: "two-hop-walk-2000",
      status: "ok",
      historyRows,
      ...summarize(times),
      counts: { coreEntries: times.length, returnedEntities },
      missingCounts: ["rows read", "pages read"],
      exercises: [
        "Production ACL-checked graph query on a file-backed store",
        "1,000 public rows on each side of a link",
        "Unrelated rows in both linked relations and a separate relation",
        "Fresh sequence after a leaf write disables retained graph evaluation state",
      ],
      leavesOut: [
        "Confidential rows",
        "Client-side display filtering",
        "Fixture commits",
        "Compiled-row plans",
      ],
      warmupSamples: 1,
    };
  } finally {
    try {
      await storage.close();
    } finally {
      await server.close();
    }
  }
}

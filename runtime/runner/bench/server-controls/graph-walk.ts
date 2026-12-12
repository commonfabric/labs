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

const WIDTH = 2_000;
const ROOT = "of:control-root";
const readClasses = {
  first: "First graph read by the owner on a freshly opened server instance",
  afterWrite: "Owner's graph read after a write changes a leaf",
  anotherViewer: "First graph read by a second authorized viewer",
  repeat: "Identical repeat of the owner's post-write graph read",
} as const;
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

/** Measures and verifies each TGT-1 read class independently. */
export async function graphWalk(
  store: URL,
  historyRows: number,
  samples: number,
): Promise<ControlRow[]> {
  const identity = await Identity.generate();
  const viewer = await Identity.generate();
  const sessions = new SessionRegistry();
  const newServer = () =>
    newLoopbackServer({ store, sessions, aclMode: "enforce" });
  const fixture = newServer();
  const storage = EmulatedStorageManager.connectTo(fixture, { as: identity });
  const sessionId = crypto.randomUUID();
  const viewerSessionId = crypto.randomUUID();
  const middle = Array.from(
    { length: WIDTH },
    (_, i) => `of:middle-${i}` as const,
  );
  const leaf = Array.from({ length: WIDTH }, (_, i) => `of:leaf-${i}` as const);
  const row = (
    id: string,
    value: Parameters<typeof fixture.writeDocument>[2],
  ): Operation => ({ op: "set", id, value: { value } });
  let seq = 0;
  let space: Awaited<ReturnType<typeof storage.createSpace>>;
  const write = async (
    server: ReturnType<typeof newServer>,
    operations: Operation[],
  ) => {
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
  let latestSeq: number;
  try {
    space = await storage.createSpace({
      [identity.did()]: "OWNER",
      [viewer.did()]: "READ",
    });
    // The registry supplies principals. graphQuery checks their current ACL.
    sessions.open(space, { sessionId }, 0, undefined, identity.did());
    sessions.open(
      space,
      { sessionId: viewerSessionId },
      0,
      undefined,
      viewer.did(),
    );
    const link = (id: `of:${string}`) =>
      createSigilLinkFromParsedLink({
        space,
        id,
        path: [],
      });
    for (let i = 0; i < historyRows; i += 500) {
      await write(
        fixture,
        Array.from(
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
        ),
      );
    }
    await write(
      fixture,
      middle.map((id, i) => row(id, { next: link(leaf[i]) })),
    );
    await write(fixture, leaf.map((id, i) => row(id, i)));
    latestSeq = await write(fixture, [row(ROOT, middle.map(link))]);
  } finally {
    try {
      await storage.close();
    } finally {
      await fixture.close();
    }
  }

  type ReadClass = keyof typeof readClasses;
  const results = new Map<ReadClass, {
    times: number[];
    returnedEntities: number;
  }>();
  let firstLeaf = 0;
  const sample = async (
    server: ReturnType<typeof newServer>,
    kind: ReadClass,
  ) => {
    const request = {
      type: "graph.query" as const,
      space,
      sessionId: kind === "anotherViewer" ? viewerSessionId : sessionId,
      requestId: `walk-${latestSeq}-${kind}`,
      query: { roots: [{ id: ROOT, selector }] },
    };
    const start = performance.now();
    const reply = await server.graphQuery(request);
    const elapsed = performance.now() - start;
    if (!reply.ok) {
      throw new Error(`Graph walk ${kind} failed: ${reply.error?.message}`);
    }
    const { entities, serverSeq } = reply.ok;
    const actual = new Map(
      entities.map((entity) => [entity.id, entity.document]),
    );
    if (
      serverSeq !== latestSeq || entities.length !== 2 * WIDTH + 1 ||
      !actual.get(ROOT) || !middle.every((id) => actual.get(id)) ||
      !leaf.every((id, i) =>
        actual.get(id)?.value === (i === 0 ? firstLeaf : i)
      )
    ) {
      throw new Error(
        `Graph walk ${kind} did not return the expected rows over both hops`,
      );
    }
    const result = results.get(kind) ?? { times: [], returnedEntities: 0 };
    result.times.push(elapsed);
    result.returnedEntities += entities.length;
    results.set(kind, result);
  };
  for (let i = 0; i < samples; i++) {
    const server = newServer();
    try {
      await sample(server, "first");
      firstLeaf = WIDTH + i;
      latestSeq = await write(server, [row(leaf[0], firstLeaf)]);
      await sample(server, "afterWrite");
      await sample(server, "anotherViewer");
      await sample(server, "repeat");
    } finally {
      await server.close();
    }
  }
  return Array.from(results, ([readClass, { times, returnedEntities }]) => ({
    target: "two-hop-walk-2000",
    status: "ok",
    historyRows,
    readClass,
    ...summarize(times),
    counts: { returnedEntities },
    missingCounts: ["coreEntries", "rows read", "pages read"],
    exercises: [
      readClasses[readClass],
      "Production ACL-checked graph query on a file-backed store",
      "2,000 public two-hop paths (4,000 hops)",
      "Unrelated rows in both linked relations and a separate relation",
    ],
    leavesOut: [
      "Fresh OS process or cleared filesystem cache",
      "Session admission",
      "Confidential rows",
      "Client-side display filtering",
      "Fixture commits",
      "Compiled-row plans",
    ],
    warmupSamples: 0,
  }));
}

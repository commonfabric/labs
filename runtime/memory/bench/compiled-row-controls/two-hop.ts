/**
 * Measures the current memory server's untracked two-hop graph query on
 * public documents, from request entry through authorized result assembly.
 */

import { join, toFileUrl } from "@std/path";

import { valueEqual } from "@commonfabric/data-model";
import { linkRefFrom } from "@commonfabric/data-model/cell-rep";

import type { EntityDocument, GraphQuery, Operation } from "../../v2.ts";
import { connect, loopback, type SpaceSession } from "../../v2/client.ts";
import { Server } from "../../v2/server.ts";
import { authorizeLoopbackSessionOpen } from "../../v2/session-open-auth.ts";

const space = "did:key:z6Mk-crr-control-space";
const reader = "did:key:z6Mk-crr-control-reader";
const outsider = "did:key:z6Mk-crr-control-outsider";
const audience = "did:key:z6Mk-crr-control-server";
const root = "of:crr-control-root";
const rowsPerSide = 1_000;
const histories = [100, 1_000, 10_000] as const;

const rowId = (relation: "parent" | "leaf", index: number) =>
  `of:crr-control-${relation}-${index}`;

const link = (id: string) => linkRefFrom({ id, path: [], space });

const rootValue = {
  parents: Array.from(
    { length: rowsPerSide },
    (_, index) => link(rowId("parent", index)),
  ),
};

const query: GraphQuery = {
  roots: [{
    id: root,
    selector: {
      path: [],
      schema: {
        type: "object",
        properties: {
          parents: {
            type: "array",
            items: {
              type: "object",
              properties: {
                child: {
                  type: "object",
                  properties: { score: { type: "number" } },
                },
              },
            },
          },
        },
      },
    },
  }],
};

function set(id: string, value: EntityDocument["value"]): Operation {
  return { op: "set", id, value: { value } };
}

function serverAt(directory: string) {
  return new Server({
    store: toFileUrl(directory + "/"),
    acl: { mode: "enforce" },
    queryEvaluationCacheBudget: 0,
    subscriptionRefreshDelayMs: "manual",
    sessionOpenAuth: { audience },
    authorizeSessionOpen: authorizeLoopbackSessionOpen,
  });
}

function mount(server: Server, principal: string) {
  return connect({ transport: loopback(server) }).then(async (client) => {
    try {
      const session = await client.mount(
        space,
        {},
        (_space, _session, auth) => ({
          invocation: {
            aud: auth.audience,
            challenge: auth.challenge.value,
          },
          authorization: { principal },
        }),
      );
      return { client, session };
    } catch (error) {
      await client.close();
      throw error;
    }
  });
}

async function transact(
  session: SpaceSession,
  localSeq: number,
  operations: Operation[],
) {
  await session.transact({
    localSeq,
    reads: { confirmed: [], pending: [] },
    operations,
  });
}

async function seed(server: Server, history: number) {
  const { client, session } = await mount(server, space);
  let seq = 0;
  try {
    await transact(session, ++seq, [set(`of:${space}`, {
      [space]: "OWNER",
      [reader]: "READ",
    })]);
    const halfHistory = history / 2;
    for (let start = 0; start < halfHistory; start += 100) {
      const operations: Operation[] = [];
      for (
        let index = start;
        index < Math.min(start + 100, halfHistory);
        index++
      ) {
        // Grow both the revision history of selected leaves and the number
        // of off-selection leaves with the same shape.
        operations.push(
          set(rowId("leaf", index % rowsPerSide), { score: -index - 1 }),
          set(rowId("leaf", rowsPerSide + index), { score: -index - 1 }),
        );
      }
      await transact(session, ++seq, operations);
    }
    for (let start = 0; start < rowsPerSide; start += 100) {
      const operations: Operation[] = [];
      for (let index = start; index < start + 100; index++) {
        operations.push(
          set(rowId("parent", index), { child: link(rowId("leaf", index)) }),
          set(rowId("leaf", index), { score: index }),
        );
      }
      await transact(session, ++seq, operations);
    }
    await transact(session, ++seq, [set(root, rootValue)]);
    await server.flushSessions();
  } finally {
    await client.close();
  }
}

async function checkOutsiderRefusal(server: Server) {
  try {
    const { client } = await mount(server, outsider);
    await client.close();
  } catch (error) {
    if (error instanceof Error && error.name === "AuthorizationError") return;
    throw error;
  }
  throw new Error("The server admitted a session without an ACL grant");
}

async function measure(directory: string, history: number, samples: number) {
  const seeder = serverAt(directory);
  let seededRevisions: number;
  try {
    await seed(seeder, history);
    await checkOutsiderRefusal(seeder);
    const engine = await seeder.engineForSpace(space);
    seededRevisions = Number(
      engine.database.prepare("SELECT COUNT(*) AS count FROM revision").get()
        ?.count,
    );
    const expectedRevisions = history + 2 * rowsPerSide + 2;
    if (seededRevisions !== expectedRevisions) {
      throw new Error(
        `Expected ${expectedRevisions} revisions, got ${seededRevisions}`,
      );
    }
  } finally {
    await seeder.close();
  }

  const sampleMs: number[] = [];
  let deliveredSnapshots = 0;
  for (let sample = 0; sample < samples; sample++) {
    const server = serverAt(directory);
    try {
      const { client, session } = await mount(server, reader);
      try {
        const start = performance.now();
        const result = await server.graphQuery({
          type: "graph.query",
          requestId: `sample-${sample}`,
          space,
          sessionId: session.sessionId,
          query,
        });
        const elapsed = performance.now() - start;
        if (!result.ok) throw new Error(JSON.stringify(result.error));
        const cache = server.evaluationCacheDiagnostics(space);
        if (cache.entries !== 0 || cache.weight !== 0) {
          throw new Error("The server retained the graph evaluation");
        }
        deliveredSnapshots = result.ok.entities.length;
        const documents = new Map(
          result.ok.entities.map((
            entity,
          ) => [entity.id, entity.document?.value]),
        );
        if (
          deliveredSnapshots !== 2 * rowsPerSide + 1 ||
          documents.size !== deliveredSnapshots ||
          !valueEqual(documents.get(root), rootValue)
        ) {
          throw new Error(
            `Unexpected graph membership (${documents.size} documents)`,
          );
        }
        for (let index = 0; index < rowsPerSide; index++) {
          const parent = documents.get(rowId("parent", index));
          const leaf = documents.get(rowId("leaf", index));
          if (
            !valueEqual(parent, { child: link(rowId("leaf", index)) }) ||
            !valueEqual(leaf, { score: index })
          ) {
            throw new Error(`Unexpected graph payload at row ${index}`);
          }
        }
        sampleMs.push(elapsed);
      } finally {
        await client.close();
      }
    } finally {
      await server.close();
    }
  }
  return {
    unrelatedHistoryRevisions: history,
    seededRevisions,
    deliveredSnapshots,
    endpoint: "Server.graphQuery entry through authorized snapshot response",
    validation: {
      status: "partial",
      eligibleForControl: false,
      checked: [
        "ungranted session refused",
        "exact public graph result",
        "no retained graph evaluation",
      ],
      unavailableConditions: [
        "recipient-specific CFC filtering at the graph-query boundary",
        "seeding through pattern handlers",
      ],
    },
    network: "absent by construction (direct server call)",
    counts: {},
    unavailableCounts: ["storageRowsRead", "storagePagesRead", "syncCalls"],
    sampleMs,
  };
}

if (import.meta.main) {
  const [scratch, inputSamples = "1"] = Deno.args;
  const samples = Number(inputSamples);
  if (!scratch || !Number.isSafeInteger(samples) || samples < 1) {
    throw new Error("Usage: two-hop.ts SCRATCH_DIRECTORY [SAMPLES_PER_SCALE]");
  }
  const temporary = await Deno.makeTempDir({
    dir: await Deno.realPath(scratch),
    prefix: "crr-controls-",
  });
  try {
    for (const history of histories) {
      const directory = join(temporary, String(history));
      await Deno.mkdir(directory);
      const record = await measure(directory, history, samples);
      console.log(
        JSON.stringify({ control: "memory-v2-two-hop-graph", ...record }),
      );
    }
  } finally {
    await Deno.remove(temporary, { recursive: true });
  }
}

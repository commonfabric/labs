/** Builds labeled reads and reference-container writes for prepare benchmarks. */

import { Identity } from "@commonfabric/identity";
import type { MemorySpace } from "@commonfabric/memory/interface";

import { cfcLabelViewFromMetadata } from "../src/cfc/label-view-state.ts";
import type { LabelMapEntry } from "../src/cfc/types.ts";
import { Runtime } from "../src/runtime.ts";
import {
  newLoopbackServer,
  StorageManager,
  StorageManagerEmulator,
} from "../src/storage/cache.deno.ts";
import type { ExtendedStorageTransaction } from "../src/storage/extended-storage-transaction.ts";
import {
  SEED_ENVELOPE_SCHEMA_HASH,
  seedStoredEnvelope,
  writeSeedEnvelopeDoc,
} from "./cfc-seed-envelope.ts";

/** Writes history before the fixture installs the selected source value. */
async function writeHistory(
  runtime: Runtime,
  space: MemorySpace,
  rows: number,
) {
  const selectedRevisions = Math.ceil(rows / 100);
  for (let index = 0; index < selectedRevisions; index++) {
    const tx = runtime.edit();
    const source = runtime.getCell(space, "source", undefined, tx);
    tx.writeOrThrow({
      ...source.getAsNormalizedFullLink(),
      path: [],
    }, { value: { generation: index } });
    const result = await tx.commit().settled;
    if (result.error) throw result.error;
  }
  const unrelatedRows = rows - selectedRevisions;
  for (let start = 0; start < unrelatedRows; start += 100) {
    const tx = runtime.edit();
    for (
      let index = start;
      index < Math.min(start + 100, unrelatedRows);
      index++
    ) {
      const cell = runtime.getCell(space, `unrelated-${index}`, undefined, tx);
      tx.writeOrThrow({
        ...cell.getAsNormalizedFullLink(),
        path: [],
      }, { value: { generation: index } });
    }
    const result = await tx.commit().settled;
    if (result.error) throw result.error;
  }
}

/** Constructs a reusable source; each sample receives a fresh transaction. */
export async function prepareLadderFixture(
  entries: number,
  history?: { store: URL; rows: number },
) {
  const signer = await Identity.fromPassphrase("cfc-prepare-ladder");
  const space = signer.did();
  const server = history &&
    newLoopbackServer({ store: history.store, subscriptionRefreshDelayMs: 0 });
  const storageManager = server
    ? StorageManagerEmulator.connectTo(server, { as: signer })
    : StorageManager.emulate({ as: signer });
  const runtime = new Runtime({
    apiUrl: new URL(import.meta.url),
    storageManager,
    cfcEnforcementMode: "enforce-explicit",
    cfcFlowLabels: "persist",
  });
  const dispose = async () => {
    try {
      await runtime.dispose();
    } finally {
      try {
        await storageManager.close();
      } finally {
        await server?.close();
      }
    }
  };
  let seededHistoryRows: number | undefined;
  try {
    if (server && history) {
      const engine = await server.engineForSpace(space);
      const count = () =>
        Number(
          engine.database.prepare("SELECT COUNT(*) AS revisions FROM revision")
            .get()?.revisions,
        );
      const baseline = count();
      await writeHistory(runtime, space, history.rows);
      seededHistoryRows = count() - baseline;
      if (seededHistoryRows !== history.rows) {
        throw new Error(
          `Expected ${history.rows} history rows, read ${seededHistoryRows}`,
        );
      }
    }
    const seed = runtime.edit();
    const source = runtime.getCell(space, "source", undefined, seed);
    const address = source.getAsNormalizedFullLink();
    const labels: LabelMapEntry[] = [];
    const value: Record<string, { text: string }> = {};
    for (let i = 0; i < entries; i++) {
      const container = `row${Math.floor(i / 4)}`;
      value[container] = { text: "payload" };
      const slot = i % 4;
      labels.push({
        path: slot === 0 ? [container] : [container, "*"],
        origin: "structure",
        observes: (["enumerate", "shape", "value", "followRef"] as const)[slot],
        label: { confidentiality: ["secret"] },
      });
    }
    writeSeedEnvelopeDoc(seed, space);
    seedStoredEnvelope(seed, { ...address, path: [] }, {
      value,
      cfc: {
        version: 1,
        schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
        labelMap: { version: 1, entries: labels },
      },
    });
    const destination = runtime.getCell(space, "destination", undefined, seed);
    seed.writeOrThrow({ ...destination.getAsNormalizedFullLink(), path: [] }, {
      value: {},
    });
    const committed = await seed.commit().settled;
    if (committed.error) throw committed.error;
    return {
      runtime,
      seededHistoryRows,
      make(reads: number, paths: number, directWrites = false) {
        const tx = runtime.edit() as ExtendedStorageTransaction;
        const target = runtime.getCell(space, "destination", undefined, tx);
        for (let p = 0; p < paths; p++) {
          const sourcePath = [`row${p % Math.ceil(entries / 4)}`];
          const view = cfcLabelViewFromMetadata({
            version: 1,
            schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
            labelMap: { version: 1, entries: labels },
          }, sourcePath);
          const sourceCell = runtime.getCellFromLink(
            { ...address, path: sourcePath },
            undefined,
            tx,
            view,
          );
          if (directWrites) {
            const targetAddress = target.getAsNormalizedFullLink();
            tx.writeOrThrow({
              ...targetAddress,
              path: ["value", `container${p}`],
            }, [sourceCell.getAsLink()]);
            tx.recordCfcWritePolicyInput({
              kind: "link-write",
              target: { ...targetAddress, path: [`container${p}`, "0"] },
              source: { ...address, path: sourcePath },
              cfcLabelView: view,
            });
          } else target.key(`container${p}`).set([sourceCell]);
        }
        for (let r = 0; r < reads; r++) {
          tx.readOrThrow({
            ...address,
            path: ["value", `row${r % Math.ceil(entries / 4)}`],
          });
        }
        runtime.resetCfcStats();
        return tx;
      },
      dispose,
    };
  } catch (error) {
    await dispose();
    throw error;
  }
}

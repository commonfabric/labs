/** Measures transaction preparation with actual CFC metadata and cell reads. */

import type { JSONSchema } from "@commonfabric/api";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import { Identity } from "@commonfabric/identity";

import { Runtime } from "../../src/runtime.ts";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "../../src/storage/v2-emulate.ts";
import { type ControlRow, summarize } from "./report.ts";

const READS = 800;
const WRITES = 200;
/** Times the production prepare check on a fresh transaction for each sample. */
export async function checkCommit(
  store: URL,
  historyRows: number,
  samples: number,
): Promise<ControlRow> {
  const identity = await Identity.generate({ implementation: "noble" });
  const principal = {
    type: CFC_ATOM_TYPE.User,
    subject: identity.did(),
  };
  const sourceSchema = {
    type: "number",
    ifc: { confidentiality: [principal] },
  } as const satisfies JSONSchema;
  const resultSchema = {
    type: "number",
    ifc: { confidentiality: [principal], maxConfidentiality: [principal] },
  } as const satisfies JSONSchema;
  const server = newLoopbackServer({ store, aclMode: "enforce" });
  const storage = EmulatedStorageManager.connectTo(server, { as: identity });
  const runtime = new Runtime({
    apiUrl: new URL("http://127.0.0.1"),
    storageManager: storage,
    cfcEnforcementMode: "enforce-strict",
  });
  try {
    const space = await storage.createSpace({ [identity.did()]: "OWNER" });
    const sources = Array.from(
      { length: READS },
      (_, i) => `control-input-${i}`,
    );
    const history = Array.from(
      { length: historyRows },
      (_, i) => `control-history-${i}`,
    );
    const outputs = Array.from(
      { length: WRITES },
      (_, i) => `control-output-${i}`,
    );
    const seed = async (ids: string[], schema: JSONSchema) => {
      // Batched setup is outside the measured region. Pull every cell from
      // the store before a timed transaction consumes it.
      for (let offset = 0; offset < ids.length; offset += 200) {
        const tx = runtime.edit();
        ids.slice(offset, offset + 200).forEach((id, i) => {
          runtime.getCell<number>(space, id, schema, tx, "user").set(
            offset + i,
          );
        });
        runtime.prepareTxForCommit(tx);
        const result = await tx.commit().settled;
        if (!result.ok) {
          throw new Error("Could not seed control cells", {
            cause: result.error,
          });
        }
      }
      await Promise.all(ids.map(async (id, i) => {
        if (
          await runtime.getCell<number>(space, id, schema, undefined, "user")
            .pull() !== i
        ) {
          throw new Error("Seeded control cell has an unexpected value");
        }
      }));
    };
    await seed(sources, sourceSchema);
    await seed(history, true);

    const prepare = (sample: number) => {
      const tx = runtime.edit();
      let sum = 0;
      for (const id of sources) {
        sum += runtime.getCell<number>(space, id, sourceSchema, tx, "user")
          .get();
      }
      if (sum !== READS * (READS - 1) / 2) {
        throw new Error("Control read returned an incorrect value");
      }
      for (const id of outputs) {
        runtime.getCell<number>(space, id, resultSchema, tx, "user").set(
          sum + sample,
        );
      }
      const start = performance.now();
      runtime.prepareTxForCommit(tx);
      const elapsed = performance.now() - start;
      const cfc = tx.getCfcState();
      if (!cfc.relevant || cfc.prepare.status !== "prepared") {
        throw new Error(
          `CFC did not accept the control transaction: ${
            cfc.diagnostics.slice(-2).join(", ")
          }`,
        );
      }
      return elapsed;
    };

    prepare(-1);
    const times = Array.from({ length: samples }, (_, index) => prepare(index));
    return {
      target: "cfc-check-800-reads-200-writes",
      status: "ok",
      historyRows,
      ...summarize(times),
      counts: { coreEntries: times.length },
      missingCounts: ["rows read", "pages read"],
      exercises: [
        "Enforce-strict production transaction preparation",
        "800 confidential input cells and 200 writes with a matching confidentiality ceiling",
        "Verified file-backed fixture seeded by runtime transactions",
      ],
      leavesOut: [
        "Handler, write admission and commit",
        "Client or transport",
        "Compiled-row plans",
      ],
      warmupSamples: 1,
    };
  } finally {
    try {
      await runtime.dispose();
    } finally {
      try {
        await storage.close();
      } finally {
        await server.close();
      }
    }
  }
}

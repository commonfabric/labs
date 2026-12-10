/**
 * Measures the current runtime's commit preparation with a fixed labeled
 * transaction and varying unrelated file-backed revision history.
 */

import { join, toFileUrl } from "@std/path";

import { prepareLadderFixture } from "./cfc-prepare-ladder-fixture.ts";

const expectedReads = 800;
const expectedWrites = 200;
const labelEntries = 800;
const histories = [100, 1_000, 10_000] as const;

async function measure(store: URL, rows: number, samples: number) {
  const fixture = await prepareLadderFixture(labelEntries, { store, rows });
  try {
    const sampleMs: number[] = [];
    let reads = 0;
    let writes = 0;
    let sourcePaths = 0;
    let destinationPaths = 0;
    let destinationDocuments = 0;
    for (let sample = 0; sample < samples; sample++) {
      const tx = fixture.make(expectedReads, expectedWrites, true);
      try {
        const readActivities = Array.from(tx.getReadActivities());
        const writeAttempts = tx.getWriteAttemptLog();
        reads = readActivities.length;
        writes = writeAttempts.length;
        sourcePaths = new Set(
          readActivities.map(({ id, path }) => JSON.stringify([id, path])),
        ).size;
        destinationPaths = new Set(
          writeAttempts.map(({ id, path }) => JSON.stringify([id, path])),
        ).size;
        destinationDocuments = new Set(writeAttempts.map(({ id }) => id)).size;
        if (reads !== expectedReads || writes !== expectedWrites) {
          throw new Error(
            `Expected ${expectedReads}/${expectedWrites} activities, recorded ${reads}/${writes}`,
          );
        }
        if (
          sourcePaths !== expectedWrites ||
          destinationPaths !== expectedWrites ||
          destinationDocuments !== 1
        ) {
          throw new Error("Unexpected source or destination shape");
        }
        const start = performance.now();
        fixture.runtime.prepareTxForCommit(tx);
        const elapsed = performance.now() - start;
        const { prepare } = tx.getCfcState();
        if (prepare.status !== "prepared") {
          throw new Error(JSON.stringify(prepare));
        }
        sampleMs.push(elapsed);
      } finally {
        tx.abort();
      }
    }
    console.log(JSON.stringify({
      control: "runtime-cfc-prepare",
      endpoint: "Runtime.prepareTxForCommit entry through prepared verdict",
      validation: {
        status: "partial",
        eligibleForControl: false,
        checked: [
          "fixed pre-prepare read and write journal sizes",
          "prepared verdict",
        ],
        unavailableConditions: [
          "production space ACL setup",
          "seeding through pattern handlers",
          "independent recomputation of the prepared labels",
        ],
      },
      network: "absent by construction (one process)",
      inputs: {
        readActivities: reads,
        sourcePaths,
        writeAttempts: writes,
        destinationPaths,
        destinationDocuments,
        labelEntries,
        linkWritePolicyInputs: "constructed by the fixture",
      },
      seededHistoryRows: fixture.seededHistoryRows,
      counts: {},
      unavailableCounts: ["storageRowsRead", "storagePagesRead", "syncCalls"],
      sampleMs,
    }));
  } finally {
    await fixture.dispose();
  }
}

if (import.meta.main) {
  const [scratch, inputSamples = "1"] = Deno.args;
  const samples = Number(inputSamples);
  if (!scratch || !Number.isSafeInteger(samples) || samples < 1) {
    throw new Error(
      "Usage: cfc-prepare-compiled-row-control.ts SCRATCH_DIRECTORY [SAMPLES_PER_SCALE]",
    );
  }
  const temporary = await Deno.makeTempDir({
    dir: await Deno.realPath(scratch),
    prefix: "crr-cfc-controls-",
  });
  try {
    for (const rows of histories) {
      const directory = join(temporary, String(rows));
      await Deno.mkdir(directory);
      await measure(toFileUrl(directory + "/"), rows, samples);
    }
  } finally {
    await Deno.remove(temporary, { recursive: true });
  }
}

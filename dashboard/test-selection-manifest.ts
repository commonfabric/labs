/**
 * Reads the newest test-selection manifest from the store, and answers the
 * questions a tile or a page asks of the manifest it gets back. The bucket
 * is publicly readable, so no credential is involved, and a manifest is
 * untrusted input like every record line: it goes through the shared
 * validator whole.
 *
 * A store that cannot be read, and a body that is not a manifest, are
 * faults, and are raised as such: the dashboard grays a tile whose collection
 * throws and puts the reason under it. Reporting nothing is reserved for a
 * store that holds no manifest, which is the one case where "none has been
 * published" is true.
 *
 * One refusal is singled out from the rest, because it behaves
 * differently. A body written in a shape from further ahead than this
 * reader is settled: the store creates objects and never overwrites one,
 * so that body is what the name holds and a later read gets the same
 * answer. It carries its own type, so a reader can record it and stop
 * fetching the object, and so the dashboard can say which shape it found
 * rather than the phrase it gives a source that went quiet. Every other
 * refusal stays a plain fault and is read again.
 *
 * `writtenAhead` is what separates the two, and every reader of this
 * store asks it rather than comparing a declared shape against a bound of
 * its own, so a dashboard passing over a body and a validator refusing one
 * cannot come to disagree. A body from a shape this reader does read and
 * still cannot parse is a broken object rather than one from further
 * ahead, and is read again.
 *
 * Following the dashboard's values (README.md): what this feeds reports on
 * the system. It names tests, never people.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import {
  declaredSchema,
  type LanePlan,
  listObjects,
  type Manifest,
  type ManifestEntry,
  MANIFEST_SCHEMA_VERSION,
  objectUrl,
  parseManifest,
  SELECTION_AREA,
  testIdentityKey,
  type WithheldEntry,
  writtenAhead,
} from "@commonfabric/test-support/records";

import type { CiDataset } from "./config.ts";

/**
 * Where `dataset`'s manifests are listed from. The version folder is the one
 * the publisher names, rather than a second copy of it here that would part
 * company the first time either moved. The trailing slash is what keeps the
 * listing inside the folder, since a bare "v1" prefix also matches "v10".
 */
export function selectionPrefix(dataset: CiDataset): string {
  return `${dataset.store.selection}/${SELECTION_AREA}/`;
}

/** The generation time in a manifest's object name, when it is one. */
export function generatedAtOf(objectName: string): string | undefined {
  return objectName.match(
    /\/manifest-(\d{4}-\d{2}-\d{2}T[0-9:.]+Z)-[^/]*\.json\.gz$/,
  )?.[1];
}

/**
 * Fetches `dataset`'s newest manifest, or `undefined` when the store holds
 * none.
 */
export async function newestManifest(
  dataset: CiDataset,
  fetchImpl: typeof fetch = fetch,
): Promise<Manifest | undefined> {
  const newest = (await manifestNames(dataset, fetchImpl)).at(-1);
  if (newest === undefined) return undefined;
  return readManifest(dataset, newest, fetchImpl);
}

/** Lists `dataset`'s available manifests in generation order. */
export async function manifestNames(
  dataset: CiDataset,
  fetchImpl: typeof fetch = fetch,
): Promise<string[]> {
  const names = await listObjects({
    bucket: dataset.store.bucket,
    prefix: selectionPrefix(dataset),
    fetch: fetchImpl,
  });
  return names.filter((name) => {
    const at = generatedAtOf(name);
    return at !== undefined && Number.isFinite(Date.parse(at));
  }).sort();
}

/**
 * A manifest body declaring a version this reader is not built for. The
 * object holding it is immutable, so a later read of that name returns the
 * same body and the same answer.
 */
export class ManifestSchemaError extends Error {
  #reason: string;

  constructor(name: string, schema: number) {
    const reason = `store holds schema ${schema}, ` +
      `this dashboard reads ${MANIFEST_SCHEMA_VERSION}`;
    super(`manifest ${name}: ${reason}`);
    this.#reason = reason;
  }

  /** The refusal alone, for a line too narrow to carry the object name. */
  get reason(): string {
    return this.#reason;
  }
}

/**
 * Fetches and validates `dataset`'s manifest `name`, throwing when the object
 * is unreadable.
 */
export async function readManifest(
  dataset: CiDataset,
  name: string,
  fetchImpl: typeof fetch = fetch,
): Promise<Manifest> {
  const response = await fetchImpl(objectUrl(dataset.store.bucket, name));
  if (!response.ok) {
    throw new Error(`manifest ${name}: HTTP ${response.status}`);
  }
  // The store serves these with transcoding, so a plain fetch has
  // already decoded the gzip the object is stored under.
  const text = await response.text();
  // A manifest holds every identity the store knows, so the body is
  // parsed once here and the one value answers both questions asked of
  // it.
  let body: unknown;
  try {
    body = JSON.parse(text);
  } catch {
    throw new Error(`manifest ${name}: not a manifest`);
  }
  const manifest = parseManifest(body);
  if (manifest !== undefined) {
    // A lane naming a test the corpus lacks leaves the share of the corpus
    // it selects undefined, so that body is not a manifest the dashboard
    // can report on.
    try {
      selectedSeconds(manifest);
    } catch (error) {
      throw new Error(
        `manifest ${name}: ${describeFailure(error)}`,
      );
    }
    return manifest;
  }
  const schema = declaredSchema(body);
  if (schema !== undefined && writtenAhead(body)) {
    throw new ManifestSchemaError(name, schema);
  }
  throw new Error(`manifest ${name}: not a manifest`);
}

/**
 * How long a manifest listing and its measurements are shared. The tiles
 * refresh on the same cadence as the workflow activity. Unchanged manifests
 * reuse their full latest inventory or their cached historical counts.
 */
export const MANIFEST_SHARE_MS = 30_000;

/** Where a tile or a page gets the manifest it reports on. */
export type ManifestReader = () => Promise<Manifest | undefined>;

/**
 * A positive number the manifest's dials name, or `fallback` when they do
 * not name one. Every manifest records the dials it was built with, so a
 * reader takes a policy number from the manifest in front of it rather
 * than from a copy here that would quietly disagree with it.
 */
export function numberDial(
  dials: Record<string, unknown>,
  name: string,
  fallback: number,
): number {
  const value = dials[name];
  return typeof value === "number" && Number.isFinite(value) && value > 0
    ? value
    : fallback;
}

/**
 * Seconds of planned work a lane may hold, for a manifest whose dials do
 * not name a budget.
 */
export const LANE_BUDGET_FALLBACK_SECONDS = 230;

/** The budget a manifest was built with, or the fallback. */
export function laneBudgetOf(dials: Record<string, unknown>): number {
  return numberDial(dials, "LANE_BUDGET_SECONDS", LANE_BUDGET_FALLBACK_SECONDS);
}

/** Days of history a flake share is measured over, when the dials say. */
export const FLAKE_WINDOW_FALLBACK_DAYS = 60;

/** The flake share past which a test is held back, when the dials say. */
export const FLAKE_EXCLUSION_FALLBACK = 0.05;

/** How many identities one lane of the reference packing would run. */
export function laneTestCount(lane: LanePlan): number {
  return lane.batches.reduce((sum, batch) => sum + batch.identities.length, 0);
}

/** How many identities the whole packing would run. */
export function selectedCount(manifest: Manifest): number {
  return manifest.lanes.reduce(
    (total, lane) => total + laneTestCount(lane),
    0,
  );
}

/** Seconds one execution of every identity in the corpus costs. */
export function corpusSeconds(manifest: Manifest): number {
  return manifest.entries.reduce((total, entry) => total + entry.cost, 0);
}

/**
 * Seconds one execution of every identity the whole packing would run costs,
 * counting only the tests themselves, as `corpusSeconds` does. A lane names
 * an identity by its test serialized as JSON, and every identity it names is
 * one of the corpus's; this throws for a manifest whose lanes break that.
 */
export function selectedSeconds(manifest: Manifest): number {
  const costs = new Map(
    manifest.entries.map((entry) => [JSON.stringify(entry.test), entry.cost]),
  );
  let total = 0;
  for (const lane of manifest.lanes) {
    for (const batch of lane.batches) {
      for (const identity of batch.identities) {
        const cost = costs.get(identity);
        if (cost === undefined) {
          throw new Error(
            `lane ${lane.lane} names ${identity}, which the corpus lacks`,
          );
        }
        total += cost;
      }
    }
  }
  return total;
}

/**
 * The percentage of the corpus, `corpus` identities or seconds, that
 * `selected` of the same unit are.
 */
export function selectedShare(selected: number, corpus: number): number {
  return (selected / corpus) * 100;
}

/**
 * A share of the corpus as the tiles and the page print it, to a tenth of a
 * percent below ten percent, or a dash for a corpus of zero to take a share
 * of.
 */
export function shareLabel(selected: number, corpus: number): string {
  if (corpus === 0) return "—";
  const share = selectedShare(selected, corpus);
  const tenths = share.toFixed(1);
  return `${Number(tenths) < 10 ? tenths : share.toFixed(0)}%`;
}

/** How many identities are held back for being too noisy to judge by. */
export function flakyCount(manifest: Manifest): number {
  return manifest.withheld.filter((entry) => entry.reason === "flaky").length;
}

/** A test held back as flaky, with what the corpus says of it. */
export interface FlakyTest {
  withheld: WithheldEntry;

  /** Absent where the corpus does not hold the test. */
  entry?: ManifestEntry;
}

/** The tests held back as flaky, worst-measured first. */
export function flakyTests(manifest: Manifest): FlakyTest[] {
  const entries = new Map(
    manifest.entries.map((entry) => [testIdentityKey(entry.test), entry]),
  );
  return manifest.withheld
    .filter((withheld) => withheld.reason === "flaky")
    .map((withheld) => {
      const entry = entries.get(testIdentityKey(withheld.test));
      return entry === undefined ? { withheld } : { withheld, entry };
    })
    .sort((a, b) => (b.entry?.flakeRate ?? 0) - (a.entry?.flakeRate ?? 0));
}

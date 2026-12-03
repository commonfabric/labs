import { getLogger } from "@commonfabric/logger";
import { sha256 } from "@/lib/sha2.ts";
import { identity } from "@/lib/identity.ts";
import {
  assertWritesConfinedTo,
  WriteOutsideSpaceError,
} from "@/lib/space-authority.ts";
import {
  type Cell,
  cellRuntime,
  type IExtendedStorageTransaction,
  type Runtime,
  sendEvent,
  WebhookConfigSchema,
} from "@commonfabric/runner";
import {
  assertWebhookCellLinkRefPayload,
  linkRefFrom,
  linkRefPayload,
  linkRefPayloadFromString,
} from "@commonfabric/runner/shared";
const _logger = getLogger("webhooks.utils");

const WEBHOOK_ID_LENGTH = 20;
const WEBHOOK_SECRET_BYTES = 32;

// Base62 alphabet for generating IDs and secrets
const BASE62 = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

export interface WebhookRegistration {
  id: string;
  name: string;
  cellLink: string;
  secretHash: string;

  /** The space the webhook delivers to. */
  createdBy: string;

  /**
   * The verified DID that created the webhook, whose write grant on
   * `createdBy` each delivery checks again. Absent on every webhook made
   * before registrations recorded it, which no delivery admits.
   */
  creator?: string;

  createdAt: string;
  enabled: boolean;
}

function randomBase62(length: number): string {
  // Use rejection sampling to avoid modulo bias (256 % 62 != 0).
  // Discard bytes >= 248 (largest multiple of 62 <= 256) and redraw.
  const LIMIT = 248; // 62 * 4
  let result = "";
  while (result.length < length) {
    const bytes = crypto.getRandomValues(
      new Uint8Array((length - result.length) * 2),
    );
    for (const byte of bytes) {
      if (byte < LIMIT) {
        result += BASE62[byte % 62];
        if (result.length === length) break;
      }
    }
  }
  return result;
}

export function generateWebhookId(): string {
  return `wh_${randomBase62(WEBHOOK_ID_LENGTH)}`;
}

export function generateWebhookSecret(): {
  secret: string;
  hashPromise: Promise<string>;
} {
  const encoded = randomBase62(WEBHOOK_SECRET_BYTES);
  const secret = `whsec_${encoded}`;
  const hashPromise = sha256(secret);
  return { secret, hashPromise };
}

export async function verifyWebhookSecret(
  provided: string,
  storedHash: string,
): Promise<boolean> {
  const providedHash = await sha256(provided);

  // Timing-safe comparison
  const a = new TextEncoder().encode(providedHash);
  const b = new TextEncoder().encode(storedHash);
  if (a.length !== b.length) return false;

  let result = 0;
  for (let i = 0; i < a.length; i++) {
    result |= a[i] ^ b[i];
  }
  return result === 0;
}

// Compute entity ID for a webhook registration in toolshed's service space
/** A storage entity id in toolshed's service space. */
type EntityId = `of:${string}`;

export async function webhookEntityId(webhookId: string): Promise<EntityId> {
  return `of:${await sha256("cf:webhook:" + webhookId)}`;
}

// Compute entity ID for a per-space webhook index in toolshed's service space
async function spaceIndexEntityId(space: string): Promise<EntityId> {
  return `of:${await sha256("cf:webhooks-for:" + space)}`;
}

// Build a cell link targeting toolshed's own service space
function serviceCellLink(entityId: EntityId) {
  return linkRefFrom({
    id: entityId,
    space: identity.did(),
    path: ["webhooks"],
  });
}

// Parse a cell-link wire string (the `fcl1:` addressing-payload form) back into
// a link the runtime can resolve. The wire carries only the plain addressing
// payload; the link envelope is reconstructed locally via `linkRefFrom`.
function parseCellLink(cellLink: string) {
  const payload = linkRefPayloadFromString(cellLink);
  assertWebhookCellLinkRefPayload(payload);
  return linkRefFrom(payload);
}

// Read a cell from toolshed's service space, returning its value, or `null`
// for a cell never written.
// Throws on storage errors so callers can distinguish "not found" from "storage failure".
async function readServiceCell<T>(
  runtime: Runtime,
  entityId: EntityId,
): Promise<T | null> {
  const cell = runtime.getCellFromLink<T | null>(serviceCellLink(entityId));
  await cell.sync();
  await runtime.storageManager.synced();
  return cell.get() ?? null;
}

// Write a value to a cell in toolshed's service space
async function writeServiceCell(
  runtime: Runtime,
  entityId: EntityId,
  value: unknown,
): Promise<void> {
  const cell = runtime.getCellFromLink(serviceCellLink(entityId));
  await cell.sync();
  await runtime.storageManager.synced();

  const { error } = await cellRuntime(cell).editWithRetry((tx) => {
    cell.withTx(tx).set(value);
  });
  if (error) throw error;
}

// Read a single webhook registration from toolshed's service space
export async function getRegistration(
  runtime: Runtime,
  webhookId: string,
): Promise<WebhookRegistration | null> {
  const entityId = await webhookEntityId(webhookId);
  return readServiceCell<WebhookRegistration>(runtime, entityId);
}

// Write a single webhook registration to toolshed's service space
export async function saveRegistration(
  runtime: Runtime,
  registration: WebhookRegistration,
): Promise<void> {
  const entityId = await webhookEntityId(registration.id);
  await writeServiceCell(runtime, entityId, registration);
}

// Null out a webhook registration
export async function deleteRegistration(
  runtime: Runtime,
  webhookId: string,
): Promise<void> {
  const entityId = await webhookEntityId(webhookId);
  await writeServiceCell(runtime, entityId, null);
}

/**
 * Writes the URL and secret to a pattern's confidential config cell, and
 * returns whether it did: it writes nothing where links stored in the cell
 * lead the write out of the space `cellLink` names.
 */
export async function writeConfidentialConfig(
  runtime: Runtime,
  cellLink: string,
  url: string,
  secret: string,
): Promise<boolean> {
  const parsedCellLink = parseCellLink(cellLink);
  let cell = runtime.getCellFromLink(parsedCellLink);
  if (!cell.schema) cell = cell.asSchema(WebhookConfigSchema);
  await cell.sync();
  await runtime.storageManager.synced();

  const { error } = await cellRuntime(cell).editWithRetry((tx) => {
    // Staged in every space it reaches, so that the check below, not the
    // transaction's refusal of a second space, decides; nothing it staged
    // outside the space commits.
    tx.enableMultiSpaceWrites?.();
    cell.withTx(tx).set({ url, secret });
    assertWritesConfinedTo(tx, cell.space);
  });
  if (
    error?.name === "StorageTransactionAborted" &&
    error.reason instanceof WriteOutsideSpaceError
  ) {
    return false;
  }
  if (error) throw error;
  return true;
}

/**
 * Helper for `sendToStream()`, which sends to `stream` in `tx` through `send`
 * and throws unless the send stays in the space `stream` names: the cell it
 * addresses, where a queued event goes, and every space it writes, as a send
 * that finds no stream at that cell writes its payload as a value. Read
 * through the transaction that sends, the links join its reads, so a link that
 * changes before the commit fails the commit rather than escaping the check.
 *
 * @throws WriteOutsideSpaceError when the send leaves the space.
 */
function sendConfined(
  stream: Cell<unknown>,
  tx: IExtendedStorageTransaction,
  send: () => void,
): void {
  const target = stream.withTx(tx).resolveAsCell();
  if (target.space !== stream.space) {
    throw new WriteOutsideSpaceError(
      `A send to a stream in \`${stream.space}\` reaches \`${target.space}\`.`,
    );
  }
  send();
  assertWritesConfinedTo(tx, stream.space);
}

// Per-space index of webhook IDs in toolshed's service space (for admin list)
export async function getServiceIndex(
  runtime: Runtime,
  space: string,
): Promise<string[]> {
  const entityId = await spaceIndexEntityId(space);
  const data = await readServiceCell<string[]>(runtime, entityId);
  return data ?? [];
}

/** The index of webhook IDs for `space`, as a synced cell. */
async function serviceIndexCell(
  runtime: Runtime,
  space: string,
): Promise<Cell<string[]>> {
  const entityId = await spaceIndexEntityId(space);
  const cell = runtime.getCellFromLink<string[]>(serviceCellLink(entityId));
  await cell.sync();
  await runtime.storageManager.synced();
  return cell;
}

/** The list held in `cell`, read through `tx`; an unwritten index is empty. */
function indexIds(
  cell: Cell<string[]>,
  tx: IExtendedStorageTransaction,
): string[] {
  const current = cell.withTx(tx).get();
  return Array.isArray(current) ? current : [];
}

/**
 * Stage adding `webhookId` to the index held in `cell` on `tx`, unless the
 * index already holds it. The list is read through `tx` so that the read
 * joins the commit's read set: a commit racing a concurrent change to the
 * index is rejected, and `editWithRetry` re-runs this against the list that
 * change produced rather than overwriting it.
 */
export function addToIndex(
  cell: Cell<string[]>,
  tx: IExtendedStorageTransaction,
  webhookId: string,
): void {
  const ids = indexIds(cell, tx);
  if (!ids.includes(webhookId)) {
    cell.withTx(tx).set([...ids, webhookId]);
  }
}

/**
 * Stage removing `webhookId` from the index held in `cell` on `tx`. The list
 * is read through `tx` for the same reason as in `addToIndex()`.
 */
export function removeFromIndex(
  cell: Cell<string[]>,
  tx: IExtendedStorageTransaction,
  webhookId: string,
): void {
  cell.withTx(tx).set(indexIds(cell, tx).filter((id) => id !== webhookId));
}

export async function addToServiceIndex(
  runtime: Runtime,
  space: string,
  webhookId: string,
): Promise<void> {
  const cell = await serviceIndexCell(runtime, space);
  const { error } = await cellRuntime(cell).editWithRetry((tx) =>
    addToIndex(cell, tx, webhookId)
  );
  if (error) throw error;
}

export async function removeFromServiceIndex(
  runtime: Runtime,
  space: string,
  webhookId: string,
): Promise<void> {
  const cell = await serviceIndexCell(runtime, space);
  const { error } = await cellRuntime(cell).editWithRetry((tx) =>
    removeFromIndex(cell, tx, webhookId)
  );
  if (error) throw error;
}

// Send incoming webhook payload to the target inbox stream.
// The cell must be schema with `asCell: ["stream"]` so .send() dispatches
// through the stream/handler system rather than being treated as a regular
// cell set.
export async function sendToStream(
  runtime: Runtime,
  cellLink: string,
  payload: unknown,
): Promise<void> {
  const parsedCellLink = parseCellLink(cellLink);
  const cell = runtime.getCellFromLink(parsedCellLink);
  const streamCell = cell.asSchema({ asCell: ["stream"] });
  await streamCell.sync();
  await runtime.storageManager.synced();

  if (runtime.experimental.serverExecution !== true) {
    // OFF arm: byte-for-byte today's behavior — the outer tx's commit
    // is the acknowledgment.
    const { error } = await cellRuntime(streamCell).editWithRetry((tx) =>
      sendConfined(streamCell, tx, () => streamCell.withTx(tx).send(payload))
    );
    if (error) throw error;
    return;
  }
  // Events-down: the durable acknowledgment rides the send's settle
  // callback (verdict blocker, 2026-08-12) — the outer tx carries NO
  // writes (the fire's one authored act is the queued event append),
  // so its commit alone would report a webhook delivery as successful
  // while the append was refused, offline, or its server-side handling
  // failed. The callback settles from the append + authoritative
  // consequence outcome; an error status there fails the delivery
  // loudly (the caller's HTTP timeout bounds an offline hold — a held
  // delivery beats a false 200 under at-least-once webhook semantics).
  const settled = new Promise<IExtendedStorageTransaction>(
    (resolve, reject) => {
      cellRuntime(streamCell).editWithRetry((tx) =>
        sendConfined(
          streamCell,
          tx,
          () => sendEvent(streamCell.withTx(tx), payload, resolve),
        )
      ).then(({ error }) => {
        if (error) reject(error);
      }, reject);
    },
  );
  const ackTx = await settled;
  const status = ackTx.status();
  if (status.status === "error") {
    throw new Error(
      `webhook delivery failed: ${status.error?.message ?? "send rejected"}`,
    );
  }
}

// Extract space DID from a serialized cell link. `parseCellLink` already
// guarantees a well-formed link (or throws), so this only needs the space.
export function extractSpaceFromCellLink(cellLink: string): string {
  const space = linkRefPayload(parseCellLink(cellLink)).space;
  if (!space) throw new Error("Cell link missing space");

  return space as string;
}

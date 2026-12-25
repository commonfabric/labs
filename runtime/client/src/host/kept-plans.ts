/**
 * The plans that a browser keeps between page loads, so that the server does
 * not send them again (`REPLICA-59`).
 *
 * A plan can contain the source text of a private pattern. The records are in
 * the store that holds the device's link, and one transaction replaces the
 * link and removes every plan. A page of an earlier link cannot add a plan
 * after that, because each write checks the link in its own transaction. It
 * also checks that no page has removed the plans of a space in the meantime.
 */

import { sha256 } from "@commonfabric/content-hash";

import type { Bytes } from "../protocol/binary.ts";
import { readPlanTable, writePlanTable } from "../protocol/plan-table.ts";
import { binaryRecords, recordBytes, type RecordChanges } from "./records.ts";

/** Lists the keys of the records with plans, the last used first. */
const listKey = "cf.row.plans";

/** Holds a random value, which changes when the plans of a space are removed. */
const removalKey = "cf.row.plans-removed";

/** The plans that a server lets one session name. A page uses up to 30. */
const maxPlans = 64;

/** The bytes of the plans that are kept for one space. */
const maxBytes = 1024 * 1024;

/** The spaces of which plans are kept. */
const maxSpaces = 16;

/** The device link that a person signs out by removing. */
export interface PlanOwner {
  /** The key of the record with the link. */
  readonly key: string;

  /** Whether that record is still the link that opened this session. */
  holds(record: unknown): boolean;
}

/** Whose plans these are, and of which space. */
export interface PlanReader {
  /** The deployment's identity. */
  readonly server: string;

  /** The session's principal. */
  readonly principal: string;

  /** The space of the page. */
  readonly space: string;
}

/** Reads the list of records. Anything else in its place is an empty list. */
function listed(record: unknown): string[] {
  return Array.isArray(record)
    ? record.filter((key) =>
      typeof key === "string" && key.startsWith(listKey + ".")
    )
    : [];
}

/** The checked plans of one record. */
interface Stored {
  readonly plans: ReadonlyMap<string, Bytes>;

  /** The value of `removalKey` when the record was read. */
  readonly removal: unknown;
}

/** Reads the record and drops each plan whose bytes do not have its hash. */
async function readStored(scope: object, key: string): Promise<Stored> {
  const [record, removal] = await binaryRecords(scope).transaction([
    key,
    removalKey,
  ]);
  let plans = new Map<string, Bytes>();
  try {
    if (recordBytes(record)) {
      plans = new Map(
        [...readPlanTable(record)].filter(([hash, bytes]) =>
          sha256(bytes).toHex() === hash
        ).slice(0, maxPlans),
      );
    }
  } catch (error) {
    console.warn("Cannot read the kept plans", error);
  }
  return { plans, removal };
}

/** Records that a page started to read before it knew its deployment. */
interface Preparation {
  /** Settles when the records are read, or cannot be read. */
  readonly ready: Promise<void>;

  /** The records by key, from when they are read until each is taken. */
  readonly records: Map<string, Stored>;
}

const prepared = new WeakMap<object, Preparation>();

/** Returns the prepared record of `key`, once. */
function takePrepared(scope: object, key: string) {
  const records = prepared.get(scope)?.records;
  const stored = records?.get(key);
  records?.delete(key);
  return stored;
}

/**
 * Starts to read the plans of the space that a page is about to open. The
 * page's connection can be ready before the page knows its deployment, and a
 * session names only plans that are read by then. The next `KeptPlans` of the
 * space takes them.
 *
 * `spaceOf` returns the space, given the record of the device's link.
 */
export function preparePlans(
  scope: object,
  linkKey: string,
  spaceOf: (link: unknown) => string | undefined,
): Promise<void> {
  const records = new Map<string, Stored>();
  const read = async () => {
    const [link, list] = await binaryRecords(scope).transaction([
      linkKey,
      listKey,
    ]);
    const space = spaceOf(link);
    const keys = listed(list).filter((key) => key.endsWith("." + space));
    await Promise.all(keys.map(async (key) => {
      records.set(key, await readStored(scope, key));
    }));
  };
  // A failure shows again where the plans are used.
  const ready = read().catch(() => {});
  prepared.set(scope, { ready, records });
  return ready;
}

/**
 * Removes the plans of every space, and applies `changes` in the same
 * transaction.
 */
export async function forgetPlans(
  scope: object,
  changes: readonly (readonly [string, unknown])[] = [],
): Promise<void> {
  prepared.delete(scope);
  await binaryRecords(scope).transaction([listKey], ([list]) => [
    ...listed(list).map((key) => [key, undefined] as const),
    [listKey, undefined],
    ...changes,
  ]);
}

/** The plans that one reader's pages of one space used last. */
export class KeptPlans {
  readonly #scope: object;
  readonly #owner: PlanOwner;
  readonly #key: string;
  readonly #loaded: Promise<void>;
  #plans: ReadonlyMap<string, Bytes> = new Map();
  #removal: unknown;
  #ended = false;

  /**
   * Constructs an instance that has the plans which `preparePlans()` has read,
   * or starts to read its record at once.
   */
  constructor(
    scope: object,
    { server, principal, space }: PlanReader,
    owner: PlanOwner,
  ) {
    this.#scope = scope;
    this.#owner = owner;
    this.#key = [listKey, server, principal, space].join(".");
    const stored = takePrepared(scope, this.#key);
    if (stored) this.#take(stored);
    this.#loaded = stored
      ? Promise.resolve()
      : this.#load().catch((error) =>
        console.warn("Cannot read the kept plans", error)
      );
  }

  /** Settles when the plans are read, or cannot be read. */
  get loaded(): Promise<void> {
    return this.#loaded;
  }

  /**
   * Returns the hashes of the plans that this instance has read and checked,
   * in increasing order.
   */
  hashes(): Bytes[] {
    return [...this.#plans.keys()].sort().map((hash) =>
      Uint8Array.fromHex(hash)
    );
  }

  /**
   * Returns a table of plans in which each plan has its bytes. The server
   * sends an empty byte string for a plan that `hashes()` named.
   *
   * @throws Error when the table names a plan that is not kept.
   */
  fill(table: Bytes): Bytes {
    const plans = readPlanTable(table);
    let filled = false;
    for (const [hash, bytes] of plans) {
      if (bytes.length) continue;
      const kept = this.#plans.get(hash);
      if (!kept) throw new Error("The server named a plan that is not kept");
      plans.set(hash, kept);
      filled = true;
    }
    return filled ? writePlanTable(plans) : table;
  }

  /**
   * Keeps the plans of a page, whose table has the bytes of each. Plans that
   * other pages of the space used stay as far as the bounds allow. This keeps
   * nothing if any page removed the plans of a space after this instance was
   * made, because the baseline can be older than the loss of access.
   */
  async keep(table: Bytes): Promise<void> {
    // The baseline's buffer goes to the worker before the read below ends.
    const used = readPlanTable(table.slice());
    await this.#loaded;
    if (this.#ended) return;
    const added = [...used.keys()].some((hash) => !this.#plans.has(hash));
    const plans = new Map<string, Bytes>();
    let bytes = 0;
    for (const [hash, plan] of [...used, ...this.#plans]) {
      if (plans.size === maxPlans) break;
      if (plans.has(hash) || bytes + plan.length > maxBytes) continue;
      plans.set(hash, plan);
      bytes += plan.length;
    }
    const key = this.#key;
    const change = ([link, list, removal]: unknown[]): RecordChanges => {
      if (
        this.#ended || !this.#owner.holds(link) || removal !== this.#removal
      ) return [];
      const before = listed(list);
      if (!added && before[0] === key) return [];
      const keys = [key, ...before.filter((other) => other !== key)];
      return [
        [listKey, keys.slice(0, maxSpaces)],
        ...keys.slice(maxSpaces).map((other) => [other, undefined] as const),
        ...(added ? [[key, writePlanTable(plans)] as const] : []),
      ];
    };
    await binaryRecords(this.#scope).transaction(
      [this.#owner.key, listKey, removalKey],
      change,
    );
  }

  /**
   * Removes the plans of this space, and keeps none from now on. `fill()`
   * still has the plans that the open session named.
   */
  async forgetSpace(): Promise<void> {
    this.#ended = true;
    const key = this.#key;
    await binaryRecords(this.#scope).transaction([listKey], ([list]) => [
      [listKey, listed(list).filter((other) => other !== key)],
      [key, undefined],
      [removalKey, crypto.randomUUID()],
    ]);
  }

  /** Removes the plans of every space, and keeps none from now on. */
  async forget(): Promise<void> {
    this.#ended = true;
    await forgetPlans(this.#scope);
  }

  #take({ plans, removal }: Stored) {
    this.#plans = plans;
    this.#removal = removal;
  }

  /** Reads the record, unless a preparation is already doing it. */
  async #load() {
    await prepared.get(this.#scope)?.ready;
    this.#take(
      takePrepared(this.#scope, this.#key) ??
        await readStored(this.#scope, this.#key),
    );
  }
}

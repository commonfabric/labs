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

/** Holds removal tokens for the device and for individual spaces. */
const removalKey = "cf.row.plans-removed";

/** The plans that a server lets one session name. A page uses up to 30. */
const maxPlans = 64;

/** The bytes of the plans that are kept for one space. */
const maxBytes = 1024 * 1024;

/** The spaces of which plans are kept. */
const maxSpaces = 16;

/** The device link that a person signs out by removing. */
export interface PlanOwner {
  /** The keys of the records that say what the link is. */
  readonly keys: readonly string[];

  /** Whether those records still have the link that opened this session. */
  holds(records: readonly unknown[]): boolean;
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

/** A device-wide removal supersedes the individual spaces' tokens. */
function token(removals: unknown, key: string): unknown {
  return removals instanceof Map
    ? removals.get(key) ?? removals.get(listKey)
    : undefined;
}

/** The checked plans of one record. */
interface Stored {
  readonly plans: ReadonlyMap<string, Bytes>;

  /** The value of `removalKey` when the record was read. */
  readonly removal: unknown;
}

/** Reads the record and drops each plan whose bytes do not have its hash. */
async function readStored(scope: object, key: string): Promise<Stored> {
  const [record, removal] = await binaryRecords(scope).readAll([
    key,
    removalKey,
  ]);
  return { plans: checkedPlans(record), removal: token(removal, key) };
}

/** Returns only intact plans, within the bounds of one space. */
function checkedPlans(record: unknown): Map<string, Bytes> {
  const plans = new Map<string, Bytes>();
  let remaining = maxBytes;
  try {
    if (recordBytes(record)) {
      for (const [hash, bytes] of readPlanTable(record)) {
        if (bytes.length > remaining || sha256(bytes).toHex() !== hash) {
          continue;
        }
        plans.set(hash, bytes);
        remaining -= bytes.length;
        if (plans.size === maxPlans) break;
      }
    }
  } catch (error) {
    console.warn("Cannot read the kept plans", error);
  }
  return plans;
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
 * `spaceOf` returns the space, given the records of `linkKeys`, which say what
 * the device's link is.
 */
export function preparePlans(
  scope: object,
  linkKeys: readonly string[],
  spaceOf: (link: readonly unknown[]) => string | undefined,
): Promise<void> {
  const records = new Map<string, Stored>();
  const read = async () => {
    const [list, ...link] = await binaryRecords(scope).readAll([
      listKey,
      ...linkKeys,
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
 * Changes the records of `linkKeys`, which say what the device's link is, and
 * removes the plans of every space in the same transaction, unless they still
 * belong to the link.
 *
 * `change` returns the new records in the order of `linkKeys`, and whether the
 * plans stay.
 */
export async function updatePlanOwner(
  scope: object,
  linkKeys: readonly string[],
  change: (
    link: readonly unknown[],
  ) => { link: readonly unknown[]; plansStay: boolean },
): Promise<void> {
  await binaryRecords(scope).transaction(
    [listKey, ...linkKeys],
    ([list, ...before]) => {
      const { link, plansStay } = change(before);
      const changes = linkKeys.map((key, i) => [key, link[i]] as const);
      if (plansStay) return changes;
      prepared.delete(scope);
      return [...changes, ...clearPlans(list), [removalKey, undefined]];
    },
  );
}

/** Deletes all the listed tables and their index together. */
function clearPlans(list: unknown): RecordChanges {
  return [
    ...listed(list).map((key) => [key, undefined] as const),
    [listKey, undefined],
  ];
}

/** Removes the plans of every space, even when the device link stays. */
export async function forgetPlans(
  scope: object,
  owner?: PlanOwner,
): Promise<void> {
  await binaryRecords(scope).transaction(
    [listKey, ...owner?.keys ?? []],
    ([list, ...link]) => {
      if (owner && !owner.holds(link)) return [];
      prepared.delete(scope);
      return [
        ...clearPlans(list),
        [removalKey, new Map([[listKey, crypto.randomUUID()]])],
      ];
    },
  );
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
   * nothing if any page removed the plans of this space after this instance was
   * made, because the baseline can be older than the loss of access.
   */
  async keep(table: Bytes): Promise<void> {
    // The baseline's buffer goes to the worker before the read below ends.
    const used = checkedPlans(table.slice());
    if (!used.size) return;
    await this.#loaded;
    if (this.#ended) return;
    const key = this.#key;
    const change = (
      [list, removal, record, ...link]: unknown[],
    ): RecordChanges => {
      if (
        this.#ended || !this.#owner.holds(link) ||
        token(removal, key) !== this.#removal
      ) return [];
      // Another page can add or evict plans while this session is open.
      const stored = checkedPlans(record);
      const plans = new Map<string, Bytes>();
      let remaining = maxBytes;
      for (const [hash, plan] of [...used, ...stored]) {
        if (plans.has(hash) || plan.length > remaining) continue;
        plans.set(hash, plan);
        remaining -= plan.length;
        if (plans.size === maxPlans) break;
      }
      if (!plans.size) return [];
      const order = [...stored.keys()];
      const changed = plans.size !== stored.size ||
        [...plans.keys()].some((hash, i) => hash !== order[i]);
      const before = listed(list);
      if (!changed && before[0] === key) return [];
      const keys = [key, ...before.filter((other) => other !== key)];
      return [
        [listKey, keys.slice(0, maxSpaces)],
        ...keys.slice(maxSpaces).map((other) => [other, undefined] as const),
        ...(changed ? [[key, writePlanTable(plans)] as const] : []),
      ];
    };
    await binaryRecords(this.#scope).transaction(
      [listKey, removalKey, key, ...this.#owner.keys],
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
    prepared.delete(this.#scope);
    await binaryRecords(this.#scope).transaction(
      [listKey, removalKey],
      ([list, removal]) => {
        const tokens = removal instanceof Map ? removal : new Map();
        tokens.set(key, crypto.randomUUID());
        // Bound the history of refusals. When it fills, bar all older
        // sessions from writing without deleting any other space's plans.
        if (tokens.size > maxSpaces) {
          tokens.clear();
          tokens.set(listKey, crypto.randomUUID());
        }
        return [
          [listKey, listed(list).filter((other) => other !== key)],
          [key, undefined],
          [removalKey, tokens],
        ];
      },
    );
  }

  /** Removes the plans of every space, and keeps none from now on. */
  async forget(): Promise<void> {
    this.#ended = true;
    await forgetPlans(this.#scope, this.#owner);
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

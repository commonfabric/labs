/** Traverses visible view nodes under the same read schemas as their components. */

import type { JSONSchema } from "@commonfabric/api";
import type { ScopeKeyIdentity, ViewInterest } from "@commonfabric/memory/v2";
import {
  isObjectNotArray,
  isObjectOrArray,
} from "@commonfabric/js-values/types";

import { type Cell, deepTraverse, isCell } from "./cell.ts";
import { ContextualFlowControl } from "./cfc.ts";
import {
  componentReadContracts,
  componentReadSchema,
} from "./component-read-contract.ts";
import { type NormalizedFullLink, toMemorySpaceAddress } from "./link-utils.ts";
import { sortAndCompactPaths } from "./reactive-dependencies.ts";
import type { Runtime } from "./runtime.ts";
import { txToReactivityLog } from "./scheduler/reactivity.ts";
import { SchedulerTriggerIndex } from "./scheduler/trigger-index.ts";
import type { Action, SpaceScopeAndURI } from "./scheduler/types.ts";
import { rendererVDOMSchema } from "./schemas.ts";
import { UI } from "./shared.ts";
import type {
  IMemorySpaceAddress,
  StorageNotification,
} from "./storage/interface.ts";
import { getTransactionReadActivities } from "./storage/transaction-inspection.ts";

/** Observed renderer reads, directly writable bindings, and visible handlers. */
export type ViewRenderReads = {
  /** Whether another viewer may replay these observations at the same roots. */
  shareable: boolean;
  reads: IMemorySpaceAddress[];
  shallowReads: IMemorySpaceAddress[];
  bindings: IMemorySpaceAddress[];
  streams: NormalizedFullLink[];
};

/**
 * What the walk found at one visible cell, read under the renderer's schema:
 * the reads its own node made, the bindings and handlers it declared, and
 * the cells its node holds, which the walk visits in turn.
 */
type WalkedCell = ViewRenderReads & {
  children: NormalizedFullLink[];
  /** The reader the memo's index knows this cell's reads by. */
  reader: Action;
  /** Each read's key, in `reads` order, as `addressKey` writes it. */
  readKeys: string[];
  /** Each shallow read's key, in `shallowReads` order. */
  shallowReadKeys: string[];
  /** Each child's key, in `children` order, as `linkKey` writes it. */
  childKeys: string[];
};

/** Names one read address: its space, scope, document, and path. */
const addressKey = (read: IMemorySpaceAddress): string =>
  JSON.stringify([read.space, read.scope ?? "space", read.id, ...read.path]);

/** Names one visible cell: the memo's key for it, and the walk's. */
const linkKey = (link: NormalizedFullLink): string =>
  JSON.stringify([link.space, link.scope, link.id, ...link.path]);

/**
 * Keeps what a walk found at each visible cell, under one viewing identity,
 * until a storage notification changes a path that cell read. A walk given
 * the memo reads only the cells it holds nothing for, and takes the rest from
 * it, so a change to a few values the UI shows costs the walk those cells
 * rather than the whole tree. The index matches changes the way the
 * scheduler matches an action's reads: by path, under the identity's scoped
 * documents. A cell the latest walk did not reach is forgotten with it.
 */
export class ViewRenderWalkMemo {
  #index: SchedulerTriggerIndex;
  #entries = new Map<string, {
    cell: WalkedCell;
    /** The documents the index holds this cell's reader under. */
    entities: Iterable<SpaceScopeAndURI>;
  }>();
  #keysByReader = new Map<Action, string>();
  #walked = 0;
  #render: ViewRenderReads | undefined;

  constructor(identity: ScopeKeyIdentity) {
    this.#index = new SchedulerTriggerIndex(() => identity);
  }

  /** The cells walked, as opposed to replayed, since construction. */
  get accessForTestingOnly(): {
    readonly walked: number;
    readonly size: number;
  } {
    return { walked: this.#walked, size: this.#entries.size };
  }

  /** The complete result while every cell contributing to it is still valid. */
  get render(): ViewRenderReads | undefined {
    return this.#render;
  }

  /** Replays a cached cell, indexing a peer's identity-free reads locally. */
  get(key: string, peer?: ViewRenderWalkMemo): WalkedCell | undefined {
    const own = this.#entries.get(key);
    if (own !== undefined || peer === undefined) return own?.cell;
    const other = peer.#entries.get(key)?.cell;
    if (!other?.shareable) return undefined;
    this.#indexCell(key, other);
    return other;
  }

  set(key: string, cell: WalkedCell): void {
    this.#walked++;
    this.#delete(key);
    this.#indexCell(key, cell);
  }

  /** Keeps the complete result under the dependencies of its reached cells. */
  finish(reached: ReadonlySet<string>, render: ViewRenderReads): void {
    for (const key of this.#entries.keys()) {
      if (!reached.has(key)) this.#delete(key);
    }
    // A notification during a read can already have removed a reached cell.
    this.#render = this.#entries.size === reached.size ? render : undefined;
  }

  /** Forgets every cell whose reads the notification's changes touch. */
  notify(notification: StorageNotification): void {
    if (notification.type === "reset") {
      this.clear();
      return;
    }
    for (const change of notification.changes) {
      const { triggeredActions } = this.#index.collectTriggeredActionsForChange(
        notification.space,
        change,
      );
      for (const reader of triggeredActions) {
        const key = this.#keysByReader.get(reader);
        if (key !== undefined) this.#delete(key);
      }
    }
  }

  clear(): void {
    this.#render = undefined;
    this.#entries.clear();
    this.#keysByReader.clear();
    this.#index.clear();
  }

  #indexCell(key: string, cell: WalkedCell): void {
    const { entities } = this.#index.addActionReads(
      cell.reader,
      sortAndCompactPaths(cell.reads),
      sortAndCompactPaths(cell.shallowReads, false),
    );
    this.#entries.set(key, { cell, entities });
    this.#keysByReader.set(cell.reader, key);
  }

  #delete(key: string): void {
    const entry = this.#entries.get(key);
    if (entry === undefined) return;
    this.#render = undefined;
    this.#entries.delete(key);
    this.#keysByReader.delete(entry.cell.reader);
    this.#index.removeActionFromEntities(entry.cell.reader, entry.entities);
  }
}

/**
 * Reads only the visible tree and its component-declared property
 * projections. With a memo, a cell the memo holds is taken from it; every
 * other cell is read and recorded there. A peer memo can supply a cell
 * whose own observations and references belong entirely to the space.
 */
export function collectViewRenderReads(
  runtime: Runtime,
  space: NormalizedFullLink["space"],
  view: ViewInterest,
  identity: ScopeKeyIdentity,
  memo?: ViewRenderWalkMemo,
  peer?: ViewRenderWalkMemo,
): ViewRenderReads {
  const reads: IMemorySpaceAddress[] = [];
  const shallowReads: IMemorySpaceAddress[] = [];
  const bindings: IMemorySpaceAddress[] = [];
  const streams: NormalizedFullLink[] = [];
  // A document two cells read is reported once, as one transaction's log
  // reports it; the consumers sort and compact what they need themselves.
  const seenReads = new Set<string>();
  const seenShallowReads = new Set<string>();
  const addReads = (
    into: IMemorySpaceAddress[],
    seen: Set<string>,
    cellReads: readonly IMemorySpaceAddress[],
    keys: readonly string[],
  ) => {
    for (let index = 0; index < cellReads.length; index++) {
      if (seen.has(keys[index])) continue;
      seen.add(keys[index]);
      into.push(cellReads[index]);
    }
  };

  const reached = new Set<string>();
  let shareable = true;

  function visitCell(link: NormalizedFullLink, key: string): void {
    if (reached.has(key)) return;
    reached.add(key);
    let cell = memo?.get(key, link.space === space ? peer : undefined);
    if (cell === undefined) {
      cell = walkCell(runtime, link, identity);
      memo?.set(key, cell);
    }
    if (!cell.shareable || link.space !== space) shareable = false;
    addReads(reads, seenReads, cell.reads, cell.readKeys);
    addReads(
      shallowReads,
      seenShallowReads,
      cell.shallowReads,
      cell.shallowReadKeys,
    );
    for (const binding of cell.bindings) bindings.push(binding);
    for (const stream of cell.streams) streams.push(stream);
    for (let index = 0; index < cell.children.length; index++) {
      visitCell(cell.children[index], cell.childKeys[index]);
    }
  }

  for (const root of view.query.roots) {
    const link: NormalizedFullLink = {
      space,
      id: root.id as NormalizedFullLink["id"],
      scope: root.scope ?? "space",
      path: root.selector.path,
    };
    visitCell(link, linkKey(link));
  }
  const render = { reads, shallowReads, bindings, streams, shareable };
  memo?.finish(reached, render);
  return render;
}

/**
 * A reader for the memo's index to know one walked cell by. It is made here
 * and not where the cell is walked: a function made in that scope would keep
 * the scope's variables for as long as the memo keeps it, the walk's
 * transaction among them.
 */
const newReader = (): Action => () => {};

/**
 * Reads one visible cell's node under the renderer's schema, in a
 * transaction of its own so that the reads recorded are that node's alone,
 * and collects the cells the node holds without reading them.
 */
function walkCell(
  runtime: Runtime,
  link: NormalizedFullLink,
  identity: ScopeKeyIdentity,
): WalkedCell {
  const tx = runtime.readTx();
  tx.tx.scopeKeyIdentity = identity;
  const bindings: IMemorySpaceAddress[] = [];
  const streams: NormalizedFullLink[] = [];
  const children: NormalizedFullLink[] = [];
  const seenObjects = new WeakSet<object>();

  function readProperty(
    cell: Cell<unknown>,
    schema: JSONSchema | undefined,
  ): void {
    const value = cell.asSchema(schema).get({ traverseCells: true });
    if (schema === undefined || ContextualFlowControl.isTrueSchema(schema)) {
      deepTraverse(value);
    }
  }

  function visit(value: unknown): void {
    if (isCell(value)) {
      children.push(value.getAsNormalizedFullLink());
      return;
    }
    if (Array.isArray(value)) {
      for (const child of value) visit(child);
      return;
    }
    if (!isObjectNotArray(value) || seenObjects.has(value)) return;
    seenObjects.add(value);
    if (UI in value) visit(value[UI]);
    if (value.type !== "vnode" || typeof value.name !== "string") return;
    // `rendererVDOMSchema` reads `props` as a cell.
    const propsCell = isCell(value.props) ? value.props.withTx(tx) : undefined;
    const props = propsCell?.get();
    if (propsCell !== undefined && isObjectNotArray(props)) {
      for (const [name, prop] of Object.entries(props)) {
        const binding = name.startsWith("$");
        const event = name.startsWith("on");
        const property = binding ? name.slice(1) : name;
        // A prop that is itself a nested render's reference is read by that
        // render, which the walk does not follow.
        const contract = componentReadContracts[value.name]?.[property];
        const schema = contract?.renders?.some((path) => path.length === 0)
          ? undefined
          : contract?.schema;
        if (binding || event) {
          const slot = isCell(prop) ? prop.withTx(tx) : propsCell.key(name);
          const source = slot.resolveAsCell();
          const link = source.getAsNormalizedFullLink();
          streams.push(link);
          if (binding) bindings.push(toMemorySpaceAddress(link));
          if (schema !== undefined) {
            readProperty(
              source,
              componentReadSchema(value.name, property, link.schema, props),
            );
          }
        } else if (isCell(prop)) {
          readProperty(prop.withTx(tx), schema ?? true);
        } else if (
          name !== "style" && isObjectOrArray(prop)
        ) {
          // The worker renderer deep-resolves ordinary object/array props.
          readProperty(propsCell.key(name), true);
        }
      }
    }
    if (isCell(value.children)) {
      const childNodes = (value.children as Cell<unknown>).withTx(tx).get();
      if (Array.isArray(childNodes)) {
        for (const child of childNodes) visit(child);
      }
    } else visit(value.children);
  }

  try {
    visit(
      runtime.getCellFromLink(link, rendererVDOMSchema, tx).get(),
    );
    const log = txToReactivityLog(tx);
    // Identity checks include raw reads that scheduling omits, such as CFC
    // verifier reads. The resolver records dependencies on the slots it
    // follows and on missing targets in the scheduler log.
    const inSpace = (
      address: { space: string; scope?: string; scopeKey?: string },
    ) =>
      address.space === link.space &&
      (address.scope === undefined || address.scope === "space") &&
      (address.scopeKey === undefined || address.scopeKey === "space");
    let shareable = inSpace(link) && children.every(inSpace) &&
      bindings.every(inSpace) && streams.every(inSpace) &&
      log.reads.every(inSpace) && log.shallowReads.every(inSpace);
    if (shareable) {
      for (const read of getTransactionReadActivities(tx)) {
        if (!inSpace(read)) {
          shareable = false;
          break;
        }
      }
    }
    return {
      reads: log.reads,
      shallowReads: log.shallowReads,
      bindings,
      streams,
      children,
      shareable,
      reader: newReader(),
      readKeys: log.reads.map(addressKey),
      shallowReadKeys: log.shallowReads.map(addressKey),
      childKeys: children.map(linkKey),
    };
  } finally {
    tx.clearReadOnly?.();
    tx.abort("view traversal complete");
  }
}

/** Projects the session's resolved exports as POSIX directories and files. */

import {
  type Authority,
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/client/address";
import {
  type Bytes,
  type Column,
  decodeRows,
  type Described,
  type EventMessage,
  type EventOutcome,
  FrameWriter,
  type InterfaceExport,
  type ReasonClass,
  type RowDelivery,
  type SourceBundle,
} from "@commonfabric/client/protocol";
import { utf8Compare } from "@commonfabric/text/utf8";

import { parseDid } from "../../client/src/identity/mod.ts";
import { journal, type Write } from "./journal.ts";
import {
  MountError,
  MountSession,
  type RowPeer,
  viewError,
  ViewRefused,
} from "./peer.ts";
import { argumentsFor, json, visible } from "./values.ts";

interface Target {
  space: string;
  instance: string;
  description: Described;
}
interface Row {
  label?: Bytes;
  fields: Map<number, Column>;
}
// Each row can require a placement and an update within the wire edit limit.
const pageSize = 16384;
const encoder = new TextEncoder();
const labelName = "user.cf.label";
const errors = {
  invalid: "EINVAL",
  "not-found": "ENOENT",
  expired: "EINVAL",
  "stale-render": "EINVAL",
  dependency: "EAGAIN",
  handler: "EACCES",
  policy: "EACCES",
  guard: "EACCES",
  evidence: "EACCES",
  budget: "EAGAIN",
  unavailable: "EAGAIN",
  role: "EACCES",
  session: "EACCES",
  unsupported: "ENOTSUP",
  unknown: "EACCES",
} as const satisfies Record<ReasonClass, MountError["code"]>;

function checkOutcome(result: EventOutcome) {
  switch (result.kind) {
    case "committed":
      return;
    case "rejected":
    case "refused":
      throw new MountError(errors[result.reason.class], result);
    case "fault":
    case "unknown":
      throw new MountError("EIO", result);
    case "undisclosed":
      throw new MountError("EACCES", result);
    default:
      throw new MountError("EAGAIN", result);
  }
}

function safe(name: string) {
  return name !== "" && name !== "." && name !== ".." && !name.includes("/") &&
    !name.includes("\0");
}

/** Maintains row identity across field edits and discards it on a new baseline. */
class View {
  readonly rows = new Map<string, Row>();
  label?: Bytes;
  error?: MountError;
  apply(packet: RowDelivery, first: boolean, changed: (id: string) => void) {
    if (this.error && !first) return;

    this.error = undefined;
    if (first) {
      for (const id of this.rows.keys()) changed(id);
      this.rows.clear();
      this.label = undefined;
    }
    for (const edit of packet.edits) {
      if (edit.kind === "existence") {
        this.label = edit.label;
        for (const id of this.rows.keys()) changed(id);
        continue;
      }
      const id = edit.id;
      if (edit.kind === "remove") {
        this.rows.delete(id);
        changed(id);
        continue;
      }
      const row = this.rows.get(id) ?? { fields: new Map<number, Column>() };
      if (edit.kind === "update") {
        if (edit.label) row.label = edit.label;
        for (const [key, column] of edit.fields) {
          if (column) row.fields.set(key, column);
          else row.fields.delete(key);
        }
      } else if (this.rows.has(id)) continue;
      this.rows.set(id, row);
      changed(id);
    }
  }
}

type FileNode = { kind: "file"; text: string; label?: string };
/** A source read pins both the other modules and the revision guard. */
type SourceFile = {
  kind: "source";
  text: string;
  space: string;
  instance: string;
  module: string;
  bundle: SourceBundle;
  revision?: bigint;
};
type Node = FileNode | SourceFile | { kind: "link"; text: string } | {
  kind: "directory";
  entries: string[];
} | {
  kind: "verb";
  target: Target;
  verb: InterfaceExport & { kind: "verb" };
};
type Pending = { event: Write; path: string; handle: bigint };
function directory(entries: string[]): Node {
  return { kind: "directory", entries };
}

/** Mount settings shared by a signed connection and any replacement connection. */
export interface MountOptions {
  authority: Authority;
  spaces: readonly string[];
  reopen?: () => Promise<RowPeer>;
  invalidate?: (path: string) => void;
  clientEventId?: () => string;
  /** Private state for startup recovery. */
  journalDirectory?: string;
}

/** Each instance belongs to exactly one principal, deployment, and session scope. */
export class RowMountVfs {
  readonly #options: MountOptions;
  readonly #binding: string;
  readonly #journal?: ReturnType<typeof journal>;
  readonly #pins = new Map<
    bigint,
    { path: string; revision?: bigint; instance: string }
  >();
  readonly #sources = new Map<
    string,
    { revision?: bigint; instance: string }
  >();
  readonly #recovered = new Map<string, { did: string; result: unknown }>();
  readonly #unsettled = new Map<string, Pending>();

  /**
   * Unsettled events that this session answered in a way that this client does
   * not know. It does not send them again in this session (CONN-28).
   */
  readonly #unclear = new Set<string>();
  readonly #outcomes = new Map<bigint, Map<string, EventOutcome>>();
  readonly #views = new Map<string, Promise<View>>();
  readonly #seeds = new Map<string, Promise<number>>();
  #session: MountSession;
  #opening?: Promise<void>;
  #closed = false;
  #bootstrap: RowPeer["bootstrap"];

  constructor(peer: RowPeer, options: MountOptions) {
    this.#options = options;
    this.#binding = peer.binding;
    if (options.journalDirectory) {
      this.#journal = journal(options.journalDirectory, peer.binding);
      for (const record of this.#journal.load()) {
        const did = record.path.split("/")[1];
        if (
          options.spaces.includes(did) &&
          parseDid(did)?.toHex() === record.event.space
        ) this.#unsettled.set(record.event.clientEventId, record);
      }
    }
    this.#bootstrap = peer.bootstrap;
    this.#session = new MountSession(peer, () => this.#reset());
  }

  /** Stable event IDs available for explicit recovery. */
  get unsettled() {
    return Array.from(this.#unsettled.keys());
  }

  /** Reconciles interrupted invocations by query. Saves use their own
   * idempotent receipt index and must repeat the identical guarded bundle. */
  async recover() {
    for (const [id, pending] of this.#unsettled) {
      const { event, path } = pending;
      const did = path.split("/")[1];
      try {
        this.#session.check();
        if (event.kind === "save") {
          await this.#settle(pending);
          continue;
        }
        const state = this.#unclear.has(id)
          ? { kind: "unknown" } as const
          : await this.#session.outcome(event);
        this.#session.check();
        if (state.kind === "unknown") this.#unclear.add(id);
        if (state.kind === "found") {
          const receipt = { ...state.outcome, clientEventId: id };
          this.#record(pending, receipt);
          this.#recovered.set(id, { did, result: receipt });
        } else {
          this.#recovered.set(id, {
            did,
            result: { ...state, createdAtMs: event.createdAtMs },
          });
        }
      } catch (error) {
        if (!(error instanceof MountError)) throw error;
        if (!this.#unsettled.has(id)) continue;
        this.#recovered.set(id, {
          did,
          result: error.outcome ?? { kind: "unsettled", error: error.code },
        });
      }
    }
  }

  /** Replaces only a connection with identical authority and read bounds. */
  reconnect(peer: RowPeer) {
    if (this.#closed || peer.binding !== this.#binding) {
      peer.close();
      throw new MountError("EACCES");
    }
    this.#session.close();
    this.#unclear.clear();
    this.#bootstrap = peer.bootstrap;
    this.#session = new MountSession(peer, () => this.#reset());
  }

  /** Releases streams and prevents reopening after unmount. */
  close() {
    this.#closed = true;
    this.#session.close();
  }

  /** Drops receipts associated with a closed file handle. */
  release(handle: bigint) {
    this.#outcomes.delete(handle);
    this.#pins.delete(handle);
  }

  /** Lists only entries accessible to this session. */
  async readdir(path: string) {
    const node = await this.#node(path);
    if (node.kind !== "directory") throw new MountError("ENOTDIR");
    return node.entries;
  }

  /** Returns POSIX type, owner permissions, and UTF-8 length. */
  async getattr(path: string, handle = 0n) {
    const node = await this.#node(path);
    if (node.kind === "directory") return { mode: 0o40500, size: 0 };
    let size = encoder.encode(this.#text(node, path, handle)).length;
    // Some kernels ask for the inode size without supplying a file handle.
    // Allow each live receipt to fit while reads stay local to the handle.
    if (node.kind === "verb" && handle === 0n) {
      for (const receipts of this.#outcomes.values()) {
        const outcome = receipts.get(node.target.instance + path);
        if (outcome) {
          size = Math.max(size, encoder.encode(json(outcome)).length);
        }
      }
    }
    return {
      mode: node.kind === "link" ? 0o120500 : node.kind === "verb" ||
          node.kind === "source" && node.revision !== undefined
        ? 0o100600
        : 0o100400,
      size,
    };
  }

  /** Reads one row, output, or the last receipt for this handle. */
  async read(path: string, handle = 0n) {
    const node = await this.#node(path);
    if (node.kind === "directory") throw new MountError("EISDIR");
    if (node.kind === "source") {
      const pin = { instance: node.instance, revision: node.revision };
      this.#sources.set(path, pin);
      if (handle) this.#pins.set(handle, { path, ...pin });
    }
    return this.#text(node, path, handle);
  }

  /** Returns the canonical address carried by a reference field. */
  async readlink(path: string) {
    const node = await this.#node(path);
    if (node.kind !== "link") throw new MountError("EINVAL");
    return node.text;
  }

  /** Lists attributes only on delivered values. */
  async listxattr(path: string) {
    const node = await this.#node(path);
    return node.kind === "file" && node.label ? [labelName] : [];
  }

  /** Exposes resolved label evidence and the corresponding declared derivations. */
  async getxattr(path: string, name: string) {
    const node = await this.#node(path);
    if (node.kind !== "file" || !node.label || name !== labelName) {
      throw new MountError("ENODATA");
    }
    return node.label;
  }

  /** Sends exactly one event and returns the byte count only on commitment. */
  async write(path: string, input: string | Bytes, handle = 0n) {
    const node = await this.#node(path);
    const bytes = typeof input === "string" ? encoder.encode(input) : input;
    if (node.kind === "source") {
      const pin = this.#pins.get(handle);
      const source = pin?.path === path ? pin : this.#sources.get(path) ?? node;
      if (source.revision === undefined) throw new MountError("EROFS");
      if (
        source.instance !== node.instance || source.revision !== node.revision
      ) throw new MountError("EAGAIN");
      const modules = new Map(node.bundle.modules);
      modules.set(node.module, bytes.slice());
      const event: Write = {
        kind: "save",
        requestId: 1,
        clientEventId: this.#id(),
        createdAtMs: BigInt(Date.now()),
        space: node.space,
        bundle: {
          entry: node.bundle.entry,
          modules,
          lock: node.bundle.lock,
        },
        lockMode: "update",
        condition: { kind: "expectedRevision", revision: source.revision },
      };
      await this.#submit({ path, handle, event });
      this.#sources.delete(path);
      this.#pins.delete(handle);
      return bytes.length;
    }
    if (node.kind !== "verb") throw new MountError("EROFS");
    const { verb, target } = node;
    let args: Bytes;
    try {
      args = argumentsFor(
        verb.event,
        JSON.parse(new TextDecoder("utf-8", { fatal: true }).decode(bytes)),
      );
    } catch {
      throw new MountError("EINVAL");
    }
    const clientEventId = this.#id();
    const event: EventMessage = {
      kind: "event",
      clientEventId,
      createdAtMs: Date.now(),
      space: target.space,
      instance: target.instance,
      handler: verb.id,
      planHash: target.description.planHash,
      arguments: args,
      dependencies: [],
      sessionValues: new Uint8Array(),
    };
    await this.#submit({ path, handle, event });
    return bytes.length;
  }

  #id() {
    return this.#options.clientEventId?.() ??
      crypto.getRandomValues(new Uint8Array(32)).toHex();
  }

  async #submit(pending: Pending) {
    const { event, path } = pending;
    const { clientEventId } = event;
    if (this.#unsettled.has(clientEventId)) throw new MountError("EAGAIN");
    this.#journal?.put(path, event);
    this.#unsettled.set(clientEventId, pending);
    const session = this.#session;
    try {
      await this.#settle(pending);
    } catch (error) {
      if (
        !session.disconnected || !this.#options.reopen || this.#closed ||
        !(error instanceof MountError) || error.outcome
      ) throw error;
      // One reconnect per write. A second loss leaves the original event for recovery.
      await this.retry(clientEventId);
    }
  }

  /** Re-establishes the session identifier before resending the original message. */
  async retry(id: string) {
    const pending = this.#unsettled.get(id);
    if (!pending) throw new MountError("ENOENT");
    const { event } = pending;
    const did = pending.path.split("/")[1];
    await this.#ensureConnected();
    this.#session.check();
    if (this.#unclear.has(id)) throw new MountError("EIO");
    if (event.kind === "save") return await this.#settle(pending);
    const found = await this.#session.resolve(
      this.#address(did, event.instance),
    );
    if (found.entity !== event.instance || found.space !== event.space) {
      throw new MountError("EACCES");
    }
    this.#session.check();
    if (this.#unsettled.get(id) !== pending) throw new MountError("ENOENT");
    return await this.#settle(pending);
  }

  /** A path deletion cannot stand in for a verb. */
  unlink(_path: string): never {
    throw new MountError("EROFS");
  }
  /** Name changes require an exported verb. */
  rename(_from: string, _to: string): never {
    throw new MountError("EROFS");
  }
  /** Directories are server projections. */
  mkdir(_path: string): never {
    throw new MountError("EROFS");
  }
  /** Only the server assigns row labels. */
  setxattr(_path: string, _name: string, _value: string): never {
    throw new MountError("EROFS");
  }

  async #ensureConnected() {
    if (
      !this.#session.disconnected || this.#session.early ||
      !this.#options.reopen || this.#closed
    ) return;
    this.#opening ??= this.#options.reopen().then((peer) =>
      this.reconnect(peer)
    ).catch((error) => {
      if (error instanceof MountError) this.#session.refuse(error);
      throw error;
    }).finally(() => {
      this.#opening = undefined;
    });
    await this.#opening;
  }

  #reset() {
    this.#views.clear();

    this.#recovered.clear();
    this.#seeds.clear();
    this.#outcomes.clear();
    for (const space of this.#options.spaces) {
      this.#options.invalidate?.("/" + space);
    }
  }

  #text(
    node: Exclude<Node, { kind: "directory" }>,
    path: string,
    handle: bigint,
  ) {
    if (node.kind !== "verb") return node.text;
    return json(
      this.#outcomes.get(handle)?.get(node.target.instance + path) ?? null,
    );
  }

  #finish(id: string) {
    this.#journal?.remove(id);
    this.#unsettled.delete(id);
  }

  async #settle(pending: Pending) {
    const { event, path } = pending;
    if (event.kind === "save") {
      const { result } = await this.#session.save(event);
      if (result.kind !== "busy") this.#finish(event.clientEventId);
      const did = path.split("/")[1];
      this.#recovered.set(event.clientEventId, { did, result });
      if (result.kind !== "accepted") {
        throw new MountError(
          result.kind === "busy"
            ? "EAGAIN"
            : result.kind === "refused"
            ? "EACCES"
            : result.kind === "fault"
            ? "EIO"
            : "EINVAL",
        );
      }
      const outcome = { ...result.outcome, clientEventId: event.clientEventId };
      checkOutcome(outcome);
      this.#options.invalidate?.(path);
      return outcome;
    }
    const response = await this.#session.invoke(event);
    this.#record(pending, response);
    checkOutcome(response);
    return response;
  }

  #record({ event, path, handle }: Pending, response: EventOutcome) {
    if (event.kind !== "event") throw new MountError("EIO");
    if (response.kind === "unknown") this.#unclear.add(event.clientEventId);
    else if (response.kind !== "busy") this.#finish(event.clientEventId);
    const receipts = this.#outcomes.get(handle) ??
      new Map<string, EventOutcome>();
    receipts.set(event.instance + path, response);
    this.#outcomes.set(handle, receipts);
  }

  #address(did: string, id?: string) {
    return formatAddress({
      authority: this.#options.authority,
      space: did,
      entity: id ? { kind: "row", id: Uint8Array.fromHex(id) } : null,
      tokens: [],
    });
  }

  async #target(did: string, name?: string) {
    this.#session.check();
    const digest = parseDid(did)?.toHex();
    if (!digest || !this.#options.spaces.includes(did)) {
      throw new MountError("ENOENT");
    }
    const entity = name === "~space"
      ? { kind: "spaceInstance" as const }
      : name === "~root"
      ? { kind: "root" as const }
      : name && /^cfrow1:[a-f0-9]{64}$/.test(name)
      ? { kind: "row" as const, id: Uint8Array.fromHex(name.slice(7)) }
      : name
      ? { kind: "name" as const, name }
      : null;
    if (
      entity?.kind === "name" &&
      (!/^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(entity.name) ||
        entity.name.length > 80)
    ) throw new MountError("ENOENT");
    const address = formatAddress({
      authority: this.#options.authority,
      space: did,
      entity,
      tokens: [],
    });
    const bootstrap = this.#bootstrap?.spaceId === digest
      ? this.#bootstrap.root
      : undefined;
    let found;
    try {
      found = await this.#session.resolve(address);
    } catch (error) {
      if (
        !bootstrap || name && name !== "~root" ||
        !(error instanceof MountError && error.code === "ENOENT")
      ) throw error;
      found = await this.#session.resolve(
        this.#address(did, bootstrap.instanceId),
      );
    }
    const canonical = parseAddressStrict(found.canonical);
    if (
      found.space !== digest || canonical.space !== did ||
      entity?.kind === "row" &&
        (found.canonical !== address || found.entity !== entity.id.toHex()) ||
      canonical.authority.host !== this.#options.authority.host ||
      canonical.authority.port !== this.#options.authority.port
    ) throw new MountError("EIO");
    if (!name) return found;
    if (found.target.kind !== "instance") throw new MountError("ENOENT");
    if (bootstrap && bootstrap.instanceId === found.entity) {
      // The native socket releases an interface only while this root has live demand.
      let seed = this.#seeds.get(did);
      if (!seed) {
        seed = this.#session.subscribe({
          space: digest,
          instance: found.entity,
          view: bootstrap.rootViewId,
        }, (m) => {
          if (m.kind === "refusal") this.#seeds.delete(did);
        }, 1);
        this.#seeds.set(did, seed);
      }
      try {
        await seed;
      } catch (error) {
        if (this.#seeds.get(did) === seed) this.#seeds.delete(did);
        throw error;
      }
    }
    const description = await this.#session.describe(digest, found.entity);
    if (
      description.planHash !== found.target.plan ||
      description.lineage !== found.target.lineage
    ) throw new MountError("EAGAIN");
    const names = description.exports.map((e) => e.name);
    if (!names.every(safe) || new Set(names).size !== names.length) {
      throw new MountError("EIO");
    }
    return { space: digest, instance: found.entity, description };
  }

  async #view(
    did: string,
    path: string,
    target: Target,
    entry: InterfaceExport,
  ) {
    const key = json([
      path,
      target.instance,
      target.description.planHash,
      entry.id,
    ]);
    let ready = this.#views.get(key);
    if (!ready) {
      const view = new View();
      const changed = (id: string) =>
        this.#options.invalidate?.(
          entry.kind === "output"
            ? path
            : path + "/" + this.#address(did, id).split("/").at(-1),
        );
      const session = this.#session;
      const subscriptions = new Set<number>();
      const reset = () => {
        if (this.#views.get(key) === ready) this.#views.delete(key);
        for (const id of subscriptions) session.unsubscribe(id);
        view.error = new MountError("EAGAIN");
        this.#options.invalidate?.(path);
      };
      // Each page stays subscribed. A change in a loaded page can move the next
      // boundary, so it discards all pages. Without one, the loaded pages are
      // still current when the next page arrives. A restored space has another
      // generation, and its pages do not fit the earlier ones.
      const load = async (canRestart: boolean): Promise<View> => {
        let cursor: Bytes = new Uint8Array();
        let generation: bigint | undefined;
        let paged = false;
        do {
          const after = cursor;
          cursor = new Uint8Array();
          let restart = false;
          let initial = true;
          await session.subscribe(
            { space: target.space, instance: target.instance, view: entry.id },
            (message, id) => {
              subscriptions.add(id);
              if (message.kind === "refusal") {
                // A continuation can lose its cursor. Restart at the first
                // page once, since even earlier pages can have moved.
                if (
                  initial && after.length && canRestart &&
                  message.reason === "refused" &&
                  (!message.code || message.code === "not-found")
                ) {
                  restart = true;
                  return;
                }
                reset();
                if (
                  !after.length || message.reason === "refused" &&
                    message.code && message.code !== "not-found"
                ) {
                  view.error = viewError(message);
                }
                return;
              }
              const packet = decodeRows(message, id, target.description);
              if (
                packet.instance !== target.instance || packet.view !== entry.id
              ) {
                throw new MountError("EIO");
              }
              if (!initial && (paged || packet.hasMore)) {
                reset();
                return;
              }
              const baseline = initial;
              if (initial) {
                if (message.kind !== "first") throw new MountError("EIO");
                initial = false;
                const current = message.positions.generation;
                if (paged && current !== generation) {
                  reset();
                  return;
                }
                generation = current;
                const count = new Set(packet.edits.flatMap((e) =>
                  e.kind === "place" || e.kind === "update" ? [e.id] : []
                )).size;
                if (packet.hasMore || count >= pageSize) {
                  paged = true;
                  const last = packet.edits.findLast((e) =>
                    e.kind === "place"
                  ) ?? packet.edits.findLast((e) =>
                    e.kind === "update"
                  );
                  if (!last || after.length && view.rows.has(last.id)) {
                    throw new MountError("EIO");
                  }
                  cursor = Uint8Array.fromHex(last.id);
                }
              }
              view.apply(
                packet,
                message.kind === "first" && !after.length,
                changed,
              );
              if (!baseline && view.rows.size >= pageSize) reset();
            },
            pageSize,
            after,
          ).catch((error) => {
            if (!restart || !(error instanceof ViewRefused)) throw error;
          });
          if (view.error) throw view.error;
          if (restart) {
            for (const id of subscriptions) session.unsubscribe(id);
            subscriptions.clear();
            return load(false);
          }
        } while (cursor.length);
        return view;
      };
      ready = load(true).catch((error) => {
        // A refusal has an error already, which depends on the page.
        const cause = view.error ?? error;
        reset();
        throw cause;
      });
      this.#views.set(key, ready);
    }
    const view = await ready;
    this.#session.check();
    if (view.error) throw view.error;
    return view;
  }

  #file(did: string, row: Row, view: View) {
    const entries = [...row.fields.values()].sort((a, b) =>
      utf8Compare(a.field.name, b.field.name)
    );
    const fields = Object.fromEntries(
      entries.flatMap(({ field, value }) =>
        value
          ? [[
            field.name,
            visible(value, field.type, (id) => this.#address(did, id)),
          ]]
          : []
      ),
    );
    const labels = Object.fromEntries(
      entries.map(
        (c) => [c.field.name, {
          declared: c.field.label,
          classes: c.labels,
          ...(c.unavailable && { unavailable: c.unavailable }),
        }],
      ),
    );
    return {
      kind: "file" as const,
      text: json(fields),
      label: json({ existence: view.label, row: row.label, fields: labels }),
    };
  }

  async #node(path: string): Promise<Node> {
    await this.#ensureConnected();
    const session = this.#session;
    session.check();
    const result = await this.#lookup(path);
    session.check();
    return result;
  }

  async #lookup(path: string): Promise<Node> {
    if (path === "/") {
      const spaces = [];
      for (const did of this.#options.spaces) {
        try {
          await this.#target(did);
          spaces.push(did);
        } catch (e) {
          if (
            !(e instanceof MountError && ["ENOENT", "EACCES"].includes(e.code))
          ) throw e;
        }
      }
      return directory(spaces);
    }
    const parts = path.split("/").slice(1);
    if (!path.startsWith("/") || !parts.every(safe)) {
      throw new MountError("ENOENT");
    }
    const [did, name, exportName, rowName] = parts;
    if (!name) {
      await this.#target(did);
      const names = new Set(["~root", "~space"]);
      const prefix = "/" + did + "/~space/names";
      try {
        const admin = await this.#target(did, "~space");
        if (!("description" in admin)) throw new MountError("EIO");
        const entry = admin.description.exports.find((e) =>
          e.name === "names" && e.kind === "view"
        );
        if (entry) {
          const view = await this.#view(did, prefix, admin, entry).catch(
            (error) => {
              if (!(error instanceof ViewRefused)) throw error;
            },
          );
          for (const row of view?.rows.values() ?? []) {
            const value = [...row.fields.values()].find((c) =>
              c.field.name === "name"
            )?.value;
            if (
              value?.kind === "text" &&
              /^[a-z0-9]+(?:-[a-z0-9]+)*$/.test(value.value) &&
              value.value.length <= 80
            ) names.add(value.value);
          }
        }
      } catch (error) {
        if (
          !(error instanceof MountError && error.code === "ENOENT" &&
            this.#bootstrap?.spaceId === parseDid(did)?.toHex())
        ) throw error;
        names.delete("~space");
      }
      if ([...this.#recovered.values()].some((v) => v.did === did)) {
        names.add("~outcomes");
      }
      return directory([...names]);
    }
    if (name === "~outcomes") {
      await this.#target(did);
      if (parts.length > 3) throw new MountError("ENOENT");
      if (!exportName) {
        return directory(
          [...this.#recovered].filter(([, v]) => v.did === did).map(([id]) =>
            id
          ),
        );
      }
      const item = this.#recovered.get(exportName);
      if (item?.did !== did) throw new MountError("ENOENT");
      return { kind: "file", text: json(item.result) };
    }
    const target = await this.#target(did, name);
    if (!("description" in target)) throw new MountError("EIO");
    if (!exportName) {
      const entries = target.description.exports.map((e) => e.name);
      if (name !== "~space" && !entries.includes("~source")) {
        entries.push("~source");
      }
      return directory(entries);
    }
    const entry = target.description.exports.find((e) => e.name === exportName);
    if (!entry && exportName === "~source" && name !== "~space") {
      const { bundle, revision } = await this.#session.source(
        target.space,
        target.description.planHash,
      );
      const module = parts.slice(3).join("/");
      const bytes = bundle.modules.get(module);
      if (bytes) {
        return {
          kind: "source",
          text: new TextDecoder("utf-8", { fatal: true, ignoreBOM: true })
            .decode(bytes),
          bundle,
          module,
          revision,
          instance: target.instance,
          space: target.space,
        };
      }
      const prefix = module ? module + "/" : "";
      const names = new Set<string>();
      for (const key of bundle.modules.keys()) {
        if (key.startsWith(prefix)) {
          names.add(key.slice(prefix.length).split("/")[0]);
        }
      }
      if (!names.size) throw new MountError("ENOENT");
      return directory([...names].sort(utf8Compare));
    }
    if (!entry || parts.length > 5) throw new MountError("ENOENT");
    if (entry.kind === "verb") {
      if (rowName) throw new MountError("ENOTDIR");
      return { kind: "verb", target, verb: entry };
    }
    if (name === "~space" && entry.kind === "query" && entry.name === "row") {
      if (!rowName) return directory([]);
      if (!/^cfrow1:[0-9a-f]{64}$/.test(rowName) || parts.length !== 4) {
        throw new MountError("ENOENT");
      }
      const id = rowName.slice(7);
      const found = await this.#session.resolve(this.#address(did, id));
      if (
        found.target.kind !== "row" || found.space !== target.space ||
        found.entity !== id || found.canonical !== this.#address(did, id)
      ) throw new MountError("ENOENT");
      const args = new FrameWriter("payload");
      args.u32(1);
      args.u8(5);
      args.blob(Uint8Array.fromHex(id));
      const result = new View();
      await this.#session.subscribe(
        { space: target.space, instance: target.instance, view: entry.id },
        (message, subId) => {
          if (message.kind !== "first") {
            return;
          }
          const packet = decodeRows(message, subId, target.description);
          if (packet.instance !== target.instance || packet.view !== entry.id) {
            throw new MountError("EIO");
          }
          result.apply(packet, true, () => {});
        },
        1,
        new Uint8Array(),
        args.finish(),
        true,
      );
      const row = result.rows.get(id);
      if (!row) throw new MountError("ENOENT");
      return this.#file(did, row, result);
    }
    const view = await this.#view(
      did,
      "/" + [did, name, exportName].join("/"),
      target,
      entry,
    );
    if (entry.kind === "output") {
      if (rowName) throw new MountError("ENOTDIR");
      const files = Array.from(
        view.rows.values(),
        (row) => this.#file(did, row, view),
      );
      if (files.length === 1) return files[0];
      return {
        kind: "file",
        text: "[" + files.map((f) => f.text).join(",") + "]",
        label: "[" + files.map((f) => f.label).join(",") + "]",
      };
    }
    if (!rowName) {
      const names: string[] = [];
      for (const [id, row] of view.rows) {
        const file = "cfrow1:" + id;
        names.push(file);
        if ([...row.fields.values()].some((c) => c.value?.kind === "ref")) {
          names.push(file + ".links");
        }
      }
      return directory(names);
    }
    const match = /^cfrow1:([a-f0-9]{64})(\.links)?$/.exec(rowName);
    const row = match && view.rows.get(match[1]);
    if (!match || !row) throw new MountError("ENOENT");
    if (match[2]) {
      const links = new Map<string, string>();
      for (const { field, value } of row.fields.values()) {
        if (value?.kind === "ref" && safe(field.name)) {
          links.set(field.name, this.#address(did, value.value));
        }
      }
      if (!links.size) throw new MountError("ENOENT");
      if (!parts[4]) return directory([...links.keys()]);
      const text = links.get(parts[4]);
      if (!text) throw new MountError("ENOENT");
      return { kind: "link", text };
    }
    if (parts.length > 4) throw new MountError("ENOTDIR");
    return this.#file(did, row, view);
  }
}

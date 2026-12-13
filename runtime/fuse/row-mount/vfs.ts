/** Projects the session's resolved exports as POSIX directories and files. */

import {
  type Authority,
  formatAddress,
  parseAddressStrict,
} from "@commonfabric/row-client/address";
import {
  type Bytes,
  type Column,
  decodeRows,
  type Described,
  type EventMessage,
  type EventOutcome,
  type InterfaceExport,
  type ReasonClass,
  type RowDelivery,
} from "@commonfabric/row-client/protocol";
import { utf8Compare } from "@commonfabric/text/utf8";

import { parseDid } from "../../row-client/src/identity/mod.ts";
import { MountError, MountSession, type RowPeer } from "./peer.ts";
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
const encoder = new TextEncoder();
const labelName = "user.cf.label";
const errors = {
  invalid: "EINVAL",
  "not-found": "ENOENT",
  expired: "EINVAL",
  dependency: "EAGAIN",
  handler: "EACCES",
  policy: "EACCES",
  guard: "EACCES",
  evidence: "EACCES",
  budget: "EAGAIN",
  unavailable: "EAGAIN",
} as const satisfies Record<ReasonClass, MountError["code"]>;

function checkOutcome(result: EventOutcome) {
  switch (result.kind) {
    case "committed":
      return;
    case "rejected":
    case "refused":
      throw new MountError(errors[result.reason.class], result);
    case "fault":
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
    if (packet.hasMore) {
      this.error = new MountError("EFBIG");
      return;
    }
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
type Node = FileNode | { kind: "directory"; entries: string[] } | {
  kind: "verb";
  target: Target;
  verb: InterfaceExport & { kind: "verb" };
};
type Pending = { event: EventMessage; path: string; handle: bigint };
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
}

/** Each instance belongs to exactly one principal, deployment, and session scope. */
export class RowMountVfs {
  readonly #options: MountOptions;
  readonly #binding: string;
  readonly #unsettled = new Map<string, Pending>();
  readonly #outcomes = new Map<bigint, Map<string, EventOutcome>>();
  readonly #views = new Map<string, Promise<View>>();
  readonly #denied = new Set<string>();
  readonly #seeds = new Map<string, Promise<number>>();
  #session: MountSession;
  #opening?: Promise<void>;
  #closed = false;
  #bootstrap: RowPeer["bootstrap"];

  constructor(peer: RowPeer, options: MountOptions) {
    this.#options = options;
    this.#binding = peer.binding;
    this.#bootstrap = peer.bootstrap;
    this.#session = new MountSession(peer, () => this.#reset());
  }

  /** Stable event IDs available for explicit recovery. */
  get unsettled() {
    return Array.from(this.#unsettled.keys());
  }

  /** Replaces only a connection with identical authority and read bounds. */
  reconnect(peer: RowPeer) {
    if (this.#closed || peer.binding !== this.#binding) {
      peer.close();
      throw new MountError("EACCES");
    }
    this.#session.close();
    this.#denied.clear();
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
    return { mode: node.kind === "verb" ? 0o100600 : 0o100400, size };
  }

  /** Reads one row, output, or the last receipt for this handle. */
  async read(path: string, handle = 0n) {
    const node = await this.#node(path);
    if (node.kind === "directory") throw new MountError("EISDIR");
    return this.#text(node, path, handle);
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
    if (node.kind !== "verb") throw new MountError("EROFS");
    const bytes = typeof input === "string" ? encoder.encode(input) : input;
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
    const clientEventId = this.#options.clientEventId?.() ??
      crypto.getRandomValues(new Uint8Array(16)).toHex();
    if (this.#unsettled.has(clientEventId)) throw new MountError("EAGAIN");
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
    const pending = { path, handle, event };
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
    return bytes.length;
  }

  /** Re-establishes the session identifier before resending the original message. */
  async retry(id: string) {
    const pending = this.#unsettled.get(id);
    if (!pending) throw new MountError("ENOENT");
    const { event } = pending;
    const did = pending.path.split("/")[1];
    await this.#ensureConnected();
    this.#check(did);
    const found = await this.#session.resolve(
      this.#address(did, event.instance),
    );
    if (found.entity !== event.instance || found.space !== event.space) {
      throw new MountError("EACCES");
    }
    this.#check(did);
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
    if (!this.#session.disconnected || !this.#options.reopen || this.#closed) {
      return;
    }
    this.#opening ??= this.#options.reopen().then((peer) =>
      this.reconnect(peer)
    ).finally(() => {
      this.#opening = undefined;
    });
    await this.#opening;
  }

  #reset() {
    this.#views.clear();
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
    if (node.kind === "file") return node.text;
    return json(
      this.#outcomes.get(handle)?.get(node.target.instance + path) ?? null,
    );
  }

  async #settle({ event, path, handle }: Pending) {
    const response = await this.#session.invoke(event);
    if (response.kind !== "busy") this.#unsettled.delete(event.clientEventId);
    const receipts = this.#outcomes.get(handle) ??
      new Map<string, EventOutcome>();
    receipts.set(event.instance + path, response);
    this.#outcomes.set(handle, receipts);
    checkOutcome(response);
    return response;
  }

  #address(did: string, id?: string) {
    return formatAddress({
      authority: this.#options.authority,
      space: did,
      entity: id ? { kind: "row", id: Uint8Array.fromHex(id) } : null,
      tokens: [],
    });
  }

  #check(did: string) {
    this.#session.check();
    if (this.#denied.has(did)) throw new MountError("EACCES");
  }

  #deny(did: string) {
    this.#denied.add(did);
    this.#outcomes.clear();
    this.#options.invalidate?.("/" + did);
  }

  async #target(did: string, name?: string) {
    this.#check(did);
    const digest = parseDid(did)?.toHex();
    if (!digest || !this.#options.spaces.includes(did)) {
      throw new MountError("ENOENT");
    }
    const entity = name === "~space"
      ? { kind: "spaceInstance" as const }
      : name === "~root"
      ? { kind: "root" as const }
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
      canonical.authority.host !== this.#options.authority.host ||
      canonical.authority.port !== this.#options.authority.port
    ) throw new MountError("EIO");
    if (!name) return found;
    if (found.target.kind !== "instance") throw new MountError("ENOENT");
    if (
      bootstrap && bootstrap.instanceId === found.entity &&
      !this.#seeds.has(did)
    ) {
      // The native socket releases an interface only while this root has live demand.
      this.#seeds.set(
        did,
        this.#session.subscribe({
          space: digest,
          instance: found.entity,
          view: bootstrap.rootViewId,
        }, (m) => {
          if (m.kind === "refusal") this.#deny(did);
        }, 1),
      );
    }
    await this.#seeds.get(did);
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
      ready = this.#session.subscribe({
        space: target.space,
        instance: target.instance,
        view: entry.id,
      }, (message, id) => {
        if (message.kind === "refusal") {
          if (message.reason === "refused") this.#deny(did);
          this.#views.delete(key);
          view.error = new MountError(
            message.reason === "busy" ? "EAGAIN" : "EACCES",
          );
          return;
        }
        const packet = decodeRows(message, id, target.description);
        if (packet.instance !== target.instance || packet.view !== entry.id) {
          throw new MountError("EIO");
        }
        view.apply(packet, message.kind === "first", changed);
      }).then(() => view, (err) => {
        this.#views.delete(key);
        throw err;
      });
      this.#views.set(key, ready);
    }
    const view = await ready;
    this.#check(did);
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
        (c) => [c.field.name, { declared: c.field.label, classes: c.labels }],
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
    if (path !== "/") this.#check(path.split("/")[1]);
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
    if (!path.startsWith("/") || parts.length > 4 || !parts.every(safe)) {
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
          const view = await this.#view(did, prefix, admin, entry);
          for (const row of view.rows.values()) {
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
        return directory(["~root"]);
      }
      return directory([...names]);
    }
    const target = await this.#target(did, name);
    if (!("description" in target)) throw new MountError("EIO");
    if (!exportName) {
      return directory(target.description.exports.map((e) => e.name));
    }
    const entry = target.description.exports.find((e) => e.name === exportName);
    if (!entry) throw new MountError("ENOENT");
    if (entry.kind === "verb") {
      if (rowName) throw new MountError("ENOTDIR");
      return { kind: "verb", target, verb: entry };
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
      return directory(
        Array.from(
          view.rows.keys(),
          (id) => this.#address(did, id).split("/").at(-1)!,
        ),
      );
    }
    const row = view.rows.get(rowName.slice(7));
    if (!row || !rowName.startsWith("cfrow1:")) throw new MountError("ENOENT");
    return this.#file(did, row, view);
  }
}

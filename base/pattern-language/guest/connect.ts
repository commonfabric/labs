/** Maintains the guest's projection and pending requests on its private port. */

import type { BlobRef, Principal } from "../src/authoring.ts";

import type {
  GuestAsset,
  GuestBlob,
  GuestBounds,
  GuestBridgeMessage,
  GuestBytes,
  GuestContract,
  GuestEntry,
  GuestOutcome,
  GuestParticipant,
  GuestProfile,
  GuestRow,
  GuestRowHandle,
  GuestTheme,
  GuestUnavailable,
  GuestUpdate,
  GuestValue,
  GuestWindowRequest,
} from "./contract.ts";

/** Window surface needed to receive the parent's single port transfer. */
export interface GuestSource {
  /** Expected sender, compared by identity. */
  readonly parent: MessageEventSource;

  /** Starts listening for a transfer. */
  addEventListener(
    type: "message",
    receive: (event: MessageEvent) => void,
  ): void;

  /** Stops listening as soon as the parent supplies the port. */
  removeEventListener(
    type: "message",
    receive: (event: MessageEvent) => void,
  ): void;
}

/** Initial windows and an optional stand-in for the browser window. */
export type GuestOptions = {
  source?: GuestSource;
  windows?: Record<string, GuestWindowRequest>;
};

/** The authored members of one binding group. */
type Members<C, K extends keyof GuestContract> = K extends keyof C
  ? NonNullable<C[K]>
  : Record<never, never>;

/** A collection's row type can be referenced by handle in an event. */
type RowOf<T> = T extends readonly (infer Row extends object)[]
  ? Exclude<Row, Principal | BlobRef | Uint8Array>
  : never;

/** Requires a matching row shape, excluding events with additional fields. */
type MatchRow<T, Row> = Row extends T ? T extends Row ? GuestRowHandle : never
  : never;

/** Event records contain handles in place of references to input rows. */
type Argument<T, Row> = T extends Principal | BlobRef | Uint8Array
  ? GuestValue<T>
  : [MatchRow<T, Row>] extends [never] ? Payload<T, Row>
  : GuestRowHandle;

/** Maps nested references in the remaining record and array positions. */
type Payload<T, Row> = T extends readonly (infer E)[]
  ? readonly Argument<E, Row>[]
  : T extends object ? { [K in keyof T]: Argument<T[K], Row> }
  : T;

/** Live API for one mounted guest. */
export type GuestConnection<
  C extends GuestContract,
  I = Members<C, "inputs">,
  V = Members<C, "verbs">,
  P = Members<C, "presence">,
> = {
  readonly inputs: { readonly [K in keyof I]: GuestValue<I[K]> | undefined };
  readonly unavailable: Partial<Record<keyof I, GuestUnavailable>>;
  readonly more: Partial<Record<keyof I, boolean>>;
  readonly bounds: GuestBounds;
  onChange(fn: (change: GuestUpdate) => void): () => void;
  readonly verbs: {
    [K in keyof V]: (
      args: Argument<V[K], RowOf<I[keyof I]>>,
    ) => Promise<GuestOutcome>;
  };
  readonly presence: {
    [K in keyof P]: {
      readonly entries: readonly GuestEntry<
        Argument<P[K], RowOf<I[keyof I]>>
      >[];
      set(value: Argument<P[K], RowOf<I[keyof I]>>): void;
      clear(): void;
    };
  };
  readonly self: C extends { self: infer Extra } ? GuestProfile<Extra>
    : undefined;
  readonly participants: C extends { participants: infer Extra }
    ? readonly GuestParticipant<Extra>[]
    : undefined;
  rowId(row: object): GuestRowHandle;
  window(rows: readonly unknown[], cursor: number, count: number): void;
  readonly assets: {
    readonly list: readonly GuestAsset[];
    bytes(asset: string | GuestBlob): Promise<Uint8Array | undefined>;
    url(asset: string | GuestBlob): Promise<string | undefined>;
  };
  readonly theme: GuestTheme;
  close(): void;
};

/** Exchanges the parent's port for one complete version 1 snapshot. */
export function connect<C extends GuestContract>(
  options: GuestOptions = {},
): Promise<GuestConnection<C>> {
  const source: GuestSource = options.source ?? window;
  return new Promise((resolve) => {
    function accept(event: MessageEvent) {
      if (
        event.source !== source.parent || event.ports.length !== 1 ||
        event.data?.kind !== "guest-port"
      ) return;
      source.removeEventListener("message", accept);
      const [port] = event.ports;
      port.onmessage = ({ data }: MessageEvent<GuestBridgeMessage>) => {
        if (data.kind === "init") resolve(connection<C>(port, data));
      };
      port.postMessage(
        {
          kind: "hello",
          version: 1,
          windows: options.windows,
        } satisfies GuestBridgeMessage,
      );
    }
    source.addEventListener("message", accept);
  });
}

/** Keeps only the current window and remembers identities weakly. */
function connection<C extends GuestContract>(
  port: MessagePort,
  init: Extract<GuestBridgeMessage, { kind: "init" }>,
): GuestConnection<C> {
  const inputs: Record<string, unknown> = Object.create(null);
  const more: Record<string, boolean> = Object.create(null);
  const ids = new WeakMap<object, GuestRowHandle>();
  const listeners = new Set<(change: GuestUpdate) => void>();
  const calls = new Map<number, (outcome: GuestOutcome) => void>();
  const files = new Map<number, (file?: GuestBytes) => void>();
  const urls = new Set<string>();
  const entriesByRoom = init.presence;
  let unavailable = init.unavailable;
  let self = init.self;
  let participants = init.participants;
  let theme = init.theme;
  let sequence = 0;
  let closed = false;

  function send(message: GuestBridgeMessage) {
    if (!closed) port.postMessage(message);
  }

  function row({ id, fields }: GuestRow) {
    ids.set(fields, id);
    return fields;
  }

  /** Applies all members before notifying any listener. */
  function apply(change: GuestUpdate) {
    Object.assign(inputs, change.inputs);
    for (const [name, value] of Object.entries(change.rows ?? {})) {
      inputs[name] = row(value);
    }
    for (const [name, value] of Object.entries(change.collections ?? {})) {
      inputs[name] = value.rows.map(row);
      more[name] = value.more;
    }
    for (const [name, patch] of Object.entries(change.patches ?? {})) {
      const rows = inputs[name] as Record<string, unknown>[];
      for (const edit of patch.edits) {
        if (edit.kind === "add") {
          rows.splice(edit.index, 0, row(edit.row));
          continue;
        }
        const from = rows.findIndex((r) => ids.get(r) === edit.id);
        if (from < 0) throw new Error("Unknown guest row");
        if (edit.kind === "change") {
          rows[from] = row({
            id: edit.id,
            fields: { ...rows[from], ...edit.fields },
          });
        } else {
          const [removed] = rows.splice(from, 1);
          if (edit.kind === "move") rows.splice(edit.index, 0, removed);
        }
      }
      more[name] = patch.more;
    }
    if (change.unavailable) {
      unavailable = change.unavailable;
      for (const name of Object.keys(unavailable)) {
        inputs[name] = undefined;
        delete more[name];
      }
    }
    if (change.presence) {
      for (const [name, entries] of Object.entries(change.presence)) {
        entriesByRoom[name] = entries;
      }
    }
    if (change.self) self = change.self;
    if (change.participants) participants = change.participants;
    if (change.theme) theme = change.theme;
  }
  apply(init);

  port.onmessage = ({ data }: MessageEvent<GuestBridgeMessage>) => {
    if (closed) return;
    switch (data.kind) {
      case "update":
        apply(data);
        for (const fn of listeners) fn(data);
        break;
      case "outcome":
        calls.get(data.call)?.(data.outcome);
        calls.delete(data.call);
        break;
      case "asset":
        if ("asset" in data) return;
        files.get(data.request)?.(data.file);
        files.delete(data.request);
    }
  };

  function read(asset: string | GuestBlob): Promise<GuestBytes | undefined> {
    return new Promise((resolve) => {
      if (closed) return resolve(undefined);
      const request = ++sequence;
      files.set(request, resolve);
      send({ kind: "asset", request, asset });
    });
  }

  const verbs = Object.fromEntries(
    init.verbs.map((
      name,
    ) => [
      name,
      (args: unknown) =>
        new Promise<GuestOutcome>((resolve, reject) => {
          if (closed) {
            return resolve({ kind: "closed" });
          }
          const call = ++sequence;
          calls.set(call, resolve);
          try {
            send({ kind: "call", call, name, args });
          } catch (error) {
            calls.delete(call);
            reject(error);
          }
        }),
    ]),
  );
  const presence = Object.fromEntries(
    Object.keys(entriesByRoom).map((name) => [name, {
      get entries() {
        return entriesByRoom[name];
      },
      set(value: unknown) {
        send({ kind: "present", name, value });
      },
      clear() {
        send({ kind: "present", name });
      },
    }]),
  );

  // The plan supplies the runtime keys for the erased contract.
  return {
    inputs,
    more,
    verbs,
    presence,
    bounds: init.bounds,
    get unavailable() {
      return unavailable;
    },
    get self() {
      return self;
    },
    get participants() {
      return participants;
    },
    get theme() {
      return theme;
    },
    onChange(fn: (change: GuestUpdate) => void) {
      listeners.add(fn);
      return () => listeners.delete(fn);
    },
    rowId(value: object) {
      const id = ids.get(value);
      if (!id) throw new TypeError("Expected a guest row");
      return id;
    },
    window(rows: readonly unknown[], cursor: number, count: number) {
      const name = Object.keys(more).find((key) => inputs[key] === rows);
      if (name === undefined) {
        throw new TypeError("Expected a guest collection");
      }
      send({ kind: "window", name, cursor, count });
    },
    assets: {
      list: init.assets,
      async bytes(asset: string | GuestBlob) {
        return (await read(asset))?.bytes;
      },
      async url(asset: string | GuestBlob) {
        const file = await read(asset);
        if (!file || closed) return;
        const url = URL.createObjectURL(
          new Blob([file.bytes], { type: file.type }),
        );
        urls.add(url);
        return url;
      },
    },
    close() {
      closed = true;
      port.close();
      for (const resolve of calls.values()) resolve({ kind: "closed" });
      for (const resolve of files.values()) resolve();
      for (const url of urls) URL.revokeObjectURL(url);
      urls.clear();
      calls.clear();
      files.clear();
      listeners.clear();
    },
  } as unknown as GuestConnection<C>;
}

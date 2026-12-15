/** Drives a guest with structured clones of supplied fixtures and outcomes. */

import type {
  GuestBlob,
  GuestBounds,
  GuestBridgeMessage,
  GuestBytes,
  GuestContract,
  GuestEntry,
  GuestOutcome,
  GuestPrincipalHandle,
  GuestRow,
  GuestRowHandle,
  GuestState,
  GuestUpdate,
  GuestWindow,
  GuestWindowRequest,
} from "./contract.ts";
import {
  connect,
  type GuestConnection,
  type GuestOptions,
  type GuestSource,
} from "./connect.ts";
import { guestWindowPatch } from "./windows.ts";

/** Fixtures in guest representation. Collection rows carry stable test handles. */
export type GuestFixtures<
  C extends GuestContract,
  G extends GuestConnection<C> = GuestConnection<C>,
> = {
  inputs?: Partial<G["inputs"]>;
  collections?: Record<string, GuestRow[]>;
  rows?: Record<string, GuestRow>;
  unavailable?: GuestState["unavailable"];
  verbs?: {
    [K in keyof G["verbs"]]: (
      args: Parameters<G["verbs"][K]>[0],
    ) => GuestOutcome | Promise<GuestOutcome>;
  };
  presence?: Record<string, GuestEntry[]>;
  self?: G["self"];
  participants?: G["participants"];
  theme?: GuestState["theme"];
  assets?: Record<string, GuestBytes>;
  blob?: (blob: GuestBlob) => GuestBytes | undefined;
  bounds?: Partial<GuestBounds>;
};

/** Creates a fixture identity shared by profiles and room entries. */
export function guestTestPrincipal(): GuestPrincipalHandle {
  return crypto.randomUUID() as GuestPrincipalHandle;
}

/** Gives a fixture row a frame-local identity independent of its fields. */
export function guestTestRow(fields: Record<string, unknown>): GuestRow {
  return { id: crypto.randomUUID() as GuestRowHandle, fields };
}

/** Creates a single-use parent and channel. Call connect after setting fixtures. */
export function createGuestTestHost<C extends GuestContract>(
  fixtures: GuestFixtures<C> = {},
) {
  const { port1: port, port2 } = new MessageChannel();
  const bounds: GuestBounds = {
    window: 100,
    eventsPerSecond: 30,
    queuedEvents: 10,
    presencePerSecond: 30,
    presenceBytes: 4096,
    ...fixtures.bounds,
  };
  const collections: Record<string, GuestWindow> = Object.create(null);
  const changed = new Set<string>();
  function rooms(values: GuestState["presence"]) {
    const result = structuredClone(values);
    for (const entries of Object.values(result)) {
      for (const entry of entries) {
        if (!entry.own) continue;
        if (fixtures.self) entry.principal = fixtures.self.id;
        else delete entry.principal;
      }
    }
    return result;
  }
  const presence = rooms(fixtures.presence ?? {});
  let started = false;
  const pending = new Set<number>();

  function send(message: GuestBridgeMessage) {
    port.postMessage(message);
  }

  function read(name: string, request?: GuestWindowRequest): GuestWindow {
    const all = fixtures.collections![name];
    const start = request?.cursor ?? 0;
    const end = start +
      Math.min(request?.count ?? bounds.window, bounds.window);
    return {
      rows: structuredClone(all.slice(start, end)),
      more: end < all.length,
    };
  }

  function update(change: GuestUpdate) {
    if (change.presence) {
      change = { ...change, presence: rooms(change.presence) };
      Object.assign(presence, change.presence);
    }
    // A hand-authored patch may diverge from the backing fixtures. Replace
    // that page on the next request instead of diffing a stale window.
    for (const name of Object.keys(change.patches ?? {})) changed.add(name);
    Object.assign(collections, structuredClone(change.collections));
    send({ ...change, kind: "update" });
  }

  port.onmessage = async ({ data }: MessageEvent<GuestBridgeMessage>) => {
    switch (data.kind) {
      case "hello": {
        if (started || data.version !== 1) return;
        started = true;
        for (const name of Object.keys(fixtures.collections ?? {})) {
          collections[name] = read(name, data.windows?.[name]);
        }
        const assets = Object.entries(fixtures.assets ?? {}).map((
          [path, file],
        ) => ({ path, type: file.type, size: file.bytes.length }));
        send({
          kind: "init",
          bounds,
          assets,
          verbs: Object.keys(fixtures.verbs ?? {}),
          inputs: { ...fixtures.inputs },
          rows: fixtures.rows ?? {},
          unavailable: fixtures.unavailable ?? {},
          presence,
          collections,
          theme: fixtures.theme ?? {},
          ...(fixtures.self && { self: fixtures.self }),
          ...(fixtures.participants &&
            { participants: [...fixtures.participants] }),
        });
        break;
      }
      case "call": {
        const { call, name, args } = data;
        pending.add(call);
        let outcome: GuestOutcome;
        try {
          const verb = fixtures.verbs && Object.hasOwn(fixtures.verbs, name)
            ? fixtures.verbs[name as keyof typeof fixtures.verbs]
            : undefined;
          outcome = verb
            ? await verb(args as never)
            : { kind: "refused", class: "contract", reason: "Unknown verb" };
        } catch {
          outcome = { kind: "fault" };
        }
        if (pending.delete(call)) send({ kind: "outcome", call, outcome });
        break;
      }
      case "window": {
        if (!Object.hasOwn(collections, data.name)) return;
        const next = read(data.name, data);
        const patch = guestWindowPatch(collections[data.name], next);
        collections[data.name] = next;
        if (changed.delete(data.name)) {
          send({ kind: "update", collections: { [data.name]: next } });
        } else send({ kind: "update", patches: { [data.name]: patch } });
        break;
      }
      case "present": {
        if (!Object.hasOwn(presence, data.name)) return;
        const entries = presence[data.name];
        const own = entries.find((entry) => entry.own);
        const next = entries.filter((entry) => !entry.own);
        if ("value" in data) {
          next.push({
            number: own?.number ??
              entries.reduce((n, e) => Math.max(n, e.number + 1), 1),
            own: true,
            value: data.value,
            ...(fixtures.self && { principal: fixtures.self.id }),
          });
        }
        update({ presence: { [data.name]: next } });
        break;
      }
      case "asset": {
        if (!("asset" in data)) return;
        const asset = data.asset;
        const file = typeof asset === "string"
          ? fixtures.assets && Object.hasOwn(fixtures.assets, asset)
            ? fixtures.assets[asset]
            : undefined
          : fixtures.blob?.(asset);
        send({ kind: "asset", request: data.request, file });
      }
    }
  };

  let attached = false;
  const source: GuestSource = {
    parent: port,
    addEventListener(_, receive) {
      if (attached) throw new Error("Guest already connected");
      attached = true;
      receive(
        new MessageEvent("message", {
          data: { kind: "guest-port" },
          source: port,
          ports: [port2],
        }),
      );
    },
    removeEventListener() {},
  };
  return {
    source,
    connect: (options?: Omit<GuestOptions, "source">) =>
      connect<C>({ ...options, source }),
    update,
    close() {
      for (const call of pending) {
        send({ kind: "outcome", call, outcome: { kind: "closed" } });
      }
      pending.clear();
      port.close();
      if (!attached) port2.close();
    },
  };
}

/** Adapts verified template projections and client event receipts to the guest port. */

import { isPlainObject } from "@commonfabric/js-values/types";
import type {
  GuestBounds,
  GuestParticipant,
} from "@commonfabric/pattern-language/guest";

import type { BlobRef } from "../protocol/blob.ts";
import type { FileLocation, FileSession } from "../render/files.ts";
import type { Welcome } from "../protocol/mod.ts";
import type { EventValue, InstanceRef, RenderEvent } from "../render/change.ts";
import type { GuestNode, GuestShape } from "../render/ir.ts";
import type { GuestEventResult, GuestHost } from "./bridge.ts";
import { createGuestMount } from "./mount.ts";
import type { GuestBindings, GuestSnapshot } from "./snapshot.ts";
import type { GuestFields, GuestType } from "./values.ts";

/** The kernel releases only public component properties to this adapter. */
type Public = "public";

/** Sends an untrusted event and waits for the final receipt. */
export type SubmitGuest = (
  event: RenderEvent,
  signal: AbortSignal,
  frame?: { plan: string; instance: InstanceRef; firstBinding: number },
) => Promise<GuestEventResult<Public>>;

/** Authenticated reads shared by mounts under the same plan. */
export function guestSession(
  base: URL,
  space: string,
  viewer: string,
  welcome: () => Welcome,
  report: (error: unknown) => void,
) {
  return guestSessionWithTransport(
    viewer,
    report,
    () => {
      const { limits } = welcome();
      return {
        eventsPerSecond: limits.eventsPerSecond,
        queuedEvents: 16,
        window: limits.window,
        presenceBytes: limits.presence?.maxPresenceBytes ?? 0,
        presencePerSecond: limits.presence?.maxPresenceRatePerSec ?? 1,
      };
    },
    (hash) =>
      createGuestMount(base, () => welcome().token.toHex(), space, hash),
  );
}

/** Shares guest lifetimes and plan file caches within one reader. */
export function guestSessionWithTransport(
  viewer: string,
  report: (error: unknown) => void,
  bounds: () => GuestBounds,
  create: (hash: string) => ReturnType<typeof createGuestMount>,
) {
  const plans = new Map<string, ReturnType<typeof createGuestMount>>();
  const frames = new Set<(active: boolean) => void>();
  let active = true;
  return {
    retire() {
      active = false;
      plans.clear();
      for (const frame of frames) frame(false);
    },
    resume() {
      if (active) return;
      active = true;
      for (const frame of frames) frame(true);
    },
    register(frame: (active: boolean) => void) {
      frames.add(frame);
      if (active) frame(true);
      return () => {
        frames.delete(frame);
        frame(false);
      };
    },
    viewer,
    report,
    get bounds(): GuestBounds {
      return bounds();
    },
    plan(hash: string) {
      let mount = plans.get(hash);
      if (!mount) {
        mount = create(hash);
        plans.set(hash, mount);
      }
      return mount;
    },
  };
}

/** Session services used by the renderer. */
export type GuestSession = ReturnType<typeof guestSession> & {
  allows?: (node: GuestNode) => boolean;
};

function fields(shape: GuestShape): GuestFields {
  return Object.fromEntries(
    shape.fields.map((field) => [field.name, guestType(field)]),
  );
}

/** Restores the names erased from numeric record columns by the core. */
function guestType(shape: GuestShape): GuestType {
  switch (shape.kind) {
    case "optional":
      return { optional: guestType(shape.fields[0]) };
    case "array":
      return { array: guestType(shape.fields[0]) };
    case "literal":
      return { literal: shape.fields.map((f) => f.name) };
    case "record":
      return { record: fields(shape) };
    case "string":
    case "boolean":
    case "number":
    case "bigint":
    case "blob":
    case "bytes":
    case "ref":
    case "principal":
    case "undefined":
      return shape.kind;
    default:
      throw new TypeError("Invalid guest value type");
  }
}

function project(shape: GuestShape, value: unknown): unknown {
  if (value === undefined) return value;
  switch (shape.kind) {
    case "record":
      if (!isPlainObject(value)) throw new TypeError("Expected a guest record");
      return Object.fromEntries(
        shape.fields.map((f, i) => [f.name, project(f, value[i])]),
      );
    case "array":
      if (!Array.isArray(value)) throw new TypeError("Expected a guest array");
      return value.map((v) => project(shape.fields[0], v));
    case "optional":
      return project(shape.fields[0], value);
    case "literal":
      return shape.fields[Number(value)]?.name;
    default:
      return value;
  }
}

/** Locates a delivered blob by the numeric field and element path used by the file service. */
function blobPath(value: unknown, ref: BlobRef): number[] | undefined {
  if (!isPlainObject(value) && !Array.isArray(value)) return;
  if (
    isPlainObject(value) && value.kind === "blob" &&
    value.space === ref.space && value.hash === ref.hash
  ) return [];
  for (const [key, child] of Object.entries(value)) {
    if (!/^\d+$/u.test(key)) continue;
    const path = blobPath(child, ref);
    if (path) return [Number(key), ...path];
  }
}

function eventValue(shape: GuestShape, value: unknown): EventValue {
  if (shape.kind === "record" && isPlainObject(value)) {
    return new Map(
      shape.fields.map((f, i) => [i, eventValue(f, value[f.name])]),
    );
  }
  if (
    typeof value === "string" || typeof value === "number" ||
    typeof value === "boolean" || typeof value === "bigint" ||
    value instanceof Uint8Array
  ) return value;
  throw new TypeError("Invalid guest argument");
}

function labeled<T>(value: T) {
  return { value, label: "public" as const };
}

function profile(data: unknown) {
  if (!isPlainObject(data) || typeof data.principal !== "string") {
    throw new TypeError("Expected a guest profile");
  }
  const { principal, ...rest } = data;
  return {
    principal,
    label: "public" as const,
    fields: Object.fromEntries(
      Object.entries(rest).map(([k, v]) => [k, labeled(v)]),
    ),
  };
}

/** Adapts the current template holes to one frame's private port. */
export function compiledGuestHost(
  session: Pick<GuestSession, "viewer" | "bounds">,
  node: GuestNode,
  instance: InstanceRef,
  index: number,
  values: ReadonlyMap<number, unknown>,
  submit: SubmitGuest,
  signal: AbortSignal,
  files?: FileSession,
  locate?: (hole: number) => FileLocation,
): GuestHost<Public> {
  const references = new Map<string, unknown>();
  const bindings: GuestBindings = {
    version: node.version,
    inputs: Object.create(null),
    verbs: Object.create(null),
    presence: Object.create(null),
  };
  for (const { kind, name, shape } of node.bindings) {
    switch (kind) {
      case "collection":
        bindings.inputs![name] = { collection: fields(shape) };
        break;
      case "input":
        bindings.inputs![name] = guestType(shape);
        break;
      case "presence": {
        const value = shape.fields[0].fields.find((f) => f.name === "value")!;
        bindings.presence![name] = guestType(value);
        break;
      }
      case "verb":
      case "empty":
      case "scalar":
        bindings.verbs![name] = {
          args: kind === "empty"
            ? "undefined"
            : guestType(kind === "scalar" ? shape.fields[0] : shape),
        };
        break;
      case "self":
        bindings.self = fields(shape);
        break;
      case "participants":
        bindings.participants ??= {};
        break;
      case "participantProfiles":
        bindings.participants = fields(shape.fields[0]);
        break;
    }
  }
  const names = [...node.events.keys()];
  function send(name: string, args: unknown) {
    const handles: Record<string, unknown> = Object.create(null);
    const payload: Record<string, EventValue> = Object.create(null);
    const binding = node.bindings.find((b) => b.name === name);
    const input = binding?.kind !== "scalar" && isPlainObject(args)
      ? args
      : { value: args };
    for (const arg of node.events.get(name)!.arguments.values()) {
      if (arg.kind === "Handle") {
        const key = input[arg.name];
        if (typeof key !== "string" || !references.has(key)) {
          return Promise.resolve<GuestEventResult<Public>>({
            kind: "refused",
            class: "invalid",
            reason: "Invalid guest call",
          });
        }
        handles[arg.name] = references.get(key);
        continue;
      }
      if (arg.kind !== "Payload") continue;
      const shape = binding?.kind === "presence"
        ? binding.shape.fields[0].fields.find((f) => f.name === "value")
        : binding?.shape;
      const field = shape?.kind === "record"
        ? shape.fields.find((f) => f.name === arg.name)
        : shape;
      if (!field) throw new TypeError("Invalid guest argument");
      payload[arg.name] = eventValue(field, input[arg.name]);
    }
    return submit({
      instance,
      bindingIndex: index + names.indexOf(name),
      eventType: name,
      handles,
      payload,
    }, signal);
  }
  return {
    viewer: session.viewer,
    bindings,
    get bounds() {
      return session.bounds;
    },
    empty: "public",
    join: () => "public",
    call: send,
    presenceSize: (_name, value) =>
      new TextEncoder().encode(
        JSON.stringify(value, (_, v) => typeof v === "bigint" ? String(v) : v),
      ).length,
    present(name, change) {
      if ("value" in change) void send(name, change.value);
      else void send(`clear:${name}`, undefined);
    },
    async blob(ref) {
      if (!files || !locate) return;
      for (const [hole, value] of values) {
        const path = blobPath(value, ref);
        if (!path) continue;
        const file = await files.read(
          { ...locate(hole), path },
          signal,
        );
        const bytes = new Uint8Array(await file.arrayBuffer());
        if (
          BigInt(bytes.length) !== ref.size ||
          new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))
              .toHex() !== ref.hash
        ) return;
        return labeled({ type: ref.mediaType, bytes });
      }
    },
    read(windows) {
      references.clear();
      const snapshot: GuestSnapshot<Public> = {
        inputs: Object.create(null),
        presence: Object.create(null),
        collections: Object.create(null),
        theme: {},
      };
      for (const { hole, shape, kind, name } of node.bindings) {
        if (hole === undefined) continue;
        if (!values.has(hole)) return;
        if (kind === "collection") {
          const rows = values.get(hole);
          if (!Array.isArray(rows)) return;
          const { cursor, count } = windows[name];
          snapshot.collections![name] = {
            rows: rows.slice(cursor, cursor + count).map((item) => {
              if (
                !isPlainObject(item) || !isPlainObject(item[0]) ||
                typeof item[0].id !== "string"
              ) throw new TypeError("Invalid guest row");
              references.set(item[0].id, item[0]);
              const data = project(shape, item[1]);
              if (!isPlainObject(data)) {
                throw new TypeError("Expected guest row fields");
              }
              return {
                id: item[0].id,
                label: "public",
                fields: Object.fromEntries(
                  Object.entries(data).map(([k, v]) => [k, labeled(v)]),
                ),
              };
            }),
            more: rows.length > cursor + count,
            label: "public",
          };
          continue;
        }
        const data = project(shape, values.get(hole));
        switch (kind) {
          case "input":
            snapshot.inputs![name] = labeled(data);
            break;
          case "presence":
            if (!Array.isArray(data)) return;
            snapshot.presence![name] = labeled(
              data.map((entry) => ({
                number: entry.number,
                own: entry.own,
                principal: entry.principal,
                value: entry.value,
                label: "public" as const,
              })),
            );
            break;
          case "self":
            snapshot.self = profile(data);
            break;
          case "participantProfiles":
            if (!Array.isArray(data)) return;
            snapshot.profiles = data.map(profile);
            break;
          case "participants":
            if (!Array.isArray(data)) return;
            snapshot.members = labeled(
              data.filter((m) => typeof m.subject === "string").map((m) => ({
                principal: String(m.subject),
                role: m.role as GuestParticipant["role"],
              })),
            );
            break;
        }
      }
      return snapshot;
    },
  };
}

/** Owns one frame, its hole values, and the lifetime of its pending calls. */
export function bindGuest(
  session: GuestSession,
  element: HTMLElement,
  node: GuestNode,
  hash: string,
  instance: InstanceRef,
  index: number,
  submit: SubmitGuest,
  files: FileSession | undefined,
  locate: (hole: number) => FileLocation,
) {
  if (session.allows && !session.allows(node)) {
    element.setAttribute("aria-label", "Guest unavailable");
    return { close() {}, write: () => true };
  }
  let lifetime = new AbortController();
  const values = new Map<number, unknown>();
  let refresh: (() => void) | undefined;
  // A new delegation gets a new port and handles after its baseline.
  // Keep the surrounding template and the view's focus intact.
  const close = session.register((active) => {
    lifetime.abort();
    refresh = undefined;
    if (!active) return;
    lifetime = new AbortController();
    const { signal } = lifetime;
    // The renderer inserts the clone synchronously after binding its holes.
    queueMicrotask(() => {
      if (signal.aborted) return;
      if (
        !("mountGuest" in element) || typeof element.mountGuest !== "function"
      ) {
        session.report(new Error("Guest component is not registered"));
        return;
      }
      const host = compiledGuestHost(
        session,
        node,
        instance,
        index,
        values,
        (event, abort) =>
          submit(event, abort, { plan: hash, instance, firstBinding: index }),
        signal,
        files,
        locate,
      );
      const mount = session.plan(hash);
      void mount(element as Parameters<typeof mount>[0], node, host, signal)
        .then(
          (handle) => {
            if (!signal.aborted) refresh = handle.refresh;
          },
          (error) => {
            if (!signal.aborted) session.report(error);
          },
        );
    });
  });
  return {
    close,
    write(hole: number, value: unknown) {
      const binding = node.bindings.find((b) => b.hole === hole)!;
      if (binding.kind === "attribute") {
        element.setAttribute(binding.name, String(value));
      }
      values.set(hole, value);
      refresh?.();
      return true;
    },
  };
}

/** Runs private browser engines for the signed directory's history branches. */

import { dirname, join } from "@std/path";

import { spacePath } from "../scripts/space-path.ts";
import { RowDriver } from "../src/driver/mod.ts";
import {
  decodeClientMessage,
  decodeServerMessage,
  encodeMessage,
  type EventMessage,
} from "../src/protocol/mod.ts";
import { connectDirectory, type SessionSigners } from "./session.ts";

/** A directory branch with an isolated engine for the compiled UI. */
interface Branch {
  /** ID returned by the space's branch verb. */
  id: bigint;

  /** Position in retained main history. */
  position: bigint;

  /** Private listener scoped to the same signed space. */
  origin: string;

  /** Lifetime of this engine and its disposable database. */
  resources: AsyncDisposableStack;

  /** Original inputs in admission order for replay through the main engine. */
  events: Map<string, EventMessage>;

  /** Inputs awaiting a private receipt, retained across a disconnect. */
  pending: Map<string, EventMessage>;

  /** A single editor owns the private session while it is mounted. */
  mounted: boolean;
}

/** Starts the same native server over a disposable, single-space directory. */
type Start = (
  resources: AsyncDisposableStack,
  directory: string,
  space: string,
  actor: string,
  id: bigint,
) => Promise<string>;

/**
 * Materializes the retained base for an engine subscription. The directory's
 * branch projection serves exported rows, while a UI needs plan dictionaries,
 * session state and internal handler bindings from the engine.
 */
async function forkEngine(
  resources: AsyncDisposableStack,
  start: Start,
  data: string,
  space: string,
  id: bigint,
  actor: string,
) {
  const temp = await Deno.makeTempDir();
  resources.defer(() => Deno.remove(temp, { recursive: true }));
  const folder = spacePath(data, "data", space);
  const target = spacePath(temp, "data", space);
  await Deno.mkdir(target, { recursive: true });
  await Deno.copyFile(join(data, "creation.json"), join(temp, "creation.json"));
  for (const tree of ["records", "restore"] as const) {
    const copy = spacePath(temp, tree, space);
    await Deno.mkdir(dirname(copy), { recursive: true });
    await Deno.copyFile(spacePath(data, tree, space), copy);
  }
  for (const file of ["space.sqlite.space", "space.sqlite.ingress"]) {
    try {
      await Deno.copyFile(join(folder, file), join(target, file));
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    }
  }
  // SQLite's online backup includes committed WAL pages under a read snapshot.
  const backup = await new Deno.Command("sqlite3", {
    cwd: target,
    args: [
      "-readonly",
      join(folder, "space.sqlite"),
      ".backup space.sqlite",
    ],
  }).output();
  if (!backup.success) throw new Error("Cannot snapshot the development space");
  const origin = await start(resources, temp, space, actor, id);
  return origin + "/spaces/" + space;
}

/** Replays the browser inputs under the editor's identity and awaits each receipt. */
async function replay(
  origin: string,
  signers: SessionSigners,
  viewer: number,
  branch: Branch,
) {
  const { socket, metadata } = await connectDirectory(origin, viewer, signers);
  const driver = RowDriver.directory(
    socket,
    metadata.spaceId,
    signers.keys[viewer],
  );
  const outcomes = [];
  try {
    for (const event of branch.events.values()) {
      const outcome = await driver.invoke(event);
      if (outcome.kind === "busy") {
        throw new Error("Main is busy. Retry the merge.");
      }
      outcomes.push({
        status: outcome.kind,
        reason: "reason" in outcome ? outcome.reason.class : undefined,
      });
    }
    return outcomes;
  } finally {
    await driver.close();
  }
}

/** Shares saved branches across owner navigations for one running demo. */
export function spaceHistory(
  resources: AsyncDisposableStack,
  start: Start,
  data: string,
  origin: string,
  space: string,
  signers: SessionSigners,
  viewer: number,
) {
  const branches = new Map<bigint, Branch>();
  resources.defer(async () => {
    for (const branch of branches.values()) {
      await branch.resources.disposeAsync();
    }
  });
  const driver = () =>
    RowDriver.connectDirectory(
      origin,
      signers.keys[viewer],
      signers.identity,
      space,
    );

  /** Releases both the durable branch and its private engine. */
  async function discard(client: RowDriver, branch: Branch) {
    await client.discard(branch.id);
    branches.delete(branch.id);
    await branch.resources.disposeAsync();
  }

  return () => {
    let active: Branch | undefined;
    let review: PromiseWithResolvers<boolean> | undefined;

    /** A branch with an uncertain receipt must survive a disconnect. */
    async function leave(client: RowDriver) {
      if (!active) return;
      if (!active.events.size && !active.pending.size) {
        await discard(client, active);
      }
      active.mounted = false;
      active = undefined;
    }

    return {
      get activeId() {
        return active?.id;
      },
      get origin() {
        return active?.origin ?? origin;
      },
      get reviewing() {
        return !!review;
      },
      confirm(approved: boolean) {
        review?.resolve(approved);
      },
      async close() {
        if (!active) return;
        if (active.events.size || active.pending.size) {
          active.mounted = false;
          return;
        }
        const client = await driver();
        try {
          await leave(client);
        } finally {
          await client.close();
        }
      },
      /** Routes only the currently displayed branch to its private engine. */
      route(bytes: Uint8Array<ArrayBuffer>) {
        if (!active) return bytes;
        const request = decodeClientMessage(bytes);
        if (request.kind === "unsubscribe" || request.kind === "window") {
          return bytes;
        }
        if (
          (request.kind !== "subscribe" && request.kind !== "event") ||
          request.branch !== active.id || request.space !== space
        ) {
          throw new Error("Unexpected branch target");
        }
        // The listener itself selects this branch. Forward the native engine
        // request there without the directory projection extension.
        const scoped = { ...request, branch: undefined };
        if (scoped.kind === "event" && scoped.handler !== 0xffff_ffff) {
          active.pending.set(scoped.clientEventId, scoped);
        }
        return encodeMessage(scoped);
      },
      /** Records admitted work, excluding transient session refreshes. */
      received(bytes: Uint8Array<ArrayBuffer>) {
        if (!active || !active.pending.size) return;
        const { pending } = active;
        const frame = decodeServerMessage(bytes);
        if (frame.kind !== "frame") return;
        for (const outcome of frame.outcomes) {
          const event = pending.get(outcome.clientEventId);
          if (!event || outcome.kind === "busy") continue;
          pending.delete(outcome.clientEventId);
          if (
            outcome.kind === "committed" || outcome.kind === "undisclosed"
          ) {
            active.events.set(event.clientEventId, event);
          }
        }
      },
      /** Serializes owner operations with their resulting branch inventory. */
      async command(command: string, send: (value: object) => void) {
        const client = await driver();
        let outcomes;
        try {
          if (command === "refresh") {
            // Reads below also establish the viewer's authority.
          } else if (command === "live") {
            await leave(client);
          } else if (/^preview \d+$/.test(command)) {
            const position = BigInt(command.slice(8));
            if (
              !(await client.history()).some((tick) =>
                tick.position === position
              )
            ) {
              throw new Error("History position unavailable");
            }
            const id = await client.branch(position);
            await using temp = new AsyncDisposableStack();
            try {
              const url = await forkEngine(
                temp,
                start,
                data,
                space,
                id,
                signers.keys[viewer].did,
              );
              await leave(client);
              active = {
                id,
                position,
                origin: url,
                resources: temp.move(),
                events: new Map(),
                pending: new Map(),
                mounted: true,
              };
              branches.set(id, active);
            } catch (error) {
              await client.discard(id);
              throw error;
            }
          } else if (/^resume \d+$/.test(command)) {
            const saved = branches.get(BigInt(command.slice(7)));
            if (!saved || saved.mounted) throw new Error("Branch unavailable");
            saved.mounted = true;
            try {
              await leave(client);
              active = saved;
            } finally {
              saved.mounted = active === saved;
            }
          } else if (active && command === "discard") {
            await discard(client, active);
            active = undefined;
          } else if (active && command === "merge") {
            if (active.pending.size) {
              throw new Error("Branch has unconfirmed changes");
            }
            const current = active;
            const retained = (await client.branches()).find((b) =>
              b.id === current.id
            );
            if (
              !retained || retained.events ||
              retained.basePosition !== current.position
            ) {
              throw new Error("Branch has changed outside this demo");
            }
            outcomes = await replay(origin, signers, viewer, active);
            await client.merge(active.id);
            branches.delete(active.id);
            await active.resources.disposeAsync();
            active = undefined;
          } else if (active && command === "recover") {
            const recovered = await client.recover(
              active.position,
              (space, position) => {
                review = Promise.withResolvers<boolean>();
                send({ review: { space, position } });
                return review.promise;
              },
            );
            if (recovered) await leave(client);
          } else throw new Error("Unknown history action");
          return {
            ticks: await client.history(),
            active: active?.id,
            branches: Array.from(
              branches.values(),
              ({ id, position, events, mounted }) => ({
                id,
                position,
                events: events.size,
                mounted,
              }),
            ),
            outcomes,
          };
        } finally {
          review = undefined;
          await client.close();
        }
      },
    };
  };
}

/** Owner operations scoped to the lifetime of one upgraded socket. */
export type HistorySession = ReturnType<ReturnType<typeof spaceHistory>>;

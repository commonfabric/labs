/** Controls native history branches on the signed development directory. */

import { RowDriver } from "../src/driver/mod.ts";
import { decodeClientMessage } from "../src/protocol/mod.ts";
import type { SessionSigners } from "./session.ts";

/** Shares the owner's branch mounts across navigations on this listener. */
export function spaceHistory(
  origin: string,
  space: string,
  signers: SessionSigners,
  viewer: number,
) {
  const key = signers.keys[viewer];
  const mounted = new Set<bigint>();
  const driver = () =>
    RowDriver.connectDirectory(origin, key, signers.identity, space);

  return () => {
    let active: bigint | undefined;
    let review: PromiseWithResolvers<boolean> | undefined;

    /** Releases an empty preview. The directory retains edits for resumption. */
    async function leave(client: RowDriver) {
      if (active === undefined) return;
      const id = active;
      const branch = (await client.branches()).find((b) => b.id === id);
      if (branch?.events === 0n) await client.discard(id);
      mounted.delete(id);
      active = undefined;
    }

    return {
      get activeId() {
        return active;
      },
      get reviewing() {
        return !!review;
      },
      confirm(approved: boolean) {
        review?.resolve(approved);
      },
      async close() {
        if (active === undefined) return;
        const id = active;
        try {
          const client = await driver();
          try {
            await leave(client);
          } finally {
            await client.close();
          }
        } finally {
          mounted.delete(id);
        }
      },
      /** Forwards the signed socket's branch scope unchanged. */
      route(bytes: Uint8Array<ArrayBuffer>) {
        if (active === undefined) return bytes;
        const request = decodeClientMessage(bytes);
        // The previous connection closed its editor rooms. Late presence
        // traffic from that view has no destination in a history preview.
        if (request.kind === "editor") return;
        if (request.kind === "unsubscribe" || request.kind === "window") {
          return bytes;
        }
        if (
          (request.kind !== "subscribe" && request.kind !== "event") ||
          request.branch !== active || request.space !== space
        ) {
          throw new Error("Unexpected branch target");
        }
        return bytes;
      },
      /** Serializes owner operations with their resulting branch inventory. */
      async command(command: string, send: (value: object) => void) {
        const client = await driver();
        const inventory = async () =>
          (await client.branches()).filter((b) => b.principal === key.did);
        let outcomes;
        try {
          if (command === "refresh") {
            // Reads below also establish the viewer's authority.
          } else if (command === "live") {
            await leave(client);
          } else if (/^preview \d+$/.test(command)) {
            const position = BigInt(command.slice(8));
            const id = await client.branch(position);
            try {
              await leave(client);
              active = id;
              mounted.add(id);
            } catch (error) {
              await client.discard(id);
              throw error;
            }
          } else if (/^resume \d+$/.test(command)) {
            const id = BigInt(command.slice(7));
            if (
              !(await inventory()).some((b) => b.id === id) || mounted.has(id)
            ) {
              throw new Error("Branch unavailable");
            }
            mounted.add(id);
            try {
              await leave(client);
              active = id;
            } finally {
              if (active !== id) mounted.delete(id);
            }
          } else if (
            active !== undefined &&
            (command === "discard" || command === "merge")
          ) {
            if (command === "merge") outcomes = await client.merge(active);
            else await client.discard(active);
            mounted.delete(active);
            active = undefined;
          } else if (active !== undefined && command === "recover") {
            const branch = (await inventory()).find((b) => b.id === active);
            if (!branch) throw new Error("Branch unavailable");
            const recovered = await client.recover(
              branch.basePosition,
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
            active,
            branches: (await inventory()).map((
              { id, basePosition, events },
            ) => ({
              id,
              position: basePosition,
              events: Number(events),
              mounted: mounted.has(id),
            })),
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

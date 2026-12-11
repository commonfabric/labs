/** Correlates event appends with their acknowledgments on the memory socket. */

import { maxOf, minOf } from "@commonfabric/collections/math";
import { isFabricPlainObject } from "@commonfabric/data-model";
import { decodeMemoryBoundary } from "@commonfabric/memory/v2";
import { decodeCompressedMemoryMessage } from "@commonfabric/memory/v2/message-compression";

import { DelayProxy } from "../delay-proxy.ts";
import { WireRelay } from "./wire-relay.ts";

export interface EventFlight {
  event: string;
  sentAt: number;
  acknowledgedAt: number;
}

/** Returns the common overlap in milliseconds, or rejects a sequential burst. */
export function assertOverlap(
  flights: readonly EventFlight[],
  expectedEvents: number,
): number {
  if (
    expectedEvents < 2 || flights.length !== expectedEvents ||
    new Set(flights.map(({ event }) => event)).size !== expectedEvents ||
    flights.some(({ sentAt, acknowledgedAt }) =>
      !Number.isFinite(sentAt) || !Number.isFinite(acknowledgedAt) ||
      sentAt >= acknowledgedAt
    )
  ) {
    throw new Error(
      `Expected ${expectedEvents} distinct timed event appends, observed ${flights.length}`,
    );
  }
  const firstReply = minOf(flights.map((flight) => flight.acknowledgedAt));
  const lastStart = maxOf(flights.map((flight) => flight.sentAt));
  if (lastStart >= firstReply) {
    throw new Error("Burst events were not in flight together");
  }
  return firstReply - lastStart;
}

/**
 * Each browser owns one tap and delay proxy. A tap decodes copies of full
 * WebSocket messages after forwarding them. Only typed event append requests
 * and their matching responses contribute intervals.
 */
export function tap(upstream: URL) {
  let toServerBytes = 0;
  let toClientBytes = 0;
  const proxy = DelayProxy.start(upstream, {
    observe(chunk) {
      if (chunk.direction === "toServer") toServerBytes += chunk.bytes;
      else toClientBytes += chunk.bytes;
    },
  });
  const flights: EventFlight[] = [];
  const errors: string[] = [];
  const requests = new Map<string, { ids: string[]; sentAt: number }>();
  let observed = Promise.resolve();
  const relay = new WireRelay(proxy.url, (frame) => {
    const { connection, direction, data, at } = frame;
    observed = observed.then(async () => {
      const json = typeof data === "string"
        ? data
        : await decodeCompressedMemoryMessage(new Uint8Array(data));
      const value = decodeMemoryBoundary(json);
      if (!isFabricPlainObject(value) || typeof value.requestId !== "string") {
        return;
      }
      const key = `${connection}/${value.requestId}`;
      if (
        direction === "up" &&
        value.type === "transact" &&
        isFabricPlainObject(value.commit) &&
        Array.isArray(value.commit.eventAppends)
      ) {
        const ids = value.commit.eventAppends.flatMap((item) =>
          isFabricPlainObject(item) && typeof item.eventId === "string"
            ? [item.eventId]
            : []
        );
        requests.set(key, { ids, sentAt: at });
      } else if (direction === "down" && value.type === "response") {
        const request = requests.get(key);
        if (!request) return;
        requests.delete(key);
        if (value.error || !value.ok) {
          errors.push(
            `An event append was refused on request ${value.requestId}`,
          );
          return;
        }
        for (const event of request.ids) {
          flights.push({ event, sentAt: request.sentAt, acknowledgedAt: at });
        }
      }
    }).catch((error: unknown) => {
      errors.push(String(error));
    });
  });
  return {
    url: relay.url,

    /** Returns acknowledged event appends sent at or after `since`. */
    async take(since: number) {
      await observed;
      if (errors.length) throw new Error(errors.join("\n"));
      return flights.filter((event) => event.sentAt >= since);
    },

    bytes() {
      return { toServerBytes, toClientBytes };
    },
    async close() {
      const closed = await Promise.allSettled([relay.close(), proxy.close()]);
      for (const result of closed) {
        if (result.status === "rejected") throw result.reason;
      }
    },
  };
}

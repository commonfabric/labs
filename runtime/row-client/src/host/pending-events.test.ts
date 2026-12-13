import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { reloadForUpdate } from "../boot/reload.ts";
import {
  type Bytes,
  encodeMessage,
  type EndSession,
  type EventMessage,
  type SettledState,
} from "../protocol/mod.ts";
import {
  PendingEventsStore,
  type UnconfirmedAction,
} from "./pending-events.ts";

function storage() {
  const data = new Map<string, string>();
  return {
    data,
    getItem: (key: string) => data.get(key) ?? null,
    setItem: (key: string, value: string) => data.set(key, value),
    removeItem: (key: string) => data.delete(key),
  };
}

const update = {
  kind: "refused",
  reason: "update-required",
  features: ["next"],
} as const;
const closing = { kind: "closing", reason: "features" } as const;
const labels = ["Create entry", "Rename entry", "Confirm change"];

function events(): EventMessage[] {
  return ["01", "02", "03"].map((clientEventId, i) => ({
    kind: "event",
    clientEventId,
    space: i === 2 ? "bb" : "aa",
    instance: "ab",
    handler: i,
    createdAtMs: 123,
    arguments: Uint8Array.of(i, 255),
    sessionValues: Uint8Array.of(1, 2),
    dependencies: i === 1 ? ["01"] : [],
    evidence: Uint8Array.of(7),
  }));
}

function track(store: PendingEventsStore) {
  events().forEach((event, i) => store.track(event, labels[i]));
}

function sent(store: PendingEventsStore, now = 1) {
  const bytes: Bytes[] = [];
  store.replay((message) => {
    bytes.push(message);
    return true;
  }, now);
  return bytes;
}

describe("pending-events", () => {
  describe("CALL-18 journal recovery", () => {
    function restart() {
      const disk = storage();
      const open = () => new PendingEventsStore("server", "actor", "tab", disk);
      const original = open();
      const event = events()[0];
      original.track(event, labels[0]);
      expect(original.persist().saved).toBe(true);
      return { open, event, queue: open() };
    }

    const committed = {
      kind: "committed",
      positions: { space: 7n },
      minted: [],
    } as const;
    for (
      const disposition of [
        {
          ...committed,
          result: { kind: "value", value: { kind: "int", value: 42n } },
        },
        { ...committed, result: { kind: "withheld" } },
        { kind: "undisclosed" },
        { kind: "refused", reason: { class: "handler", detail: "closed" } },
        { kind: "fault" },
        { kind: "plan-changed" },
      ] as const
    ) {
      const name = disposition.kind === "committed"
        ? disposition.kind + " " + disposition.result.kind
        : disposition.kind;
      it("returns and clears " + name + " without retrying", async () => {
        const { queue, event, open } = restart();
        const outcome = {
          ...disposition,
          generation: 1n,
          clientEventId: event.clientEventId,
        };
        const result = await queue.recover(event.clientEventId, (saved) => {
          expect(encodeMessage(saved)).toEqual(encodeMessage(event));
          return Promise.resolve({ kind: "found", outcome });
        });
        expect(result).toEqual(outcome);
        expect(queue.actions).toEqual([]);
        expect(sent(open())).toEqual([]);
      });
    }

    it("holds admitted events on reconnect and resumes the same bytes only after a conclusive miss", async () => {
      const { queue, event, open } = restart();
      const lookup = (state: SettledState) =>
        queue.recover(event.clientEventId, () => Promise.resolve(state));
      expect(await lookup({ kind: "admitted" })).toEqual({ kind: "admitted" });
      queue.reconnect();
      expect(sent(queue)).toEqual([]);
      expect(sent(open())).toEqual([]);
      expect(queue.actions).toHaveLength(1);
      expect(await lookup({ kind: "not-recorded", trimmedBeforeMs: 122n }))
        .toEqual({ kind: "not-applied" });
      expect(sent(queue)).toEqual([encodeMessage(event)]);
      expect(sent(open())).toEqual([encodeMessage(event)]);
    });

    it("keeps a query refusal distinct from an event refusal", async () => {
      const { queue, event, open } = restart();
      const rejection = {
        kind: "rejected",
        reason: { class: "not-found" },
      } as const;
      expect(
        await queue.recover(
          event.clientEventId,
          () => Promise.resolve(rejection),
        ),
      ).toEqual(rejection);
      expect(sent(open())).toEqual([]);
      expect(queue.actions).toHaveLength(1);
    });

    it("does not clear an unrelated entry on a mismatched receipt", async () => {
      const { queue, event, open } = restart();
      await expect(queue.recover(event.clientEventId, () =>
        Promise.resolve({
          kind: "found",
          outcome: { generation: 1n, clientEventId: "ff", kind: "undisclosed" },
        }))).rejects.toThrow("Mismatched receipt");
      const restored = open();
      expect(sent(restored)).toEqual([encodeMessage(event)]);
      expect(restored.actions).toHaveLength(1);
    });

    it("preserves busy deadlines and serializes lookups through a transport failure", async () => {
      const { queue, event } = restart();
      const id = event.clientEventId;
      expect(sent(queue, 0)).toEqual([encodeMessage(event)]);
      queue.settle({ kind: "busy", clientEventId: id, retryAfterMs: 10 }, 1);
      const wait = Promise.withResolvers<SettledState>();
      const lookup = queue.recover(id, () => wait.promise);
      expect(sent(queue, 20)).toEqual([]);
      expect(
        await queue.recover(id, () => {
          throw new Error("duplicate");
        }),
      ).toBeUndefined();
      wait.reject(new Error("disconnected"));
      await expect(lookup).rejects.toThrow("disconnected");
      await queue.recover(
        id,
        () => Promise.resolve({ kind: "not-recorded", trimmedBeforeMs: 0n }),
      );
      expect(sent(queue, 10)).toEqual([]);
      expect(sent(queue, 11)).toEqual([encodeMessage(event)]);
    });

    for (const trimmedBeforeMs of [123n, 124n]) {
      it("preserves uncertainty at cutoff " + trimmedBeforeMs, async () => {
        const { queue, event, open } = restart();
        expect(
          await queue.recover(
            event.clientEventId,
            () => Promise.resolve({ kind: "not-recorded", trimmedBeforeMs }),
          ),
        ).toEqual({ kind: "outside-retry-window" });
        queue.reconnect();
        expect(sent(queue)).toEqual([]);
        expect(sent(open())).toEqual([]);
        expect(queue.actions).toHaveLength(1);
      });
    }
  });

  for (const end of [update, closing]) {
    it("replays three exact wire images after " + end.reason, () => {
      const disk = storage();
      const open = () => new PendingEventsStore("server", "actor", "tab", disk);
      const original = open();
      track(original);
      let reloads = 0;
      reloadForUpdate(end, original, () => {
        expect(disk.data.size).toBe(1);
        reloads++;
      }, () => {
        throw new Error("Unexpected prompt");
      });
      expect(reloads).toBe(1);
      const after = open();
      expect(sent(after)).toEqual(events().map(encodeMessage));
      expect(sent(after)).toEqual([]);
      expect(after.actions.map((a) => a.label)).toEqual(labels);
      for (const [i, event] of events().entries()) {
        const outcome = {
          kind: "committed",
          generation: 1n,
          clientEventId: event.clientEventId,
          positions: { space: BigInt(i + 1) },
          minted: [],
          result: { kind: "withheld" },
        } as const;
        after.settle(outcome);
        after.settle(outcome);
        expect(sent(open())).toEqual(events().slice(i + 1).map(encodeMessage));
      }
      expect(disk.data.size).toBe(0);
    });
  }

  it("keeps busy attempts, orders dependencies and forgets refused actions", () => {
    const disk = storage();
    const open = () => new PendingEventsStore("server", "actor", "tab", disk);
    const before = open();
    track(before);
    expect(before.persist().saved).toBe(true);
    const after = open();
    sent(after);
    after.settle({ clientEventId: "01", kind: "busy", retryAfterMs: 20 }, 1);
    expect(sent(after, 20)).toEqual([]);
    expect(sent(after, 21)).toEqual(events().slice(0, 2).map(encodeMessage));
    after.settle({
      clientEventId: "01",
      kind: "rejected",
      reason: { class: "policy" },
    });
    after.reconnect();
    expect(sent(after)).toEqual([encodeMessage(events()[2])]);
    const [text] = disk.data.values();
    expect(Object.keys(JSON.parse(text)[0]).sort()).toEqual(
      ["bytes", "clientEventId", "instance", "label", "space"],
    );
    expect(sent(open())).toEqual([encodeMessage(events()[2])]);
  });

  it("keeps actions separate across principals, deployments and tabs", () => {
    const disk = storage();
    const first = new PendingEventsStore("one", "user", "tab", disk);
    track(first);
    first.persist();
    expect(sent(new PendingEventsStore("two", "user", "tab", disk))).toEqual(
      [],
    );
    expect(sent(new PendingEventsStore("one", "other", "tab", disk))).toEqual(
      [],
    );
    expect(sent(new PendingEventsStore("one", "user", "next", disk))).toEqual(
      [],
    );
    expect(sent(new PendingEventsStore("one", "user", "tab", disk)))
      .toHaveLength(3);
  });

  for (const fault of ["read", "quota", "silent write"]) {
    it(
      "waits for a choice with the full action list on " + fault + " failure",
      () => {
        const pending = new PendingEventsStore("origin", "actor", "tab", {
          ...storage(),
          getItem() {
            if (fault === "read") throw new Error("unavailable");
            return null;
          },
          setItem() {
            if (fault === "quota") {
              throw new DOMException("Full", "QuotaExceededError");
            }
          },
        });
        track(pending);
        let reloads = 0;
        let choose: (() => void) | undefined;
        let reported: readonly UnconfirmedAction[] = [];
        reloadForUpdate(
          update,
          pending,
          () => reloads++,
          (actions, proceed) => {
            reported = actions;
            choose = proceed;
          },
        );
        expect(reloads).toBe(0);
        expect(reported).toEqual(
          events().map(({ clientEventId, space, instance }, i) => ({
            clientEventId,
            space,
            instance,
            label: labels[i],
          })),
        );
        expect(pending.actions).toEqual(reported);
        choose!();
        choose!();
        expect(reloads).toBe(1);
      },
    );
  }

  it("preserves the original snapshot when stored routing metadata is inconsistent", () => {
    const disk = storage();
    const open = () => new PendingEventsStore("server", "actor", "tab", disk);
    const first = open();
    track(first);
    first.persist();
    const [[key, text]] = disk.data;
    const records = JSON.parse(text);
    records[2].space = "ee";
    const corrupt = JSON.stringify(records);
    disk.setItem(key, corrupt);
    const fresh = open();
    let sends = 0;
    expect(() =>
      fresh.replay(() => {
        sends++;
        return true;
      })
    ).toThrow();
    expect(sends).toBe(0);
    expect(fresh.persist().saved).toBe(false);
    expect(disk.getItem(key)).toBe(corrupt);
  });

  it("leaves restart, expiry and other refusals to the session transport", () => {
    const disk = storage();
    const store = new PendingEventsStore("server", "actor", "tab", disk);
    track(store);
    const ends: EndSession[] = [{ kind: "closing", reason: "expired" }, {
      kind: "closing",
      reason: "restart",
    }, { kind: "refused", reason: "features", features: ["future"] }];
    const fail = () => {
      throw new Error("Unexpected reload");
    };
    for (const end of ends) {
      expect(reloadForUpdate(end, store, fail, fail)).toBe(false);
    }
    expect(disk.data.size).toBe(0);
  });
});

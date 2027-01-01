import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";

import {
  type Bytes,
  type EventMessage,
  readSpaceArguments,
  type ResultValue,
  spaceVerbs,
} from "@commonfabric/client/protocol";
import { DirectoryBusy, type RowDriver } from "@commonfabric/lib-shell/row";
import { describe, it } from "@commonfabric/test-support/test";

import { sendPending, storeStatement } from "../src/row/entry.ts";

const instance = "0a".repeat(32);
const statement = Uint8Array.of(1, 2, 3);
const refused = { kind: "refused", reason: { class: "guard" } };
const guard = { kind: "rejected", reason: { class: "guard" } };

/** A window of the view that lists delegations, holding one of them. */
function delegations(bytes: Bytes, revoked: boolean, more = false) {
  const id = bytes.toHex();
  const fields = new Map<number, { value: ResultValue }>([
    [3, { value: { kind: "bytes", value: bytes } }],
    [4, { value: { kind: "bool", value: revoked } }],
  ]);
  return {
    hasMore: more,
    edits: [{ kind: "place", id, at: 0 }, { kind: "update", id, fields }],
  };
}

/**
 * A connection to Home that gives each list of answers in turn. An `Error` is
 * thrown.
 */
function home(
  { invoke, describe = [], read = [] }: {
    invoke: unknown[];
    describe?: unknown[];
    read?: unknown[];
  },
) {
  const sent: EventMessage[] = [];
  const next = (answers: unknown[]) => {
    if (!answers.length) throw new Error("Unexpected request");
    const answer = answers.shift();
    return answer instanceof Error
      ? Promise.reject(answer)
      : Promise.resolve(answer);
  };
  const driver = {
    event: (handler: number, args: Bytes, _id: undefined, options: object) => ({
      handler,
      arguments: args,
      ...options,
    }),
    invoke(event: EventMessage) {
      sent.push(event);
      return next(invoke);
    },
    describe: () => next(describe),
    read: () => next(read),
  };
  return { sent, driver: driver as unknown as RowDriver };
}

/** Advances the clock from one wait to the next until `result` is there. */
async function elapse<T>(time: FakeTime, result: Promise<T>): Promise<T> {
  let waiting = true;
  const done = result.finally(() => waiting = false);
  while (waiting) await time.nextAsync();
  return done;
}

describe("storeStatement()", () => {
  const verbs = [
    ["record-delegation", spaceVerbs.recordDelegation],
    ["revoke-delegation", spaceVerbs.revokeDelegation],
  ] as const;
  for (const [verb, handler] of verbs) {
    it(`sends the same \`${verb}\` again while Home is busy`, async () => {
      using time = new FakeTime();
      const { driver, sent } = home({
        invoke: [
          new DirectoryBusy(),
          { kind: "busy", retryAfterMs: 250 },
          { kind: "committed" },
        ],
      });
      await elapse(time, storeStatement(driver, instance, verb, statement));
      expect(sent.length).toBe(3);
      expect(sent.every((event) => event === sent[0])).toBe(true);
      expect(sent[0]).toMatchObject({ handler, instance });
      expect(readSpaceArguments(sent[0].arguments)).toEqual(
        new Map([[1, { kind: "bytes", value: statement }]]),
      );
    });
  }

  it("finds a delegation that Home already holds, though Home is busy", async () => {
    using time = new FakeTime();
    const { driver, sent } = home({
      invoke: [guard],
      describe: [new DirectoryBusy(), { exports: [] }],
      read: [
        delegations(Uint8Array.of(9), false, true),
        new DirectoryBusy(),
        delegations(statement, false),
      ],
    });
    await elapse(
      time,
      storeStatement(driver, instance, "record-delegation", statement),
    );
    expect(sent.length).toBe(1);
  });

  it("sends no delegation again that Home already holds", async () => {
    const { driver, sent } = home({
      invoke: [],
      describe: [{ exports: [] }],
      read: [delegations(statement, false)],
    });
    await storeStatement(
      driver,
      instance,
      "record-delegation",
      statement,
      true,
    );
    expect(sent.length).toBe(0);
  });

  it("sends a delegation again that Home does not hold", async () => {
    const { driver, sent } = home({
      invoke: [{ kind: "committed" }],
      describe: [{ exports: [] }],
      read: [delegations(Uint8Array.of(9), false)],
    });
    await storeStatement(
      driver,
      instance,
      "record-delegation",
      statement,
      true,
    );
    expect(sent.length).toBe(1);
  });

  it("throws if Home holds another delegation or has revoked this one", async () => {
    for (
      const held of [
        delegations(Uint8Array.of(9), false),
        delegations(statement, true),
      ]
    ) {
      const { driver } = home({
        invoke: [guard],
        describe: [{ exports: [] }],
        read: [held],
      });
      await expect(
        storeStatement(driver, instance, "record-delegation", statement),
      ).rejects.toThrow("Something changed at the same time");
    }
  });

  it("throws after one attempt at a revocation that is refused", async () => {
    const { driver, sent } = home({ invoke: [refused] });
    await expect(
      storeStatement(driver, instance, "revoke-delegation", statement),
    ).rejects.toThrow("Something changed at the same time");
    expect(sent.length).toBe(1);
  });
});

describe("sendPending()", () => {
  const key = "delegation";

  /** Records in memory. An update of `broken` fails. */
  function records(entries: [string, unknown][], broken?: string) {
    const held = new Map(entries);
    return {
      held,
      update(at: string, change: (value: unknown) => unknown) {
        if (at === broken) return Promise.reject(new Error("No storage"));
        const value = change(held.get(at));
        if (value === undefined) held.delete(at);
        else held.set(at, value);
        return Promise.resolve(value);
      },
    };
  }

  /** Runs `sendPending()` and lists whether each send was a repetition. */
  async function run(stored: ReturnType<typeof records>) {
    const sent: boolean[] = [];
    const kept = await sendPending(
      stored,
      key,
      statement,
      (bytes, repeated) => {
        expect(bytes).toEqual(statement);
        sent.push(repeated);
        return Promise.resolve();
      },
    );
    return { sent, kept };
  }

  it("clears both records after the first send", async () => {
    const stored = records([[key, statement]]);
    expect(await run(stored)).toEqual({ sent: [false], kept: false });
    expect(stored.held.size).toBe(0);
  });

  it("says that an earlier page has sent the same delegation", async () => {
    const stored = records([[key, statement], [key + ".sent", statement]]);
    expect(await run(stored)).toEqual({ sent: [true], kept: false });
  });

  it("does not take another delegation for a repetition", async () => {
    const other = Uint8Array.of(1, 2, 4);
    const stored = records([[key, statement], [key + ".sent", other]]);
    expect(await run(stored)).toEqual({ sent: [false], kept: false });
  });

  it("keeps the note of a send that fails", async () => {
    const stored = records([[key, statement]]);
    await expect(
      sendPending(
        stored,
        key,
        statement,
        () => Promise.reject(new Error("Lost connection")),
      ),
    ).rejects.toThrow("Lost connection");
    expect(stored.held.get(key + ".sent")).toEqual(statement);
    expect(await run(stored)).toEqual({ sent: [true], kept: false });
  });

  it("keeps a newer delegation that arrived during the send", async () => {
    const newer = Uint8Array.of(9);
    const stored = records([[key, statement]]);
    await sendPending(stored, key, statement, () => {
      stored.held.set(key, newer);
      return Promise.resolve();
    });
    expect([...stored.held]).toEqual([[key, newer]]);
  });

  it("sends without the note if it cannot be stored", async () => {
    const stored = records([[key, statement]], key + ".sent");
    expect(await run(stored)).toEqual({ sent: [false], kept: true });
  });
});

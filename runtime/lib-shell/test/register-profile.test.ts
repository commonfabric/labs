import { expect } from "@std/expect";

import type { EventMessage } from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import { registerProfile } from "../src/row/connection.ts";
import { DirectoryBusy, type RowDriver } from "../src/row/device-identity.ts";

const homeAddress = "cf://server.invalid/did:key:home/~root";
const profileAddress = "cf://server.invalid/did:key:profile/~root";
const space = "0a".repeat(32);
const entity = "0b".repeat(32);

const addProfile = {
  kind: "verb",
  name: "addProfile",
  id: 7,
  event: {
    kind: "record",
    fields: [
      { id: 3, name: "root", type: { kind: "text" } },
      { id: 4, name: "target", type: { kind: "instance" } },
    ],
  },
};

const target = {
  kind: "found",
  target: { kind: "instance" },
  space,
  entity,
};

/**
 * A connection to Home that gives each list of answers in turn, then its last
 * answer again. An `Error` is thrown.
 */
function home(
  {
    resolve = [target],
    describe = [],
    invoke = [{ kind: "committed" }],
    exports = [
      addProfile,
    ],
  }: {
    resolve?: unknown[];
    describe?: unknown[];
    invoke?: unknown[];
    exports?: unknown[];
  },
) {
  const sent: EventMessage[] = [];
  const descriptions = [...describe, { planHash: "plan", exports }];
  const next = (answers: unknown[]) => {
    const answer = answers.length > 1 ? answers.shift() : answers[0];
    return answer instanceof Error
      ? Promise.reject(answer)
      : Promise.resolve(answer);
  };
  const driver = {
    resolve: () => next(resolve),
    describe: () => next(descriptions),
    event: (
      handler: number,
      args: Uint8Array,
      clientEventId: string,
      options: object,
    ) => ({ handler, arguments: args, clientEventId, ...options }),
    invoke(event: EventMessage) {
      sent.push(event);
      return next(invoke);
    },
  };
  return { sent, driver: driver as unknown as RowDriver };
}

describe("registerProfile()", () => {
  it("adds the profile once its server and Home are ready", async () => {
    const { driver, sent } = home({
      resolve: [
        new DirectoryBusy(),
        { kind: "unavailable", retryAfterMs: 1 },
        target,
      ],
      describe: [new DirectoryBusy()],
      invoke: [{ kind: "busy", retryAfterMs: 1 }, { kind: "committed" }],
    });
    await registerProfile(driver, homeAddress, profileAddress);
    expect(sent.length).toBe(2);
    expect(sent[1]).toBe(sent[0]);
    const [event] = sent;
    expect(event.handler).toBe(addProfile.id);
    expect(event.instance).toBe(entity);
    expect(event.planHash).toBe("plan");
    // Text travels as UTF-16, least significant byte first.
    const text = Array.from(
      profileAddress,
      (c) => c.charCodeAt(0).toString(16) + "00",
    ).join("");
    expect(event.arguments.toHex()).toContain(text);
    expect(event.arguments.toHex()).toContain(space + entity);
  });

  const failures: [string, Parameters<typeof home>[0], string][] = [
    [
      "a profile that does not exist",
      { resolve: [{ kind: "notFound" }] },
      "Could not resolve persona profile or Home root",
    ],
    [
      "a Home without the verb",
      { exports: [] },
      "Home does not expose addProfile",
    ],
    [
      "a verb that takes no profile",
      {
        exports: [{ ...addProfile, event: { kind: "record", fields: [] } }],
      },
      "Home addProfile is missing required fields",
    ],
    [
      "a refused write",
      { invoke: [{ kind: "refused", reason: { class: "policy" } }] },
      "Registering persona profile in Home failed",
    ],
  ];
  for (const [name, answers, message] of failures) {
    it("reports " + name, async () => {
      const { driver, sent } = home(answers);
      await expect(registerProfile(driver, homeAddress, profileAddress))
        .rejects.toThrow(message);
      expect(sent.length).toBe(answers.invoke ? 1 : 0);
    });
  }
});

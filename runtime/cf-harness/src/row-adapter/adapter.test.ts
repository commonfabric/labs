import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { withDeployment } from "../../../row-client/conformance/mod.ts";
import {
  didFromDigest,
  fullScope,
  issueDelegation,
} from "../../../row-client/src/identity/mod.ts";
import {
  connectRowAdapter,
  enqueueHarnessTask,
  type HarnessTaskSite,
} from "./mod.ts";

describe("Harness row adapter", () => {
  it("enforces a public read bound and refuses an overlong delegation without retry", async () => {
    await withDeployment(
      async ({ identity, key, other, space, withDirectory }) => {
        await withDirectory(async (url) => {
          const directory = {
            space: didFromDigest(Uint8Array.fromHex(space)),
            entity: "~space",
          };
          const policy = { ceiling: [], label: () => ({}) };
          const bounded = await connectRowAdapter(
            url,
            { key, readBound: [], directory },
            identity,
            policy,
          );
          try {
            expect(bounded.discover().views).toContain("me");
            expect(bounded.discover().views).not.toContain("members");
          } finally {
            await bounded.close();
          }
          const start = BigInt(Date.now());
          const link = issueDelegation(key, {
            delegate: other.did,
            kind: "acts-for",
            scope: fullScope,
            notBefore: start,
            expires: start + 3600001n,
          });
          await expect(connectRowAdapter(
            url,
            {
              key: other,
              delegationChain: [link],
              directory,
            },
            identity,
            policy,
          )).rejects.toThrow("authentication");
        });
      },
    );
  });

  it("stages an immutable non-repeatable request only through a handler", () => {
    const staged: Parameters<HarnessTaskSite["enqueue"]>[0][] = [];
    const site: HarnessTaskSite = {
      sink: "harness",
      origin: "handler",
      repeatable: false,
      enqueue: (request) => staged.push(request),
    };
    const payload = Uint8Array.of(1, 2);
    enqueueHarnessTask(site, payload, 3);
    payload.fill(0);
    for (const wrong of [{ origin: "derived" }, { repeatable: true }]) {
      expect(() =>
        enqueueHarnessTask(Object.assign({}, site, wrong), payload, 3)
      ).toThrow("Invalid harness task site");
    }
    expect(staged).toEqual([{
      sink: "harness",
      repeatable: false,
      payload: Uint8Array.of(1, 2),
      label: 3,
    }]);
  });
});

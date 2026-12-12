import { expect } from "@std/expect";

import {
  Identity,
  issueDelegation,
  type PrincipalDID,
} from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";

import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "../../src/storage/v2-emulate.ts";

const owner = await Identity.fromPassphrase("v2-emulate owner");
const guest = await Identity.fromPassphrase("v2-emulate guest");
const spaceKey = await Identity.fromPassphrase("v2-emulate space");
const space = spaceKey.did();

describe("EmulatedStorageManager", () => {
  describe("instance members", () => {
    describe("close()", () => {
      it("ends its sessions on a server it shares, which counts none of them as a client session from then on", async () => {
        // A session whose connection only closed would stay a client session
        // for its detach grace; the guest stands for the serving loop that
        // asks.

        const server = newLoopbackServer();
        const storage = EmulatedStorageManager.connectTo(server, { as: owner });
        try {
          expect((await storage.open(space).sync("of:closing")).error)
            .toBeUndefined();
          expect(
            server.hasLiveSessionsForSpace(space, {
              excludePrincipal: guest.did(),
            }),
          ).toBe(true);

          await storage.close();

          expect(
            server.hasLiveSessionsForSpace(space, {
              excludePrincipal: guest.did(),
            }),
          ).toBe(false);
        } finally {
          await storage.close();
          await server.close();
        }
      });
    });

    describe("delegationChainFor()", () => {
      it("returns a copy of the chain added over a space, and nothing for another space", async () => {
        const toOwner = await issueDelegation(spaceKey, {
          aud: owner.did(),
          sub: space as PrincipalDID,
          cmd: "/memory",
          pol: [],
        });
        const toGuest = await issueDelegation(owner, {
          aud: guest.did(),
          sub: space as PrincipalDID,
          cmd: "/memory",
          pol: [],
        });
        const chain = [toOwner.bytes, toGuest.bytes];
        const storage = EmulatedStorageManager.emulate({ as: guest });
        try {
          expect(storage.delegationChainFor(space)).toBeUndefined();
          await storage.addDelegationChain(chain);

          const held = storage.delegationChainFor(space);
          expect(held).toEqual(chain);
          held?.[0].fill(0);
          expect(storage.delegationChainFor(space)).toEqual(chain);
          expect(storage.delegationChainFor(owner.did())).toBeUndefined();
        } finally {
          await storage.close();
        }
      });
    });
  });
});

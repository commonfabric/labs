import { expect } from "@std/expect";

import { connect, loopback } from "../v2/client.ts";
import { Server } from "../v2/server.ts";
import {
  testSessionOpenAuthFactory,
  testSessionOpenServerOptions,
} from "./v2-auth-test-helpers.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const space = "did:key:z6Mk-memory-v2-server-unencodable-commit";

const setOperation = (id: string, value: unknown) => ({
  op: "set" as const,
  id,
  value: { value } as never,
});

describe("server", () => {
  describe("transact()", () => {
    // A commit reaches `transact()` decoded, and the boundary decoder refuses
    // what the encoder does, so these cases hand the server a commit in
    // process, as a host that takes one without the wire would.

    let server: Server;

    beforeEach(() => {
      server = new Server({
        ...testSessionOpenServerOptions,
        store: new URL("memory://memory-v2-server-unencodable-commit"),
        subscriptionRefreshDelayMs: "manual",
      });
    });

    afterEach(async () => {
      await server.close();
    });

    /** Opens a session on `server` and returns its id. */
    const openSession = async (): Promise<string> => {
      const client = await connect({ transport: loopback(server) });
      await client.mount(space, {}, testSessionOpenAuthFactory);
      const [session] = server.accessForTestingOnly.sessionsForSpace(space);
      expect(session).toBeDefined();
      return session!.id;
    };

    it("returns an `UnencodableValueError` whose `code` is the refusal's kind and whose message names the operation", async () => {
      const sessionId = await openSession();

      const response = await server.transact({
        type: "transact",
        requestId: "commit-1",
        space,
        sessionId,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [
            setOperation("of:fine", { n: 1 }),
            setOperation("of:refused", { ["k".repeat(1025)]: 1 }),
          ],
        },
      });

      expect(response.ok).toBeUndefined();
      expect(response.error?.name).toBe("UnencodableValueError");
      expect(response.error?.code).toBe("record-key-too-long");
      expect(response.error?.message).toMatch(
        /^operation 1 of the commit holds a value that cannot be encoded: /,
      );
    });

    it("admits the same session's next commit after refusing one", async () => {
      const sessionId = await openSession();
      await server.transact({
        type: "transact",
        requestId: "commit-1",
        space,
        sessionId,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [setOperation("of:refused", { ["k".repeat(1025)]: 1 })],
        },
      });

      const response = await server.transact({
        type: "transact",
        requestId: "commit-2",
        space,
        sessionId,
        commit: {
          localSeq: 1,
          reads: { confirmed: [], pending: [] },
          operations: [setOperation("of:fine", { n: 1 })],
        },
      });

      expect(response.error).toBeUndefined();
      expect(response.ok?.seq).toBeGreaterThan(0);
    });
  });
});

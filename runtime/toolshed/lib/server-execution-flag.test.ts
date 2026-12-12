import { expect } from "@std/expect";
import { SERVER_EXECUTION_DEFAULT_ENABLED } from "@commonfabric/memory/v2/server-execution-default";
import { Identity } from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";
import {
  memoryAclPrincipalsFor,
  serverExecutionEnabledFromEnv,
} from "@/lib/server-execution-flag.ts";

// The toolshed process's ONE flag resolution (server-execution v2 Phase 7,
// the flip): unset means the FIRST-PARTY DEFAULT — the value of
// `SERVER_EXECUTION_DEFAULT_ENABLED`, whichever it is — and an explicit
// "false" is the OFF arm and an explicit "true" the ON arm. Tests pin the
// contract against the constant rather than duplicating its current value,
// so a deliberate default change stays a one-value edit while CI exercises
// both resolved roles.

const envOf = (values: Record<string, string | undefined>) => (name: string) =>
  values[name];

describe("serverExecutionEnabledFromEnv", () => {
  it("resolves an UNSET flag to the first-party default", () => {
    expect(serverExecutionEnabledFromEnv(envOf({}))).toBe(
      SERVER_EXECUTION_DEFAULT_ENABLED,
    );
  });

  it("honors an explicit value either way so both CI arms stay selectable", () => {
    expect(
      serverExecutionEnabledFromEnv(
        envOf({ EXPERIMENTAL_SERVER_EXECUTION: "false" }),
      ),
    ).toBe(false);
    expect(
      serverExecutionEnabledFromEnv(
        envOf({ EXPERIMENTAL_SERVER_EXECUTION: "true" }),
      ),
    ).toBe(true);
  });

  it("follows the posture another host publishes, unless the flag is set explicitly", () => {
    for (const followed of [true, false]) {
      const posture = JSON.stringify({ serverExecution: followed });
      expect(
        serverExecutionEnabledFromEnv(
          envOf({ EXPERIMENTAL_FOLLOWED_POSTURE: posture }),
        ),
      ).toBe(followed);
      expect(
        serverExecutionEnabledFromEnv(
          envOf({
            EXPERIMENTAL_FOLLOWED_POSTURE: posture,
            EXPERIMENTAL_SERVER_EXECUTION: String(!followed),
          }),
        ),
      ).toBe(!followed);
    }
  });

  it("garbage reads as unset (the canonical mapping's warn-and-ignore), so it resolves to the default", () => {
    const originalWarn = console.warn;
    console.warn = () => {};
    try {
      expect(
        serverExecutionEnabledFromEnv(
          envOf({ EXPERIMENTAL_SERVER_EXECUTION: "yes" }),
        ),
      ).toBe(SERVER_EXECUTION_DEFAULT_ENABLED);
    } finally {
      console.warn = originalWarn;
    }
  });
});

describe("memoryAclPrincipalsFor", () => {
  // OW31 (RULED 2026-08-18/19): the process identity is a DELEGATING principal
  // under the flag (session-level acting-as-owner READ binding; ACL-only
  // service reads), NEVER an OWNER-class service DID by default — the
  // operator's configured list is verbatim there, retiring the Phase-7
  // implicit-OWNER blanket. OFF the flag the process identity is an
  // OWNER-class service DID, for the indexed-collection host's sessions.

  const me = "did:key:z6MkToolshedProcess";
  const operator = "did:key:z6MkOperator";

  it("OFF the flag: the configured list with the process identity added, and an EMPTY delegating list (the binding is unreachable)", () => {
    expect(
      memoryAclPrincipalsFor({
        configured: [operator],
        processIdentityDid: me,
        serverExecution: false,
      }),
    ).toEqual({ serviceDids: [operator, me], delegatingDids: [] });
    expect(
      memoryAclPrincipalsFor({
        configured: [],
        processIdentityDid: me,
        serverExecution: false,
      }),
    ).toEqual({ serviceDids: [me], delegatingDids: [] });
    expect(
      memoryAclPrincipalsFor({
        configured: [me, operator],
        processIdentityDid: me,
        serverExecution: false,
      }),
    ).toEqual({ serviceDids: [me, operator], delegatingDids: [] });
  });

  it("ON: the process identity is DELEGATING and — the absolute pin — NOT an OWNER-class service DID unless the operator configured it", () => {
    expect(
      memoryAclPrincipalsFor({
        configured: [operator],
        processIdentityDid: me,
        serverExecution: true,
      }),
    ).toEqual({ serviceDids: [operator], delegatingDids: [me] });
    // The absolute pin (OW31's guard against creep): under ON the
    // process identity is not an OWNER-class service DID by default.
    expect(
      memoryAclPrincipalsFor({
        configured: [operator],
        processIdentityDid: me,
        serverExecution: true,
      }).serviceDids,
    ).not.toContain(me);
  });

  it("returns the caller's `listsPeer` as `isDelegatingPeer` under the flag, and none off it", () => {
    const listsPeer = (did: string) => did === "did:key:z6MkPeerToolshed";

    expect(
      memoryAclPrincipalsFor({
        configured: [],
        processIdentityDid: me,
        serverExecution: true,
        listsPeer,
      }),
    ).toEqual({
      serviceDids: [],
      delegatingDids: [me],
      isDelegatingPeer: listsPeer,
    });
    expect(
      memoryAclPrincipalsFor({
        configured: [],
        processIdentityDid: me,
        serverExecution: false,
        listsPeer,
      }),
    ).toEqual({ serviceDids: [me], delegatingDids: [] });
  });

  describe("with `delegating`", () => {
    // A person's toolshed: its peers are the provider's serving identities.

    const provider = async (byte: number) =>
      (await Identity.fromRaw(new Uint8Array(32).fill(byte))).did();

    it('returns an `isDelegatingPeer` that answers `"reads"` for exactly the listed DIDs, in place of `listsPeer`', async () => {
      const serving = await provider(41);
      const other = await provider(42);

      const principals = memoryAclPrincipalsFor({
        configured: [operator],
        processIdentityDid: me,
        serverExecution: true,
        listsPeer: () => true,
        delegating: [serving],
      });

      expect(principals.serviceDids).toEqual([operator]);
      expect(principals.delegatingDids).toEqual([me]);
      expect(principals.isDelegatingPeer?.(serving)).toBe("reads");
      expect(principals.isDelegatingPeer?.(other)).toBe(false);
    });

    it("returns no `isDelegatingPeer` for an empty list", () => {
      expect(
        memoryAclPrincipalsFor({
          configured: [],
          processIdentityDid: me,
          serverExecution: true,
          delegating: [],
        }),
      ).toEqual({ serviceDids: [], delegatingDids: [me] });
    });

    it("throws without server execution", async () => {
      const serving = await provider(41);

      expect(() =>
        memoryAclPrincipalsFor({
          configured: [],
          processIdentityDid: me,
          serverExecution: false,
          delegating: [serving],
        })
      ).toThrow("requires server execution");
    });

    it("throws for a DID that is not a principal's DID", () => {
      expect(() =>
        memoryAclPrincipalsFor({
          configured: [],
          processIdentityDid: me,
          serverExecution: true,
          delegating: ["did:key:z6MkNotAKey"],
        })
      ).toThrow("not a principal's DID");
    });

    it("throws for the process identity", async () => {
      const self = await provider(43);

      expect(() =>
        memoryAclPrincipalsFor({
          configured: [],
          processIdentityDid: self,
          serverExecution: true,
          delegating: [self],
        })
      ).toThrow("own identity");
    });

    it("throws for a DID `configured` lists as a service DID", async () => {
      const serving = await provider(41);

      expect(() =>
        memoryAclPrincipalsFor({
          configured: [serving],
          processIdentityDid: me,
          serverExecution: true,
          delegating: [serving],
        })
      ).toThrow("both list");
    });
  });

  it("operator-configured OWNER-class listing of the process identity is kept VERBATIM (scope report flag F1: explicit configuration wins; the route logs the combination)", () => {
    expect(
      memoryAclPrincipalsFor({
        configured: [me, operator],
        processIdentityDid: me,
        serverExecution: true,
      }),
    ).toEqual({ serviceDids: [me, operator], delegatingDids: [me] });
  });
});

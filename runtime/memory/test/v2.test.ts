import { assert, assertEquals, assertThrows } from "@std/assert";
import { expect } from "@std/expect";

import {
  type EntityRef,
  entityRefFromString,
  resetModernCellRepConfig,
  setModernCellRepConfig,
} from "@commonfabric/data-model/cell-rep";
import { describe, it } from "@commonfabric/test-support/test";

import {
  acquireServerExecutionEnabler,
  compatibleMemoryProtocolFlags,
  decodeMemoryBoundary,
  DEFAULT_BRANCH,
  encodeMemoryBoundary,
  type EntityDocument,
  getEntityDocumentMetadata,
  getMemoryProtocolFlags,
  identityOfScopeKey,
  MEMORY_PROTOCOL,
  parseMemoryProtocolFlags,
  principalOfSessionKey,
  resetCommitPreconditionsConfig,
  resetMessageCompressionConfig,
  resetServerExecutionConfig,
  resetSyncSchemaTableConfig,
  serverExecutionEnablerCount,
  setCommitPreconditionsConfig,
  setMessageCompressionConfig,
  setServerExecutionConfig,
  setSyncSchemaTableConfig,
  toDocumentPath,
  toDocumentSelector,
  toValuePath,
  wireMemoryProtocolFlags,
} from "../v2.ts";

const toEntityDocument = (
  value: unknown,
  source?: EntityRef,
  metadata: Record<string, unknown> = {},
) => {
  const document: Record<string, unknown> = {
    ...metadata,
    ...(source !== undefined ? { source } : {}),
  };
  if (value !== undefined) {
    document.value = value;
  }
  return document;
};

//
// Flag-independent tests (run once, not per-flag-state)
//

describe("memory v2 protocol constants", () => {
  it("exports the phase-1 protocol constants", () => {
    assertEquals(MEMORY_PROTOCOL, "memory");
    assertEquals(DEFAULT_BRANCH, "");
  });
});

describe("memory v2 documents", () => {
  it("builds explicit in-memory documents", () => {
    const source = entityRefFromString("abc123");
    assertEquals(
      toEntityDocument({ hello: "world" }, source),
      {
        value: { hello: "world" },
        source,
      },
    );
  });

  it("builds explicit logical documents", () => {
    assertEquals(
      toEntityDocument({
        hello: "world",
      }),
      {
        value: { hello: "world" },
      },
    );
  });

  it("extracts document metadata without value", () => {
    const source = entityRefFromString("abc123");
    const document: EntityDocument = {
      value: { hello: "world" },
      source,
      label: "example",
      count: 2,
    };

    assertEquals(
      getEntityDocumentMetadata(document),
      {
        source,
        label: "example",
        count: 2,
      },
    );
  });
});

describe("principalOfSessionKey()", () => {
  it("returns the decoded principal of a session key", () => {
    expect(principalOfSessionKey("session:did%3Akey%3Aalice:s%3A1")).toBe(
      "did:key:alice",
    );
  });

  it("returns `undefined` for a session key with too few or too many segments", () => {
    expect(principalOfSessionKey("session:did%3Akey%3Aalice")).toBeUndefined();
    expect(principalOfSessionKey("session:did%3Akey%3Aalice:s:1"))
      .toBeUndefined();
  });

  it("returns `undefined` for a principal that does not decode", () => {
    expect(principalOfSessionKey("session:%E0%A4%A:s1")).toBeUndefined();
  });
});

describe("identityOfScopeKey()", () => {
  it("returns the decoded principal and session of a session key", () => {
    expect(identityOfScopeKey("session:did%3Akey%3Aalice:s%3A1")).toEqual({
      principal: "did:key:alice",
      sessionId: "s:1",
    });
  });

  it("returns the decoded principal of a user key", () => {
    expect(identityOfScopeKey("user:did%3Akey%3Aalice")).toEqual({
      principal: "did:key:alice",
    });
  });

  it("returns `undefined` for a session key with too few or too many segments", () => {
    expect(identityOfScopeKey("session:did%3Akey%3Aalice")).toBeUndefined();
    expect(identityOfScopeKey("session:did%3Akey%3Aalice:s:1"))
      .toBeUndefined();
  });

  it("returns `undefined` for a session key whose principal or session does not decode", () => {
    expect(identityOfScopeKey("session:%E0%A4%A:s1")).toBeUndefined();
    expect(identityOfScopeKey("session:did%3Akey%3Aalice:%E0%A4%A"))
      .toBeUndefined();
  });

  it("returns `undefined` for a user key with an empty or undecodable principal", () => {
    expect(identityOfScopeKey("user:")).toBeUndefined();
    expect(identityOfScopeKey("user:%E0%A4%A")).toBeUndefined();
  });

  it("returns `undefined` for the space key", () => {
    expect(identityOfScopeKey("space")).toBeUndefined();
  });
});

describe("acquireServerExecutionEnabler()", () => {
  it("returns a release that gives up its own claim once however often it is called", () => {
    const before = serverExecutionEnablerCount();
    const first = acquireServerExecutionEnabler();
    const second = acquireServerExecutionEnabler();
    try {
      expect(serverExecutionEnablerCount()).toBe(before + 2);
      first();
      first();
      expect(serverExecutionEnablerCount()).toBe(before + 1);
    } finally {
      first();
      second();
    }
    expect(serverExecutionEnablerCount()).toBe(before);
  });
});

describe("memory v2 paths", () => {
  it("document paths are explicit full-document paths", () => {
    assertEquals([...toDocumentPath([])], []);
    assertEquals(
      [...toDocumentPath(["value", "items", "0", "title"])],
      ["value", "items", "0", "title"],
    );
  });

  it("value-relative paths stay distinct from document paths", () => {
    assertEquals([...toValuePath([])], []);
    assertEquals(
      toDocumentSelector({
        path: toValuePath(["items", "0"]),
        schema: false,
      }),
      {
        path: toDocumentPath(["value", "items", "0"]),
        schema: false,
      },
    );
  });
});

//
// Flag-mechanism test (explicitly tests both OFF and ON in one test)
//

describe("memory v2 flags", () => {
  it("reflects the active runtime storage flags", () => {
    resetModernCellRepConfig();
    resetCommitPreconditionsConfig();
    resetMessageCompressionConfig();
    resetSyncSchemaTableConfig();
    setServerExecutionConfig(false);
    setModernCellRepConfig(false);
    setCommitPreconditionsConfig(false);
    setMessageCompressionConfig(false);
    setSyncSchemaTableConfig(false);

    assertEquals(getMemoryProtocolFlags(), {
      genesisRoot: true,
      spaceKind: true,
      modernCellRep: false,
      stableExpressionResultIds: true,
      commitPreconditions: false,
      applyOp: true,
      operationCodecs: ["codemirror-changeset@1"],
      messageCompressionV1: false,
      // Build-inherent capability, not configuration: always advertised.
      sqliteCommitRowLabelEval: true,
      sqliteQueryReader: true,
      pendingReadStacks: true,
      verdictCatchUpMarkers: true,
      entityIdListing: true,
      entityIdPagination: true,
      entityIdLookup: true,
      sessionHoldings: true,
      viewScopedReplicationV1: false,
      sessionReadCeiling: true,
      markedSplicesV1: true,
      presenceV1: true,
      sessionReportV1: true,
      instanceNameMark: true,
      branches: true,
      patternLifecycleOrigins: true,
      patternLifecycleScopes: true,
      patternLifecycle: false,
      servedRequests: false,
      spaceInvites: false,
      spaceInvitesRevision: true,
      sessionClose: true,
      connectionAuth: true,
      sessionOpenProofs: true,
      admissionNotice: true,
      elidedVerdicts: true,
      routedAuthV1: false,
      routedCompressionV1: false,
      routedLargeMessagesV1: true,
      syncCrossingsV1: true,
      watchRemoveV1: true,
      syncPartsV1: true,
      syncCidReferencesV1: false,
      watchSetPartsV1: true,
      syncSchemaTableV2: false,
      syncLabelTableV1: true,
      commitLabelTableV1: true,
      groupedCommitReadsV1: true,
    });

    setModernCellRepConfig(true);
    setCommitPreconditionsConfig(true);
    setMessageCompressionConfig(true);
    setSyncSchemaTableConfig(true);

    assertEquals(getMemoryProtocolFlags(), {
      genesisRoot: true,
      spaceKind: true,
      modernCellRep: true,
      stableExpressionResultIds: true,
      commitPreconditions: true,
      applyOp: true,
      operationCodecs: ["codemirror-changeset@1"],
      messageCompressionV1: true,
      sqliteCommitRowLabelEval: true,
      sqliteQueryReader: true,
      pendingReadStacks: true,
      verdictCatchUpMarkers: true,
      entityIdListing: true,
      entityIdPagination: true,
      entityIdLookup: true,
      sessionHoldings: true,
      viewScopedReplicationV1: false,
      sessionReadCeiling: true,
      markedSplicesV1: true,
      presenceV1: true,
      sessionReportV1: true,
      instanceNameMark: true,
      branches: true,
      patternLifecycleOrigins: true,
      patternLifecycleScopes: true,
      patternLifecycle: false,
      servedRequests: false,
      spaceInvites: false,
      spaceInvitesRevision: true,
      sessionClose: true,
      connectionAuth: true,
      sessionOpenProofs: true,
      admissionNotice: true,
      elidedVerdicts: true,
      routedAuthV1: false,
      routedCompressionV1: false,
      routedLargeMessagesV1: true,
      syncCrossingsV1: true,
      watchRemoveV1: true,
      syncPartsV1: true,
      syncCidReferencesV1: false,
      watchSetPartsV1: true,
      syncSchemaTableV2: true,
      syncLabelTableV1: true,
      commitLabelTableV1: true,
      groupedCommitReadsV1: true,
    });

    resetModernCellRepConfig();
    resetCommitPreconditionsConfig();
    resetMessageCompressionConfig();
    resetSyncSchemaTableConfig();
    resetServerExecutionConfig();
  });

  it("treats non-wire-shape flags as optional capabilities", () => {
    assert(compatibleMemoryProtocolFlags(
      {
        modernCellRep: true,
        stableExpressionResultIds: true,
        commitPreconditions: true,
        applyOp: true,
        syncSchemaTableV2: true,
        syncLabelTableV1: true,
        commitLabelTableV1: true,
        groupedCommitReadsV1: true,
        messageCompressionV1: true,
        sqliteCommitRowLabelEval: true,
        sqliteQueryReader: true,
        pendingReadStacks: true,
        verdictCatchUpMarkers: false,
        entityIdListing: true,
        entityIdPagination: true,
        entityIdLookup: true,
        sessionHoldings: false,
        viewScopedReplicationV1: true,
        sessionReadCeiling: true,
        markedSplicesV1: false,
        presenceV1: true,
        sessionReportV1: true,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        sessionClose: true,
        connectionAuth: true,
        sessionOpenProofs: true,
        admissionNotice: true,
        elidedVerdicts: true,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
      {
        modernCellRep: true,
        stableExpressionResultIds: true,
        commitPreconditions: false,
        applyOp: false,
        syncSchemaTableV2: false,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: false,
        // A peer without commit-time sqlite row-label evaluation stays
        // compatible — the capability only gates the runner's write-gate
        // relaxation, never the connection.
        sqliteCommitRowLabelEval: false,
        sqliteQueryReader: false,
        pendingReadStacks: false,
        verdictCatchUpMarkers: false,
        entityIdListing: false,
        entityIdPagination: false,
        entityIdLookup: false,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        // Likewise: a client carrying a read ceiling refuses such a
        // server itself, and one carrying none connects as before.
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
    ));
  });
});

describe("parseMemoryProtocolFlags", () => {
  it("returns `null` for a boolean flag advertised as any other value", () => {
    // Every flag an empty object parses to as `false`, and the one flag it
    // leaves absent rather than false.

    const booleanFlags = [
      ...Object.entries(parseMemoryProtocolFlags({})!)
        .filter(([, value]) => typeof value === "boolean")
        .map(([name]) => name),
      "serverExecution",
    ];
    expect(booleanFlags).toContain("watchSetPartsV1");
    for (const name of booleanFlags) {
      for (const advertised of [true, false]) {
        const parsed: Readonly<Record<string, unknown>> | null =
          parseMemoryProtocolFlags({ [name]: advertised });
        expect(parsed?.[name]).toBe(advertised);
      }
      for (const invalid of [null, 1, "true", [], {}]) {
        expect({ name, parsed: parseMemoryProtocolFlags({ [name]: invalid }) })
          .toEqual({ name, parsed: null });
      }
    }
  });

  it("requires an explicit boolean commit-label capability advertisement", () => {
    expect(getMemoryProtocolFlags().commitLabelTableV1).toBe(true);
    expect(parseMemoryProtocolFlags({})?.commitLabelTableV1).toBe(false);
    for (const enabled of [false, true]) {
      const flags = {
        ...getMemoryProtocolFlags(),
        commitLabelTableV1: enabled,
      };
      expect(parseMemoryProtocolFlags(flags)?.commitLabelTableV1).toBe(enabled);
    }
    for (const invalid of [null, 0, 1, "true", [], {}]) {
      expect(parseMemoryProtocolFlags({ commitLabelTableV1: invalid }))
        .toBeNull();
    }
  });
  it("requires explicit boolean label-table capability advertisement", () => {
    expect(getMemoryProtocolFlags().syncLabelTableV1).toBe(true);
    expect(parseMemoryProtocolFlags({})?.syncLabelTableV1).toBe(false);
    for (const enabled of [false, true]) {
      const flags = { ...getMemoryProtocolFlags(), syncLabelTableV1: enabled };
      expect(parseMemoryProtocolFlags(wireMemoryProtocolFlags(flags)))
        .toEqual(flags);
    }
    for (const invalid of [null, 1, "true", [], {}]) {
      expect(parseMemoryProtocolFlags({ syncLabelTableV1: invalid }))
        .toBeNull();
    }
  });

  it("requires an explicit custom-root capability", () => {
    assertEquals(parseMemoryProtocolFlags({})?.genesisRoot, false);
    assertEquals(
      parseMemoryProtocolFlags({ genesisRoot: true })?.genesisRoot,
      true,
    );
    assertEquals(parseMemoryProtocolFlags({ genesisRoot: "true" }), null);
  });
  it("requires an explicit space-kind capability", () => {
    assertEquals(parseMemoryProtocolFlags({})?.spaceKind, false);
    assertEquals(
      parseMemoryProtocolFlags({ spaceKind: true })?.spaceKind,
      true,
    );
    assertEquals(parseMemoryProtocolFlags({ spaceKind: "true" }), null);
  });
  it("keeps an absent server-execution flag absent, and a boolean one as given", () => {
    assertEquals(
      "serverExecution" in parseMemoryProtocolFlags({})!,
      false,
    );
    assertEquals(
      parseMemoryProtocolFlags({ serverExecution: true })?.serverExecution,
      true,
    );
    assertEquals(
      parseMemoryProtocolFlags({ serverExecution: false })?.serverExecution,
      false,
    );
    assertEquals(parseMemoryProtocolFlags({ serverExecution: "true" }), null);
  });
  it("negotiates view replication as an optional server-execution capability", () => {
    try {
      setServerExecutionConfig(false);
      assertEquals(getMemoryProtocolFlags().viewScopedReplicationV1, false);
      setServerExecutionConfig(true);
      assertEquals(getMemoryProtocolFlags().viewScopedReplicationV1, true);
      assertEquals(
        parseMemoryProtocolFlags({ viewScopedReplicationV1: true })
          ?.viewScopedReplicationV1,
        true,
      );
      assertEquals(
        parseMemoryProtocolFlags({ modernCellRep: true })
          ?.viewScopedReplicationV1,
        false,
      );
      assertEquals(
        parseMemoryProtocolFlags({ viewScopedReplicationV1: "true" }),
        null,
      );
    } finally {
      resetServerExecutionConfig();
    }
  });

  it("requires explicit SQLite reader capability advertisement", () => {
    assertEquals(parseMemoryProtocolFlags({})?.sqliteQueryReader, false);
    assertEquals(
      parseMemoryProtocolFlags({ sqliteQueryReader: true })?.sqliteQueryReader,
      true,
    );
    assertEquals(
      parseMemoryProtocolFlags({ sqliteQueryReader: false })?.sqliteQueryReader,
      false,
    );
    assertEquals(parseMemoryProtocolFlags({ sqliteQueryReader: "true" }), null);
    assertEquals(
      parseMemoryProtocolFlags(
        wireMemoryProtocolFlags(getMemoryProtocolFlags()),
      )?.sqliteQueryReader,
      true,
    );
  });

  it("accepts the modernCellRep key", () => {
    assertEquals(parseMemoryProtocolFlags({ modernCellRep: true }), {
      genesisRoot: false,
      spaceKind: false,
      modernCellRep: true,
      stableExpressionResultIds: false,
      commitPreconditions: false,
      applyOp: false,
      syncSchemaTableV2: false,
      syncLabelTableV1: false,
      commitLabelTableV1: false,
      groupedCommitReadsV1: false,
      messageCompressionV1: false,
      sqliteCommitRowLabelEval: false,
      sqliteQueryReader: false,
      pendingReadStacks: false,
      verdictCatchUpMarkers: false,
      entityIdListing: false,
      entityIdPagination: false,
      entityIdLookup: false,
      sessionHoldings: false,
      viewScopedReplicationV1: false,
      sessionReadCeiling: false,
      markedSplicesV1: false,
      presenceV1: false,
      sessionReportV1: false,
      patternLifecycle: false,
      servedRequests: false,
      spaceInvites: false,
      spaceInvitesRevision: false,
      instanceNameMark: false,
      branches: false,
      patternLifecycleOrigins: false,
      patternLifecycleScopes: false,
      sessionClose: false,
      connectionAuth: false,
      sessionOpenProofs: false,
      admissionNotice: false,
      elidedVerdicts: false,
      routedAuthV1: false,
      routedCompressionV1: false,
      routedLargeMessagesV1: false,
      syncCrossingsV1: false,
      watchRemoveV1: false,
      syncPartsV1: false,
      syncCidReferencesV1: false,
      watchSetPartsV1: false,
    });
    assertEquals(parseMemoryProtocolFlags({ modernCellRep: false }), {
      genesisRoot: false,
      spaceKind: false,
      modernCellRep: false,
      stableExpressionResultIds: false,
      commitPreconditions: false,
      applyOp: false,
      syncSchemaTableV2: false,
      syncLabelTableV1: false,
      commitLabelTableV1: false,
      groupedCommitReadsV1: false,
      messageCompressionV1: false,
      sqliteCommitRowLabelEval: false,
      sqliteQueryReader: false,
      pendingReadStacks: false,
      verdictCatchUpMarkers: false,
      entityIdListing: false,
      entityIdPagination: false,
      entityIdLookup: false,
      sessionHoldings: false,
      viewScopedReplicationV1: false,
      sessionReadCeiling: false,
      markedSplicesV1: false,
      presenceV1: false,
      sessionReportV1: false,
      patternLifecycle: false,
      servedRequests: false,
      spaceInvites: false,
      spaceInvitesRevision: false,
      instanceNameMark: false,
      branches: false,
      patternLifecycleOrigins: false,
      patternLifecycleScopes: false,
      sessionClose: false,
      connectionAuth: false,
      sessionOpenProofs: false,
      admissionNotice: false,
      elidedVerdicts: false,
      routedAuthV1: false,
      routedCompressionV1: false,
      routedLargeMessagesV1: false,
      syncCrossingsV1: false,
      watchRemoveV1: false,
      syncPartsV1: false,
      syncCidReferencesV1: false,
      watchSetPartsV1: false,
    });
  });

  it("accepts the canonical commitPreconditions key", () => {
    assertEquals(
      parseMemoryProtocolFlags({
        commitPreconditions: true,
      }),
      {
        genesisRoot: false,
        spaceKind: false,
        modernCellRep: false,
        stableExpressionResultIds: false,
        commitPreconditions: true,
        applyOp: false,
        syncSchemaTableV2: false,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: false,
        sqliteCommitRowLabelEval: false,
        sqliteQueryReader: false,
        pendingReadStacks: false,
        verdictCatchUpMarkers: false,
        entityIdListing: false,
        entityIdPagination: false,
        entityIdLookup: false,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
    );
  });

  it("accepts the applyOp capability key", () => {
    assertEquals(parseMemoryProtocolFlags({ applyOp: true })?.applyOp, true);
  });

  it("accepts only versioned operation codec capability ids", () => {
    assertEquals(
      parseMemoryProtocolFlags({
        applyOp: true,
        operationCodecs: ["codemirror-changeset@1"],
      })?.operationCodecs,
      ["codemirror-changeset@1"],
    );
    assertEquals(
      parseMemoryProtocolFlags({ operationCodecs: ["missing"] }),
      null,
    );
  });

  it("accepts the watchRemoveV1 capability key", () => {
    assertEquals(parseMemoryProtocolFlags({})?.watchRemoveV1, false);
    assertEquals(
      parseMemoryProtocolFlags({ watchRemoveV1: true })?.watchRemoveV1,
      true,
    );
    assertEquals(parseMemoryProtocolFlags({ watchRemoveV1: "true" }), null);
    assertEquals(
      wireMemoryProtocolFlags(getMemoryProtocolFlags()).watchRemoveV1,
      true,
    );
  });

  for (
    const flag of [
      "syncPartsV1",
      "watchSetPartsV1",
      "routedLargeMessagesV1",
    ] as const
  ) {
    it(`accepts the ${flag} capability key`, () => {
      assertEquals(parseMemoryProtocolFlags({})?.[flag], false);
      assertEquals(parseMemoryProtocolFlags({ [flag]: true })?.[flag], true);
      assertEquals(parseMemoryProtocolFlags({ [flag]: "true" }), null);
      assertEquals(
        wireMemoryProtocolFlags(getMemoryProtocolFlags())[flag],
        true,
      );
    });
  }

  it("accepts the syncCidReferencesV1 capability key, which neither peer advertises by build", () => {
    expect(parseMemoryProtocolFlags({})?.syncCidReferencesV1).toBe(false);
    expect(
      parseMemoryProtocolFlags({ syncCidReferencesV1: true })
        ?.syncCidReferencesV1,
    ).toBe(true);
    expect(parseMemoryProtocolFlags({ syncCidReferencesV1: "true" })).toBe(
      null,
    );
    expect(
      wireMemoryProtocolFlags(getMemoryProtocolFlags()).syncCidReferencesV1,
    )
      .toBe(false);
  });

  it("accepts the syncCrossingsV1 capability key", () => {
    assertEquals(parseMemoryProtocolFlags({})?.syncCrossingsV1, false);
    assertEquals(
      parseMemoryProtocolFlags({ syncCrossingsV1: true })?.syncCrossingsV1,
      true,
    );
    assertEquals(parseMemoryProtocolFlags({ syncCrossingsV1: "true" }), null);
    assertEquals(
      wireMemoryProtocolFlags(getMemoryProtocolFlags()).syncCrossingsV1,
      true,
    );
  });

  it("accepts the canonical syncSchemaTableV2 key", () => {
    assertEquals(
      parseMemoryProtocolFlags({
        syncSchemaTableV2: true,
      }),
      {
        genesisRoot: false,
        spaceKind: false,
        modernCellRep: false,
        stableExpressionResultIds: false,
        commitPreconditions: false,
        applyOp: false,
        syncSchemaTableV2: true,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: false,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
        sqliteCommitRowLabelEval: false,
        sqliteQueryReader: false,
        pendingReadStacks: false,
        verdictCatchUpMarkers: false,
        entityIdListing: false,
        entityIdPagination: false,
        entityIdLookup: false,
      },
    );
  });

  it("accepts the messageCompressionV1 capability key", () => {
    assertEquals(
      parseMemoryProtocolFlags({ messageCompressionV1: true }),
      {
        genesisRoot: false,
        spaceKind: false,
        modernCellRep: false,
        stableExpressionResultIds: false,
        commitPreconditions: false,
        applyOp: false,
        syncSchemaTableV2: false,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: true,
        sqliteCommitRowLabelEval: false,
        sqliteQueryReader: false,
        pendingReadStacks: false,
        verdictCatchUpMarkers: false,
        entityIdListing: false,
        entityIdPagination: false,
        entityIdLookup: false,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
    );
  });

  it("accepts the sqliteCommitRowLabelEval capability key", () => {
    assertEquals(
      parseMemoryProtocolFlags({
        sqliteCommitRowLabelEval: true,
      }),
      {
        genesisRoot: false,
        spaceKind: false,
        modernCellRep: false,
        stableExpressionResultIds: false,
        commitPreconditions: false,
        applyOp: false,
        syncSchemaTableV2: false,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: false,
        sqliteCommitRowLabelEval: true,
        sqliteQueryReader: false,
        pendingReadStacks: false,
        verdictCatchUpMarkers: false,
        entityIdListing: false,
        entityIdPagination: false,
        entityIdLookup: false,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
    );
  });

  it("round-trips verdictCatchUpMarkers through the wire flags shape", () => {
    const flags = getMemoryProtocolFlags();
    assertEquals(flags.verdictCatchUpMarkers, true);
    const wire = wireMemoryProtocolFlags(flags);
    assertEquals(wire.verdictCatchUpMarkers, true);
    assertEquals(parseMemoryProtocolFlags(wire), flags);
  });

  it("accepts the verdictCatchUpMarkers capability key", () => {
    assertEquals(
      parseMemoryProtocolFlags({
        verdictCatchUpMarkers: true,
      }),
      {
        genesisRoot: false,
        spaceKind: false,
        modernCellRep: false,
        stableExpressionResultIds: false,
        commitPreconditions: false,
        applyOp: false,
        syncSchemaTableV2: false,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: false,
        sqliteCommitRowLabelEval: false,
        sqliteQueryReader: false,
        pendingReadStacks: false,
        verdictCatchUpMarkers: true,
        entityIdListing: false,
        entityIdPagination: false,
        entityIdLookup: false,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
    );
  });

  it("accepts the pendingReadStacks capability key", () => {
    assertEquals(
      parseMemoryProtocolFlags({
        pendingReadStacks: true,
        verdictCatchUpMarkers: false,
      }),
      {
        genesisRoot: false,
        spaceKind: false,
        modernCellRep: false,
        stableExpressionResultIds: false,
        commitPreconditions: false,
        applyOp: false,
        syncSchemaTableV2: false,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: false,
        sqliteCommitRowLabelEval: false,
        sqliteQueryReader: false,
        pendingReadStacks: true,
        verdictCatchUpMarkers: false,
        entityIdListing: false,
        entityIdPagination: false,
        entityIdLookup: false,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
    );
  });

  it("accepts the entityIdListing capability key", () => {
    assertEquals(
      parseMemoryProtocolFlags({ entityIdListing: true }),
      {
        genesisRoot: false,
        spaceKind: false,
        modernCellRep: false,
        stableExpressionResultIds: false,
        commitPreconditions: false,
        applyOp: false,
        syncSchemaTableV2: false,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: false,
        sqliteCommitRowLabelEval: false,
        sqliteQueryReader: false,
        pendingReadStacks: false,
        verdictCatchUpMarkers: false,
        entityIdListing: true,
        entityIdPagination: false,
        entityIdLookup: false,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
    );
  });

  it("accepts entity identifier pagination and lookup capability keys", () => {
    assertEquals(
      parseMemoryProtocolFlags({
        entityIdPagination: true,
        entityIdLookup: true,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      }),
      {
        genesisRoot: false,
        spaceKind: false,
        modernCellRep: false,
        stableExpressionResultIds: false,
        commitPreconditions: false,
        applyOp: false,
        syncSchemaTableV2: false,
        syncLabelTableV1: false,
        commitLabelTableV1: false,
        groupedCommitReadsV1: false,
        messageCompressionV1: false,
        sqliteCommitRowLabelEval: false,
        sqliteQueryReader: false,
        pendingReadStacks: false,
        verdictCatchUpMarkers: false,
        entityIdListing: false,
        entityIdPagination: true,
        entityIdLookup: true,
        sessionHoldings: false,
        viewScopedReplicationV1: false,
        sessionReadCeiling: false,
        markedSplicesV1: false,
        presenceV1: false,
        sessionReportV1: false,
        patternLifecycle: false,
        servedRequests: false,
        spaceInvites: false,
        spaceInvitesRevision: false,
        instanceNameMark: false,
        branches: false,
        patternLifecycleOrigins: false,
        patternLifecycleScopes: false,
        sessionClose: false,
        connectionAuth: false,
        sessionOpenProofs: false,
        admissionNotice: false,
        elidedVerdicts: false,
        routedAuthV1: false,
        routedCompressionV1: false,
        routedLargeMessagesV1: false,
        syncCrossingsV1: false,
        watchRemoveV1: false,
        syncPartsV1: false,
        syncCidReferencesV1: false,
        watchSetPartsV1: false,
      },
    );
  });

  it("accepts the admissionNotice capability key", () => {
    assertEquals(
      parseMemoryProtocolFlags({ admissionNotice: true })?.admissionNotice,
      true,
    );
    assertEquals(parseMemoryProtocolFlags({})?.admissionNotice, false);
    assertEquals(parseMemoryProtocolFlags({ admissionNotice: "true" }), null);
  });

  it("accepts the sessionReportV1 capability key", () => {
    assertEquals(
      parseMemoryProtocolFlags({ sessionReportV1: true })?.sessionReportV1,
      true,
    );
    assertEquals(parseMemoryProtocolFlags({})?.sessionReportV1, false);
    assertEquals(parseMemoryProtocolFlags({ sessionReportV1: "true" }), null);
  });

  it("accepts the servedRequests capability key", () => {
    assertEquals(
      parseMemoryProtocolFlags({ servedRequests: true })?.servedRequests,
      true,
    );
    assertEquals(parseMemoryProtocolFlags({})?.servedRequests, false);
    assertEquals(parseMemoryProtocolFlags({ servedRequests: "true" }), null);
  });

  it("rejects values that are not a recognizable flags shape", () => {
    assertEquals(parseMemoryProtocolFlags(null), null);
    assertEquals(
      parseMemoryProtocolFlags({ pendingReadStacks: "true" }),
      null,
    );
    assertEquals(parseMemoryProtocolFlags(undefined), null);
    assertEquals(parseMemoryProtocolFlags("modernCellRep"), null);
    assertEquals(parseMemoryProtocolFlags([true]), null);
    assertEquals(parseMemoryProtocolFlags({ modernCellRep: "true" }), null);
    assertEquals(parseMemoryProtocolFlags({ syncSchemaTableV2: "true" }), null);
    assertEquals(parseMemoryProtocolFlags({ applyOp: "true" }), null);
    assertEquals(
      parseMemoryProtocolFlags({ messageCompressionV1: "true" }),
      null,
    );
    assertEquals(
      parseMemoryProtocolFlags({ verdictCatchUpMarkers: "true" }),
      null,
    );
    assertEquals(
      parseMemoryProtocolFlags({ sqliteCommitRowLabelEval: "true" }),
      null,
    );
    assertEquals(parseMemoryProtocolFlags({ entityIdListing: "true" }), null);
    assertEquals(
      parseMemoryProtocolFlags({ entityIdPagination: "true" }),
      null,
    );
    assertEquals(parseMemoryProtocolFlags({ entityIdLookup: "true" }), null);
    assertEquals(parseMemoryProtocolFlags({ sessionHoldings: "true" }), null);
    assertEquals(
      parseMemoryProtocolFlags({
        modernCellRep: true,
        stableExpressionResultIds: false,
        commitPreconditions: "true",
      }),
      null,
    );
  });
});

//
// Boundary encode/decode dispatch test (explicitly tests OFF and ON paths)
//

describe("memory v2 boundary decode", () => {
  it("returns deeply-frozen plain JSON trees", () => {
    const decoded = decodeMemoryBoundary<{
      value: {
        nested: {
          count: number;
        };
      };
    }>(
      encodeMemoryBoundary({
        value: {
          nested: {
            count: 1,
          },
        },
      }),
    );

    assertEquals(decoded, {
      value: {
        nested: {
          count: 1,
        },
      },
    });
    assert(Object.isFrozen(decoded));
    assert(Object.isFrozen(decoded.value));
    assert(Object.isFrozen(decoded.value.nested));

    assertThrows(() => {
      decoded.value.nested.count = 2;
    }, TypeError);
    assertEquals(decoded.value.nested.count, 1);
  });
});

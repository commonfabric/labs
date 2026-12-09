import { describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";
import { cfcAtom } from "@commonfabric/api/cfc";

import {
  type ActorContext,
  createRowLabelHeader,
  EMPTY_INTEG_ID,
  PUBLIC_CONF_ID,
  SplitCfcEngine,
} from "../../src/cfc/mod.ts";
import { InMemoryTupleStore } from "../../src/ivm/mod.ts";
import { createWorkCounters, type StoredTuple } from "../../src/types.ts";
import {
  CfcTrustedRenderProfile,
  type RedactedRetractionEvent,
  SEALED_IFRAME_CSP,
  SealedIframeHost,
  SealedIframeMountError,
  SlotBindingHandle,
  TwoLaneDomScheduler,
  VirtualKeysetWindow,
  ZeroCommitLlmStreamSideband,
} from "../../src/ui/mod.ts";
import { encodeBinaryTuple } from "../../src/vm/mod.ts";

const ALICE = "did:key:z6MkAlice";
const BOB = "did:key:z6MkBob";

function actor(principal: string, nowSec = 1_000): ActorContext {
  return {
    viewerPrincipal: principal,
    trustsFlowPrecisionVerifier: true,
    viewerEpoch: 1,
    policyEpoch: 1,
    grantEpoch: 1,
    nowSec,
  };
}

function makeTuple(
  relationId: number,
  primaryKey: string,
  text: string,
  seq: number,
): StoredTuple {
  const base: StoredTuple = {
    relationId,
    descriptorId: 1,
    primaryKey,
    createdSeq: seq,
    opIdx: 0,
    updatedSeq: seq,
    header: createRowLabelHeader(),
    slots: [{
      slotId: 0,
      confId: PUBLIC_CONF_ID,
      integId: EMPTY_INTEG_ID,
      lastSlotWriteSeq: seq,
    }],
    values: [text],
    encodedBytes: new Uint8Array(0),
  };
  return { ...base, encodedBytes: encodeBinaryTuple(base) };
}

describe("slot-bridge", () => {
  describe("CfcTrustedRenderProfile", () => {
    it("memoizes §18.4 decisions in O(1), propagates upward authorship redactions, and fires immediate purge callbacks on retraction", () => {
      const cfc = new SplitCfcEngine();
      const profile = new CfcTrustedRenderProfile(cfc, {
        allowedRemoteOrigins: ["https://safe.example"],
      });
      const aliceCtx = actor(ALICE);
      const bobSecretConfId = cfc.confInterner.intern([cfcAtom.user(BOB)]);

      profile.registerAuthorshipBoundary("root-author");
      profile.registerAuthorshipBoundary("nested-card", "root-author");

      const first = profile.evaluateSlot({
        slotKey: "card:1:title",
        sinkClass: "display",
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        actorContext: aliceCtx,
        authorshipBoundaryId: "nested-card",
      });
      expect(first.admitted).toBe(true);
      expect(first.cacheHit).toBe(false);

      const counters = createWorkCounters();
      const second = profile.evaluateSlot(
        {
          slotKey: "card:2:title",
          sinkClass: "display",
          confId: PUBLIC_CONF_ID,
          integId: EMPTY_INTEG_ID,
          actorContext: aliceCtx,
          authorshipBoundaryId: "nested-card",
        },
        counters,
      );
      expect(second.admitted).toBe(true);
      expect(second.cacheHit).toBe(true);
      expect(counters.cfcChecks).toBe(0);

      // Blocked remote_load and blocked secret display propagate upward.
      const blockedImg = profile.evaluateSlot({
        slotKey: "card:1:img",
        sinkClass: "remote_load",
        confId: PUBLIC_CONF_ID,
        integId: EMPTY_INTEG_ID,
        actorContext: aliceCtx,
        authorshipBoundaryId: "nested-card",
        remoteUrl: "https://evil.test/pixel.png",
      });
      expect(blockedImg.admitted).toBe(false);
      expect(profile.isAuthorshipRedacted("nested-card")).toBe(true);
      expect(profile.isAuthorshipRedacted("root-author")).toBe(true);
      expect(profile.blockedRefCount("root-author")).toBe(1);

      const blockedSecret = profile.evaluateSlot({
        slotKey: "card:1:secret",
        sinkClass: "display",
        confId: bobSecretConfId,
        integId: EMPTY_INTEG_ID,
        actorContext: aliceCtx,
        authorshipBoundaryId: "nested-card",
      });
      expect(blockedSecret.admitted).toBe(false);
      expect(profile.blockedRefCount("root-author")).toBe(2);

      const purges: RedactedRetractionEvent[] = [];
      profile.onRedactedRetraction((ev) => purges.push(ev));

      // Declassifying/retracting decrements ancestor refcounts cleanly back to 0.
      profile.retractSlot("card:1:img", "declassified");
      expect(profile.blockedRefCount("root-author")).toBe(1);
      expect(profile.isAuthorshipRedacted("root-author")).toBe(true);

      profile.retractSlot("card:1:secret", "redacted");
      expect(profile.blockedRefCount("root-author")).toBe(0);
      expect(profile.isAuthorshipRedacted("nested-card")).toBe(false);
      expect(profile.isAuthorshipRedacted("root-author")).toBe(false);
      expect(purges.length).toBe(1);
      expect(purges[0].slotKey).toBe("card:1:secret");
      expect(profile.accessForTestingOnly.memoEntries).toBe(0);
    });
  });

  describe("SlotBindingHandle and TwoLaneDomScheduler", () => {
    it("protects active IME composition from remote clobbering and counts only changed DOM slot mutations", () => {
      const domWrites: string[] = [];
      const handle = new SlotBindingHandle<string>("composer:body", "initial", {
        onDomWrite: (v) => domWrites.push(v),
      });
      const scheduler = new TwoLaneDomScheduler();
      const counters = createWorkCounters();

      // Synchronous local gesture updates immediately.
      const changed = scheduler.scheduleLocalGestureUpdate(
        handle,
        "hello ",
        counters,
      );
      expect(changed).toBe(true);
      expect(handle.domValue).toBe("hello ");
      expect(counters.domSlotMutations).toBe(1);

      // Identical value produces zero DOM mutations.
      const noOpChanged = scheduler.scheduleLocalGestureUpdate(
        handle,
        "hello ",
        counters,
      );
      expect(noOpChanged).toBe(false);
      expect(counters.domSlotMutations).toBe(1);

      // Remote deltas coalesce and buffer without wiping active IME composition.
      handle.beginComposition();
      handle.updateCompositionInput("hello nihon", counters);
      scheduler.scheduleRemoteDeltaUpdate(handle, "stale-remote-1");
      scheduler.scheduleRemoteDeltaUpdate(handle, "stale-remote-2");
      expect(scheduler.pendingRemoteCount).toBe(1);

      const flushedDuringIme = scheduler.flushAnimationFrame(counters);
      expect(flushedDuringIme).toBe(0);
      expect(handle.domValue).toBe("hello nihon");
      expect(handle.hasBufferedRemote).toBe(true);
      expect(handle.bufferedRemoteValue).toBe("stale-remote-2");

      // Ending composition preserves user's composed text and clears buffer.
      const resolved = handle.endComposition("hello 日本", counters);
      expect(resolved).toBe("hello 日本");
      expect(handle.isComposing).toBe(false);
      expect(handle.hasBufferedRemote).toBe(false);
    });
  });

  describe("VirtualKeysetWindow", () => {
    it("keeps mounted DOM rows <= 60 across N = 10,000 items during seeks and keyset paging", () => {
      const items = Array.from({ length: 10_000 }, (_, idx) => ({
        id: `row_${String(idx + 1).padStart(5, "0")}`,
        text: `Item ${idx + 1}`,
      }));

      const virtualWindow = new VirtualKeysetWindow<
        { readonly id: string; readonly text: string }
      >({
        viewportSize: 50,
        overscan: 5,
        getKey: (row) => row.id,
      });
      const counters = createWorkCounters();
      virtualWindow.setItems(items, counters);

      const snap1 = virtualWindow.currentSnapshot();
      expect(snap1.totalItems).toBe(10_000);
      expect(snap1.mountedCount).toBeLessThanOrEqual(60);
      expect(snap1.mountedRows[0].id).toBe("row_00001");

      const snapMid = virtualWindow.seekByKey("row_05000", counters);
      expect(snapMid.mountedCount).toBe(60);
      expect(snapMid.mountedRows.some((r) => r.id === "row_05000")).toBe(true);

      const snapTail = virtualWindow.pageAfter("row_09980", counters);
      expect(snapTail.mountedCount).toBeLessThanOrEqual(60);
      expect(snapTail.mountedRows[snapTail.mountedRows.length - 1].id).toBe(
        "row_10000",
      );
    });
  });

  describe("ZeroCommitLlmStreamSideband", () => {
    it("streams 60 fps tokens to cleared Alice with 0 tokens to uncleared Bob and 0 WAL writes until settleToStore()", () => {
      const cfc = new SplitCfcEngine();
      const store = new InMemoryTupleStore("did:key:z6MkLlmSpace");
      const aliceOnlyConfId = cfc.confInterner.intern([cfcAtom.user(ALICE)]);
      const sideband = new ZeroCommitLlmStreamSideband(cfc);
      const counters = createWorkCounters();

      const initialState = sideband.startStream({
        streamId: "llm-stream-1",
        observationCeilingConfId: aliceOnlyConfId,
      });
      expect(initialState.status).toBe("pending");

      const aliceTokens: string[] = [];
      const bobTokens: string[] = [];

      const aliceSubscribed = sideband.subscribeViewer(
        "llm-stream-1",
        "sess-alice",
        actor(ALICE),
        (ev) => aliceTokens.push(ev.deltaText),
      );
      const bobSubscribed = sideband.subscribeViewer(
        "llm-stream-1",
        "sess-bob",
        actor(BOB),
        (ev) => bobTokens.push(ev.deltaText),
      );

      expect(aliceSubscribed).toBe(true);
      expect(bobSubscribed).toBe(false);

      sideband.pushToken("llm-stream-1", "Hello ");
      sideband.pushToken("llm-stream-1", "Alice!");

      expect(aliceTokens).toEqual(["Hello ", "Alice!"]);
      expect(bobTokens).toEqual([]);
      expect(sideband.getPatternState("llm-stream-1").status).toBe("pending");
      expect(counters.walRecordsWritten).toBe(0);
      expect(counters.walBytesWritten).toBe(0);

      const commitRes = sideband.settleToStore(
        "llm-stream-1",
        store,
        (fullText, streamId) => ({
          eventId: `settle-${streamId}`,
          actorDid: ALICE,
          timeSec: 1_000,
          partition: { kind: "space" },
          deltas: [{
            relationId: 1,
            weight: 1,
            tuple: makeTuple(1, streamId, fullText, 1),
          }],
          stagedOutboxIntents: [],
        }),
        counters,
      );

      expect(commitRes.committedSeq).toBe(1);
      expect(counters.walRecordsWritten).toBe(1);
      expect(sideband.getPatternState("llm-stream-1").status).toBe("settled");
      expect(store.getTuple(1, "llm-stream-1")?.values[0]).toBe(
        "Hello Alice!",
      );
    });
  });

  describe("SealedIframeHost", () => {
    it("enforces CSP, rejects mounting inside <TrustedSurface>, blocks tainted MessagePort/SQLite/ephemeralRoom exfiltration, and reloads on ACL tightening", () => {
      const cfc = new SplitCfcEngine();
      const secretConfId = cfc.confInterner.intern([cfcAtom.user(ALICE)]);

      expect(() =>
        new SealedIframeHost({
          iframeId: "bad-mount",
          cfcEngine: cfc,
          insideTrustedSurface: true,
        })
      ).toThrow(SealedIframeMountError);

      let nowMs = 10_000;
      const host = new SealedIframeHost({
        iframeId: "widget-1",
        cfcEngine: cfc,
        nowMs: () => nowMs,
      });

      expect(host.cspHeader).toBe(SEALED_IFRAME_CSP);
      expect(host.generation).toBe(1);

      // Public delivery permits outbound channels within 1 Hz per root domain.
      host.deliverRow(PUBLIC_CONF_ID);
      expect(
        host.sendMessagePortEvent({
          rootDomain: "room.app",
          targetCeilingConfId: PUBLIC_CONF_ID,
        }).permitted,
      ).toBe(true);

      // Second event within 1000 ms on same root domain is rate-shaped.
      nowMs += 200;
      const rateBlocked = host.sendMessagePortEvent({
        rootDomain: "room.app",
        targetCeilingConfId: PUBLIC_CONF_ID,
      });
      expect(rateBlocked.permitted).toBe(false);
      expect(rateBlocked.permitted === false && rateBlocked.rateLimited).toBe(
        true,
      );

      // Delivering secret SQLite projection raises monotone iframePcConfId.
      nowMs += 1_000;
      host.deliverSqliteProjection(secretConfId);
      expect(host.iframePcConfId).toBe(secretConfId);

      // Outbound MessagePort, bridged SQLite, and ephemeralRoom presence all fail closed.
      expect(
        host.sendMessagePortEvent({
          rootDomain: "room.app",
          targetCeilingConfId: PUBLIC_CONF_ID,
        }).permitted,
      ).toBe(false);
      expect(
        host.writeBridgedSqlite({
          targetCeilingConfId: PUBLIC_CONF_ID,
        }).permitted,
      ).toBe(false);
      expect(
        host.broadcastEphemeralPresence({
          targetCeilingConfId: PUBLIC_CONF_ID,
        }).permitted,
      ).toBe(false);

      // Tightening ACL reloads guest (generation += 1) and resets PC to newly admitted state.
      const nextGen = host.reloadOnAclTightened([PUBLIC_CONF_ID]);
      expect(nextGen).toBe(2);
      expect(host.iframePcConfId).toBe(PUBLIC_CONF_ID);
      expect(
        host.broadcastEphemeralPresence({
          targetCeilingConfId: PUBLIC_CONF_ID,
        }).permitted,
      ).toBe(true);
    });
  });
});

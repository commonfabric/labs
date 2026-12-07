import { expect } from "@std/expect";
import {
  SEED_ENVELOPE_SCHEMA_HASH,
  seedStoredEnvelope,
  writeSeedEnvelopeDoc,
} from "./cfc-seed-envelope.ts";

import { CFC_CONCEPT_KIND, cfcAtom } from "@commonfabric/api/cfc";
import { Identity } from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";

import {
  commitSnapshotShare,
  prepareSnapshotShare,
  shareCopyRetainedClauses,
  type SnapshotShareConsent,
} from "../src/cfc/share-snapshot.ts";
import { hostGestureProvenance } from "../src/cfc/host-review.ts";
import { commitCfcFieldValue } from "../src/cfc/label-representation.ts";
import { readStoredCfcMetadata } from "../src/cfc/metadata.ts";
import { markRendererTrustedEvent } from "../src/cfc/ui-contract.ts";
import { Runtime } from "../src/runtime.ts";
import { StorageManager } from "../src/storage/cache.deno.ts";
import { setCfcImplementationIdentity } from "../src/storage/extended-storage-transaction.ts";
import { createTransactionCommitReceipt } from "../src/storage/commit-receipt.ts";

const visitor = await Identity.fromPassphrase("snapshot-share-visitor");
const owner = await Identity.fromPassphrase("snapshot-share-owner");
const third = await Identity.fromPassphrase("snapshot-share-third");
const fourth = await Identity.fromPassphrase("snapshot-share-fourth");

/** Creates the renderer-side mark attached only by the trusted host. */
const trustedClick = () => {
  const event = {
    type: "click",
    provenance: hostGestureProvenance("ShareSnapshot"),
  };
  markRendererTrustedEvent(event);
  return event;
};

/** Creates three readers of one store with a private book and attested owner. */
const setup = async () => {
  const storage = StorageManager.emulate({ as: visitor });
  const runtimes = [visitor, owner, third].map((identity) =>
    new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: storage,
      trustSnapshotProvider: () => ({
        id: identity.did(),
        actingPrincipal: identity.did(),
      }),
      cfcReadMaxConfidentiality: [cfcAtom.user(identity.did())],
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    })
  );
  const [reader, author] = runtimes;
  const authorTx = author.edit();
  setCfcImplementationIdentity(authorTx, {
    kind: "builtin",
    builtinId: "snapshot-owner",
  });
  const recipient = author.getCell(visitor.did(), "owner-descriptor", {
    type: "object",
    additionalProperties: false,
    ifc: {
      ownerPrincipal: owner.did(),
      addIntegrity: [{ kind: "represents-principal", subject: owner.did() }],
      writeAuthorizedBy: ["snapshot-owner"],
    },
  }, authorTx);
  recipient.set({});
  expect((await authorTx.commit().settled).error).toBeUndefined();
  const tx = reader.edit();
  const source = reader.getCell<{ title: string; author: string }>(
    visitor.did(),
    "selected-book",
    {
      type: "object",
      properties: { title: { type: "string" }, author: { type: "string" } },
      required: ["title", "author"],
      ifc: { confidentiality: [cfcAtom.user(visitor.did())] },
    },
    tx,
  );
  source.set({ title: "Solaris", author: "Stanisław Lem" });
  expect((await tx.commit().settled).error).toBeUndefined();
  await source.sync();
  await recipient.sync();
  await storage.synced();
  return {
    source: source.withTx(undefined),
    recipient: reader.getCellFromLink(recipient.getAsNormalizedFullLink()),
    runtimes,
    storage,
    async dispose() {
      await storage.synced();
      for (const runtime of runtimes) await runtime.dispose();
      await storage.close();
    },
  };
};

describe("cfc-share-snapshot", () => {
  it("previews the authenticated actor's private value without a runtime-wide read ceiling", async () => {
    const fixture = await setup();
    const unbounded = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: fixture.storage,
      trustSnapshotProvider: () => ({
        id: visitor.did(),
        actingPrincipal: visitor.did(),
      }),
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    try {
      const source = unbounded.getCellFromLink(
        fixture.source.getAsNormalizedFullLink(),
      );
      const recipient = unbounded.getCellFromLink(
        fixture.recipient.getAsNormalizedFullLink(),
      );
      const prepared = prepareSnapshotShare(source, { user: recipient });
      expect(prepared.value).toEqual({
        title: "Solaris",
        author: "Stanisław Lem",
      });
      expect(prepared.audience).toEqual(cfcAtom.user(owner.did()));
      const shared = await commitSnapshotShare(
        prepared.consent,
        trustedClick(),
      );
      expect(shared.get()).toEqual(prepared.value);
    } finally {
      await unbounded.dispose();
      await fixture.dispose();
    }
  });

  it("refuses an unbounded host's preview of another user's private value", async () => {
    const fixture = await setup();
    const unbounded = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: fixture.storage,
      trustSnapshotProvider: () => ({
        id: visitor.did(),
        actingPrincipal: visitor.did(),
      }),
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    try {
      const author = fixture.runtimes[1];
      const linkedTx = author.edit();
      const linked = author.getCell(visitor.did(), "unshared-book", {
        ifc: { confidentiality: [cfcAtom.user(owner.did())] },
      }, linkedTx);
      linked.set("The linked title");
      expect((await linkedTx.commit().settled).error).toBeUndefined();
      const tx = author.edit();
      const privateBook = author.getCell(visitor.did(), "author-private-book", {
        type: "object",
        properties: { reference: { asCell: ["readonly"] } },
        ifc: { confidentiality: [cfcAtom.user(owner.did())] },
      }, tx);
      privateBook.set({
        reference: linked,
      });
      expect((await tx.commit().settled).error).toBeUndefined();
      await privateBook.sync();
      expect(() =>
        prepareSnapshotShare(
          unbounded.getCellFromLink(privateBook.getAsNormalizedFullLink()),
          {
            user: unbounded.getCellFromLink(
              fixture.recipient.getAsNormalizedFullLink(),
            ),
          },
        )
      ).toThrow(/authenticated actor's read ceiling/);
    } finally {
      await unbounded.dispose();
      await fixture.dispose();
    }
  });

  it("refuses a missing source value without creating a share", async () => {
    const fixture = await setup();
    try {
      const absent = fixture.runtimes[0].getCell(
        visitor.did(),
        "absent-source",
      );
      expect(() => prepareSnapshotShare(absent, { user: fixture.recipient }))
        .toThrow(/JSON values without cell references/);
    } finally {
      await fixture.dispose();
    }
  });

  it("copies JSON primitives without granting public access", async () => {
    const fixture = await setup();
    const runtime = fixture.runtimes[0];
    try {
      for (const [index, value] of [null, true, 42].entries()) {
        const tx = runtime.edit();
        const source = runtime.getCell(visitor.did(), `primitive-${index}`, {
          ifc: { confidentiality: [cfcAtom.user(visitor.did())] },
        }, tx);
        source.set(value);
        expect((await tx.commit().settled).error).toBeUndefined();
        await source.sync();
        const prepared = prepareSnapshotShare(source.withTx(undefined), {
          user: fixture.recipient,
        });
        expect(prepared.value).toBe(value);
        const shared = await commitSnapshotShare(
          prepared.consent,
          trustedClick(),
        );
        await fixture.storage.synced();
        expect(
          fixture.runtimes[1].getCellFromLink(shared.getAsNormalizedFullLink())
            .get(),
        )
          .toBe(value);
        expect(() =>
          fixture.runtimes[2].getCellFromLink(shared.getAsNormalizedFullLink())
            .get()
        )
          .toThrow(/read ceiling/);
      }
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a selected value containing an opaque cell reference", async () => {
    const fixture = await setup();
    const runtime = fixture.runtimes[0];
    try {
      const tx = runtime.edit();
      const source = runtime.getCell(visitor.did(), "selection-with-link", {
        type: "object",
        properties: { book: { asCell: ["readonly"] } },
      }, tx);
      source.set({ book: fixture.source });
      expect((await tx.commit().settled).error).toBeUndefined();
      await source.sync();
      expect(() =>
        prepareSnapshotShare(source.withTx(undefined), {
          user: fixture.recipient,
        })
      ).toThrow(/JSON values without cell references/);
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses an actor changed between validation and publication", async () => {
    const fixture = await setup();
    let preparations = 0;
    const runtime = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: fixture.storage,
      trustSnapshotProvider: () => {
        const identity = ++preparations <= 2 ? visitor : owner;
        return { id: identity.did(), actingPrincipal: identity.did() };
      },
      cfcReadMaxConfidentiality: [cfcAtom.user(visitor.did())],
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    try {
      const prepared = prepareSnapshotShare(
        runtime.getCellFromLink(fixture.source.getAsNormalizedFullLink()),
        {
          user: runtime.getCellFromLink(
            fixture.recipient.getAsNormalizedFullLink(),
          ),
        },
      );
      await expect(commitSnapshotShare(prepared.consent, trustedClick()))
        .rejects.toThrow(/actor changed after review/);
    } finally {
      await runtime.dispose();
      await fixture.dispose();
    }
  });

  it("refuses an unauthenticated actor and handles from another runtime", async () => {
    const fixture = await setup();
    const anonymous = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: fixture.storage,
      trustSnapshotProvider: () => ({
        id: "anonymous",
        actingPrincipal: "anonymous",
      }),
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    try {
      const source = anonymous.getCellFromLink(
        fixture.source.getAsNormalizedFullLink(),
      );
      const recipient = anonymous.getCellFromLink(
        fixture.recipient.getAsNormalizedFullLink(),
      );
      expect(() => prepareSnapshotShare(source, { user: recipient }))
        .toThrow(/authenticated actor/);
      expect(() =>
        prepareSnapshotShare(fixture.source, {
          user: fixture.runtimes[1].getCellFromLink(
            fixture.recipient.getAsNormalizedFullLink(),
          ),
        })
      ).toThrow(/same runtime/);
    } finally {
      await anonymous.dispose();
      await fixture.dispose();
    }
  });

  it("refuses append bindings from another runtime before granting consent", async () => {
    const fixture = await setup();
    try {
      const foreign = fixture.runtimes[1].getCellFromLink(
        fixture.source.getAsNormalizedFullLink(),
      );
      const audience = { user: fixture.recipient };
      expect(() =>
        prepareSnapshotShare(fixture.source, audience, {
          recommended: foreign,
          received: fixture.source,
        })
      ).toThrow(/append targets must use the source runtime/);
      expect(() =>
        prepareSnapshotShare(fixture.source, audience, {
          recommended: fixture.source,
          received: foreign,
        })
      ).toThrow(/append targets must use the source runtime/);
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a space audience whose address is not a DID", async () => {
    const fixture = await setup();
    try {
      const invalid = fixture.runtimes[0].getCell(
        "not-a-did" as ReturnType<typeof visitor.did>,
        "audience",
      );
      expect(() => prepareSnapshotShare(fixture.source, { space: invalid }))
        .toThrow(/space DID/);
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a preview when the transaction has no read journal", async () => {
    const fixture = await setup();
    const runtime = fixture.runtimes[0];
    const edit = runtime.edit.bind(runtime);
    try {
      runtime.edit = (...args: Parameters<typeof runtime.edit>) => {
        const tx = edit(...args);
        Object.defineProperty(tx, "getReadActivities", { value: undefined });
        return tx;
      };
      expect(() =>
        prepareSnapshotShare(fixture.source, {
          user: fixture.recipient,
        })
      ).toThrow(/verifiable read journal/);
    } finally {
      runtime.edit = edit;
      await fixture.dispose();
    }
  });

  it("shares a new snapshot with the reader and originator while preserving the private source", async () => {
    const fixture = await setup();
    try {
      const prepared = prepareSnapshotShare(fixture.source, {
        user: fixture.recipient,
      });
      expect(prepared.value).toEqual({
        title: "Solaris",
        author: "Stanisław Lem",
      });
      expect(prepared.audience).toEqual(cfcAtom.user(owner.did()));
      const shared = await commitSnapshotShare(
        prepared.consent,
        trustedClick(),
      );
      await fixture.storage.synced();
      expect(shared.getAsNormalizedFullLink().id).not.toBe(
        fixture.source.getAsNormalizedFullLink().id,
      );
      for (const runtime of fixture.runtimes.slice(0, 2)) {
        expect(runtime.getCellFromLink(shared.getAsNormalizedFullLink()).get())
          .toEqual(prepared.value);
      }
      expect(() =>
        fixture.runtimes[2].getCellFromLink(shared.getAsNormalizedFullLink())
          .get()
      ).toThrow(/read ceiling/);
      expect(() =>
        fixture.runtimes[1].getCellFromLink(
          fixture.source.getAsNormalizedFullLink(),
        ).get()
      ).toThrow(/read ceiling/);
    } finally {
      await fixture.dispose();
    }
  });
  it("refuses forged, untrusted, and replayed consent", async () => {
    const fixture = await setup();
    try {
      await expect(
        commitSnapshotShare({} as SnapshotShareConsent, trustedClick()),
      )
        .rejects.toThrow(/unknown or already consumed/);
      const untrusted = prepareSnapshotShare(fixture.source, {
        user: fixture.recipient,
      });
      await expect(commitSnapshotShare(untrusted.consent, {
        type: "click",
        provenance: hostGestureProvenance("ShareSnapshot"),
      })).rejects.toThrow(/trusted host share gesture/);
      const genuine = prepareSnapshotShare(fixture.source, {
        user: fixture.recipient,
      });
      await commitSnapshotShare(genuine.consent, trustedClick());
      await expect(commitSnapshotShare(genuine.consent, trustedClick()))
        .rejects.toThrow(/already consumed/);
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a changed value after the reader reviewed it", async () => {
    const fixture = await setup();
    try {
      const prepared = prepareSnapshotShare(fixture.source, {
        user: fixture.recipient,
      });
      const tx = fixture.runtimes[0].edit();
      fixture.source.withTx(tx).key("title").set("A different private title");
      expect((await tx.commit().settled).error).toBeUndefined();
      await fixture.storage.synced();
      await expect(commitSnapshotShare(prepared.consent, trustedClick()))
        .rejects.toThrow(/review is stale/);
      expect(prepared.value).toEqual({
        title: "Solaris",
        author: "Stanisław Lem",
      });
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a recipient whose only attestation a link carried", async () => {
    // A document whose root holds a link to the owner's descriptor carries
    // that descriptor's attestation as a link's entry, which names whom the
    // linked document represents, not this one.
    const fixture = await setup();
    try {
      const tx = fixture.runtimes[0].edit();
      const linking = fixture.runtimes[0].getCell(
        visitor.did(),
        "link-carried-recipient",
        undefined,
        tx,
      );
      writeSeedEnvelopeDoc(tx, visitor.did());
      seedStoredEnvelope(tx, {
        space: visitor.did(),
        id: linking.getAsNormalizedFullLink().id,
        type: "application/json",
        path: [],
      }, {
        value: {},
        cfc: {
          version: 1,
          schemaHash: SEED_ENVELOPE_SCHEMA_HASH,
          labelMap: {
            version: 1,
            entries: [{
              path: [],
              label: {
                integrity: [{
                  kind: "represents-principal",
                  subject: owner.did(),
                }],
              },
              origin: "link",
            }],
          },
        },
      });
      expect((await tx.commit().settled).error).toBeUndefined();
      await linking.sync();
      expect(() =>
        prepareSnapshotShare(fixture.source, {
          user: linking.withTx(undefined),
        })
      ).toThrow(/one persisted principal attestation/);
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a recipient changed after review", async () => {
    const fixture = await setup();
    try {
      const target = { user: fixture.recipient };
      const prepared = prepareSnapshotShare(fixture.source, target);
      const tx = fixture.runtimes[0].edit();
      setCfcImplementationIdentity(tx, {
        kind: "builtin",
        builtinId: "snapshot-owner",
      });
      const another = fixture.runtimes[0].getCell(
        visitor.did(),
        "other-recipient",
        {
          type: "object",
          ifc: {
            ownerPrincipal: visitor.did(),
            writeAuthorizedBy: ["snapshot-owner"],
            addIntegrity: [{
              kind: "represents-principal",
              subject: visitor.did(),
            }],
          },
        },
        tx,
      );
      another.set({});
      expect((await tx.commit().settled).error).toBeUndefined();
      await another.sync();
      target.user = another.withTx(undefined);
      await expect(commitSnapshotShare(prepared.consent, trustedClick()))
        .rejects.toThrow(/review is stale/);
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses authored recipient claims without persisted attestation", async () => {
    const fixture = await setup();
    try {
      const tx = fixture.runtimes[0].edit();
      const target = fixture.runtimes[0].getCell(visitor.did(), "unattested", {
        type: "object",
      }, tx);
      target.set({});
      expect((await tx.commit().settled).error).toBeUndefined();
      await target.sync();
      const forged = target.withTx(undefined).asSchema({
        ifc: {
          addIntegrity: [{
            kind: "represents-principal",
            subject: owner.did(),
          }],
        },
      });
      expect(() => prepareSnapshotShare(fixture.source, { user: forged }))
        .toThrow(/persisted principal attestation/);
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses clauses that the actor does not own and the recipient cannot read", async () => {
    const fixture = await setup();
    const broad = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: fixture.storage,
      cfcReadMaxConfidentiality: [
        cfcAtom.user(owner.did()),
        cfcAtom.space(owner.did()),
        cfcAtom.user(visitor.did()),
        "private-policy",
      ],
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    try {
      for (
        const [index, clause] of [
          cfcAtom.user(owner.did()),
          cfcAtom.space(owner.did()),
          "private-policy",
        ].entries()
      ) {
        const tx = broad.edit();
        const protectedValue = broad.getCell(
          visitor.did(),
          `other-secret-${index}`,
          {
            type: "string",
            ifc: { confidentiality: [clause] },
          },
          tx,
        );
        protectedValue.set("not yours to release");
        expect((await tx.commit().settled).error).toBeUndefined();
        await protectedValue.sync();
        const target = broad.getCellFromLink(
          fixture.recipient.getAsNormalizedFullLink(),
        );
        expect(() =>
          prepareSnapshotShare(protectedValue.withTx(undefined), {
            space: target,
          })
        )
          .toThrow(/name the authenticated actor/);
      }
    } finally {
      await broad.dispose();
      await fixture.dispose();
    }
  });

  it("copies a private library for a reviewed space audience", async () => {
    const fixture = await setup();
    try {
      const prepared = prepareSnapshotShare(fixture.source, {
        space: fixture.recipient,
      });
      expect(prepared.audience).toEqual(cfcAtom.space(visitor.did()));
      const shared = await commitSnapshotShare(
        prepared.consent,
        trustedClick(),
      );
      await fixture.storage.synced();
      const spaceReader = new Runtime({
        apiUrl: new URL("http://toolshed.test"),
        storageManager: fixture.storage,
        cfcReadMaxConfidentiality: [cfcAtom.space(visitor.did())],
        cfcEnforcementMode: "enforce-strict",
        cfcFlowLabels: "persist",
      });
      try {
        expect(
          spaceReader.getCellFromLink(shared.getAsNormalizedFullLink()).get(),
        ).toEqual(prepared.value);
        expect(() =>
          spaceReader.getCellFromLink(fixture.source.getAsNormalizedFullLink())
            .get()
        ).toThrow(/read ceiling/);
      } finally {
        await spaceReader.dispose();
      }
    } finally {
      await fixture.dispose();
    }
  });

  it("keeps the shared copy immutable to ordinary writes", async () => {
    const fixture = await setup();
    try {
      const prepared = prepareSnapshotShare(fixture.source, {
        user: fixture.recipient,
      });
      const shared = await commitSnapshotShare(
        prepared.consent,
        trustedClick(),
      );
      await fixture.storage.synced();
      const tx = fixture.runtimes[0].edit();
      shared.withTx(tx).set({ title: "Replacement", author: "Mallory" });
      const result = await tx.commit().settled;
      expect(result.error?.message).toContain("writeAuthorizedBy");
      expect(shared.get()).toEqual(prepared.value);
    } finally {
      await fixture.dispose();
    }
  });
  it("refuses a source changed between validation and publication", async () => {
    const fixture = await setup();
    const runtime = fixture.runtimes[0];
    const edit = runtime.edit.bind(runtime);
    try {
      const prepared = prepareSnapshotShare(fixture.source, {
        user: fixture.recipient,
      });
      let edits = 0;
      runtime.edit = (...args: Parameters<typeof runtime.edit>) => {
        const tx = edit(...args);
        if (++edits === 2) {
          const commit = tx.commit.bind(tx);
          tx.commit = () =>
            createTransactionCommitReceipt((async () => {
              const change = edit();
              fixture.source.withTx(change).key("title").set(
                "Changed after verification",
              );
              expect((await change.commit().settled).error).toBeUndefined();
              await fixture.storage.synced();
              return await commit().settled;
            })());
        }
        return tx;
      };
      await expect(commitSnapshotShare(prepared.consent, trustedClick()))
        .rejects.toThrow(/Snapshot share failed/);
    } finally {
      runtime.edit = edit;
      await fixture.dispose();
    }
  });
  it("refuses a review the committing transaction reads differently", async () => {
    // Nothing between the stale check and the committing transaction yields,
    // so the change is landed as that transaction opens.

    const fixture = await setup();
    const runtime = fixture.runtimes[0];
    const edit = runtime.edit.bind(runtime);
    const landed: Promise<unknown>[] = [];
    try {
      const prepared = prepareSnapshotShare(fixture.source, {
        user: fixture.recipient,
      });
      let edits = 0;
      runtime.edit = (...args: Parameters<typeof runtime.edit>) => {
        if (++edits === 2) {
          const change = edit();
          fixture.source.withTx(change).key("title").set("Changed");
          landed.push(change.commit().settled);
        }
        return edit(...args);
      };
      await expect(commitSnapshotShare(prepared.consent, trustedClick()))
        .rejects.toThrow("Snapshot review changed before commit");
      runtime.edit = edit;
      await Promise.all(landed);
      expect(fixture.source.key("title").get()).toBe("Changed");
    } finally {
      runtime.edit = edit;
      await fixture.dispose();
    }
  });

  it("refuses a recommendation binding retargeted after review, and appends nothing", async () => {
    const fixture = await setup();
    const runtime = fixture.runtimes[0];
    const space = visitor.did();
    try {
      const tx = runtime.edit();
      const library = runtime.getCell<{ books: string[] }>(space, "library", {
        type: "object",
        properties: { books: { type: "array", items: { type: "string" } } },
        required: ["books"],
        ifc: { confidentiality: [cfcAtom.user(visitor.did())] },
      }, tx);
      library.set({ books: ["Solaris"] });
      const list = (name: string, scope: "user" | "space") =>
        runtime.getCell<string[]>(space, name, undefined, tx, scope);
      const recommendedList = list("recommended-list", "user");
      recommendedList.set([]);
      const otherList = list("other-recommended-list", "user");
      otherList.set([]);
      const receivedList = list("received-list", "space");
      receivedList.set([]);
      const recommended = runtime.getCell<unknown>(
        space,
        "recommended",
        undefined,
        tx,
      );
      recommended.set(recommendedList);
      const received = runtime.getCell<unknown>(
        space,
        "received",
        undefined,
        tx,
      );
      received.set(receivedList);
      expect((await tx.commit().settled).error).toBeUndefined();

      const prepared = prepareSnapshotShare(
        library.withTx(undefined),
        { user: fixture.recipient },
        {
          recommended: recommended.withTx(undefined),
          received: received.withTx(undefined),
        },
      );
      const retarget = runtime.edit();
      recommended.withTx(retarget).set(otherList);
      expect((await retarget.commit().settled).error).toBeUndefined();

      await expect(commitSnapshotShare(prepared.consent, trustedClick()))
        .rejects.toThrow("Snapshot recommendation targets changed");
      expect(recommendedList.withTx(undefined).get()).toEqual([]);
      expect(otherList.withTx(undefined).get()).toEqual([]);
      expect(receivedList.withTx(undefined).get()).toEqual([]);
    } finally {
      await fixture.dispose();
    }
  });

  it("retains a shared library clause while releasing only the visitor's private clause", async () => {
    const fixture = await setup();
    const invitationSpace = visitor.did();
    const reader = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: fixture.storage,
      cfcReadMaxConfidentiality: [
        cfcAtom.user(visitor.did()),
        cfcAtom.space(invitationSpace),
      ],
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    const thirdMember = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: fixture.storage,
      trustSnapshotProvider: () => ({
        id: third.did(),
        actingPrincipal: third.did(),
      }),
      cfcReadMaxConfidentiality: [
        cfcAtom.user(third.did()),
        cfcAtom.space(invitationSpace),
      ],
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    try {
      const tx = reader.edit();
      const suggestions = reader.getCell(
        invitationSpace,
        "library-informed-suggestions",
        {
          type: "object",
          properties: { title: { type: "string" } },
          ifc: {
            confidentiality: [cfcAtom.user(visitor.did()), {
              anyOf: [
                cfcAtom.user(owner.did()),
                cfcAtom.space(invitationSpace),
              ],
            }],
          },
        },
        tx,
      );
      suggestions.set({ title: "Solaris" });
      expect((await tx.commit().settled).error).toBeUndefined();
      await suggestions.sync();
      const target = reader.getCellFromLink(
        fixture.recipient.getAsNormalizedFullLink(),
      );
      const prepared = prepareSnapshotShare(suggestions.withTx(undefined), {
        user: target,
      });
      const shared = await commitSnapshotShare(
        prepared.consent,
        trustedClick(),
      );
      await fixture.storage.synced();
      expect(reader.getCellFromLink(shared.getAsNormalizedFullLink()).get())
        .toEqual({ title: "Solaris" });
      expect(
        fixture.runtimes[1].getCellFromLink(shared.getAsNormalizedFullLink())
          .get(),
      ).toEqual({ title: "Solaris" });
      expect(() =>
        thirdMember.getCellFromLink(shared.getAsNormalizedFullLink()).get()
      ).toThrow(/read ceiling/);
      const createOutsider = thirdMember.edit();
      setCfcImplementationIdentity(createOutsider, {
        kind: "builtin",
        builtinId: "snapshot-owner",
      });
      const outsider = thirdMember.getCell(
        invitationSpace,
        "outsider-descriptor",
        {
          type: "object",
          ifc: {
            ownerPrincipal: third.did(),
            writeAuthorizedBy: ["snapshot-owner"],
            addIntegrity: [{
              kind: "represents-principal",
              subject: third.did(),
            }],
          },
        },
        createOutsider,
      );
      outsider.set({});
      expect((await createOutsider.commit().settled).error).toBeUndefined();
      await outsider.sync();
      expect(() =>
        prepareSnapshotShare(suggestions.withTx(undefined), {
          user: reader.getCellFromLink(outsider.getAsNormalizedFullLink()),
        })
      ).toThrow(/already admit the recipient/);
    } finally {
      await reader.dispose();
      await thirdMember.dispose();
      await fixture.dispose();
    }
  });

  describe("which source clauses a copy releases", () => {
    const actorAtom = cfcAtom.user(visitor.did());
    const audienceAtom = cfcAtom.user(owner.did());
    const alice = cfcAtom.user(third.did());
    const bob = cfcAtom.user(fourth.did());
    const caveat = cfcAtom.caveat(
      CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
      actorAtom,
    );

    /**
     * Writes `value` under `schema` in the visitor's space, as the visitor,
     * and returns a preparation of its share with the owner. A runtime with
     * no `ceiling` is the owner view; one with a ceiling lets a source the
     * visitor alone could not read reach the release rule.
     */
    const share = async (
      fixture: Awaited<ReturnType<typeof setup>>,
      name: string,
      schema: Record<string, unknown>,
      value: unknown,
      ceiling?: unknown[],
    ) => {
      const broad = new Runtime({
        apiUrl: new URL("http://toolshed.test"),
        storageManager: fixture.storage,
        trustSnapshotProvider: () => ({
          id: visitor.did(),
          actingPrincipal: visitor.did(),
        }),
        ...(ceiling && { cfcReadMaxConfidentiality: ceiling as never }),
        cfcEnforcementMode: "enforce-strict",
        cfcFlowLabels: "persist",
      });
      const tx = broad.edit();
      const source = broad.getCell(visitor.did(), name, schema as never, tx);
      source.set(value as never);
      expect((await tx.commit().settled).error).toBeUndefined();
      await source.sync();
      const target = broad.getCellFromLink(
        fixture.recipient.getAsNormalizedFullLink(),
      );
      return {
        broad,
        prepare: () =>
          prepareSnapshotShare(source.withTx(undefined), { user: target }),
      };
    };

    /** The confidentiality the stored copy's root carries. */
    const copyConfidentiality = (
      runtime: Runtime,
      shared: Awaited<ReturnType<typeof commitSnapshotShare>>,
    ) => {
      const tx = runtime.edit();
      try {
        return (readStoredCfcMetadata(tx, shared.getAsNormalizedFullLink())
          ?.labelMap.entries ?? [])
          .flatMap((entry) => entry.label.confidentiality ?? []);
      } finally {
        tx.abort("label read");
      }
    };

    /**
     * Shares one string under `confidentiality`, returning the copy's label
     * and its value as the owner reads it under `ownerCeiling`.
     */
    const shareString = async (
      fixture: Awaited<ReturnType<typeof setup>>,
      name: string,
      confidentiality: unknown[],
      ownerCeiling: unknown[] = [audienceAtom],
    ) => {
      const { broad, prepare } = await share(fixture, name, {
        type: "string",
        ifc: { confidentiality },
      }, "a co-held message");
      try {
        const prepared = prepare();
        const shared = await commitSnapshotShare(
          prepared.consent,
          trustedClick(),
        );
        await fixture.storage.synced();
        const ownerView = new Runtime({
          apiUrl: new URL("http://toolshed.test"),
          storageManager: fixture.storage,
          cfcReadMaxConfidentiality: ownerCeiling as never,
          cfcEnforcementMode: "enforce-strict",
          cfcFlowLabels: "persist",
        });
        try {
          return {
            value: ownerView.getCellFromLink(shared.getAsNormalizedFullLink())
              .get(),
            label: copyConfidentiality(broad, shared),
          };
        } finally {
          await ownerView.dispose();
        }
      } finally {
        await broad.dispose();
      }
    };

    it("releases a clause the actor holds with someone else, and drops the co-holder", async () => {
      const fixture = await setup();
      try {
        const copied = await shareString(fixture, "co-held", [{
          anyOf: [actorAtom, alice],
        }]);
        expect(copied.value).toBe("a co-held message");
        expect(JSON.stringify(copied.label)).not.toContain(third.did());
        expect(copied.label).toContainEqual({
          anyOf: expect.arrayContaining([actorAtom, audienceAtom]),
        });
      } finally {
        await fixture.dispose();
      }
    });

    it("releases a one-alternative clause naming the actor", async () => {
      const fixture = await setup();
      try {
        const copied = await shareString(fixture, "single-alternative", [{
          anyOf: [actorAtom],
        }]);
        expect(copied.value).toBe("a co-held message");
      } finally {
        await fixture.dispose();
      }
    });

    it("releases two fields held with different people", async () => {
      const fixture = await setup();
      try {
        const { broad, prepare } = await share(fixture, "two-fields", {
          type: "object",
          properties: {
            subject: {
              type: "string",
              ifc: { confidentiality: [{ anyOf: [actorAtom, alice] }] },
            },
            body: {
              type: "string",
              ifc: { confidentiality: [{ anyOf: [actorAtom, bob] }] },
            },
          },
        }, { subject: "lunch", body: "at noon" });
        try {
          const shared = await commitSnapshotShare(
            prepare().consent,
            trustedClick(),
          );
          await fixture.storage.synced();
          expect(
            fixture.runtimes[1].getCellFromLink(
              shared.getAsNormalizedFullLink(),
            ).get(),
          ).toEqual({ subject: "lunch", body: "at noon" });
          const label = JSON.stringify(copyConfidentiality(broad, shared));
          expect(label).not.toContain(third.did());
          expect(label).not.toContain(fourth.did());
        } finally {
          await broad.dispose();
        }
      } finally {
        await fixture.dispose();
      }
    });

    it("refuses a clause the actor is not in and the audience cannot read", async () => {
      const fixture = await setup();
      try {
        const { broad, prepare } = await share(
          fixture,
          "not-the-actors",
          {
            type: "string",
            ifc: { confidentiality: [{ anyOf: [alice, bob] }] },
          },
          "theirs",
          [actorAtom, alice, bob],
        );
        try {
          expect(prepare).toThrow(/name the authenticated actor/);
        } finally {
          await broad.dispose();
        }
      } finally {
        await fixture.dispose();
      }
    });

    it("releases one clause without discharging another that names the co-holder alone", async () => {
      const fixture = await setup();
      try {
        const { broad, prepare } = await share(
          fixture,
          "two-clauses",
          {
            type: "string",
            ifc: { confidentiality: [{ anyOf: [actorAtom, alice] }, alice] },
          },
          "alice's too",
          [actorAtom, alice],
        );
        try {
          expect(prepare).toThrow(/name the authenticated actor/);
        } finally {
          await broad.dispose();
        }
      } finally {
        await fixture.dispose();
      }
    });

    it("never releases a clause with a caveat or expiry alternative", () => {
      // §3.1.8 requirement 2 refuses authoring these, so a store reaches the
      // rule with one only by a defect; the rule refuses it all the same.
      for (
        const alternative of [caveat, cfcAtom.expires(Date.now() + 60_000)]
      ) {
        expect(() =>
          shareCopyRetainedClauses(
            [{ anyOf: [actorAtom, alternative] }],
            visitor.did(),
            audienceAtom,
          )
        ).toThrow(/Caveat or Expires alternative/);
      }
    });

    it("keeps a caveat clause whose tiers are alternatives of one another", () => {
      const screened = cfcAtom.caveat(
        CFC_CONCEPT_KIND.PromptInjectionRiskIngressScreened,
        actorAtom,
      );
      expect(
        shareCopyRetainedClauses(
          [actorAtom, { anyOf: [caveat, screened] }],
          visitor.did(),
          audienceAtom,
        ),
      ).toEqual([
        expect.objectContaining({
          anyOf: expect.arrayContaining([caveat, screened]),
        }),
      ]);
    });

    it("reads the actor's User alternative through a commitment to the actor's DID", () => {
      const committed = {
        ...actorAtom,
        subject: commitCfcFieldValue(visitor.did()),
      };
      expect(
        shareCopyRetainedClauses(
          [{ anyOf: [committed, alice] }],
          visitor.did(),
          audienceAtom,
        ),
      ).toEqual([]);
    });

    it("does not read the actor's spaces or bare DID as the actor's User", () => {
      for (
        const actorForm of [
          visitor.did(),
          cfcAtom.personalSpace(visitor.did()),
          cfcAtom.space(visitor.did()),
        ]
      ) {
        expect(() =>
          shareCopyRetainedClauses(
            [{ anyOf: [actorForm, alice] }],
            visitor.did(),
            audienceAtom,
          )
        ).toThrow(/name the authenticated actor/);
      }
    });

    it("previews a caveat outside the display's allowance only under a ceiling that admits it", async () => {
      const fixture = await setup();
      try {
        const { broad, prepare } = await share(fixture, "other-caveat", {
          type: "string",
          ifc: {
            confidentiality: [
              actorAtom,
              cfcAtom.caveat("https://example.test/material-risk", actorAtom),
            ],
          },
        }, "risky");
        try {
          expect(prepare).toThrow(/read ceiling/);
        } finally {
          await broad.dispose();
        }
      } finally {
        await fixture.dispose();
      }
    });

    it("carries a caveat clause onto the copy unchanged", async () => {
      const fixture = await setup();
      try {
        const copied = await shareString(fixture, "caveated", [
          actorAtom,
          caveat,
        ], [audienceAtom, caveat]);
        expect(copied.value).toBe("a co-held message");
        expect(copied.label).toContainEqual(caveat);
      } finally {
        await fixture.dispose();
      }
    });
  });
});

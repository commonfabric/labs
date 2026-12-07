import { expect } from "@std/expect";

import { CFC_CONCEPT_KIND, cfcAtom } from "@commonfabric/api/cfc";
import { Identity } from "@commonfabric/identity";
import { describe, it } from "@commonfabric/test-support/test";

import { readStoredCfcMetadata } from "../src/cfc/metadata.ts";
import { SNAPSHOT_SHARE_WRITER } from "../src/cfc/share-snapshot.ts";
import {
  commitStandingShare,
  readStandingSheet,
  standingSheetCause,
  standingSheetOwnerOf,
} from "../src/cfc/standing-share.ts";
import { Runtime } from "../src/runtime.ts";
import { StorageManager } from "../src/storage/cache.deno.ts";
import { setCfcImplementationIdentity } from "../src/storage/extended-storage-transaction.ts";

const owner = await Identity.fromPassphrase("standing-share-owner");
const member = await Identity.fromPassphrase("standing-share-member");
const alice = await Identity.fromPassphrase("standing-share-alice");
const loomIdentity = await Identity.fromPassphrase("standing-share-loom");
const loom = loomIdentity.did();

const ownerAtom = cfcAtom.user(owner.did());
const caveat = cfcAtom.caveat(
  CFC_CONCEPT_KIND.PromptInjectionRiskUnscreened,
  ownerAtom,
);
const rowLabel = [{ anyOf: [ownerAtom, cfcAtom.user(alice.did())] }, caveat];

/** One store, and runtimes for each person that the test disposes. */
const setup = () => {
  const storage = StorageManager.emulate({ as: owner });
  const opened: Runtime[] = [];
  const runtimeFor = (
    identity: Identity | undefined,
    ceiling?: unknown[],
  ) => {
    const runtime = new Runtime({
      apiUrl: new URL("http://toolshed.test"),
      storageManager: storage,
      ...(identity && {
        trustSnapshotProvider: () => ({
          id: identity.did(),
          actingPrincipal: identity.did(),
        }),
      }),
      ...(ceiling && { cfcReadMaxConfidentiality: ceiling as never }),
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    opened.push(runtime);
    return runtime;
  };
  /** The owner's host, fresh for each call as a daemon's run would be. */
  const share = async (
    shareId: string,
    value: unknown,
    sourceLabel: unknown[] = rowLabel,
  ) => {
    const link = await commitStandingShare(runtimeFor(owner), {
      space: loom,
      shareId,
      value: value as never,
      sourceLabel: sourceLabel as never,
    });
    await storage.synced();
    return link;
  };
  /** The sheet at `attempt` as a loom member with no connector reads it. */
  const memberReads = async (attempt = 0) => {
    const reader = runtimeFor(member, [
      cfcAtom.user(member.did()),
      cfcAtom.space(loom),
      caveat,
    ]);
    const cell = reader.getCell(loom, standingSheetCause(owner.did(), attempt));
    await cell.sync();
    return cell.getRaw();
  };
  /** The confidentiality stored on the sheet at `attempt`. */
  const storedLabel = (attempt = 0) => {
    const runtime = runtimeFor(owner);
    const tx = runtime.edit();
    try {
      const link = runtime.getCell(
        loom,
        standingSheetCause(owner.did(), attempt),
      ).getAsNormalizedFullLink();
      return (readStoredCfcMetadata(tx, link)?.labelMap.entries ?? [])
        .flatMap((entry) => entry.label.confidentiality ?? []);
    } finally {
      tx.abort("label read");
    }
  };
  /** The integrity stored at the root of the sheet at `attempt`. */
  const storedIntegrity = (attempt = 0) => {
    const runtime = runtimeFor(owner);
    const tx = runtime.edit();
    try {
      const link = runtime.getCell(
        loom,
        standingSheetCause(owner.did(), attempt),
      ).getAsNormalizedFullLink();
      return (readStoredCfcMetadata(tx, link)?.labelMap.entries ?? [])
        .filter((entry) => entry.path.length === 0)
        .flatMap((entry) => entry.label.integrity ?? []);
    } finally {
      tx.abort("label read");
    }
  };
  return {
    storage,
    runtimeFor,
    share,
    memberReads,
    storedLabel,
    storedIntegrity,
    async dispose() {
      await storage.synced();
      for (const runtime of opened) await runtime.dispose();
      await storage.close();
    },
  };
};

describe("commitStandingShare", () => {
  it("writes the owner's sheet for loom members, without the rows' other holders", async () => {
    const fixture = setup();
    try {
      const link = await fixture.share("mail", { rows: [{ subject: "hi" }] });
      expect(link?.space).toBe(loom);
      expect(await fixture.memberReads()).toEqual({
        owner: owner.did(),
        shares: { mail: { rows: [{ subject: "hi" }] } },
      });
      const label = fixture.storedLabel();
      expect(JSON.stringify(label)).not.toContain(alice.did());
      expect(label).toContainEqual(caveat);
      expect(label).toContainEqual({
        anyOf: expect.arrayContaining([ownerAtom, cfcAtom.space(loom)]),
      });
    } finally {
      await fixture.dispose();
    }
  });

  it("labels the sheet as authored by its owner", async () => {
    const fixture = setup();
    try {
      await fixture.share("mail", { rows: [] });

      expect(fixture.storedIntegrity()).toEqual([{
        kind: "authored-by",
        subject: owner.did(),
      }]);
    } finally {
      await fixture.dispose();
    }
  });

  it("adds the owner's authorship to a sheet stored without it", async () => {
    // A sheet as the writer stored one before it declared the claim: the
    // lock and the label, and no integrity.

    const fixture = setup();
    try {
      const runtime = fixture.runtimeFor(owner);
      const tx = runtime.edit();
      setCfcImplementationIdentity(tx, {
        kind: "builtin",
        builtinId: SNAPSHOT_SHARE_WRITER,
      });
      runtime.getCell(loom, standingSheetCause(owner.did(), 0), {
        type: "object",
        additionalProperties: true,
        ifc: {
          confidentiality: [{ anyOf: [ownerAtom, cfcAtom.space(loom)] }],
          writeAuthorizedBy: [SNAPSHOT_SHARE_WRITER],
        },
      }, tx).setRawUntyped(
        { owner: owner.did(), shares: { old: { rows: [] } } },
        true,
      );
      expect((await tx.commit().settled).error).toBeUndefined();
      await fixture.storage.synced();
      expect(fixture.storedIntegrity()).toEqual([]);

      await fixture.share("mail", { rows: [] }, [ownerAtom]);

      expect(fixture.storedIntegrity()).toEqual([{
        kind: "authored-by",
        subject: owner.did(),
      }]);
      expect(await fixture.memberReads()).toEqual({
        owner: owner.did(),
        shares: { old: { rows: [] }, mail: { rows: [] } },
      });
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a write whose acting principal is no longer the one its address was derived for", async () => {
    const fixture = setup();
    try {
      const principals = [owner.did(), member.did()];
      const runtime = new Runtime({
        apiUrl: new URL("http://toolshed.test"),
        storageManager: fixture.storage,
        trustSnapshotProvider: () => {
          const principal = principals.length > 1
            ? principals.shift()!
            : principals[0]!;
          return { id: principal, actingPrincipal: principal };
        },
        cfcEnforcementMode: "enforce-strict",
        cfcFlowLabels: "persist",
      });
      try {
        await expect(commitStandingShare(runtime, {
          space: loom,
          shareId: "mail",
          value: { rows: [] },
          sourceLabel: [ownerAtom],
        })).rejects.toMatchObject({ reason: "unauthenticated" });
      } finally {
        await runtime.dispose();
      }
      await fixture.storage.synced();

      expect(fixture.storedIntegrity()).toEqual([]);
    } finally {
      await fixture.dispose();
    }
  });

  describe("standingSheetOwnerOf()", () => {
    /** The owner a reader finds for the document at the owner's `attempt`. */
    const ownerAt = (
      fixture: ReturnType<typeof setup>,
      link: NonNullable<Awaited<ReturnType<typeof commitStandingShare>>>,
    ) => {
      const runtime = fixture.runtimeFor(member);
      const tx = runtime.edit();
      try {
        return standingSheetOwnerOf(runtime, tx, link);
      } finally {
        tx.abort("owner read");
      }
    };

    it("returns the owner of a sheet, read at the sheet or at a share inside it", async () => {
      const fixture = setup();
      try {
        const link = (await fixture.share("mail", { rows: [] }))!;

        expect(ownerAt(fixture, link)).toBe(owner.did());
        expect(ownerAt(fixture, { ...link, path: ["shares", "mail"] })).toBe(
          owner.did(),
        );
      } finally {
        await fixture.dispose();
      }
    });

    it("returns `undefined` for a sheet stored without the owner's authorship", async () => {
      const fixture = setup();
      try {
        const runtime = fixture.runtimeFor(owner);
        const tx = runtime.edit();
        setCfcImplementationIdentity(tx, {
          kind: "builtin",
          builtinId: SNAPSHOT_SHARE_WRITER,
        });
        const cell = runtime.getCell(loom, standingSheetCause(owner.did(), 0), {
          type: "object",
          additionalProperties: true,
          ifc: {
            confidentiality: [{ anyOf: [ownerAtom, cfcAtom.space(loom)] }],
            writeAuthorizedBy: [SNAPSHOT_SHARE_WRITER],
          },
        }, tx);
        cell.setRawUntyped({ owner: owner.did(), shares: {} }, true);
        expect((await tx.commit().settled).error).toBeUndefined();
        await fixture.storage.synced();

        expect(ownerAt(fixture, cell.getAsNormalizedFullLink())).toBe(
          undefined,
        );
      } finally {
        await fixture.dispose();
      }
    });
  });

  it("replaces one share and keeps the owner's others", async () => {
    const fixture = setup();
    try {
      await fixture.share("mail", { rows: [1] });
      await fixture.share("calendar", { rows: [2] });
      await fixture.share("mail", { rows: [3] });
      expect(await fixture.memberReads()).toEqual({
        owner: owner.did(),
        shares: { mail: { rows: [3] }, calendar: { rows: [2] } },
      });
    } finally {
      await fixture.dispose();
    }
  });

  it("removes a share, and removing the last empties the sheet", async () => {
    const fixture = setup();
    try {
      await fixture.share("mail", { rows: [1] });
      await fixture.share("calendar", { rows: [2] });
      await fixture.share("mail", undefined);
      expect(await fixture.memberReads()).toEqual({
        owner: owner.did(),
        shares: { calendar: { rows: [2] } },
      });
      await fixture.share("calendar", undefined);
      expect(await fixture.memberReads()).toBeUndefined();
      expect(await fixture.memberReads()).toBeUndefined();
      const again = await fixture.share("mail", { rows: [4] });
      expect(again?.id).toBe(
        fixture.runtimeFor(owner).getCell(
          loom,
          standingSheetCause(owner.did(), 0),
        ).getAsNormalizedFullLink().id,
      );
    } finally {
      await fixture.dispose();
    }
  });

  it("removes nothing when the owner has no sheet", async () => {
    const fixture = setup();
    try {
      expect(await fixture.share("mail", undefined)).toBeUndefined();
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses an unauthenticated host and writes nothing", async () => {
    const fixture = setup();
    try {
      const anonymous = new Runtime({
        apiUrl: new URL("http://toolshed.test"),
        storageManager: StorageManager.emulate({ as: owner }),
        trustSnapshotProvider: () => ({ id: "anonymous" }),
        cfcEnforcementMode: "enforce-strict",
        cfcFlowLabels: "persist",
      });
      try {
        await expect(
          commitStandingShare(anonymous, {
            space: loom,
            shareId: "mail",
            value: { rows: [] },
            sourceLabel: rowLabel,
          }),
        ).rejects.toMatchObject({ reason: "unauthenticated" });
      } finally {
        await anonymous.dispose();
      }
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a row label the owner is not in, and writes nothing", async () => {
    const fixture = setup();
    try {
      await expect(
        fixture.share("mail", { rows: [] }, [cfcAtom.user(alice.did())]),
      ).rejects.toMatchObject({ reason: "refused-clause" });
      expect(await fixture.memberReads()).toBeUndefined();
    } finally {
      await fixture.dispose();
    }
  });

  it("keeps a member's own write off the sheet", async () => {
    const fixture = setup();
    try {
      await fixture.share("mail", { rows: [1] });
      const runtime = fixture.runtimeFor(member, [
        cfcAtom.user(member.did()),
        cfcAtom.space(loom),
        caveat,
      ]);
      const sheet = runtime.getCell(loom, standingSheetCause(owner.did(), 0));
      await sheet.sync();
      const tx = runtime.edit();
      sheet.withTx(tx).setRawUntyped({ owner: owner.did(), shares: {} }, true);
      expect((await tx.commit().settled).error).toBeDefined();
      expect(await fixture.memberReads()).toEqual({
        owner: owner.did(),
        shares: { mail: { rows: [1] } },
      });
    } finally {
      await fixture.dispose();
    }
  });

  it("moves past an address a member took with a label the sheet cannot carry", async () => {
    const fixture = setup();
    try {
      const runtime = fixture.runtimeFor(member);
      const tx = runtime.edit();
      runtime.getCell(loom, standingSheetCause(owner.did(), 0), {
        type: "object",
        ifc: { confidentiality: [cfcAtom.user(member.did())] },
      }, tx).set({ squatted: true });
      expect((await tx.commit().settled).error).toBeUndefined();
      await fixture.storage.synced();
      const link = await fixture.share("mail", { rows: [1] });
      expect(link?.id).toBe(
        fixture.runtimeFor(owner).getCell(
          loom,
          standingSheetCause(owner.did(), 1),
        ).getAsNormalizedFullLink().id,
      );
      expect(await fixture.memberReads(1)).toEqual({
        owner: owner.did(),
        shares: { mail: { rows: [1] } },
      });
      await fixture.share("mail", { rows: [2] });
      expect(await fixture.memberReads(1)).toEqual({
        owner: owner.did(),
        shares: { mail: { rows: [2] } },
      });
    } finally {
      await fixture.dispose();
    }
  });

  it("leaves an unlocked document that holds a value to whoever wrote it", async () => {
    const fixture = setup();
    try {
      const runtime = fixture.runtimeFor(member);
      const tx = runtime.edit();
      runtime.getCell(loom, standingSheetCause(owner.did(), 0), {
        type: "object",
        additionalProperties: true,
      }, tx).set({ owner: owner.did(), shares: { forged: true } });
      expect((await tx.commit().settled).error).toBeUndefined();
      await fixture.storage.synced();
      await fixture.share("mail", { rows: [1] });
      expect(await fixture.memberReads(1)).toEqual({
        owner: owner.did(),
        shares: { mail: { rows: [1] } },
      });
      const reader = fixture.runtimeFor(member, [
        cfcAtom.user(member.did()),
        cfcAtom.space(loom),
        caveat,
      ]);
      const read = reader.edit();
      try {
        expect(readStandingSheet(reader, read, loom, owner.did())?.value)
          .toEqual({ owner: owner.did(), shares: { mail: { rows: [1] } } });
      } finally {
        read.abort("sheet read");
      }
    } finally {
      await fixture.dispose();
    }
  });

  it("keeps its address after the last share is removed and a narrower one is shared", async () => {
    const fixture = setup();
    try {
      for (let round = 0; round < 5; round++) {
        await fixture.share("mail", { rows: [round] });
        await fixture.share("mail", undefined);
        const link = await fixture.share("bank", { rows: [round] }, [
          ownerAtom,
        ]);
        expect(link?.id).toBe(
          fixture.runtimeFor(owner).getCell(
            loom,
            standingSheetCause(owner.did(), 0),
          ).getAsNormalizedFullLink().id,
        );
        await fixture.share("bank", undefined);
      }
    } finally {
      await fixture.dispose();
    }
  });

  it("refuses a locked sheet at the owner's address that names someone else", async () => {
    const fixture = setup();
    try {
      const runtime = fixture.runtimeFor(member);
      const tx = runtime.edit();
      setCfcImplementationIdentity(tx, {
        kind: "builtin",
        builtinId: SNAPSHOT_SHARE_WRITER,
      });
      runtime.getCell(loom, standingSheetCause(owner.did(), 0), {
        type: "object",
        additionalProperties: true,
        ifc: {
          confidentiality: [{
            anyOf: [ownerAtom, cfcAtom.space(loom)],
          }],
          writeAuthorizedBy: [SNAPSHOT_SHARE_WRITER],
        },
      }, tx).setRawUntyped({ owner: member.did(), shares: {} }, true);
      expect((await tx.commit().settled).error).toBeUndefined();
      await fixture.storage.synced();
      await expect(fixture.share("mail", { rows: [1] })).rejects
        .toMatchObject({ reason: "foreign-sheet" });
    } finally {
      await fixture.dispose();
    }
  });

  it("tells a host to retry when another run changed the sheet first", async () => {
    const fixture = setup();
    try {
      const runs = await Promise.allSettled(
        ["mail", "calendar"].map((shareId) =>
          commitStandingShare(fixture.runtimeFor(owner), {
            space: loom,
            shareId,
            value: { rows: [shareId] },
            sourceLabel: rowLabel,
          })
        ),
      );
      for (const run of runs) {
        if (run.status === "rejected") {
          expect(run.reason).toMatchObject({ reason: "commit-conflict" });
        }
      }
      expect(runs.some((run) => run.status === "fulfilled")).toBe(true);
      await fixture.storage.synced();
      const sheet = await fixture.memberReads() as {
        shares: Record<string, unknown>;
      };
      // No run is lost silently: each share either landed or its run was
      // told to retry.
      for (const [index, shareId] of ["mail", "calendar"].entries()) {
        if (runs[index].status === "fulfilled") {
          expect(sheet.shares[shareId]).toEqual({ rows: [shareId] });
        }
      }
    } finally {
      await fixture.dispose();
    }
  });
});

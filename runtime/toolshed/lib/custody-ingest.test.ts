import { expect } from "@std/expect";
import { Identity } from "@commonfabric/identity";
import { parseLink, Runtime } from "@commonfabric/runner";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { CFC_ATOM_TYPE } from "@commonfabric/api/cfc";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";
import {
  custodyIngest,
  durableSet,
  type VouchedChannel,
} from "./custody-ingest.ts";
import {
  createAclServer,
  genesisAcl,
  LoopbackSessionFactory,
  TestStorageManager,
} from "@/test/support/memory-acl.ts";
import { storedLabelEntries } from "../../runner/test/cfc-stored-labels.ts";
import { WriteOutsideSpaceError } from "./space-authority.ts";

const channel: VouchedChannel = {
  channel: "did:key:test-channel",
  audience: "did:key:test-presenter",
};

type StoredEntry = {
  path: string[];
  label: { integrity?: unknown[] };
  origin?: string;
};

describe("custodyIngest", () => {
  // custodyIngest is the one durable-write path for a vouched ingest channel: a
  // governed write that mints the ExternalIngest mark by construction. These
  // tests run a default runtime (enforce-explicit, flow off) — the posture
  // toolshed itself inherits by passing no CFC options.

  let signer: Identity;
  let space: ReturnType<Identity["did"]>;
  let storageManager: ReturnType<typeof StorageManager.emulate>;
  let runtime: Runtime;

  beforeEach(async () => {
    signer = await Identity.fromPassphrase("custody-ingest-test");
    space = signer.did();
    storageManager = StorageManager.emulate({ as: signer });
    runtime = new Runtime({
      apiUrl: new URL("https://custody-test.invalid"),
      storageManager,
    });
  });

  afterEach(async () => {
    await runtime.dispose();
    await storageManager.close();
  });

  const ingestMarks = (id: string): unknown[] => {
    const replica = storageManager.open(space).replica as unknown as {
      getDocument(id: string): { value?: unknown; cfc?: unknown } | undefined;
    };
    return storedLabelEntries<StoredEntry>(
      replica.getDocument(id)?.cfc,
      (labelId) => replica.getDocument(labelId),
    )
      .filter((e) => e.origin === "external-ingest")
      .flatMap((e) => e.label.integrity ?? []);
  };

  const markType = (atom: unknown) => (atom as { type?: string })?.type;

  it("durably appends and mints the ExternalIngest mark", async () => {
    const cell = runtime.getCell<{ at: string }[]>(space, "events");
    const id = cell.getAsNormalizedFullLink().id;

    await custodyIngest.append(cell, { at: "first" }, channel);
    await custodyIngest.append(cell, { at: "second" }, channel);

    // Durable append: the array accumulates both records.
    expect(cell.get()).toEqual([{ at: "first" }, { at: "second" }]);

    // Exactly one provenance mark on the doc, carrying the channel metadata.
    const marks = ingestMarks(id);
    expect(marks.length).toBe(1);
    expect(markType(marks[0])).toBe(CFC_ATOM_TYPE.ExternalIngest);
    expect(marks[0]).toMatchObject({
      channel: "did:key:test-channel",
      audience: "did:key:test-presenter",
    });
  });

  it("durably sets a value and mints the mark", async () => {
    const cell = runtime.getCell<{ token: string }>(space, "oauth-token");
    const id = cell.getAsNormalizedFullLink().id;

    await custodyIngest.set(cell, { token: "abc" }, channel);
    expect(cell.get()).toEqual({ token: "abc" });

    const marks = ingestMarks(id);
    expect(marks.length).toBe(1);
    expect(markType(marks[0])).toBe(CFC_ATOM_TYPE.ExternalIngest);
  });

  describe("replaceIfNewer()", () => {
    const newer = (current: { seq: number }, next: { seq: number }) =>
      next.seq > current.seq;

    it("fills an empty cell, replaces a superseded value, and mints the mark", async () => {
      const cell = runtime.getCell<{ seq: number }>(space, "latest-cell");
      const id = cell.getAsNormalizedFullLink().id;

      expect(
        await custodyIngest.replaceIfNewer(
          cell,
          { seq: 1 },
          () => false,
          channel,
        ),
      ).toBe(true);
      expect(
        await custodyIngest.replaceIfNewer(
          cell,
          { seq: 2 },
          (current) => newer(current, { seq: 2 }),
          channel,
        ),
      ).toBe(true);

      expect(cell.get()).toEqual({ seq: 2 });
      const marks = ingestMarks(id);
      expect(marks.length).toBe(1);
      expect(markType(marks[0])).toBe(CFC_ATOM_TYPE.ExternalIngest);
    });

    it("writes nothing, mints nothing, and wakes no subscriber for a value that does not supersede", async () => {
      const cell = runtime.getCell<{ seq: number }>(space, "latest-cell");
      const id = cell.getAsNormalizedFullLink().id;
      await custodyIngest.replaceIfNewer(
        cell,
        { seq: 2 },
        () => false,
        channel,
      );
      await runtime.idle();
      const marksBefore = ingestMarks(id);
      let fired = 0;
      const stop = cell.sink(() => {
        fired++;
      });
      await runtime.idle();
      const firedOnSubscribe = fired;

      const written = await custodyIngest.replaceIfNewer(
        cell,
        { seq: 1 },
        (current) => newer(current, { seq: 1 }),
        channel,
      );
      await runtime.idle();
      stop();

      expect(written).toBe(false);
      expect(cell.get()).toEqual({ seq: 2 });
      expect(ingestMarks(id)).toEqual(marksBefore);
      expect(fired).toBe(firedOnSubscribe);
    });
  });

  it("durableSet writes durably WITHOUT a provenance mark (non-ingest path)", async () => {
    const cell = runtime.getCell<{ tokens: null }>(space, "cleared-auth");
    const id = cell.getAsNormalizedFullLink().id;

    await durableSet(cell, { tokens: null });

    // The value is durably written, but it carries no ExternalIngest mark —
    // clearing/operator writes are not ingest.
    expect(cell.get()).toEqual({ tokens: null });
    expect(ingestMarks(id).length).toBe(0);
  });

  it("throws the refusal of a space that does not grant the writer, writing nothing", async () => {
    // An ACL-enforcing memory server, and a space whose ACL names someone
    // else, so the commit is refused rather than retried.

    const server = createAclServer(`custody-${crypto.randomUUID()}`);
    const factory = new LoopbackSessionFactory(server);
    const owner = await Identity.fromPassphrase("custody-ingest-owner");
    await genesisAcl(factory, owner, { [owner.did()]: "OWNER" });
    const refusing = TestStorageManager.overServer({ as: signer }, factory);
    const outsider = new Runtime({
      apiUrl: new URL("https://custody-test.invalid"),
      storageManager: refusing,
    });
    try {
      const cell = outsider.getCell<number>(owner.did(), "custody-refused");
      await cell.sync();
      await expect(durableSet(cell, 1)).rejects.toMatchObject({
        name: "AuthorizationError",
      });
      expect(cell.get()).toBeUndefined();
    } finally {
      await outsider.dispose();
      await refusing.close();
      await server.close();
    }
  });

  describe("a cell holding a write redirect", () => {
    // Returns a cell in `space` whose stored value redirects writes to a cell
    // in `targetSpace`, and that target cell.
    async function redirecting(
      targetSpace: ReturnType<Identity["did"]>,
      name: string,
    ) {
      const target = runtime.getCell<{ token: string }>(targetSpace, name);
      const cell = runtime.getCell<unknown>(space, `${name}-alias`);
      const { error } = await runtime.editWithRetry((tx) => {
        cell.withTx(tx).setRaw(target.getAsWriteRedirectLink());
      });
      if (error) throw error;
      return { cell, target };
    }

    it("writes the cell the redirect names in the same space", async () => {
      const { cell, target } = await redirecting(space, "same-space");

      await durableSet(cell, { token: "abc" });

      expect(target.get()).toEqual({ token: "abc" });
    });

    it("throws for a redirect into another space, writing nothing there", async () => {
      const elsewhere = (await Identity.fromPassphrase("custody-elsewhere"))
        .did();
      const { cell, target } = await redirecting(elsewhere, "other-space");

      const written = durableSet(cell, { token: "abc" });
      await expect(written).rejects.toMatchObject({
        reason: expect.any(WriteOutsideSpaceError),
      });
      await expect(written).rejects.toMatchObject({
        reason: {
          message:
            `A write to a cell in \`${space}\` lands in \`${elsewhere}\`.`,
        },
      });
      await runtime.storageManager.synced();
      expect(target.get()).toBeUndefined();
    });
  });

  it("binds the mark digest to the appended element, and re-mint replaces", async () => {
    const cell = runtime.getCell<number[]>(space, "points");
    const id = cell.getAsNormalizedFullLink().id;

    await custodyIngest.append(cell, 1, channel);
    const first = ingestMarks(id) as { valueDigest: string }[];

    await custodyIngest.append(cell, 2, channel);
    const second = ingestMarks(id) as { valueDigest: string }[];

    // One mark at a time, and the digest tracks the latest element (different
    // payloads -> different digests), never accumulating the stale one.
    expect(first.length).toBe(1);
    expect(second.length).toBe(1);
    expect(second[0].valueDigest).not.toBe(first[0].valueDigest);
  });

  describe("appendAll()", () => {
    it("appends every element in order and mints one mark", async () => {
      const cell = runtime.getCell<{ at: string }[]>(space, "batch-events");
      const id = cell.getAsNormalizedFullLink().id;

      await custodyIngest.appendAll(cell, [{ at: "first" }], channel);
      await custodyIngest.appendAll(
        cell,
        [{ at: "second" }, { at: "third" }],
        channel,
      );

      expect(cell.get()).toEqual([
        { at: "first" },
        { at: "second" },
        { at: "third" },
      ]);
      const marks = ingestMarks(id);
      expect(marks.length).toBe(1);
      expect(markType(marks[0])).toBe(CFC_ATOM_TYPE.ExternalIngest);
    });

    it("binds the mark digest to the batch appended, not to the accumulated list", async () => {
      // The same batch appended to two lists of different contents yields the
      // same digest only when the digest covers the batch alone.

      const batch = [{ at: "shared" }];
      const empty = runtime.getCell<{ at: string }[]>(space, "digest-empty");
      const seeded = runtime.getCell<{ at: string }[]>(space, "digest-seeded");
      await custodyIngest.appendAll(seeded, [{ at: "earlier" }], channel);

      await custodyIngest.appendAll(empty, batch, channel);
      await custodyIngest.appendAll(seeded, batch, channel);

      const digestOf = (cell: typeof empty) =>
        (ingestMarks(cell.getAsNormalizedFullLink().id) as {
          valueDigest: string;
        }[])[0].valueDigest;
      expect(digestOf(seeded)).toBe(digestOf(empty));
      expect(digestOf(empty)).toMatch(/^sha256:/);
    });

    it("keeps the document behind each earlier element", async () => {
      const cell = runtime.getCell<{ at: string }[]>(space, "stable-events");
      const elementIds = () =>
        ((cell.getRaw() ?? []) as readonly unknown[]).map((link) =>
          parseLink(link, cell)?.id
        );

      await custodyIngest.appendAll(cell, [{ at: "first" }], channel);
      const [first] = elementIds();
      await custodyIngest.appendAll(cell, [{ at: "second" }], channel);

      expect(typeof first).toBe("string");
      expect(elementIds()[0]).toBe(first);
      expect(new Set(elementIds()).size).toBe(2);
    });

    it("lands every element of concurrent appends", async () => {
      const cell = runtime.getCell<{ n: number }[]>(space, "concurrent-events");

      await Promise.all(
        [1, 2, 3, 4].map((n) =>
          custodyIngest.appendAll(cell, [{ n }], channel)
        ),
      );

      const landed = (cell.get() ?? []).map((element) => element.n);
      expect([...landed].sort()).toEqual([1, 2, 3, 4]);
    });
  });
});

/**
 * Rehearses the update every FabriChat change ships as: data stored by the
 * deployed FabriChat, read and written by this tree's FabriChat after Home and
 * each room follow their origins to it.
 *
 * The deployed release is a frozen copy of FabriChat's pattern source, under
 * `fixtures/fabrichat-update-rehearsal/`: every module of
 * `patterns/system/fabrichat/` and the room's roster module,
 * `system/loom/participants.tsx`, each at its key in that release. The test
 * serves that copy through the patterns route in place of the tree's own, each
 * module at its pattern's current key, and starts Home from its `system:`
 * origin.
 * It seeds through the deployed handlers alone, each from its reviewed
 * gesture, so every record carries the deployed modules as its writers: a
 * profile, a direct room, a group room, the manager's request outcomes, its
 * direct room and its queued notices, and in the group room messages, an edit,
 * a thread reply, a reaction, a refused reaction and an add whose offer the
 * manager answers. The one record written directly is a request still being
 * worked on, which no handler leaves behind on purpose.
 *
 * The group room's view is read as a renderer reads it, before and after the
 * release, so that its message rows exist as the nested pieces a browser
 * leaves behind: a release sets each one up again with the argument the room
 * carries, and a stored argument the new schema refuses fails every row's
 * start on every later open.
 *
 * It then serves the tree's source and opens Home and each room as a person
 * would. That open is how a deployed FabriChat piece takes a release: Home
 * follows `system:system/home/home.tsx`, each room the
 * `system:system/fabrichat/room.tsx` it claimed when the manager created it,
 * and the source reconciler adopts the source each origin now serves. A release
 * adopted that way hands the deployed modules' write authority to their
 * successors (`docs/specs/module-loading.md`, "Module update delegation"),
 * which is what lets the updated handlers write the seeded records. The test
 * checks that each piece adopted the tree's source, that nothing logged a
 * refused transition, a dropped stored slot or a failed start of a nested
 * piece, that every stored slot and per-user outcome reads as it did, that the
 * updated room can edit and react to a seeded message, that the manager lists
 * its rooms and its outgoing notices and the group room its members and that
 * its reader can send, before and after a room is started, and that starting a
 * direct chat with the same person again finds the room the manager holds.
 *
 * The whole rehearsal runs twice: once with the manager's and the group room's
 * views never read before the update, and once with a client showing Home and
 * reading them first. Which of the two a deployed piece is in decides what it
 * has stored for those views, and so what the update finds there.
 *
 * The copy is only a rehearsal while it matches what is deployed, which is
 * `main`. `deno task refresh-fabrichat-rehearsal` replaces it with
 * `origin/main`'s FabriChat and records the commit in `SOURCE.txt`; a branch
 * changing FabriChat runs it after each merge of `main`, so that its own
 * rehearsal starts from `main`. A branch that breaks the room's stored shape
 * on purpose, which `tasks/pattern-compat-accepted-breaks.ts` records,
 * refreshes the copy from its own tree instead, since the data the deployed
 * release stored is left behind rather than carried over. Where the copy and
 * the tree match, as on `main` itself, the opens find nothing to adopt, and
 * the test still holds the seeded data to reading back and taking writes.
 */

import { expect } from "@std/expect";
import { walk } from "@std/fs";
import { fromFileUrl, join, relative } from "@std/path";
import * as posix from "@std/path/posix";

import { createSession, Identity } from "@commonfabric/identity";
import { PiecesController } from "@commonfabric/piece/ops";
import { getLoggerCountsBreakdown } from "@commonfabric/logger";
import {
  type Cell,
  currentPatternKey,
  getPatternIdentityRef,
  getPatternSource,
  isCell,
  Runtime,
} from "@commonfabric/runner";
import {
  markRendererTrustedEvent,
  reviewedActionProvenance,
} from "@commonfabric/runner/cfc";
import { PatternsRoute } from "@commonfabric/runner/patterns-route.deno";
import { rendererVDOMSchema } from "@commonfabric/runner/schemas";
import {
  EmulatedStorageManager,
  newLoopbackServer,
} from "@commonfabric/runner/storage/cache.deno";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { AdmittedCommitNotice } from "@commonfabric/memory/v2/server";

import { moduleByteCache } from "./pieces-controller.ts";

const owner = await Identity.fromPassphrase("FabriChat update rehearsal");

// Principals the owner chats with, none of whom has a profile, so each is
// told of a room by a queued notice.
const counterpart = (await Identity.fromPassphrase("rehearsal counterpart"))
  .did();
const member = (await Identity.fromPassphrase("rehearsal group member")).did();
const added = (await Identity.fromPassphrase("rehearsal added member")).did();

// Someone whose data none of the rehearsal's documents hold, named by the
// stand-in stamp the stamped run leaves on the manager's result.
const stranger = (await Identity.fromPassphrase("rehearsal stranger")).did();

/** A `PersonalSpace` clause naming `owner`. */
const personalSpace = (owner: string) => ({
  type: "https://commonfabric.org/cfc/atom/PersonalSpace",
  owner,
});

const PATTERNS = fromFileUrl(new URL("..", import.meta.url));

const FROZEN = fromFileUrl(
  new URL("./fixtures/fabrichat-update-rehearsal/", import.meta.url),
);

/**
 * The log lines that say an update refused or lost stored data, by the logger
 * that writes them: a source transition its commit refused, a swap whose setup
 * failed, a stored slot setup dropped, and a nested piece whose start the
 * updated room's setup of it failed.
 */
const UPDATE_FAILURES = [
  ["runner.source-reconcile", "reconcile-failed"],
  ["runner.source-reconcile", "reconcile-commit-failed"],
  ["runner", "pattern-swap-setup-error"],
  ["runner", "pattern-swap-setup-withdrawn"],
  ["runner", "setup-stored-slot-dropped"],
  ["runner", "piece-start-commit-failed"],
] as const;

/** How many of each of `UPDATE_FAILURES` have been logged in this process. */
const updateFailureCounts = (): Record<string, number> =>
  Object.fromEntries(
    UPDATE_FAILURES.map(([logger, key]) => [
      key,
      getLoggerCountsBreakdown()[logger]?.[key]?.total ?? 0,
    ]),
  );

/** `event` as the renderer delivers a click on `surface`'s `action`. */
const trusted = (
  event: Record<string, unknown>,
  surface: string,
  action: string,
): Record<string, unknown> => {
  const click = {
    type: "click",
    ...event,
    provenance: reviewedActionProvenance("dom", { surface, action }),
  };
  markRendererTrustedEvent(click);
  return click;
};

/** Reads a link, or a list of links, as cells rather than as copies. */
const asCell = { asCell: ["cell"] } as const;
const asCells = { type: "array", items: asCell } as const;

/**
 * Writes the frozen copy into `directory`, each module at the key its pattern
 * is served under now, and links every other file of the tree's `system/loom/`
 * beside the frozen roster, so the route serves the copy where the tree's
 * FabriChat would be.
 *
 * The copy holds each module at its key in the release it came from, which
 * may predate a move of the patterns (`currentPatternKey`). Each of its
 * relative imports is respelled to reach the same module at its current key.
 */
const writeFrozenRelease = async (directory: string): Promise<void> => {
  for await (const { path } of walk(FROZEN, { exts: [".txt"] })) {
    const formerKey = relative(FROZEN, path).replace(/\.txt$/, "");
    if (formerKey === "SOURCE") continue;
    const key = currentPatternKey(formerKey);
    const source = (await Deno.readTextFile(path)).replace(
      /(from\s+")(\.\.?\/[^"]+)"/g,
      (_, from: string, specifier: string) => {
        const target = currentPatternKey(
          posix.join(posix.dirname(formerKey), specifier),
        );
        const moved = posix.relative(posix.dirname(key), target);
        return `${from}${moved.startsWith(".") ? moved : `./${moved}`}"`;
      },
    );
    await Deno.mkdir(join(directory, posix.dirname(key)), { recursive: true });
    await Deno.writeTextFile(join(directory, key), source);
  }
  for await (const entry of Deno.readDir(join(PATTERNS, "system", "loom"))) {
    const target = join(directory, "system", "loom", entry.name);
    if (entry.isFile && !(await exists(target))) {
      await Deno.symlink(join(PATTERNS, "system", "loom", entry.name), target);
    }
  }
};

/** Whether anything is at `path`. */
const exists = async (path: string): Promise<boolean> => {
  try {
    await Deno.lstat(path);
    return true;
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
};

/** A stored slot: where it lives, and the value stored there. */
interface StoredSlot {
  name: string;
  address: { space: string; id: string; path: readonly string[] };
  value: unknown;
}

/**
 * Each slot of the argument document that holds `anchor`'s value, read raw, as
 * stored, with the address it resolves to. A projected read could change as
 * the source rolls; the stored value is what an update has to keep.
 */
const storedSlots = async (
  runtime: Runtime,
  anchor: Cell<unknown>,
): Promise<StoredSlot[]> => {
  const argument = runtime.getCellFromLink({
    ...anchor.resolveAsCell().getAsNormalizedFullLink(),
    path: [],
  });
  await argument.sync();
  const names = Object.keys(
    (argument.getRaw() ?? {}) as Record<string, unknown>,
  ).sort();
  return await Promise.all(names.map(async (name) => {
    const stored = argument.key(name).resolveAsCell();
    await stored.sync();
    const { space, id, path } = stored.getAsNormalizedFullLink();
    return { name, address: { space, id, path }, value: stored.getRaw() };
  }));
};

/**
 * Reads what a renderer reads of `piece`'s view: the view, through
 * `rendererVDOMSchema`, and every cell it binds, each once. The nested pieces
 * the view maps a list to, a room's message rows among them, are set up by
 * that read, as a browser showing the room sets them up.
 */
const render = async (piece: Cell<unknown>): Promise<void> => {
  const read = new Set<string>();
  const visit = async (value: unknown): Promise<void> => {
    if (isCell(value)) {
      const { space, id, scope, path } = value.getAsNormalizedFullLink();
      const address = JSON.stringify([space, id, scope, path]);
      if (read.has(address)) return;
      read.add(address);
      await value.pull();
      return visit(value.get());
    }
    if (Array.isArray(value)) {
      for (const member of value) await visit(member);
    } else if (value !== null && typeof value === "object") {
      for (const member of Object.values(value)) await visit(member);
    }
  };
  await visit(piece.key("$UI").asSchema(rendererVDOMSchema));
};

/**
 * Writes the tree's `system/fabrichat/` into `directory` with the manager's
 * name rewired to a cell of its own, so that a release of it sets the manager
 * up again with a changed result wiring even where the tree's FabriChat is the
 * one deployed.
 *
 * @throws If the manager's result no longer names `core[NAME]` once.
 */
const writeChangedManagerRelease = async (directory: string): Promise<void> => {
  const fabrichat = join(PATTERNS, "system", "fabrichat");
  for await (const { path, isFile } of walk(fabrichat)) {
    if (!isFile) continue;
    const target = join(directory, relative(fabrichat, path));
    await Deno.mkdir(posix.dirname(target), { recursive: true });
    const source = await Deno.readTextFile(path);
    if (relative(fabrichat, path) !== "manager.tsx") {
      await Deno.writeTextFile(target, source);
      continue;
    }
    const named = "    [NAME]: core[NAME],\n";
    if (source.split(named).length !== 2) {
      throw new Error("the manager's result no longer names `core[NAME]` once");
    }
    await Deno.writeTextFile(
      target,
      source.replace(named, "    [NAME]: computed(() => core[NAME]),\n"),
    );
  }
};

/**
 * The stored label entries of the document `cell` resolves to, read raw.
 */
const storedLabelEntries = (
  runtime: Runtime,
  cell: Cell<unknown>,
): { observes?: string; label?: { confidentiality?: unknown[] } }[] => {
  const link = cell.resolveAsCell().getAsNormalizedFullLink();
  const tx = runtime.edit();
  try {
    const stored = tx.readOrThrow({ ...link, path: [] }) as
      | { cfc?: { labelMap?: { entries?: unknown[] } } }
      | undefined;
    return (stored?.cfc?.labelMap?.entries ?? []) as {
      observes?: string;
      label?: { confidentiality?: unknown[] };
    }[];
  } finally {
    tx.abort("label read");
  }
};

/** Whether any of `entries` names `owner`'s personal space. */
const namesPersonalSpace = (
  entries: { label?: { confidentiality?: unknown[] } }[],
  owner: string,
): boolean =>
  entries.some((entry) =>
    (entry.label?.confidentiality ?? []).some((clause) => {
      const atom = clause as { type?: unknown; owner?: unknown };
      return atom.type === personalSpace(owner).type && atom.owner === owner;
    })
  );

/** The slots of `after` that `before` holds too, in `after`'s order. */
const kept = (
  after: readonly StoredSlot[],
  before: readonly StoredSlot[],
): StoredSlot[] =>
  after.filter((slot) => before.some(({ name }) => name === slot.name));

/** Each room's kind, in order, as a reader reads a list of rooms. */
const kindsOf = (rooms: unknown): string[] | undefined =>
  Array.isArray(rooms)
    ? rooms.map((entry) => (entry as { kind?: string }).kind ?? "none").sort()
    : undefined;

/**
 * A room's members, each as its principal and how many profiles it holds, in
 * the order the room lists them.
 */
const membersOf = (members: unknown): string[] | undefined =>
  Array.isArray(members)
    ? members.map((member) => {
      const { principal, profiles } = member as {
        principal?: string;
        profiles?: unknown[];
      };
      return `${principal ?? "none"}:${profiles?.length ?? "none"}`;
    })
    : undefined;

const recipientsOf = (notices: unknown): string[] | undefined =>
  Array.isArray(notices)
    ? notices.map((notice) =>
      (notice as { recipient?: string }).recipient ?? "none"
    ).sort()
    : undefined;

/**
 * Rehearses the update as `title`. With `readBefore`, a client shows Home and
 * reads the manager's and the group room's views before the update, as one
 * showing them would have. Without it, nothing reads those views until the
 * update has happened. A deployed piece can be updated in either state.
 *
 * With `stamped`, the manager's result carries, before the update, a
 * membership stamp naming someone whose data it does not hold, as an earlier
 * setup can leave one (spec §8.9.1.3), and the update releases a manager whose
 * result wiring differs from the deployed one, so that the update sets the
 * manager up again and writes its wiring. An update that leaves the wiring
 * unchanged keeps the stamp: the manager is set up in Home's start, a
 * transaction the runner makes, which restates no unchanged wiring until it
 * carries the reads that decided the update.
 */
const rehearse = (
  title: string,
  readBefore: boolean,
  stamped = false,
): void => {
  describe(title, () => {
    // Set up once, in `beforeAll()`: the deployed release, seeded and then
    // updated to this tree's source. Each test reads what that left, so each
    // holds on its own.
    let server: ReturnType<typeof newLoopbackServer>;
    let temporary: string;
    let http: Deno.HttpServer<Deno.NetAddr>;
    let storage: EmulatedStorageManager;
    let runtime: Runtime;
    let controller: PiecesController;
    let route: PatternsRoute;
    let home: Cell<unknown>;
    let manager: Cell<unknown>;
    let directRoom: Cell<unknown>;
    let room: Cell<unknown>;
    let first: Cell<unknown>;
    let second: Cell<unknown>;
    let before: Snapshot;
    let after: Snapshot;
    let failuresBefore: Record<string, number>;
    let failuresAfter: Record<string, number>;
    let stampedBefore = false;
    let stampedAfter = false;
    const adopted: {
      source: string | undefined;
      identity: string | undefined;
      expected: string;
    }[] = [];

    /** Sends `event` to `target`'s `stream`, and waits for what it does. */
    const send = async (
      target: Cell<unknown>,
      stream: string,
      event: Record<string, unknown>,
    ): Promise<void> => {
      const tx = runtime.edit();
      target.withTx(tx).key(stream).send(event);
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();
      await runtime.idle();
    };

    /**
     * The piece a link at `at` names, resolved and readable. Its provenance
     * belongs to the resolved piece, which a read through the link's own opaque
     * reference schema does not reach.
     */
    const pieceAt = async (at: Cell<unknown>): Promise<Cell<unknown>> => {
      const link = await at.asSchema<Cell<unknown>>(asCell).pull();
      expect(link).toBeDefined();
      const handle = runtime.getCellFromLink(
        link!.getAsNormalizedFullLink(),
        {},
      );
      await handle.sync();
      const piece = handle.resolveAsCell();
      await piece.sync();
      return piece;
    };

    /** The group room's newest messages, as cells. */
    const latest = () =>
      room.key("messages").key("latest").key("messages")
        .asSchema<Cell<unknown>[]>(asCells).pull();

    /** What the rehearsal holds to reading back unchanged. */
    const snapshot = async () => ({
      manager: await storedSlots(runtime, manager.key("requests")),
      rooms: await Promise.all(
        [directRoom, room].map((each) =>
          storedSlots(runtime, each.getArgumentCell<unknown>()!)
        ),
      ),
      // Kept per user, outside the room's argument.
      addRequests: await room.key("addRequests").pull(),
      bodies: await Promise.all(
        (await latest()).map((message) => message.key("body").pull()),
      ),
    });
    type Snapshot = Awaited<ReturnType<typeof snapshot>>;

    /**
     * What a client reads of the manager's rooms, of the group room's
     * members, and of whether the group room's reader can send, each
     * directly and through the views a client that draws natively reads. Rooms
     * are listed by kind, sorted, since two rooms started in the same instant
     * may list in either order.
     */
    const views = async () => ({
      rooms: kindsOf(await manager.key("rooms").pull()),
      viewedRooms: kindsOf(
        await manager.key("$VIEWS").key("chats").key("rooms").pull(),
      ),
      members: membersOf(await room.key("members").pull()),
      viewedMembers: membersOf(
        await room.key("$VIEWS").key("room").key("members").pull(),
      ),
      notices: recipientsOf(await manager.key("outgoingNotices").pull()),
      viewedNotices: recipientsOf(
        await manager.key("$VIEWS").key("chats").key("outgoingNotices").pull(),
      ),
      canSend: await room.key("canSend").pull(),
      viewedCanSend: await room.key("$VIEWS").key("room").key("canSend").pull(),
    });
    type Views = Awaited<ReturnType<typeof views>>;
    let viewsBefore: Views | undefined;

    beforeAll(async () => {
      server = newLoopbackServer();
      temporary = await Deno.makeTempDir({
        prefix: "fabrichat-update-rehearsal-",
      });
      await writeFrozenRelease(temporary);
      route = new PatternsRoute(PATTERNS, [
        {
          routePrefix: "system/fabrichat/",
          directory: join(temporary, "system", "fabrichat"),
        },
        {
          routePrefix: "system/loom/",
          directory: join(temporary, "system", "loom"),
        },
      ]);
      http = Deno.serve(
        { hostname: "127.0.0.1", port: 0, onListen() {} },
        async (request) =>
          await route.serve(request) ??
            new Response("Not found", { status: 404 }),
      );
      const apiUrl = new URL(`http://127.0.0.1:${http.addr.port}`);
      storage = EmulatedStorageManager.connectTo(server, { as: owner });
      runtime = new Runtime({
        apiUrl,
        storageManager: storage,
        moduleByteCache,
      });
      controller = new PiecesController(
        createSession({ identity: owner, spaceDid: owner.did() }),
        runtime,
      );

      // The deployed release, and what it stores.
      home = (await controller.ensureDefaultPattern()).getCell();
      expect(getPatternSource(home)).toBe("system:system/home/home.tsx");
      await runtime.idle();
      await home.pull();

      await send(
        home,
        "createProfile",
        trusted(
          { target: { value: "Rehearsal owner" } },
          "ProfileCreateSurface",
          "CreateProfile",
        ),
      );

      manager = home.key("chatManager");
      await send(
        manager,
        "openDirect",
        trusted(
          { requestId: "direct", counterpart },
          "ChatStartSurface",
          "ChatStart",
        ),
      );
      await send(
        manager,
        "createGroup",
        trusted(
          { requestId: "group", title: "Rehearsal", members: [member] },
          "ChatStartSurface",
          "ChatStart",
        ),
      );
      // A start this user can't make, which the manager refuses.
      await send(
        manager,
        "openDirect",
        trusted(
          { requestId: "refused", counterpart: "not a principal" },
          "ChatStartSurface",
          "ChatStart",
        ),
      );
      // A request still being worked on when the release changes.
      {
        const tx = runtime.edit();
        manager.withTx(tx).key("requests").key("in flight").set({
          status: "pending",
        });
        runtime.prepareTxForCommit(tx);
        expect((await tx.commit().settled).error).toBeUndefined();
        await runtime.idle();
      }

      directRoom = await pieceAt(
        manager.key("direct").key(counterpart).key("room"),
      );
      room = await pieceAt(
        manager.key("requests").key("group").key("entry").key("room"),
      );
      const rooms = [directRoom, room];
      for (const room of rooms) {
        // A room follows the release of its own module, as Home does its.
        expect(getPatternSource(room)).toBe("system:system/fabrichat/room.tsx");
      }
      await send(
        directRoom,
        "sendMessage",
        trusted(
          { body: "Hello, you" },
          "ChatSendSurface",
          "ChatSend",
        ),
      );
      await send(
        room,
        "sendMessage",
        trusted(
          { body: "First" },
          "ChatSendSurface",
          "ChatSend",
        ),
      );
      await send(
        room,
        "sendMessage",
        trusted(
          { body: "Second" },
          "ChatSendSurface",
          "ChatSend",
        ),
      );
      [first, second] = await latest();
      await send(
        room,
        "editMessage",
        trusted(
          { message: second, body: "Second, edited" },
          "ChatEditSurface",
          "ChatEdit",
        ),
      );
      await send(
        room,
        "sendMessage",
        trusted(
          {
            body: "In the thread",
            replyTo: { thread: first, shownIn: "thread" },
          },
          "ChatSendSurface",
          "ChatSend",
        ),
      );
      await send(
        room,
        "sendReaction",
        trusted(
          { message: first, emoji: "👍" },
          "ChatReactSurface",
          "ChatReact",
        ),
      );
      // An act the room drops: a reaction that is not a single emoji.
      await send(
        room,
        "sendReaction",
        trusted(
          { message: first, emoji: "two words" },
          "ChatReactSurface",
          "ChatReact",
        ),
      );
      await send(
        room,
        "addMember",
        trusted(
          { requestId: "add", target: { value: added } },
          "ChatAddMemberSurface",
          "ChatAddMember",
        ),
      );
      await runtime.idle();
      // The rows a browser showing the room would have set up, the thread's
      // root among them.
      await render(room);
      await runtime.idle();
      if (readBefore) {
        await render(home);
        await runtime.idle();
        viewsBefore = await views();
      }

      before = await snapshot();

      // The seed is what the rehearsal is about, so it is checked to be there.
      const managerSlot = (name: string) =>
        before.manager.find((slot) => slot.name === name)?.value;
      expect(managerSlot("requests")).toMatchObject({
        direct: { status: "done" },
        group: { status: "done" },
        refused: { status: "refused" },
        "in flight": { status: "pending" },
      });
      expect(managerSlot("direct")).toHaveProperty(counterpart);
      // One for each person told of a room: the direct room's, the group
      // member's, and the added member's, whom no profile can be offered to.
      expect(managerSlot("outgoingNotices")).toHaveLength(3);
      expect(before.bodies).toEqual(["First", "Second, edited"]);
      expect(before.addRequests).toMatchObject({ add: { status: "done" } });
      for (const slots of before.rooms) {
        expect(slots.map((slot) => slot.name)).toContain("messages");
      }

      if (stamped) {
        // The stand-in stamp: the manager's result's membership, its root's
        // `enumerate` entry and its slots' templates, naming the stranger
        // beside the owner. It is written as the runtime writes a label map,
        // under the transaction's privileged system write.
        const result = home.key("chatManager");
        const link = result.resolveAsCell().getAsNormalizedFullLink();
        const document = { ...link, path: [] };
        const tx = runtime.edit();
        const stored = tx.readOrThrow(document) as {
          schema?: { $ref?: string };
          cfc?: {
            schemaHash?: string;
            labelMap?: { entries?: unknown[] };
          };
        };
        const label = {
          confidentiality: [
            personalSpace(owner.did()),
            personalSpace(stranger),
          ],
        };
        (tx as unknown as {
          accessForTestingOnly: {
            privilegedSystemWrite(address: unknown, value: unknown): void;
          };
        }).accessForTestingOnly.privilegedSystemWrite(
          { ...document, path: ["cfc"] },
          {
            ...(stored.cfc ?? {}),
            version: 1,
            schemaHash: stored.cfc?.schemaHash ??
              (stored.schema?.$ref ?? "").replace(/^cid:/, ""),
            labelMap: {
              version: 1,
              entries: [
                ...(stored.cfc?.labelMap?.entries ?? []),
                ...[
                  { path: [], observes: "enumerate" },
                  { path: ["*"], observes: "followRef" },
                  { path: ["*"], observes: "shape" },
                  { path: ["*"], observes: "value" },
                ].map((entry) => ({ ...entry, origin: "structure", label })),
              ],
            },
          },
        );
        runtime.prepareTxForCommit(tx);
        expect((await tx.commit().settled).error).toBeUndefined();
        await runtime.idle();
        stampedBefore = namesPersonalSpace(
          storedLabelEntries(runtime, result),
          stranger,
        );
      }

      // The update to this tree's source.
      failuresBefore = updateFailureCounts();
      // A route made afresh models a release replacing its source cache.
      if (stamped) {
        const changed = join(temporary, "changed");
        await writeChangedManagerRelease(join(changed, "system", "fabrichat"));
        route = new PatternsRoute(PATTERNS, [
          {
            routePrefix: "system/fabrichat/",
            directory: join(changed, "system", "fabrichat"),
          },
        ]);
      } else {
        route = new PatternsRoute(PATTERNS);
      }
      const expected = [
        await route.identity("system/home/home.tsx"),
        ...rooms.map(() => route.identity("system/fabrichat/room.tsx")),
      ];
      // Each piece is opened as a person opening it would: the open follows
      // its origin to the source the route now serves, and waits for the
      // running piece to swap to it.
      for (const piece of [home, ...rooms]) await controller.openPiece(piece);
      await runtime.idle();
      // The rows again, as the browser that opened the room shows them: each
      // is set up over the argument the updated room carries.
      await render(room);
      await runtime.idle();

      failuresAfter = updateFailureCounts();
      if (stamped) {
        stampedAfter = namesPersonalSpace(
          storedLabelEntries(runtime, home.key("chatManager")),
          stranger,
        );
      }
      const resolved = await Promise.all(expected);
      for (const [index, piece] of [home, ...rooms].entries()) {
        const current = await piece.withTx().sync();
        adopted.push({
          source: getPatternSource(current),
          identity: getPatternIdentityRef(current)?.identity,
          expected: resolved[index],
        });
      }
      after = await snapshot();
    });

    afterAll(async () => {
      await runtime?.sourceReconciler.idle();
      await controller?.dispose();
      await runtime?.dispose();
      await storage?.close();
      await server?.close();
      await http?.shutdown();
      if (temporary !== undefined) {
        await Deno.remove(temporary, { recursive: true });
      }
    });

    it("adopts this tree's source for Home and each room, refusing and dropping nothing", () => {
      expect(
        failuresAfter,
        "The update refused or dropped stored data; the log above says which " +
          "piece, and why",
      ).toEqual(failuresBefore);
      for (const { source, identity, expected } of adopted) {
        expect(identity, `${source} did not adopt this tree's source`).toBe(
          expected,
        );
      }
    });

    it("reads back every stored slot and per-user outcome the deployed release wrote", () => {
      // The update may add slots, each with its default; every slot the
      // deployed release stored has to read back as it was.
      expect(
        kept(after.manager, before.manager),
        "The manager's stored slots changed",
      ).toEqual(before.manager);
      after.rooms.forEach((slots, index) =>
        expect(
          kept(slots, before.rooms[index]),
          `Room ${index}'s stored slots changed`,
        ).toEqual(before.rooms[index])
      );
      expect(after.addRequests).toEqual(before.addRequests);
      expect(after.bodies).toEqual(before.bodies);
    });

    it("edits, and changes the reactions on, a message the deployed release stored", async () => {
      // The deployed handlers wrote the seeded records, so each carries their
      // module as its writer. The updated handlers write them through the
      // authority the release hands their modules, so these writes commit only
      // if the update went through a path that hands it on.
      await send(
        room,
        "editMessage",
        trusted(
          { message: second, body: "Second, edited after" },
          "ChatEditSurface",
          "ChatEdit",
        ),
      );
      const firstReaction = first.key("reactions").asSchema<Cell<unknown>[]>(
        asCells,
      ).key(0);
      await send(
        room,
        "deleteReaction",
        trusted(
          { message: first, reaction: firstReaction },
          "ChatReactSurface",
          "ChatUnreact",
        ),
      );
      await send(
        room,
        "sendReaction",
        trusted(
          { message: first, emoji: "🎉" },
          "ChatReactSurface",
          "ChatReact",
        ),
      );
      expect(await second.key("body").pull()).toBe("Second, edited after");
      const emoji = await first.key("reactions").asSchema<{ emoji: string }[]>({
        type: "array",
        items: { type: "object", properties: { emoji: { type: "string" } } },
      }).pull();
      expect(emoji.map((reaction) => reaction.emoji)).toEqual(["🎉"]);
    });

    it("lists the manager's rooms and outgoing notices and the group room's members after the update, and a room started since", async () => {
      const groupPrincipals = [owner.did(), member, added].sort();
      const groupMembers = groupPrincipals.map((did) =>
        `${did}:${did === owner.did() ? 1 : 0}`
      );
      const listed = {
        rooms: ["direct", "group"],
        viewedRooms: ["direct", "group"],
        // Everyone the group room's space admits, of whom only the owner has
        // joined, so has a profile.
        members: groupMembers,
        viewedMembers: groupMembers,
        // No room's roster attests anyone but the owner, so every notice is
        // still to be delivered.
        notices: [added, counterpart, member].sort(),
        viewedNotices: [added, counterpart, member].sort(),
        canSend: true,
        viewedCanSend: true,
      };
      // What the group room reports of its members is derived from its
      // space's access list in this tree and may be derived otherwise in the
      // deployed release, so what was read of it before the update is not
      // held to what is read after.
      const membership = ["members", "viewedMembers"];
      const withoutMembers = (views: object | undefined) =>
        Object.fromEntries(
          Object.entries(views ?? {}).filter(([key]) =>
            !membership.includes(key)
          ),
        );
      if (readBefore) {
        expect(withoutMembers(viewsBefore)).toEqual(withoutMembers(listed));
      }
      expect(await views()).toEqual(listed);

      await send(
        manager,
        "createGroup",
        trusted(
          { requestId: "group since", title: "Since", members: [member] },
          "ChatStartSurface",
          "ChatStart",
        ),
      );
      expect(
        await manager.key("requests").key("group since").key("status").pull(),
      ).toBe("done");
      expect(await views()).toMatchObject({
        rooms: ["direct", "group", "group"],
        viewedRooms: ["direct", "group", "group"],
        notices: [added, counterpart, member, member].sort(),
        viewedNotices: [added, counterpart, member, member].sort(),
        canSend: true,
        viewedCanSend: true,
      });
    });

    it("finds the direct room the manager holds when a direct chat with the same person starts again", async () => {
      // Starting a direct chat with the same person again writes the
      // manager's seeded records, and finds the room the manager already
      // holds, rather than making a second.
      await send(
        manager,
        "openDirect",
        trusted(
          { requestId: "direct again", counterpart },
          "ChatStartSurface",
          "ChatStart",
        ),
      );
      expect(
        await manager.key("requests").key("direct again").key("status")
          .pull(),
      ).toBe("done");
      const again = await pieceAt(
        manager.key("requests").key("direct again").key("entry").key("room"),
      );
      expect(again.equalLinks(directRoom)).toBe(true);
      const direct = await manager.key("direct").asSchema<
        Record<string, unknown>
      >({ type: "object" }).pull();
      expect(Object.keys(direct)).toEqual([counterpart]);
    });

    it("lists another profile on a roster the deployed release stored", async () => {
      // The deployed release's `addParticipant` listed the owner, so the
      // roster names its module as its writer. The updated one writes it
      // through the authority the release hands its module. The direct room
      // takes the write, since the group room's members are held to the
      // owner's one profile.
      const roster = () =>
        directRoom.key("participants").asSchema<Cell<unknown>[]>(asCells)
          .pull();
      expect(await roster()).toHaveLength(1);
      await send(
        home,
        "createProfile",
        trusted(
          { target: { value: "Rehearsal owner, again" } },
          "ProfileCreateSurface",
          "CreateProfile",
        ),
      );
      const profiles = await home.key("profiles").asSchema<Cell<unknown>[]>(
        asCells,
      ).pull();
      expect(profiles).toHaveLength(2);
      await send(directRoom, "addParticipant", { profile: profiles[1] });
      const listed = await roster();
      expect(listed).toHaveLength(2);
      expect(listed[1].equalLinks(profiles[1].resolveAsCell())).toBe(true);
    });

    it("writes as many documents in a later session's scope of the updated group room however many messages it holds", async () => {
      // A page load is a new session. What the updated room keeps per reader
      // is stored per user, so a later session of a reader the room has been
      // rendered for reads it as stored, and writes in its own scope nothing
      // that grows with the messages. A cell the deployed release stored per
      // session would keep a later session writing behind it had the update
      // broadened its scope under the name it had.
      const sessionScopedWritesOfNewSession = async (): Promise<string[]> => {
        const admitted: AdmittedCommitNotice[] = [];
        const stopWatching = server.watchAdmittedCommits((notice) => {
          admitted.push(notice);
        });
        const laterStorage = EmulatedStorageManager.connectTo(server, {
          as: owner,
        });
        const later = new Runtime({
          apiUrl: new URL(`http://127.0.0.1:${http.addr.port}`),
          storageManager: laterStorage,
          moduleByteCache,
        });
        const laterController = new PiecesController(
          createSession({ identity: owner, spaceDid: owner.did() }),
          later,
        );
        try {
          const opened = later.getCellFromLink(
            room.getAsNormalizedFullLink(),
            {},
          );
          await opened.sync();
          await laterController.openPiece(opened);
          await later.idle();
          await render(opened);
          await later.idle();
          await later.storageManager.synced();
        } finally {
          stopWatching();
          await later.sourceReconciler.idle();
          await laterController.dispose();
          await later.dispose();
          await laterStorage.close();
        }
        const { space } = room.getAsNormalizedFullLink();
        return [
          ...new Set(
            admitted.filter((notice) => notice.space === space)
              .flatMap((notice) => notice.writes)
              .filter((write) => write.scopeKey.startsWith("session:"))
              .map((write) => `${write.id} in ${write.scopeKey}`),
          ),
        ];
      };

      const withSeededMessages = await sessionScopedWritesOfNewSession();
      for (const body of ["Third", "Fourth", "Fifth"]) {
        await send(
          room,
          "sendMessage",
          trusted({ body }, "ChatSendSurface", "ChatSend"),
        );
      }
      // The first session renders the new rows, which stores what they derive
      // of their reader.
      await render(room);
      await runtime.idle();
      await runtime.storageManager.synced();
      const withThreeMore = await sessionScopedWritesOfNewSession();
      expect(withThreeMore.length).toBe(withSeededMessages.length);
    });

    if (stamped) {
      it("takes a stamp naming someone whose data it does not hold off the manager's result at the update", () => {
        // The release changes the manager's result wiring. One that leaves it
        // unchanged keeps the stamp, until the start that sets the manager up
        // carries the reads that decided the update (#9650).

        expect(stampedBefore).toBe(true);
        expect(stampedAfter).toBe(false);
      });

      it("commits the outcome of an add made after the update", async () => {
        await send(
          room,
          "addMember",
          trusted(
            { requestId: "add after the update", target: { value: added } },
            "ChatAddMemberSurface",
            "ChatAddMember",
          ),
        );
        await runtime.idle();
        expect(
          await room.key("addRequests").key("add after the update").pull(),
        ).toMatchObject({ status: "done" });
      });
    }
  });
};

rehearse("FabriChat update rehearsal", false);
rehearse("FabriChat update rehearsal, its views read before the update", true);
rehearse(
  "FabriChat update rehearsal, its manager's result stamped before the update",
  false,
  true,
);

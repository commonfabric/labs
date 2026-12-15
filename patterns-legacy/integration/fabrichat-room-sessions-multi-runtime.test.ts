/**
 * A FabriChat room across sessions of one person, under either
 * server-execution posture: a session that starts once the room holds
 * messages and has been rendered for the person reads the rendering as
 * stored, and what a session writes in its own scope while it renders the
 * room does not grow with the number of messages. A page load is a new
 * session, so a room that derived a value per message for each session would
 * derive and commit it again on every load.
 *
 * No toolshed or browser required (Deno workers + in-process storage server).
 */

import { expect } from "@std/expect";
import { join } from "@std/path";
import type { FabricValue } from "@commonfabric/data-model";
import { Identity } from "@commonfabric/identity";
import { afterEach, describe, it } from "@commonfabric/test-support/test";
import {
  MultiRuntimeHarness,
  type MultiRuntimeSession,
} from "./multi-runtime-harness.ts";

const PROGRAM_PATH = join(
  import.meta.dirname!,
  "fixtures",
  "fabrichat-room-profile-wish",
  "main.tsx",
);
const ROOT_PATH = join(import.meta.dirname!, "..");

// The reviewed action a send is admitted from, as
// `../system/fabrichat/schemas.tsx` names it.
const SEND_ACTION = { surface: "ChatSendSurface", action: "ChatSend" };

// The surface a message row's editor is rendered on, as
// `../system/fabrichat/schemas.tsx` names it. Each row holds one.
const EDIT_SURFACE = "ChatEditSurface";

/** A view node as a session reads it: its children are links to read. */
interface ViewNode {
  props?: Record<string, FabricValue> | null;
  children?: FabricValue;
}

/** `value` as a view node, or `undefined` where it isn't one. */
const viewNode = (value: FabricValue): ViewNode | undefined =>
  typeof value === "object" && value !== null && !Array.isArray(value) &&
    "props" in value
    ? value as ViewNode
    : undefined;

/**
 * The path to the first node at or below `path` in `session`'s rendering
 * whose props hold `value` under `prop`, searched depth first, or `undefined`
 * where none does. Each node is read at its own path, as a renderer draws it,
 * which is what has the room derive what the node shows.
 */
const pathToProp = async (
  session: MultiRuntimeSession,
  path: (string | number)[],
  prop: string,
  value: string,
): Promise<(string | number)[] | undefined> => {
  const read = await session.read(path);
  if (Array.isArray(read)) {
    for (let index = 0; index < read.length; index++) {
      const found = await pathToProp(session, [...path, index], prop, value);
      if (found !== undefined) return found;
    }
    return undefined;
  }
  // A mapped row is its pattern's result, which holds the row's view.
  if (typeof read === "object" && read !== null && "$UI" in read) {
    return await pathToProp(session, [...path, "$UI"], prop, value);
  }
  const node = viewNode(read);
  if (node === undefined) return undefined;
  if (node.props?.[prop] === value) return path;
  return node.children === undefined
    ? undefined
    : await pathToProp(session, [...path, "children"], prop, value);
};

/**
 * Has `session` render the editor of each of the room's message rows, and
 * returns the display each row derives for its reader, one per row.
 */
const editorDisplays = async (
  session: MultiRuntimeSession,
): Promise<unknown[]> => {
  const list = await pathToProp(session, ["$UI"], "id", "fabrichat-messages");
  expect(list).toBeDefined();
  const rows = await session.read([...list!, "children", 0]);
  const displays: unknown[] = [];
  for (let index = 0; Array.isArray(rows) && index < rows.length; index++) {
    const editor = await pathToProp(
      session,
      [...list!, "children", 0, index],
      "data-ui-pattern",
      EDIT_SURFACE,
    );
    if (editor === undefined) continue;
    displays.push(
      await session.read([...editor, "props", "style", "display"]),
    );
  }
  return displays;
};

describe("fabrichat room across sessions", () => {
  let harness: MultiRuntimeHarness | undefined;

  afterEach(async () => {
    await harness?.dispose();
    harness = undefined;
  });

  for (const serverExecution of [false, true]) {
    describe(`with server execution ${serverExecution ? "on" : "off"}`, () => {
      const cfc = { experimental: { serverExecution } };

      /** A room one person's first session has a profile and a room in. */
      async function roomOf(passphrase: string): Promise<{
        person: Identity;
        first: MultiRuntimeSession;
      }> {
        const person = await Identity.fromPassphrase(passphrase, {
          implementation: "noble",
        });
        harness = await MultiRuntimeHarness.create({
          programPath: PROGRAM_PATH,
          rootPath: ROOT_PATH,
          sessions: [{ label: `${passphrase}-first`, identity: person, cfc }],
        });
        // The person's home lists their profile before any later session
        // opens the room, as a home made before any room does.
        const [first] = harness.sessions;
        const profile = await first.createOwnProfile("Person");
        await first.send("holdProfile", { profile });
        await harness.settle();
        await first.client().call("selectProfile", { path: ["profile"] });
        await harness.settle();
        return { person, first };
      }

      /**
       * Has `session` send `count` messages, waits for the room to hold
       * `total`, and has it render them, so everything the rendering derives
       * for the person is stored before a later session of theirs starts.
       */
      async function send(
        session: MultiRuntimeSession,
        count: number,
        total: number,
      ): Promise<void> {
        for (let index = 0; index < count; index++) {
          await session.send(
            "sendMessage",
            { body: `Message ${total - count + index + 1}` },
            SEND_ACTION,
          );
        }
        await harness!.settleUntil(async () =>
          (await editorDisplays(session)).length === total
        );
        await harness!.settle();
      }

      /**
       * Starts another session of the person's, has it render the room's
       * `rows` rows, and returns each document a session wrote in its own
       * scope while it did, once.
       */
      async function sessionScopedWritesOfNewSession(
        label: string,
        person: Identity,
        rows: number,
      ): Promise<string[]> {
        const admitted = await harness!.admittedCommitsDuring(async () => {
          const session = await harness!.addSession({
            label,
            identity: person,
            cfc,
          });
          await harness!.settleUntil(async () =>
            (await editorDisplays(session)).length === rows
          );
          await harness!.settle();
        });
        return [
          ...new Set(
            admitted.filter((notice) => notice.space === harness!.spaceDid)
              .flatMap((notice) => notice.writes)
              .filter((write) => write.scopeKey.startsWith("session:"))
              .map((write) => `${write.id} in ${write.scopeKey}`),
          ),
        ];
      }

      it("writes as many documents in a later session's scope whether the room holds one message or four", async () => {
        const { person, first } = await roomOf("fabrichat-room-sessions-rows");
        await send(first, 1, 1);
        const withOneMessage = await sessionScopedWritesOfNewSession(
          "fabrichat-room-sessions-second",
          person,
          1,
        );

        await send(first, 3, 4);
        const withFourMessages = await sessionScopedWritesOfNewSession(
          "fabrichat-room-sessions-third",
          person,
          4,
        );

        expect(withFourMessages.length).toBe(withOneMessage.length);
      });
    });
  }
});

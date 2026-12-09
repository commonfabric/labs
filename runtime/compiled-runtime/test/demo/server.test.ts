import { afterEach, describe, it } from "@std/testing/bdd";
import { expect } from "@std/expect";

import { isObjectNotArray } from "@commonfabric/js-values/types";

import {
  type CompiledRuntimeDemoApp,
  createDemoApp,
  type DemoSocket,
} from "../../demo/server.ts";
import {
  FABRICHAT_MANAGER_PATTERN_SOURCE,
  FABRICHAT_ROOM_PATTERN_SOURCE,
  JOIN_NEEDS_PROFILE,
  LUNCH_POLL_PATTERN_SOURCE,
  PROFILE_HOME_PATTERN_SOURCE,
  TOPIC_DETAIL_PATTERN_SOURCE,
  TOPICS_PATTERN_SOURCE,
} from "../../src/patterns/mod.ts";

type JsonMap = Record<string, unknown>;

function asMap(val: unknown, label = "object"): JsonMap {
  if (!isObjectNotArray(val)) {
    throw new Error(`Expected ${label} to be a JSON object`);
  }
  return val;
}

function asArray(val: unknown, label = "array"): unknown[] {
  if (!Array.isArray(val)) {
    throw new Error(`Expected ${label} to be a JSON array`);
  }
  return val;
}

function str(obj: JsonMap, key: string): string {
  const v = obj[key];
  if (typeof v !== "string") {
    throw new Error(`Expected ${key} to be string, got ${typeof v}`);
  }
  return v;
}

function num(obj: JsonMap, key: string): number {
  const v = obj[key];
  if (typeof v !== "number") {
    throw new Error(`Expected ${key} to be number, got ${typeof v}`);
  }
  return v;
}

function bool(obj: JsonMap, key: string): boolean {
  const v = obj[key];
  if (typeof v !== "boolean") {
    throw new Error(`Expected ${key} to be boolean, got ${typeof v}`);
  }
  return v;
}

async function reqJson(
  app: CompiledRuntimeDemoApp,
  path: string,
  init?: RequestInit,
): Promise<{ readonly status: number; readonly body: JsonMap }> {
  const response = await app.handleRequest(
    new Request(`http://127.0.0.1:8788${path}`, init),
  );
  const raw: unknown = await response.json();
  return { status: response.status, body: asMap(raw, path) };
}

function postJson(path: string, payload: unknown): [string, RequestInit] {
  return [
    path,
    {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify(payload),
    },
  ];
}

class InMemoryDemoSocket implements DemoSocket {
  readonly #events = new EventTarget();
  readonly #messages: string[] = [];
  #readyState: number = WebSocket.CONNECTING;

  get readyState(): number {
    return this.#readyState;
  }

  get messages(): readonly string[] {
    return this.#messages;
  }

  send(data: string): void {
    this.#messages.push(data);
  }

  close(): void {
    if (this.#readyState === WebSocket.CLOSED) return;
    this.#readyState = WebSocket.CLOSED;
    this.#events.dispatchEvent(new Event("close"));
  }

  open(): void {
    this.#readyState = WebSocket.OPEN;
    this.#events.dispatchEvent(new Event("open"));
  }

  receiveClientJson(payload: unknown): void {
    this.#events.dispatchEvent(
      new MessageEvent("message", { data: JSON.stringify(payload) }),
    );
  }

  addEventListener(
    type: "open" | "close" | "error",
    listener: (event: Event) => void,
  ): void;
  addEventListener(
    type: "message",
    listener: (event: MessageEvent) => void,
  ): void;
  addEventListener(
    type: string,
    listener: (event: never) => void,
  ): void {
    this.#events.addEventListener(type, (ev) => {
      Reflect.apply(listener, undefined, [ev]);
    });
  }
}

describe("CompiledRuntimeDemoApp", () => {
  const openApps: CompiledRuntimeDemoApp[] = [];

  afterEach(() => {
    for (const app of openApps.splice(0, openApps.length)) {
      app.close();
    }
  });

  describe("HTML endpoints and initial multi-viewer state", () => {
    it("serves offline-safe playground HTML on GET / and explainer HTML on GET /explainer", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const homeRes = await app.handleRequest(
        new Request("http://127.0.0.1:8788/"),
      );
      expect(homeRes.status).toBe(200);
      expect(homeRes.headers.get("content-type")).toContain("text/html");
      const homeHtml = await homeRes.text();
      expect(homeHtml).toContain("FabriChat");
      expect(homeHtml).toContain("Cozy Lunch Poll");
      expect(homeHtml).toContain('id="topics-board-view"');
      expect(homeHtml).toContain('id="topics-detail-view"');
      expect(homeHtml).toContain("data-back-topics");
      expect(homeHtml).toContain("poll-vote-group");
      expect(homeHtml).toContain('<dialog id="trusted-dialog"');
      expect(homeHtml).toContain('id="btn-topics-load-real"');
      expect(homeHtml).toContain("📥 Load Real Topics Board");
      expect(homeHtml).toContain('id="btn-bench-faithful"');
      expect(homeHtml).toContain("Faithful Patterns + Real Topics Snapshot");
      expect(homeHtml).toContain('location.protocol === "https:"');

      const scriptBlocks = [
        ...homeHtml.matchAll(/<script>([\s\S]*?)<\/script>/g),
      ];
      expect(scriptBlocks.length).toBe(1);
      expect(() => new Function(scriptBlocks[0]![1]!)).not.toThrow();

      const explainerRes = await app.handleRequest(
        new Request("http://127.0.0.1:8788/explainer"),
      );
      expect(explainerRes.status).toBe(200);
      expect(explainerRes.headers.get("content-type")).toContain("text/html");
      const explainerHtml = await explainerRes.text();
      expect(explainerHtml).toContain("Compiled Relational Runtime");
      expect(explainerHtml).toContain("../src/stdlib/pattern-dsl.ts");
      expect(explainerHtml).toContain("PlanBundleRuntime");
      expect(explainerHtml).toContain("NeedsTuple");
      const explainerScripts = [
        ...explainerHtml.matchAll(/<script>([\s\S]*?)<\/script>/g),
      ];
      expect(explainerScripts.length).toBe(1);
      expect(() => new Function(explainerScripts[0]![1]!)).not.toThrow();
    });

    it("returns initial state across Alice, Bob, Charlie, and unprofiled Visitor plus memory telemetry", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const aliceRes = await reqJson(app, "/api/state?viewer=alice");
      expect(aliceRes.status).toBe(200);
      expect(str(aliceRes.body, "viewerKey")).toBe("alice");
      expect(asMap(aliceRes.body.viewerProfile).name).toBe("Alice Chen");

      const aliceChat = asMap(aliceRes.body.fabrichat);
      expect(asArray(aliceChat.allVisibleRooms).length).toBe(3);

      const aliceTopics = asMap(aliceRes.body.topics);
      expect(asArray(aliceTopics.topics).length).toBe(7);

      const memory = asMap(aliceRes.body.memory);
      expect(num(memory, "v8HeapUsedBytes")).toBeGreaterThan(0);
      expect(num(memory, "v8HeapTotalBytes")).toBeGreaterThan(0);
      expect(num(memory, "rssBytes")).toBeGreaterThan(0);
      expect(num(memory, "wasmBinaryBytes")).toBeGreaterThan(0);
      expect(num(memory, "wasmLinearMemoryBytes")).toBeGreaterThan(0);
      expect(num(memory, "wasmLinearMemoryGrowthBytes")).toBe(0);
      expect(num(memory, "sqliteDiskBytes")).toBeGreaterThan(0);

      // Bob sees TeamEng topics and rooms too.
      const bobRes = await reqJson(app, "/api/state?viewer=bob");
      expect(asArray(asMap(bobRes.body.topics).topics).length).toBe(7);
      expect(asArray(asMap(bobRes.body.fabrichat).allVisibleRooms).length).toBe(
        3,
      );

      // Charlie lacks TeamEng clearance: top/4 and #compiler-cfc-wg are hidden.
      const charlieRes = await reqJson(app, "/api/state?viewer=charlie");
      expect(asArray(asMap(charlieRes.body.topics).topics).length).toBe(6);
      const charlieRooms = asArray(
        asMap(charlieRes.body.fabrichat).allVisibleRooms,
      ).map((r) => str(asMap(r), "slug"));
      expect(charlieRooms).toEqual(["fabrichat-general"]);

      // Visitor starts with no #profile yet.
      const visitorRes = await reqJson(app, "/api/state?viewer=visitor");
      expect(visitorRes.body.viewerProfile).toBeNull();
      expect(bool(asMap(visitorRes.body.fabrichat), "canSend")).toBe(false);
    });

    it("pushes BigInt-safe state snapshots over attached WebSocket channels on open, subscribe, and poll vote", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const socket = new InMemoryDemoSocket();
      app.attachSocket(socket, { viewer: "bob" });
      expect(app.webSocketClientCount).toBe(1);

      socket.open();
      expect(app.webSocketClientCount).toBe(1);
      expect(socket.messages.length).toBe(1);

      const connectedMsg = asMap(JSON.parse(socket.messages[0]!));
      expect(str(connectedMsg, "event")).toBe("connected");
      const connectedState = asMap(connectedMsg.state);
      expect(str(connectedState, "viewerKey")).toBe("bob");
      const firstChatMsg = asMap(
        asArray(
          asMap(asMap(connectedState.fabrichat).roomView).mainMessages,
        )[0],
      );
      expect(str(asMap(firstChatMsg.record), "sentAtNsec")).toMatch(
        /^[0-9]+n$/,
      );

      socket.receiveClientJson({
        type: "subscribe",
        viewer: "alice",
        topicId: "top/7",
      });
      expect(socket.messages.length).toBe(2);
      const subMsg = asMap(JSON.parse(socket.messages[1]!));
      expect(str(subMsg, "event")).toBe("subscribed");
      expect(str(asMap(subMsg.state), "viewerKey")).toBe("alice");
      expect(str(asMap(asMap(subMsg.state).topics), "selectedTopicId")).toBe(
        "top/7",
      );

      const [votePath, voteInit] = postJson("/api/poll/vote", {
        viewer: "bob",
        optionId: "opt-2",
        voteType: "green",
      });
      await reqJson(app, votePath, voteInit);
      expect(app.webSocketClientCount).toBe(1);
      expect(socket.messages.length).toBe(3);
      const voteBroadcast = asMap(JSON.parse(socket.messages[2]!));
      expect(str(voteBroadcast, "event")).toBe("poll-vote");

      socket.close();
      expect(app.webSocketClientCount).toBe(0);
    });
  });

  describe("Profiles & ShareInbox", () => {
    it("enforces profile requirement on LunchPoll join, creates and edits #profile, refuses non-owner spoof writes, and propagates live across all 3 apps", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      // Visitor fails LunchPoll join before creating a #profile.
      const [joinPath, joinInit] = postJson("/api/poll/join", {
        viewer: "visitor",
      });
      const failJoin = await reqJson(app, joinPath, joinInit);
      expect(failJoin.status).toBe(200);
      expect(bool(failJoin.body, "joined")).toBe(false);
      expect(str(failJoin.body, "joinMessage")).toBe(JOIN_NEEDS_PROFILE);

      // Visitor creates #profile, edits name/avatar/bio/links.
      const [createPath, createInit] = postJson("/api/profile/create", {
        viewer: "visitor",
        name: "Jordan Lee",
        avatar: "🦊",
        bio: "Distributed systems explorer",
      });
      const created = await reqJson(app, createPath, createInit);
      expect(created.status).toBe(200);
      expect(str(asMap(created.body.profile), "name")).toBe("Jordan Lee");

      const [editPath, editInit] = postJson("/api/profile/edit", {
        viewer: "visitor",
        name: "Jordan L.",
        avatar: "🦉",
        bio: "Updated bio",
      });
      const edited = await reqJson(app, editPath, editInit);
      expect(edited.status).toBe(200);
      expect(num(edited.body, "verifyLatencyUs")).toBeLessThan(1000);
      expect(str(asMap(edited.body.profile), "name")).toBe("Jordan L.");
      expect(str(asMap(edited.body.profile), "avatar")).toBe("🦉");

      const [linkPath, linkInit] = postJson("/api/profile/link/add", {
        viewer: "visitor",
        label: "Site",
        url: "https://jordan.example",
      });
      const linked = await reqJson(app, linkPath, linkInit);
      expect(linked.status).toBe(200);
      expect(
        asArray(
          asMap(asMap(linked.body.state).viewerProfile).externalLinks,
        ).length,
      ).toBe(1);

      // Non-owner spoof write is refused.
      const [spoofPath, spoofInit] = postJson("/api/profile/spoof", {
        viewer: "bob",
        targetDid: "alice",
        avatar: "🏴‍☠️",
      });
      const spoofRes = await reqJson(app, spoofPath, spoofInit);
      expect(spoofRes.status).toBe(200);
      expect(bool(spoofRes.body, "permitted")).toBe(false);
      expect(str(spoofRes.body, "reason")).toContain(
        "OwnerProtectedProfileWrite",
      );

      // Visitor now joins LunchPoll, sends a chat message, and submits a topic, then edits name to verify live propagation.
      const okJoin = await reqJson(app, joinPath, joinInit);
      expect(bool(okJoin.body, "joined")).toBe(true);

      const generalRoomId = str(
        asMap(
          asArray(
            asMap(okJoin.body.state).fabrichat
              ? asMap(asMap(okJoin.body.state).fabrichat).allVisibleRooms
              : [],
          )[0],
        ),
        "id",
      );
      const [sendPath, sendInit] = postJson("/api/chat/send", {
        viewer: "visitor",
        roomId: generalRoomId,
        body: "Hello from Jordan!",
      });
      await reqJson(app, sendPath, sendInit);

      const [topicPath, topicInit] = postJson("/api/topics/submit", {
        viewer: "visitor",
        title: "Jordan's Topic",
        body: "Testing live profile propagation",
      });
      const topicRes = await reqJson(app, topicPath, topicInit);
      const topicId = str(asMap(topicRes.body.topic), "id");

      // Rename visitor again -> propagates live to FabriChat, Topics, and LunchPoll.
      const [renamePath, renameInit] = postJson("/api/profile/edit", {
        viewer: "visitor",
        name: "Jordan Renamed",
      });
      const renamed = await reqJson(app, renamePath, renameInit);
      const st = asMap(renamed.body.state);

      const chatMsgs = asArray(
        asMap(asMap(st.fabrichat).roomView).mainMessages,
      );
      expect(
        chatMsgs.some((m) => str(asMap(m), "authorName") === "Jordan Renamed"),
      ).toBe(true);

      const pollParticipants = asArray(
        asMap(asMap(st.lunchPoll).board).participants,
      );
      expect(
        pollParticipants.some((p) =>
          str(asMap(p), "name") === "Jordan Renamed"
        ),
      ).toBe(true);

      const topicCheck = await reqJson(
        app,
        `/api/state?viewer=visitor&topicId=${topicId}`,
      );
      const selTopic = asMap(asMap(topicCheck.body.topics).selectedTopic);
      expect(str(asMap(selTopic.author), "name")).toBe("Jordan Renamed");
    });
  });

  describe("FabriChat", () => {
    it("supports messaging, reactions, quote-replies, threads with alsoToMain, edit, delete, owner obliterate, TrustedSurface invites, and 1:1 DMs", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const initAlice = await reqJson(app, "/api/state?viewer=alice");
      const aliceRooms = asArray(
        asMap(initAlice.body.fabrichat).allVisibleRooms,
      ).map((r) => asMap(r));
      const general = aliceRooms.find((r) =>
        str(r, "slug") === "fabrichat-general"
      )!;
      const cfcWg = aliceRooms.find((r) =>
        str(r, "slug") === "compiler-cfc-wg"
      )!;
      const generalId = str(general, "id");
      const cfcWgId = str(cfcWg, "id");

      // Charlie cannot read #compiler-cfc-wg before invite.
      const charlieDenied = await reqJson(
        app,
        `/api/state?viewer=charlie&roomId=${cfcWgId}`,
      );
      expect(str(asMap(asMap(charlieDenied.body.fabrichat).roomView), "status"))
        .toBe("refused");

      // Alice invites Charlie via <TrustedSurface> addMember -> ShareInbox offer -> Charlie accepts -> accesses room.
      const [addMemPath, addMemInit] = postJson("/api/chat/room/add-member", {
        viewer: "alice",
        roomId: cfcWgId,
        targetViewer: "charlie",
      });
      const added = await reqJson(app, addMemPath, addMemInit);
      expect(added.status).toBe(200);
      expect(num(added.body, "verifyLatencyUs")).toBeLessThan(1000);

      const charlieInboxState = await reqJson(app, "/api/state?viewer=charlie");
      const offers = asArray(charlieInboxState.body.viewerInbox);
      expect(offers.length).toBe(1);
      const offerId = str(asMap(offers[0]), "id");

      const [acceptPath, acceptInit] = postJson("/api/profile/inbox/accept", {
        viewer: "charlie",
        offerId,
      });
      const accepted = await reqJson(app, acceptPath, acceptInit);
      expect(accepted.status).toBe(200);
      expect(
        str(
          asMap(asMap(asMap(accepted.body.state).fabrichat).roomView),
          "status",
        ),
      ).toBe("ok");

      // Send, react, quote-reply, thread reply (alsoToMain), edit, delete, obliterate in general room.
      const [sendPath, sendInit] = postJson("/api/chat/send", {
        viewer: "bob",
        roomId: generalId,
        body: "First message for thread & reaction",
      });
      const sent1 = await reqJson(app, sendPath, sendInit);
      const msg1Id = str(asMap(sent1.body.message), "id");

      const [reactPath, reactInit] = postJson("/api/chat/react", {
        viewer: "alice",
        roomId: generalId,
        messageId: msg1Id,
        emoji: "👍",
      });
      const reactedOn = await reqJson(app, reactPath, reactInit);
      expect(bool(reactedOn.body, "active")).toBe(true);

      // Toggle same emoji off.
      const reactedOff = await reqJson(app, reactPath, reactInit);
      expect(bool(reactedOff.body, "active")).toBe(false);

      // Quote reply in main.
      const [quotePath, quoteInit] = postJson("/api/chat/send", {
        viewer: "alice",
        roomId: generalId,
        body: "Quoting Bob",
        replyToMessageId: msg1Id,
      });
      const quoted = await reqJson(app, quotePath, quoteInit);
      expect(quoted.status).toBe(200);

      // Thread reply with alsoToMain: true.
      const [threadPath, threadInit] = postJson("/api/chat/send", {
        viewer: "charlie",
        roomId: generalId,
        body: "Thread reply mirrored to main",
        threadRootId: msg1Id,
        alsoToMain: true,
      });
      const threadRes = await reqJson(app, threadPath, threadInit);
      const threadRoomView = asMap(
        asMap(asMap(threadRes.body.state).fabrichat).roomView,
      );
      const mainIds = asArray(threadRoomView.mainMessages).map((m) =>
        str(asMap(asMap(m).record), "id")
      );
      expect(mainIds).toContain(str(asMap(threadRes.body.message), "id"));

      // Edit message.
      const [editPath, editInit] = postJson("/api/chat/edit", {
        viewer: "bob",
        roomId: generalId,
        messageId: msg1Id,
        body: "Edited message body",
      });
      const edited = await reqJson(app, editPath, editInit);
      expect(str(asMap(edited.body.message), "body")).toBe(
        "Edited message body",
      );

      // Delete own message -> "This message was deleted."
      const [delPath, delInit] = postJson("/api/chat/delete", {
        viewer: "bob",
        roomId: generalId,
        messageId: msg1Id,
      });
      const deleted = await reqJson(app, delPath, delInit);
      const deletedView = asArray(
        asMap(asMap(asMap(deleted.body.state).fabrichat).roomView).allMessages,
      ).find((m) => str(asMap(asMap(m).record), "id") === msg1Id);
      expect(str(asMap(deletedView), "displayBody")).toBe(
        "This message was deleted.",
      );

      // Owner obliterate -> "This message was removed."
      const [oblitPath, oblitInit] = postJson("/api/chat/obliterate", {
        viewer: "alice",
        roomId: generalId,
        messageId: msg1Id,
      });
      const oblit = await reqJson(app, oblitPath, oblitInit);
      const oblitView = asArray(
        asMap(asMap(asMap(oblit.body.state).fabrichat).roomView).allMessages,
      ).find((m) => str(asMap(asMap(m).record), "id") === msg1Id);
      expect(str(asMap(oblitView), "displayBody")).toBe(
        "This message was removed.",
      );

      // 1:1 DM creation between Alice and Charlie.
      const [dmPath, dmInit] = postJson("/api/chat/room/dm", {
        viewer: "alice",
        counterpartViewer: "charlie",
      });
      const dmRes = await reqJson(app, dmPath, dmInit);
      expect(dmRes.status).toBe(200);
      expect(str(asMap(dmRes.body.room), "kind")).toBe("direct");

      // Create group room, retitle room, retitle thread, and archive room.
      const [crPath, crInit] = postJson("/api/chat/room/create", {
        viewer: "alice",
        title: "Design Review",
        joinable: true,
        memberViewers: ["bob"],
      });
      const crRes = await reqJson(app, crPath, crInit);
      const customRoomId = str(asMap(crRes.body.room), "id");

      const [retPath, retInit] = postJson("/api/chat/room/retitle", {
        viewer: "alice",
        roomId: customRoomId,
        title: "Design Review v2",
      });
      const retRes = await reqJson(app, retPath, retInit);
      expect(str(asMap(retRes.body.room), "title")).toBe("Design Review v2");

      const [archPath, archInit] = postJson("/api/chat/room/archive", {
        viewer: "alice",
        roomId: customRoomId,
        state: "archived",
      });
      const archRes = await reqJson(app, archPath, archInit);
      expect(
        asArray(asMap(asMap(archRes.body.state).fabrichat).rooms).some((r) =>
          str(asMap(r), "id") === customRoomId
        ),
      ).toBe(true);
    });

    it("exposes opaque of:fid1:... IDs and faithful direct-room vs group-room messageRights over HTTP", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const [dmPath, dmInit] = postJson("/api/chat/room/dm", {
        viewer: "alice",
        counterpartViewer: "charlie",
      });
      const dmRes = await reqJson(app, dmPath, dmInit);
      const dmId = str(asMap(dmRes.body.room), "id");
      expect(dmId).toMatch(/^of:fid1:/);

      const [aSendPath, aSendInit] = postJson("/api/chat/send", {
        viewer: "alice",
        roomId: dmId,
        body: "Alice DM message",
      });
      const aSent = await reqJson(app, aSendPath, aSendInit);
      const aliceMsgId = str(asMap(aSent.body.message), "id");
      expect(aliceMsgId).toMatch(/^of:fid1:/);

      const [cSendPath, cSendInit] = postJson("/api/chat/send", {
        viewer: "charlie",
        roomId: dmId,
        body: "Charlie DM message",
      });
      const cSent = await reqJson(app, cSendPath, cSendInit);
      const charlieMsgId = str(asMap(cSent.body.message), "id");
      expect(charlieMsgId).toMatch(/^of:fid1:/);

      const dmState = await reqJson(
        app,
        `/api/state?viewer=alice&roomId=${encodeURIComponent(dmId)}`,
      );
      const dmMessages = asArray(
        asMap(asMap(dmState.body.fabrichat).roomView).allMessages,
      ).map((m) => asMap(m));
      const aliceRow = dmMessages.find((m) =>
        str(asMap(m.record), "id") === aliceMsgId
      )!;
      const charlieRow = dmMessages.find((m) =>
        str(asMap(m.record), "id") === charlieMsgId
      )!;
      expect(asMap(aliceRow.messageRights)).toEqual({
        canEdit: true,
        canDelete: true,
        canObliterate: true,
      });
      expect(asMap(charlieRow.messageRights)).toEqual({
        canEdit: false,
        canDelete: false,
        canObliterate: false,
      });

      // Attempting cross-author obliterate in direct room returns HTTP 400 error.
      const [badOblitPath, badOblitInit] = postJson("/api/chat/obliterate", {
        viewer: "alice",
        roomId: dmId,
        messageId: charlieMsgId,
      });
      const badOblit = await reqJson(app, badOblitPath, badOblitInit);
      expect(badOblit.status).toBe(400);
      expect(str(badOblit.body, "error")).toBe(
        "Only its author can remove a message in this chat.",
      );
    });
  });

  describe("Topics", () => {
    it("allocates top/N sequences, extracts @top/N crossrefs via WASM, mutates links/comments, and enforces CFC §8.17 fail vs cleared on top/7", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      // CLI addTopic -> top/8, browser submitTopic -> top/9.
      const [addPath, addInit] = postJson("/api/topics/add", {
        viewer: "alice",
        title: "CLI Agent Topic",
        body: "Initial body",
        agentName: "copilot-agent",
      });
      const top8Res = await reqJson(app, addPath, addInit);
      expect(str(asMap(top8Res.body.topic), "id")).toBe("top/8");

      const [subPath, subInit] = postJson("/api/topics/submit", {
        viewer: "bob",
        title: "Browser Topic",
        body: "Initial note",
      });
      const top9Res = await reqJson(app, subPath, subInit);
      expect(str(asMap(top9Res.body.topic), "id")).toBe("top/9");

      // setBody extracts @top/7 crossref via WASM.
      const [bodyPath, bodyInit] = postJson("/api/topics/set-body", {
        viewer: "bob",
        topicId: "top/9",
        body: "Updated living doc referencing @top/7.",
      });
      const bodyRes = await reqJson(app, bodyPath, bodyInit);
      expect(asArray(asMap(bodyRes.body.topic).activeMentions)).toContain(
        "top/7",
      );

      // Link add & remove.
      const [lAddPath, lAddInit] = postJson("/api/topics/link/add", {
        viewer: "bob",
        topicId: "top/9",
        kind: "pr",
        url: "https://github.com/commonfabric/labs/pull/555",
        label: "PR #555",
      });
      const lAdded = await reqJson(app, lAddPath, lAddInit);
      const linkId = str(asMap(lAdded.body.link), "id");

      const [lRmPath, lRmInit] = postJson("/api/topics/link/remove", {
        viewer: "bob",
        topicId: "top/9",
        linkId,
      });
      const lRemoved = await reqJson(app, lRmPath, lRmInit);
      expect(str(asMap(lRemoved.body.link), "removedAt")).toBeDefined();

      // Comment add, edit, remove.
      const [cAddPath, cAddInit] = postJson("/api/topics/comment/add", {
        viewer: "charlie",
        topicId: "top/9",
        body: "First comment",
      });
      const cAdded = await reqJson(app, cAddPath, cAddInit);
      const commentId = str(asMap(cAdded.body.comment), "id");

      const [cEditPath, cEditInit] = postJson("/api/topics/comment/edit", {
        viewer: "charlie",
        topicId: "top/9",
        commentId,
        body: "Edited comment",
      });
      const cEdited = await reqJson(app, cEditPath, cEditInit);
      expect(str(asMap(cEdited.body.comment), "editedAt")).toBeDefined();

      const [cRmPath, cRmInit] = postJson("/api/topics/comment/remove", {
        viewer: "charlie",
        topicId: "top/9",
        commentId,
      });
      const cRemoved = await reqJson(app, cRmPath, cRmInit);
      expect(str(asMap(cRemoved.body.comment), "removedAt")).toBeDefined();

      // CFC §8.17 fail vs cleared on top/7.
      const failTop7 = await reqJson(
        app,
        "/api/state?viewer=charlie&topicId=top/7&s817Mode=fail",
      );
      const failComp = asMap(
        asMap(failTop7.body.topics).s817Comparison,
      );
      expect(str(asMap(failComp.alice), "status")).toBe("ok");
      expect(str(asMap(failComp.charlie), "status")).toBe("refused");
      expect(str(asMap(failComp.charlie), "reason")).toBe(
        "UNCLEARED_CONTRIBUTING_STRATUM",
      );

      const clearedTop7 = await reqJson(
        app,
        "/api/state?viewer=charlie&topicId=top/7&s817Mode=cleared",
      );
      const clearedComp = asMap(
        asMap(clearedTop7.body.topics).s817Comparison,
      );
      expect(str(asMap(clearedComp.charlie), "status")).toBe("ok");
      expect(num(asMap(clearedComp.charlie), "skippedCount"))
        .toBeGreaterThanOrEqual(1);
      expect(asArray(clearedComp.skipAuditLog).length).toBeGreaterThanOrEqual(
        1,
      );

      // Shared mode excludes Alice's userSeq private-note.
      const sharedTop7 = await reqJson(
        app,
        "/api/state?viewer=alice&topicId=top/7&s817Mode=shared",
      );
      const sharedComp = asMap(asMap(sharedTop7.body.topics).s817Comparison);
      expect(
        asArray(asMap(sharedComp.alice).items).some((it) =>
          str(asMap(it), "kind") === "private-note"
        ),
      ).toBe(false);

      // Rename, mention/unmention, survey, and bulk seed.
      const [stPath, stInit] = postJson("/api/topics/set-title", {
        viewer: "bob",
        topicId: "top/9",
        title: "Browser Topic Renamed",
      });
      const stRes = await reqJson(app, stPath, stInit);
      expect(str(asMap(stRes.body.topic), "title")).toBe(
        "Browser Topic Renamed",
      );

      const [mPath, mInit] = postJson("/api/topics/mention", {
        viewer: "bob",
        sourceTopicId: "top/9",
        targetTopicId: "top/2",
      });
      await reqJson(app, mPath, mInit);
      const [umPath, umInit] = postJson("/api/topics/unmention", {
        viewer: "bob",
        sourceTopicId: "top/9",
        targetTopicId: "top/2",
      });
      const umRes = await reqJson(app, umPath, umInit);
      expect(bool(umRes.body, "retracted")).toBe(true);

      const [seedPath, seedInit] = postJson("/api/topics/seed", { count: 250 });
      const seedRes = await reqJson(app, seedPath, seedInit);
      expect(num(seedRes.body, "added")).toBe(250);

      const surveyRes = await reqJson(
        app,
        "/api/topics/survey?viewer=alice&limit=217",
      );
      expect(num(surveyRes.body, "count")).toBe(217);
    });

    it("loads a Topics board snapshot via POST /api/topics/import-snapshot and continues sequence allocation past maxNumericId", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const [impPath, impInit] = postJson("/api/topics/import-snapshot", {
        viewer: "alice",
      });
      const impRes = await reqJson(app, impPath, impInit);
      expect(impRes.status).toBe(200);
      expect(bool(impRes.body, "ok")).toBe(true);

      const stats = asMap(impRes.body.stats);
      const importedTopics = num(stats, "importedTopics");
      const maxNumericId = num(stats, "maxNumericId");
      expect(importedTopics).toBeGreaterThanOrEqual(50);
      expect(maxNumericId).toBeGreaterThanOrEqual(importedTopics);
      expect(num(stats, "importedComments")).toBeGreaterThan(50);

      const topicsState = asMap(asMap(impRes.body.state).topics);
      expect(num(topicsState, "totalTopicCount")).toBe(importedTopics);
      expect(asArray(topicsState.topics).length).toBe(50);

      const expectedNextNum = String(maxNumericId + 1);
      const expectedNextId = `top/${expectedNextNum}`;
      const [subPath, subInit] = postJson("/api/topics/submit", {
        viewer: "alice",
        title: "Live topic after board snapshot import",
        body: "Cross-referencing @top/42.",
      });
      const subRes = await reqJson(app, subPath, subInit);
      expect(str(asMap(subRes.body.topic), "id")).toBe(expectedNextId);
      const entityId = str(asMap(subRes.body.topic), "entityId");
      expect(entityId).toMatch(/^of:fid1:/);
      expect(str(asMap(subRes.body.topic), "shortName")).toBe(expectedNextNum);

      const byEntityRes = await reqJson(
        app,
        `/api/state?viewer=alice&topicId=${encodeURIComponent(entityId)}`,
      );
      expect(
        str(asMap(asMap(byEntityRes.body.topics).selectedTopic), "id"),
      ).toBe(expectedNextId);
    });
  });

  describe("Cozy Lunch Poll", () => {
    it("supports 3-color keyed voting with rowsVisited === 1, toggle clear, winner rule, host takeover, option/visit logging, timezone rollover, and 100-vote burst", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      // Initial winner: opt-1 (Mensho Tokyo Ramen: 0 reds, 2 greens).
      const initRes = await reqJson(app, "/api/state?viewer=alice&tz=UTC");
      const initBoard = asMap(asMap(initRes.body.lunchPoll).board);
      expect(str(asMap(asMap(initBoard.winner).option), "title")).toBe(
        "Mensho Tokyo Ramen",
      );

      // Keyed 3-color cast -> recast (rowsVisited === 1) -> same-color toggle clear.
      const [votePath, voteInit] = postJson("/api/poll/vote", {
        viewer: "charlie",
        optionId: "opt-2",
        voteType: "green",
      });
      const cast1 = await reqJson(app, votePath, voteInit);
      expect(str(cast1.body, "action")).toBe("cast");

      const [recastPath, recastInit] = postJson("/api/poll/vote", {
        viewer: "charlie",
        optionId: "opt-2",
        voteType: "yellow",
      });
      const cast2 = await reqJson(app, recastPath, recastInit);
      expect(str(cast2.body, "action")).toBe("recast");
      expect(num(asMap(cast2.body.counters), "rowsVisited")).toBe(1);

      const cleared = await reqJson(app, recastPath, recastInit);
      expect(str(cleared.body, "action")).toBe("cleared");
      expect(num(asMap(cleared.body.counters), "rowsVisited")).toBe(1);

      // Non-host Charlie attempting /api/poll/option/add is rejected by CFC IsAdmin floor.
      const [nonHostOptPath, nonHostOptInit] = postJson(
        "/api/poll/option/add",
        {
          viewer: "charlie",
          title: "Unauthorized Option",
        },
      );
      const nonHostOptRes = await reqJson(app, nonHostOptPath, nonHostOptInit);
      expect(nonHostOptRes.status).toBe(400);
      expect(str(nonHostOptRes.body, "error")).toContain(
        "CFC_INTEGRITY_FLOOR_UNMET",
      );

      // Bob claims host, adds option, logs visit -> updates Recently eaten + Lunch stats.
      const [claimPath, claimInit] = postJson("/api/poll/claim-host", {
        viewer: "bob",
      });
      const claimRes = await reqJson(app, claimPath, claimInit);
      expect(bool(asMap(asMap(claimRes.body.state).lunchPoll), "isAdmin")).toBe(
        true,
      );

      const [optPath, optInit] = postJson("/api/poll/option/add", {
        viewer: "bob",
        title: "Marufuku Ramen",
      });
      const optRes = await reqJson(app, optPath, optInit);
      const newOptId = str(asMap(optRes.body.option), "id");

      const [visitPath, visitInit] = postJson("/api/poll/log-visit", {
        viewer: "bob",
        optionId: newOptId,
        tz: "UTC",
      });
      const visitRes = await reqJson(app, visitPath, visitInit);
      const visitBoard = asMap(
        asMap(asMap(visitRes.body.state).lunchPoll).board,
      );
      expect(
        asArray(visitBoard.history).some((h) =>
          str(asMap(h), "title") === "Marufuku Ramen"
        ),
      ).toBe(true);
      expect(
        asArray(visitBoard.lunchStats).some((s) =>
          str(asMap(s), "title") === "Marufuku Ramen"
        ),
      ).toBe(true);

      // Timezone rollover: UTC is 2026-12-08, Asia/Tokyo is 2026-12-09 with 0 WAL writes.
      const tokyoRes = await reqJson(
        app,
        "/api/state?viewer=alice&tz=Asia/Tokyo",
      );
      const tokyoBoard = asMap(asMap(tokyoRes.body.lunchPoll).board);
      expect(str(tokyoBoard, "todayDate")).toBe("2026-12-09");
      expect(num(tokyoBoard, "walRecordsWritten")).toBe(0);

      // 10x10 = 100-vote keyed burst.
      const [burstPath, burstInit] = postJson("/api/poll/burst", {
        voters: 10,
        options: 10,
      });
      const burstRes = await reqJson(app, burstPath, burstInit);
      expect(num(burstRes.body, "waveCount")).toBe(100);
      expect(num(asMap(burstRes.body.counters), "walRecordsWritten")).toBe(100);
    });

    it("returns JoinNeedsProfile when an unprofiled visitor votes and auto-joins once a #profile exists", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const [votePath, voteInit] = postJson("/api/poll/vote", {
        viewer: "visitor",
        optionId: "opt-1",
        voteType: "green",
      });
      const needsProfile = await reqJson(app, votePath, voteInit);
      expect(needsProfile.status).toBe(200);
      expect(bool(needsProfile.body, "ok")).toBe(false);
      expect(str(needsProfile.body, "errorCode")).toBe("JoinNeedsProfile");
      expect(str(needsProfile.body, "message")).toBe(JOIN_NEEDS_PROFILE);

      const [createPath, createInit] = postJson("/api/profile/create", {
        viewer: "visitor",
        name: "Jordan Lee",
        avatar: "🦊",
        bio: "Lunch voter",
      });
      await reqJson(app, createPath, createInit);

      const autoJoinedVote = await reqJson(app, votePath, voteInit);
      expect(autoJoinedVote.status).toBe(200);
      expect(bool(autoJoinedVote.body, "ok")).toBe(true);
      expect(str(autoJoinedVote.body, "action")).toBe("cast");

      const pollAfter = asMap(asMap(autoJoinedVote.body.state).lunchPoll);
      expect(bool(pollAfter, "isJoined")).toBe(true);
      const participants = asArray(asMap(pollAfter.board).participants);
      expect(
        participants.some((p) => str(asMap(p), "name") === "Jordan Lee"),
      ).toBe(true);
    });
  });

  describe("Compiler, <TrustedSurface>, and Benchmarks", () => {
    it("compiles all 6 authentic Common Fabric pattern presets with zero errors and WASM verification", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const presets = [
        { name: "ProfileHome", source: PROFILE_HOME_PATTERN_SOURCE },
        { name: "Topics", source: TOPICS_PATTERN_SOURCE },
        { name: "TopicDetail", source: TOPIC_DETAIL_PATTERN_SOURCE },
        { name: "LunchPoll", source: LUNCH_POLL_PATTERN_SOURCE },
        { name: "FabriChatManager", source: FABRICHAT_MANAGER_PATTERN_SOURCE },
        { name: "FabriChatRoom", source: FABRICHAT_ROOM_PATTERN_SOURCE },
      ];

      for (const preset of presets) {
        const [path, init] = postJson("/api/compile", {
          patternName: preset.name,
          sourceText: preset.source,
        });
        const res = await reqJson(app, path, init);
        expect(res.status).toBe(200);
        const bundle = asMap(res.body.bundle);
        const errors = asArray(bundle.diagnostics).filter((d) =>
          str(asMap(d), "severity") === "error"
        );
        expect(errors).toEqual([]);
        const verifications = asArray(res.body.verifications);
        expect(verifications.length).toBeGreaterThanOrEqual(1);
        for (const v of verifications) {
          expect(bool(asMap(v), "ok")).toBe(true);
        }
      }
    });

    it("verifies <TrustedSurface> witness cone after +500 unrelated commits, blocks replay, and rejects slot tampers", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const [prepPath, prepInit] = postJson("/api/trusted-prepare", {});
      const prep = await reqJson(app, prepPath, prepInit);
      const renderSeq = num(prep.body, "renderSeq");
      const disclosureDigest = str(prep.body, "disclosureDigest");
      const gestureNonce = str(prep.body, "gestureNonce");

      const [noisePath, noiseInit] = postJson("/api/trusted-noise", {
        count: 500,
      });
      const noise = await reqJson(app, noisePath, noiseInit);
      expect(num(noise.body, "headSeq")).toBeGreaterThanOrEqual(
        renderSeq + 500,
      );

      const [verifyPath, verifyInit] = postJson("/api/trusted-verify", {
        renderSeq,
        disclosureDigest,
        gestureNonce,
        userNote: "Approved after 500 unrelated commits",
      });
      const verified = await reqJson(app, verifyPath, verifyInit);
      expect(bool(verified.body, "ok")).toBe(true);
      expect(num(verified.body, "verifyUs")).toBeLessThan(1000);

      // Replay blocked.
      const replay = await reqJson(app, verifyPath, verifyInit);
      expect(bool(replay.body, "ok")).toBe(false);
      expect(str(replay.body, "errorCode")).toBe(
        "DuplicateGestureConsumptionError",
      );

      // Slot tamper rejected.
      const prep2 = await reqJson(app, prepPath, prepInit);
      const [tamperPath, tamperInit] = postJson("/api/trusted-tamper", {});
      await reqJson(app, tamperPath, tamperInit);

      const [verify2Path, verify2Init] = postJson("/api/trusted-verify", {
        renderSeq: num(prep2.body, "renderSeq"),
        disclosureDigest: str(prep2.body, "disclosureDigest"),
        gestureNonce: str(prep2.body, "gestureNonce"),
        userNote: "",
      });
      const tampered = await reqJson(app, verify2Path, verify2Init);
      expect(bool(tampered.body, "ok")).toBe(false);
      expect(str(tampered.body, "errorCode")).toBe(
        "StaleDisclosureConflictError",
      );
    });

    it("executes live cold-load, federation, and heap profile benchmarks", async () => {
      const app = await createDemoApp();
      openApps.push(app);

      const [coldPath, coldInit] = postJson("/api/bench-cold-load", {});
      const coldRes = await reqJson(app, coldPath, coldInit);
      expect(bool(coldRes.body, "ok")).toBe(true);
      expect(
        asArray(asMap(coldRes.body.report).modeComparisons).length,
      ).toBeGreaterThan(0);

      const [fedPath, fedInit] = postJson("/api/bench-federation", {});
      const fedRes = await reqJson(app, fedPath, fedInit);
      expect(bool(fedRes.body, "ok")).toBe(true);
      expect(
        num(
          asMap(asMap(fedRes.body.report).weaverFanOut),
          "warmSpeedupOverV2",
        ),
      ).toBeGreaterThan(1);

      const [heapPath, heapInit] = postJson("/api/bench-heap", {});
      const heapRes = await reqJson(app, heapPath, heapInit);
      expect(bool(heapRes.body, "ok")).toBe(true);
      expect(
        num(
          asMap(asMap(heapRes.body.report).wasmEngine),
          "wasmLinearMemoryGrowthBytes",
        ),
      ).toBe(0);

      const [faithfulPath, faithfulInit] = postJson(
        "/api/bench-faithful-patterns",
        {},
      );
      const faithfulRes = await reqJson(app, faithfulPath, faithfulInit);
      expect(bool(faithfulRes.body, "ok")).toBe(true);
      const faithfulReport = asMap(faithfulRes.body.report);
      expect(
        num(asMap(asMap(faithfulReport.topics).dataset), "topicCount"),
      ).toBeGreaterThanOrEqual(50);
      expect(
        num(
          asMap(asMap(faithfulReport.fabriChatAndProfile).fabriChat),
          "totalCountAt10k",
        ),
      ).toBe(10_000);
    });
  });
});

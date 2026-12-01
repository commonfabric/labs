import { expect } from "@std/expect";
import { spy, stub } from "@std/testing/mock";

import { ChangeSet } from "@codemirror/state";

import { aclDocId } from "../acl.ts";
import {
  encodeMemoryBoundary,
  getMemoryProtocolFlags,
  type HelloOkMessage,
  MEMORY_PROTOCOL,
  resetServerExecutionConfig,
  type ResponseMessage,
  type ServerMessage,
  type SessionOpenResult,
  setServerExecutionConfig,
  toValuePath,
  type ViewInterest,
  type WatchSetResult,
  type WatchSpec,
} from "../v2.ts";
import { createBranch } from "../v2/engine.ts";
import {
  CODEMIRROR_CHANGESET_CODEC,
  operationBaselineHash,
} from "../v2/operation-codec.ts";
import { Server } from "../v2/server.ts";
import { parseViewQuery } from "../v2/view-interest.ts";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

const space = "did:key:z6Mk-view-space";
const principal = "did:key:z6Mk-view-reader";
const query = (id: string) => ({
  roots: [{ id, selector: { path: [], schema: false as const } }],
});
const watch = (id: string): WatchSpec => ({
  id,
  kind: "graph",
  query: query(id),
});
const view = (revision = 0): ViewInterest => ({
  id: "screen",
  revision,
  query: query("of:render"),
  mode: "speculate",
  componentContractVersion: "1",
});

function response<T>(messages: ServerMessage[], requestId: string): T {
  const message = messages.find((candidate) =>
    candidate.type === "response" && candidate.requestId === requestId
  ) as ResponseMessage<T> | undefined;
  if (message?.ok === undefined) {
    throw new Error(`Request failed: ${message?.error?.message}`);
  }
  return message.ok;
}

describe("view interests", () => {
  let server: Server;
  let connection: ReturnType<Server["connect"]>;
  let messages: ServerMessage[];
  let sessionId: string;
  let requests: number;

  async function set(watches: WatchSpec[], views?: ViewInterest[]) {
    const requestId = `watch-${requests++}`;
    await connection.receive(encodeMemoryBoundary({
      type: "session.watch.set",
      requestId,
      space,
      sessionId,
      watches,
      ...(views === undefined ? {} : { views }),
    }));
    return response<WatchSetResult>(messages, requestId).sync;
  }

  /** Reopens the session over a fresh connection; `descriptor` adds to the
   * resume's session descriptor, such as the serving binding. */
  async function resume(descriptor: { actingAs?: "space-owner" } = {}) {
    const initial = response<SessionOpenResult>(messages, "open");
    connection.close();
    connection = server.connect((message) => messages.push(message));
    const offset = messages.length;
    await connection.receive(encodeMemoryBoundary({
      type: "hello",
      protocol: MEMORY_PROTOCOL,
      flags: getMemoryProtocolFlags(),
    }));
    const hello = messages[offset] as HelloOkMessage;
    await connection.receive(encodeMemoryBoundary({
      type: "session.open",
      requestId: "resume-evaluation",
      space,
      session: {
        sessionId: initial.sessionId,
        sessionToken: initial.sessionToken,
        ...descriptor,
      },
      invocation: {
        iss: principal,
        aud: hello.sessionOpen!.audience,
        challenge: hello.sessionOpen!.challenge.value,
      },
    }));
    expect(response<SessionOpenResult>(messages, "resume-evaluation").resumed)
      .toBe(true);
  }

  beforeEach(async () => {
    requests = 0;
    messages = [];
    server = new Server({
      store: new URL("memory://view-interests"),
      subscriptionRefreshDelayMs: "manual",
      authorizeSessionOpen: (message) =>
        typeof message.invocation?.iss === "string"
          ? message.invocation.iss
          : undefined,
      sessionOpenAuth: { audience: "did:key:z6Mk-view-audience" },
    });
    connection = server.connect((message) => messages.push(message));
    await connection.receive(encodeMemoryBoundary({
      type: "hello",
      protocol: MEMORY_PROTOCOL,
      flags: getMemoryProtocolFlags(),
    }));
    const hello = messages[0] as HelloOkMessage;
    await connection.receive(encodeMemoryBoundary({
      type: "session.open",
      requestId: "open",
      space,
      session: {},
      invocation: {
        iss: principal,
        aud: hello.sessionOpen!.audience,
        challenge: hello.sessionOpen!.challenge.value,
      },
    }));
    sessionId = response<SessionOpenResult>(messages, "open").sessionId;
    const result = await server.transact({
      type: "transact",
      requestId: "seed",
      space,
      sessionId,
      commit: {
        localSeq: 1,
        reads: { confirmed: [], pending: [] },
        operations: ["of:ordinary", "of:render", "of:support"].map((id) => ({
          op: "set",
          id,
          value: { value: { label: id } },
        })),
      },
    });
    expect(result.error).toBeUndefined();
    setServerExecutionConfig(true);
  });

  afterEach(async () => {
    await server.close();
    resetServerExecutionConfig();
  });

  it("excludes the serving principal's serving session from visible client demand, and keeps its client session", async () => {
    await set([], [view()]);
    expect(server.viewInterestsForSpace(space, { excludePrincipal: principal }))
      .toHaveLength(1);

    await resume({ actingAs: "space-owner" });
    expect(server.viewInterestsForSpace(space, { excludePrincipal: principal }))
      .toEqual([]);
    expect(server.viewInterestsForSpace(space, { excludePrincipal: "another" }))
      .toHaveLength(1);
  });

  it("reports a views change for a watch set that carries views, and none for one that does not", async () => {
    const changes: Array<{ space: string; sessionId: string }> = [];
    server.setServerExecutionObserver({
      viewsChanged: (changedSpace, changedSession) => {
        changes.push({ space: changedSpace, sessionId: changedSession });
      },
    });

    await set([watch("of:ordinary")]);
    expect(changes).toEqual([]);
    await set([watch("of:ordinary")], [view()]);
    expect(changes).toEqual([{ space, sessionId }]);
    await set([watch("of:support")]);
    expect(changes).toHaveLength(1);
    await set([], []);
    expect(changes).toHaveLength(2);
  });

  it("refuses view interests when server execution is disabled", async () => {
    setServerExecutionConfig(false);
    const result = await server.watchSet({
      type: "session.watch.set",
      requestId: "disabled",
      space,
      sessionId,
      watches: [],
      views: [view()],
    });
    expect(result.error?.name).toBe("ProtocolError");
    expect(server.viewInterestsForSpace(space)).toEqual([]);
  });

  it("requires a newer revision to change an existing view", async () => {
    await set([], [view(1)]);
    for (const revision of [1, 0]) {
      const result = await server.watchSet({
        type: "session.watch.set",
        requestId: "stale-view",
        space,
        sessionId,
        watches: [],
        views: [{ ...view(revision), query: query("of:support") }],
      });
      expect(result.error?.name).toBe("ProtocolError");
      expect(server.viewInterestsForSpace(space)[0].view).toEqual(view(1));
    }
    const sync = await set([], [{ ...view(2), query: query("of:support") }]);
    expect(sync.removes.map((entry) => entry.id)).toEqual(["of:render"]);
    expect(sync.upserts.map((entry) => entry.id)).toEqual(["of:support"]);
  });

  it("refuses replacement through watch addition while a view is mounted", async () => {
    await set([watch("of:ordinary")], [view()]);
    const result = await server.watchAdd({
      type: "session.watch.add",
      requestId: "replace-watch",
      space,
      sessionId,
      watches: [{
        id: "of:ordinary",
        kind: "graph",
        query: query("of:support"),
      }],
    });
    expect(result.error?.name).toBe("ProtocolError");
    expect(
      server.demandedInstancesForSpace(space).map((entry) => entry.id)
        .toSorted(),
    )
      .toEqual(["of:ordinary", "of:render"]);
    const sync = await set([watch("of:ordinary")]);
    expect(sync.upserts.map((entry) => entry.id).toSorted())
      .toEqual(["of:ordinary", "of:render"]);
  });

  it("refuses invalid planner generations without replacing valid delivery", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    expect(
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [query("of:support")],
      }),
    ).toBe(true);
    for (const generation of [-1, 1.5, Number.MAX_SAFE_INTEGER + 1]) {
      await expect(server.setViewSelection(space, handle, {
        generation,
        delivery: [],
      })).rejects.toThrow("Invalid view selection");
    }
    const sync = await set([]);
    expect(sync.viewPlans?.[0].generation).toBe(1);
    expect(sync.upserts.map((entry) => entry.id)).toContain("of:support");
  });

  it("rechecks read authority before accepting a planner selection", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.writeDocument(space, aclDocId(space), { [space]: "OWNER" });
    server.options.acl = { mode: "enforce" };
    expect(
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [query("of:support")],
      }),
    ).toBe(false);
    expect(server.viewInterestsForSpace(space)[0].selectionGeneration)
      .toBeUndefined();
  });

  it("preserves delivery when a serving session selects an unnamed foreign scoped root", async () => {
    // A session under the serving binding that does not serve the space on
    // this server (protocol.md §2's grant-scoped read).
    await resume({ actingAs: "space-owner" });
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    expect(
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [query("of:support")],
      }),
    ).toBe(true);

    expect(
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [{
          roots: [{
            id: "of:ordinary",
            scope: "user",
            selector: { path: [], schema: false },
          }],
        }],
      }),
    ).toBe(false);

    const sync = await set([]);
    expect(sync.viewPlans?.[0].generation).toBe(1);
    expect(sync.upserts.map((entry) => entry.id).toSorted()).toEqual([
      "of:render",
      "of:support",
    ]);
  });

  it("does not publish a selection evaluated across session replacement", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    const evaluate = server.evaluateWatchSet.bind(server);
    const sync = server.syncSessionForConnection.bind(server);
    const replacing = Promise.withResolvers<void>();
    let resuming: Promise<void> | undefined;
    using _sync = stub(server, "syncSessionForConnection", (...args) => {
      replacing.resolve();
      return sync(...args);
    });
    using _evaluation = stub(server, "evaluateWatchSet", async (...args) => {
      const result = await evaluate(...args);
      if (resuming === undefined) {
        resuming = resume();
        await replacing.promise;
      }
      return result;
    });
    expect(
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [query("of:support")],
      }),
    ).toBe(false);
    await resuming;
    expect(server.viewInterestsForSpace(space)[0].selectionGeneration)
      .toBeUndefined();
  });

  it("does not publish a watch replacement evaluated across session replacement", async () => {
    // A session's first view is evaluated whole, which is the evaluation a
    // resume can land in the middle of.
    await set([watch("of:ordinary")]);
    const evaluate = server.evaluateWatchSet.bind(server);
    const sync = server.syncSessionForConnection.bind(server);
    const replacing = Promise.withResolvers<void>();
    let resuming: Promise<void> | undefined;
    using _sync = stub(server, "syncSessionForConnection", (...args) => {
      replacing.resolve();
      return sync(...args);
    });
    using _evaluation = stub(server, "evaluateWatchSet", async (...args) => {
      const result = await evaluate(...args);
      if (resuming === undefined) {
        resuming = resume();
        await replacing.promise;
      }
      return result;
    });
    const result = await server.watchSet({
      type: "session.watch.set",
      requestId: "replaced-session",
      space,
      sessionId,
      watches: [],
      views: [{ ...view(1), query: query("of:support") }],
    });
    expect(result.error?.name).toBe("SessionError");
    await resuming;
    expect(server.viewInterestsForSpace(space)).toEqual([]);
  });

  it("evaluates render demand once when adding supporting delivery", async () => {
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [query("of:support")],
      });
      await set([]);
      const renderEvaluations = evaluations.calls.filter((call) =>
        call.args[1].some((watch) =>
          watch.kind === "graph" &&
          watch.query.roots.some((root) => root.id === "of:render")
        )
      );
      expect(renderEvaluations).toHaveLength(1);
    } finally {
      evaluations.restore();
    }
  });

  it("refreshes changed render and support documents without rebuilding the watch union", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    messages.length = 0;
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      for (const id of ["of:render", "of:support"]) {
        await server.writeDocument(space, id, { label: "updated" });
      }
      await server.flushSessions();
      const ids = messages.flatMap((message) =>
        message.type === "session/effect"
          ? message.effect.upserts.map((entry) => entry.id)
          : []
      );
      expect(ids.toSorted()).toEqual(["of:render", "of:support"]);
      expect(evaluations.calls).toHaveLength(0);
      expect(server.demandedInstancesForSpace(space).map((entry) => entry.id))
        .not.toContain("of:support");
    } finally {
      evaluations.restore();
    }
  });

  it("keeps delivering a document the support graph reaches after the rendered graph stops reaching it", async () => {
    // The render graph and the support graph of one view are two graphs
    // over one branch, and a refresh retires a document per graph.
    const linkSchema = {
      type: "object",
      properties: {
        primary: { type: "object", properties: { label: { type: "string" } } },
      },
    } as const;
    const linked = (id: string) => ({
      primary: { "/": { "link@1": { id, path: [], space } } },
    });
    const following = (id: string) => ({
      roots: [{ id, selector: { path: [], schema: linkSchema } }],
    });
    await server.writeDocument(space, "of:shared", { label: "shared" });
    await server.writeDocument(space, "of:render", linked("of:shared"));
    await server.writeDocument(space, "of:support", linked("of:shared"));
    await set([], [{ ...view(), query: following("of:render") }]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [following("of:support")],
    });
    await server.flushSessions();
    messages.length = 0;
    await server.writeDocument(space, "of:other", { label: "other" });
    await server.writeDocument(space, "of:render", linked("of:other"));
    await server.flushSessions();
    const effects = messages.flatMap((message) =>
      message.type === "session/effect" ? [message.effect] : []
    );
    expect(effects.flatMap((effect) => effect.upserts.map((entry) => entry.id)))
      .toContain("of:other");
    expect(effects.flatMap((effect) => effect.removes.map((entry) => entry.id)))
      .not.toContain("of:shared");
  });

  it("keeps delivering a document the rendered graph stops reaching in the pass that grows the support graph to it", async () => {
    // The support graph grows in the same refresh that retires the document
    // from the rendered graph, and what is retracted is judged against the
    // graphs as they grew.
    const linkSchema = {
      type: "object",
      properties: {
        primary: { type: "object", properties: { label: { type: "string" } } },
      },
    } as const;
    const linked = (id: string) => ({
      primary: { "/": { "link@1": { id, path: [], space } } },
    });
    const following = (id: string) => ({
      roots: [{ id, selector: { path: [], schema: linkSchema } }],
    });
    await server.writeDocument(space, "of:shared", { label: "shared" });
    await server.writeDocument(space, "of:render", linked("of:shared"));
    await set([], [{ ...view(), query: following("of:render") }]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    messages.length = 0;
    await server.writeDocument(space, "of:other", { label: "other" });
    await server.writeDocument(space, "of:render", linked("of:other"));
    await server.setViewSelection(space, handle, {
      generation: 2,
      delivery: [query("of:support"), query("of:shared")],
    });
    await server.flushSessions();
    const effects = messages.flatMap((message) =>
      message.type === "session/effect" ? [message.effect] : []
    );
    expect(effects.flatMap((effect) => effect.upserts.map((entry) => entry.id)))
      .toContain("of:other");
    expect(effects.flatMap((effect) => effect.removes.map((entry) => entry.id)))
      .not.toContain("of:shared");
    // The grown graph keeps the document current.
    messages.length = 0;
    await server.writeDocument(space, "of:shared", { label: "updated" });
    await server.flushSessions();
    expect(
      messages.flatMap((message) =>
        message.type === "session/effect"
          ? message.effect.upserts.map((entry) => entry.id)
          : []
      ),
    ).toEqual(["of:shared"]);
  });

  it("ignores unrelated commits without rebuilding queries or resending a manifest", async () => {
    await set([], [view()]);
    await server.flushSessions();
    messages.length = 0;
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      await server.writeDocument(space, "of:ordinary", { label: "updated" });
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(0);
      expect(messages.filter((message) => message.type === "session/effect"))
        .toHaveLength(0);
    } finally {
      evaluations.restore();
    }
  });

  it("updates visible link demand incrementally and retires unreachable misses", async () => {
    const changed = spy();
    server.setServerExecutionObserver({ demandChanged: changed });
    const linked = (id: string) => ({
      primary: { "/": { "link@1": { id, path: [], space } } },
    });
    await server.writeDocument(space, "of:render", linked("of:unborn"));
    await set([], [{
      ...view(),
      query: {
        roots: [{
          id: "of:render",
          selector: {
            path: [],
            schema: {
              type: "object",
              properties: {
                primary: {
                  type: "object",
                  properties: { label: { type: "string" } },
                },
              },
            },
          },
        }],
      },
    }]);
    await server.flushSessions();
    const demanded = () =>
      server.demandedInstancesForSpace(space).map((row) => row.id);
    expect(demanded()).toContain("of:unborn");
    const notifications = changed.calls.length;
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      await server.writeDocument(space, "of:render", linked("of:arriving"));
      await server.flushSessions();
      expect(demanded()).not.toContain("of:unborn");
      expect(demanded()).toContain("of:arriving");
      expect(changed.calls.slice(notifications).map((call) => call.args))
        .toEqual([[space, "push-growth", principal, sessionId, undefined]]);
      messages.length = 0;
      await server.writeDocument(space, "of:unborn", { label: "orphan" });
      await server.flushSessions();
      expect(messages.filter((message) => message.type === "session/effect"))
        .toHaveLength(0);
      await server.writeDocument(space, "of:arriving", { label: "visible" });
      await server.flushSessions();
      expect(
        messages.flatMap((message) =>
          message.type === "session/effect"
            ? message.effect.upserts.map((entry) => entry.id)
            : []
        ),
      ).toContain("of:arriving");
      await server.writeDocument(space, "of:render", linked("of:next-missing"));
      await server.flushSessions();
      expect(demanded()).toContain("of:next-missing");
      expect(evaluations.calls).toHaveLength(0);
    } finally {
      evaluations.restore();
    }
  });

  it("retains detached views and marks them attached when the session resumes", async () => {
    await set([], [view()]);
    const initial = response<SessionOpenResult>(messages, "open");
    const [interest] = server.viewInterestsForSpace(space);
    expect(interest).toMatchObject({ attached: true });
    connection.close();
    expect(server.viewInterestsForSpace(space)).toEqual([
      { ...interest, attached: false },
    ]);
    connection = server.connect((message) => messages.push(message));
    const offset = messages.length;
    await connection.receive(encodeMemoryBoundary({
      type: "hello",
      protocol: MEMORY_PROTOCOL,
      flags: getMemoryProtocolFlags(),
    }));
    const hello = messages[offset] as HelloOkMessage;
    await connection.receive(encodeMemoryBoundary({
      type: "session.open",
      requestId: "resume",
      space,
      session: {
        sessionId: initial.sessionId,
        sessionToken: initial.sessionToken,
      },
      invocation: {
        iss: principal,
        aud: hello.sessionOpen!.audience,
        challenge: hello.sessionOpen!.challenge.value,
      },
    }));
    expect(response<SessionOpenResult>(messages, "resume").resumed).toBe(true);
    expect(server.viewInterestsForSpace(space)).toEqual([interest]);
  });

  it("keeps ordinary watch ownership independent of visible roots", async () => {
    const first = await set([watch("of:ordinary")], [view()]);
    expect(first.upserts.map((entry) => entry.id).toSorted()).toEqual([
      "of:ordinary",
      "of:render",
    ]);
    const ordinaryRemoved = await set([]);
    expect(ordinaryRemoved.upserts.map((entry) => entry.id)).toEqual([
      "of:render",
    ]);
    expect(server.viewInterestsForSpace(space)).toHaveLength(1);
    const viewRemoved = await set([watch("of:ordinary")], []);
    expect(viewRemoved.removes.map((entry) => entry.id)).toEqual(["of:render"]);
    expect(viewRemoved.upserts.map((entry) => entry.id)).toEqual([
      "of:ordinary",
    ]);
    expect(server.viewInterestsForSpace(space)).toHaveLength(0);
  });

  it("delivers selected support without adding execution demand", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    expect(
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [query("of:support")],
      }),
    ).toBe(true);
    const selected = await set([]);
    expect(selected.upserts.map((entry) => entry.id).toSorted()).toEqual([
      "of:render",
      "of:support",
    ]);
    expect(server.demandedInstancesForSpace(space).map((row) => row.id))
      .toEqual(["of:render"]);
    expect(
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [],
      }),
    ).toBe(true);
    const shrunk = await set([]);
    expect(shrunk.removes.map((entry) => entry.id)).toEqual(["of:support"]);
  });

  it("adds an ordinary watch without resending unchanged view documents", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    expect(
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [query("of:support")],
      }),
    ).toBe(true);
    await set([]);
    await server.flushSessions();
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      const added = await server.watchAdd({
        type: "session.watch.add",
        requestId: "add-ordinary",
        space,
        sessionId,
        watches: [watch("of:ordinary")],
      });
      expect(added.error).toBeUndefined();
      expect(added.ok?.sync.upserts.map((entry) => entry.id)).toEqual([
        "of:ordinary",
      ]);
      expect(added.ok?.sync.viewPlans?.[0].generation).toBe(1);
      const unchanged = await server.watchAdd({
        type: "session.watch.add",
        requestId: "add-existing",
        space,
        sessionId,
        watches: [watch("of:ordinary")],
      });
      expect(unchanged.error).toBeUndefined();
      expect(unchanged.ok?.sync.upserts).toEqual([]);
      expect(
        server.demandedInstancesForSpace(space).map((row) => row.id).toSorted(),
      )
        .toEqual(["of:ordinary", "of:render"]);
      expect(evaluations.calls).toHaveLength(0);
    } finally {
      evaluations.restore();
    }
  });

  it("delivers the support growth a selection owed in the answer to an ordinary watch added before the pass", async () => {
    await server.writeDocument(space, "of:extra", { label: "extra" });
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    await server.setViewSelection(space, handle, {
      generation: 2,
      delivery: [query("of:support"), query("of:ordinary")],
    });
    const added = await server.watchAdd({
      type: "session.watch.add",
      requestId: "add-before-growth",
      space,
      sessionId,
      watches: [watch("of:extra")],
    });
    expect(added.error).toBeUndefined();
    // The answer carries the plans of the grown selection, and with them
    // the document the growth adds.
    expect(added.ok?.sync.viewPlans?.[0].generation).toBe(2);
    expect(added.ok?.sync.upserts.map((entry) => entry.id).toSorted())
      .toEqual(["of:extra", "of:ordinary"]);
    messages.length = 0;
    await server.flushSessions();
    expect(
      messages.flatMap((message) =>
        message.type === "session/effect"
          ? message.effect.upserts.map((entry) => entry.id)
          : []
      ),
    ).toEqual([]);
    // The grown graph tracks the added document from here on.
    await server.writeDocument(space, "of:ordinary", { label: "updated" });
    await server.flushSessions();
    expect(
      messages.flatMap((message) =>
        message.type === "session/effect"
          ? message.effect.upserts.map((entry) => entry.id)
          : []
      ),
    ).toEqual(["of:ordinary"]);
  });

  it("answers an ordinary watch added before the pass with the documents a selected link was retargeted to", async () => {
    const linked = (id: string) => ({
      primary: { "/": { "link@1": { id, path: [], space } } },
    });
    const following = {
      roots: [{
        id: "of:support",
        selector: {
          path: [],
          schema: {
            type: "object" as const,
            properties: {
              primary: {
                type: "object" as const,
                properties: { label: { type: "string" as const } },
              },
            },
          },
        },
      }],
    };
    for (const id of ["of:before", "of:after", "of:extra"]) {
      await server.writeDocument(space, id, { label: id });
    }
    await server.writeDocument(space, "of:support", linked("of:before"));
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [following],
    });
    await server.flushSessions();
    await server.setViewSelection(space, handle, {
      generation: 2,
      delivery: [following, query("of:ordinary")],
    });
    await server.writeDocument(space, "of:support", linked("of:after"));
    const added = await server.watchAdd({
      type: "session.watch.add",
      requestId: "add-after-retarget",
      space,
      sessionId,
      watches: [watch("of:extra")],
    });
    expect(added.error).toBeUndefined();
    expect(added.ok?.sync.viewPlans?.[0].generation).toBe(2);
    expect(added.ok?.sync.upserts.map((entry) => entry.id).toSorted())
      .toEqual(["of:after", "of:extra", "of:ordinary", "of:support"]);
    expect(added.ok?.sync.removes.map((entry) => entry.id)).toEqual([
      "of:before",
    ]);
    messages.length = 0;
    await server.flushSessions();
    expect(
      messages.flatMap((message) =>
        message.type === "session/effect"
          ? [...message.effect.upserts, ...message.effect.removes]
          : []
      ),
    ).toEqual([]);
  });

  it("adds a watch on another branch while retaining the active view", async () => {
    const engine = await server.engineForSpace(space);
    createBranch(engine, "feature");
    await server.writeDocument(space, "of:ordinary", {
      value: { label: "updated on main" },
    });
    await set([], [view()]);
    const [session] = server.accessForTestingOnly.sessionsForSpace(space);
    const viewGraphs = new Map(session.graphs);
    expect(viewGraphs.size).toBeGreaterThan(0);

    const added = await server.watchAdd({
      type: "session.watch.add",
      requestId: "add-feature",
      space,
      sessionId,
      watches: [{
        id: "feature-owner",
        kind: "graph",
        query: { ...query("of:ordinary"), branch: "feature" },
      }],
    });
    expect(added.error).toBeUndefined();
    expect(added.ok?.sync.upserts).toHaveLength(1);
    expect(added.ok?.sync.upserts[0]).toMatchObject({
      id: "of:ordinary",
      branch: "feature",
      doc: { value: { label: "of:ordinary" } },
    });
    for (const [key, graph] of viewGraphs) {
      expect(session.graphs.get(key)).toBe(graph);
    }
    expect(session.graphs.size).toBe(viewGraphs.size + 1);
    expect(server.viewInterestsForSpace(space)[0].view).toEqual(view());

    const removed = await set([]);
    expect(removed.removes).toEqual([{
      id: "of:ordinary",
      branch: "feature",
      scope: "space",
    }]);
    expect(removed.upserts.map((entry) => entry.id)).toEqual(["of:render"]);
    expect(session.graphs.size).toBe(viewGraphs.size);
  });

  it("does not install staged view watch additions when a later query fails", async () => {
    await set([], [view()]);
    const failed = await server.watchAdd({
      type: "session.watch.add",
      requestId: "bad-add",
      space,
      sessionId,
      watches: [watch("of:ordinary"), {
        id: "invalid-schema",
        kind: "graph",
        query: {
          branch: "other",
          roots: [{
            id: "of:broken",
            selector: {
              path: [],
              schema: {
                $ref:
                  "cid:bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku",
              },
            },
          }],
        },
      }],
    });
    expect(failed.error).toBeDefined();
    expect(server.demandedInstancesForSpace(space).map((row) => row.id)).not
      .toContain("of:ordinary");
    const added = await server.watchAdd({
      type: "session.watch.add",
      requestId: "good-add",
      space,
      sessionId,
      watches: [watch("of:ordinary")],
    });
    expect(added.error).toBeUndefined();
    expect(added.ok?.sync.upserts.map((entry) => entry.id)).toEqual([
      "of:ordinary",
    ]);
  });

  it("rejects results from replaced and removed views even when an id is reused", async () => {
    await set([], [view()]);
    const [first] = server.viewInterestsForSpace(space);
    await set([], [view(1)]);
    expect(
      await server.setViewSelection(space, first.handle, {
        generation: 1,
        delivery: [query("of:support")],
      }),
    ).toBe(false);
    const [second] = server.viewInterestsForSpace(space);
    await set([], []);
    await set([], [view(1)]);
    expect(
      await server.setViewSelection(space, second.handle, {
        generation: 2,
        delivery: [query("of:support")],
      }),
    ).toBe(false);
  });

  it("rejects an older selection and accepts an identical replay", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    const selection = { generation: 2, delivery: [query("of:support")] };
    expect(await server.setViewSelection(space, handle, selection)).toBe(true);
    expect(await server.setViewSelection(space, handle, selection)).toBe(true);
    expect(
      await server.setViewSelection(space, handle, {
        ...selection,
        generation: 1,
      }),
    ).toBe(false);
    expect(
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [],
      }),
    ).toBe(false);
  });

  it("emits plan changes when the delivered documents stay identical", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
      eligibleActions: ["first"],
    });
    await server.flushSessions();
    messages.length = 0;
    await server.setViewSelection(space, handle, {
      generation: 2,
      delivery: [query("of:support")],
      eligibleActions: ["second"],
    });
    await server.flushSessions();
    const effects = messages.filter((message) =>
      message.type === "session/effect"
    );
    expect(effects).toHaveLength(1);
    const effect = effects[0];
    if (effect.type !== "session/effect") {
      throw new Error("Expected session effect");
    }
    expect(effect.effect.upserts).toEqual([]);
    expect(effect.effect.viewPlans?.[0].generation).toBe(2);
    expect(effect.effect.viewPlans?.[0].eligibleActions).toEqual(["second"]);
  });

  it("delivers a changed plan over an unchanged delivery without re-evaluating the watch set", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
      eligibleActions: ["first"],
    });
    await server.flushSessions();
    messages.length = 0;
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [query("of:support")],
        eligibleActions: ["second"],
      });
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(0);
    } finally {
      evaluations.restore();
    }
    const effects = messages.filter((message) =>
      message.type === "session/effect"
    );
    expect(effects).toHaveLength(1);
    const effect = effects[0];
    if (effect.type !== "session/effect") {
      throw new Error("Expected session effect");
    }
    expect(effect.effect.upserts).toEqual([]);
    expect(effect.effect.viewPlans?.[0].generation).toBe(2);
    expect(effect.effect.viewPlans?.[0].eligibleActions).toEqual(["second"]);
    // A later frame carries the plans only when a selection changed them: a
    // write to a delivered document reaches the session without them.
    messages.length = 0;
    await server.writeDocument(space, "of:support", { label: "updated" });
    await server.flushSessions();
    const later = messages.filter((message) =>
      message.type === "session/effect"
    );
    expect(later).toHaveLength(1);
    const next = later[0];
    if (next.type !== "session/effect") {
      throw new Error("Expected session effect");
    }
    expect(next.effect.upserts.map((entry) => entry.id)).toEqual([
      "of:support",
    ]);
    expect(next.effect.viewPlans).toBeUndefined();
  });

  it("extends a view's support graph for a delivery that only grew, without re-evaluating its demand", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    messages.length = 0;
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [query("of:support"), query("of:ordinary")],
      });
      // The one evaluation resolves the new delivery's closure before it is
      // accepted; the pass that delivers it extends the support graph and
      // evaluates nothing again.
      expect(evaluations.calls).toHaveLength(1);
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(1);
    } finally {
      evaluations.restore();
    }
    const effects = messages.filter((message) =>
      message.type === "session/effect"
    );
    expect(effects).toHaveLength(1);
    const effect = effects[0];
    if (effect.type !== "session/effect") {
      throw new Error("Expected session effect");
    }
    expect(effect.effect.upserts.map((entry) => entry.id)).toEqual([
      "of:ordinary",
    ]);
    expect(effect.effect.viewPlans?.[0].generation).toBe(2);
    // The grown graph tracks the added document from here on.
    messages.length = 0;
    await server.writeDocument(space, "of:ordinary", { label: "updated" });
    await server.flushSessions();
    const ids = messages.flatMap((message) =>
      message.type === "session/effect"
        ? message.effect.upserts.map((entry) => entry.id)
        : []
    );
    expect(ids).toEqual(["of:ordinary"]);
  });

  it("takes a delivery that only reorders its roots as the same delivery", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support"), query("of:ordinary")],
    });
    await server.flushSessions();
    messages.length = 0;
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [query("of:ordinary"), query("of:support")],
      });
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(0);
    } finally {
      evaluations.restore();
    }
    const effects = messages.flatMap((message) =>
      message.type === "session/effect" ? [message.effect] : []
    );
    expect(effects.flatMap((effect) => [...effect.upserts, ...effect.removes]))
      .toEqual([]);
    expect(effects.at(-1)?.viewPlans?.[0].generation).toBe(2);
  });

  it("resolves only the roots a selection adds to the view's installed delivery", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [query("of:support"), query("of:ordinary")],
      });
      expect(
        evaluations.calls.map((call) =>
          call.args[1].flatMap((watch) =>
            (watch as { query: { roots: { id: string }[] } }).query.roots
              .map((root) => root.id)
          )
        ),
      ).toEqual([["of:ordinary"]]);
    } finally {
      evaluations.restore();
    }
  });

  it("leaves the current delivery intact when a root a selection adds has an invalid schema", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    await expect(server.setViewSelection(space, handle, {
      generation: 2,
      delivery: [query("of:support"), {
        roots: [{
          id: "of:ordinary",
          selector: {
            path: [],
            schema: {
              $ref:
                "cid:bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku",
            },
          },
        }],
      }],
    })).rejects.toThrow();
    const sync = await set([]);
    expect(sync.upserts.map((upsert) => upsert.id).toSorted()).toEqual([
      "of:render",
      "of:support",
    ]);
  });

  it("rebuilds only the support graphs for a plan that drops a delivered root", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support"), query("of:ordinary")],
    });
    await server.flushSessions();
    messages.length = 0;
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [query("of:support")],
      });
      expect(evaluations.calls).toHaveLength(1);
      await server.flushSessions();
      // The pass evaluates the support watches, and the view's demand not
      // at all.
      const passWatches = evaluations.calls.slice(1).flatMap((call) =>
        call.args[1].map((watch) => watch.id)
      );
      expect(passWatches.length).toBeGreaterThan(0);
      expect(passWatches.every((id) => id.startsWith("view-support:")))
        .toBe(true);
    } finally {
      evaluations.restore();
    }
    const removed = messages.flatMap((message) =>
      message.type === "session/effect"
        ? message.effect.removes.map((entry) => entry.id)
        : []
    );
    expect(removed).toEqual(["of:ordinary"]);
  });

  it("delivers a demand change in the pass that rebuilds the support graphs", async () => {
    await set([watch("of:ordinary")], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support"), query("of:extra")],
    });
    await server.flushSessions();
    messages.length = 0;
    await server.writeDocument(space, "of:ordinary", { label: "updated" });
    await server.setViewSelection(space, handle, {
      generation: 2,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    const effects = messages.flatMap((message) =>
      message.type === "session/effect" ? [message.effect] : []
    );
    expect(effects.flatMap((effect) => effect.upserts.map((entry) => entry.id)))
      .toContain("of:ordinary");
    expect(effects.flatMap((effect) => effect.removes.map((entry) => entry.id)))
      .toEqual(["of:extra"]);
  });

  it("reports a demand change the pass that rebuilds the support graphs refreshes into the rendered graph", async () => {
    // The rebuild refreshes the rendered graph in place with the pass's
    // dirty documents, so the demand it held is read before the refresh.
    const changed = spy();
    server.setServerExecutionObserver({ demandChanged: changed });
    const linked = (id: string) => ({
      primary: { "/": { "link@1": { id, path: [], space } } },
    });
    await server.writeDocument(space, "of:render", linked("of:unborn"));
    await set([], [{
      ...view(),
      query: {
        roots: [{
          id: "of:render",
          selector: {
            path: [],
            schema: {
              type: "object",
              properties: {
                primary: {
                  type: "object",
                  properties: { label: { type: "string" } },
                },
              },
            },
          },
        }],
      },
    }]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support"), query("of:extra")],
    });
    await server.flushSessions();
    const notifications = changed.calls.length;
    await server.writeDocument(space, "of:render", linked("of:arriving"));
    await server.setViewSelection(space, handle, {
      generation: 2,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    expect(
      server.demandedInstancesForSpace(space).map((row) => row.id),
    ).toContain("of:arriving");
    expect(changed.calls.slice(notifications).map((call) => call.args))
      .toEqual([[space, "push-growth", principal, sessionId, undefined]]);
  });

  it("rebuilds only the support graphs for a plan that keeps a root under another selector", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    const evaluations = spy(server, "evaluateWatchSet");
    try {
      // The root's id stays and its selector changes, beside an added root:
      // what the old selector reached leaves only with a fresh support
      // graph, so this is not a delivery that only grew.
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: [{
          roots: [{
            id: "of:support",
            selector: { path: ["label"], schema: false as const },
          }],
        }, query("of:ordinary")],
      });
      expect(evaluations.calls).toHaveLength(1);
      await server.flushSessions();
      const passWatches = evaluations.calls.slice(1).flatMap((call) =>
        call.args[1].map((watch) => watch.id)
      );
      expect(passWatches.length).toBeGreaterThan(0);
      expect(passWatches.every((id) => id.startsWith("view-support:")))
        .toBe(true);
    } finally {
      evaluations.restore();
    }
  });

  it("isolates a stored selection from its caller's later mutations", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    const selection = {
      generation: 1,
      delivery: [query("of:support")],
      eligibleActions: ["allowed"],
    };
    await server.setViewSelection(space, handle, selection);
    selection.eligibleActions.push("unpublished");
    selection.delivery.length = 0;
    const sync = await set([]);
    expect(sync.viewPlans?.[0].eligibleActions).toEqual(["allowed"]);
    expect(sync.upserts.map((upsert) => upsert.id)).toContain("of:support");
  });

  it("leaves the current delivery intact when a selection schema is invalid", async () => {
    await set([watch("of:ordinary")], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await expect(server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [{
        roots: [{
          id: "of:support",
          selector: {
            path: [],
            schema: {
              $ref:
                "cid:bafkreihdwdcefgh4dqkjv67uzcmw7ojee6xedzdetojuzjevtenxquvyku",
            },
          },
        }],
      }],
    })).rejects.toThrow();
    const sync = await set([watch("of:ordinary")]);
    expect(sync.upserts.map((upsert) => upsert.id).toSorted()).toEqual([
      "of:ordinary",
      "of:render",
    ]);
  });

  it("refuses explicit foreign instance roots at the wire boundary", async () => {
    await connection.receive(encodeMemoryBoundary({
      type: "session.watch.set",
      requestId: "invalid",
      space,
      sessionId,
      watches: [],
      views: [{
        ...view(),
        query: {
          roots: [{
            id: "of:render",
            entityScopeKey: "user:foreign",
            selector: { path: [] },
          }],
        },
      }],
    }));
    const message = messages.find((entry) =>
      entry.type === "response" && entry.requestId === "invalid"
    ) as ResponseMessage<unknown>;
    expect(message.error).toBeDefined();
    expect(server.viewInterestsForSpace(space)).toHaveLength(0);
  });
  it("rearms a plan-only failed delivery", async () => {
    await set([], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
      eligibleActions: ["first"],
    });
    await server.flushSessions();
    await server.setViewSelection(space, handle, {
      generation: 2,
      delivery: [query("of:support")],
      eligibleActions: ["second"],
    });
    const frame = await server.syncSessionForConnection(
      space,
      sessionId,
      new Set(),
    );
    expect(frame?.effect.upserts).toEqual([]);
    expect(frame?.effect.viewPlans?.[0].generation).toBe(2);
    server.rollbackUndeliveredSync(space, sessionId, frame!);
    const retry = await server.syncSessionForConnection(
      space,
      sessionId,
      new Set(),
    );
    expect(retry?.effect.viewPlans?.[0].generation).toBe(2);
  });

  it("retains operation cursors when adding an ordinary watch to a view", async () => {
    expect(
      (await server.transact({
        type: "transact",
        requestId: "seed-text",
        space,
        sessionId,
        commit: {
          localSeq: 2,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "set",
            id: "of:text",
            value: { value: { body: "a" } },
          }],
        },
      })).error,
    ).toBeUndefined();
    expect(
      (await server.transact({
        type: "transact",
        requestId: "edit-text",
        space,
        sessionId,
        commit: {
          localSeq: 3,
          reads: { confirmed: [], pending: [] },
          operations: [{
            op: "apply-op",
            id: "of:text",
            path: toValuePath(["body"]),
            codec: CODEMIRROR_CHANGESET_CODEC,
            submissionId: "review:1",
            base: null,
            baselineHash: operationBaselineHash("a"),
            payload: {
              updates: [{
                clientId: "writer",
                changes: ChangeSet.of({ from: 1, insert: "b" }, 1).toJSON(),
              }],
            },
          }],
        },
      })).error,
    ).toBeUndefined();
    const original = await set([{
      id: "body-operations",
      kind: "operation",
      query: {
        id: "of:text",
        path: toValuePath(["body"]),
        after: { epoch: 1, version: 0 },
      },
    }], [view()]);
    expect(original.operationFields?.[0].field.operations).toHaveLength(1);
    const added = await server.watchAdd({
      type: "session.watch.add",
      requestId: "add",
      space,
      sessionId,
      watches: [watch("of:ordinary")],
    });
    expect(added.error).toBeUndefined();
    expect(added.ok?.sync.operationFields?.[0].field.operations).toHaveLength(
      0,
    );
  });

  it("refuses string schemas at the view query boundary", () => {
    expect(
      parseViewQuery({
        roots: [{ id: "of:render", selector: { path: [], schema: "invalid" } }],
      }),
    ).toBeNull();
    for (const schema of [true, false, { type: "string" }]) {
      expect(
        parseViewQuery({
          roots: [{ id: "of:render", selector: { path: [], schema } }],
        }),
      ).not.toBeNull();
    }
  });

  it("replaces a view's revision without walking the demand or support it keeps", async () => {
    await set([watch("of:ordinary")], [view()]);
    const [{ handle }] = server.viewInterestsForSpace(space);
    await server.setViewSelection(space, handle, {
      generation: 1,
      delivery: [query("of:support")],
    });
    await server.flushSessions();
    using evaluations = spy(server, "evaluateWatchSet");
    const sync = await set([watch("of:ordinary")], [view()]);
    const replaced = await set([watch("of:ordinary")], [view(1)]);
    expect(evaluations.calls).toHaveLength(0);
    expect(sync.upserts.map((entry) => entry.id).toSorted()).toEqual([
      "of:ordinary",
      "of:render",
      "of:support",
    ]);
    // The new revision has no selection yet, so its support goes, and the
    // documents its demand keeps stay.
    expect(replaced.upserts.map((entry) => entry.id).toSorted()).toEqual([
      "of:ordinary",
      "of:render",
    ]);
    expect(replaced.removes.map((entry) => entry.id)).toEqual(["of:support"]);
  });

  for (const namedDirtyDocuments of [true, false]) {
    it(`delivers pending changes when replacing views with ${namedDirtyDocuments ? "named" : "unnamed"} dirty documents`, async () => {
      await set([watch("of:ordinary")], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [query("of:support")],
      });
      await server.flushSessions();
      const holdings = await set([watch("of:ordinary")], [view()]);
      const markDirty = server.markSpaceDirty.bind(server);
      using _dirty = stub(server, "markSpaceDirty", (space, ids, origin) => {
        markDirty(space, namedDirtyDocuments ? ids : undefined, origin);
      });
      const ids = ["of:ordinary", "of:render", "of:support"];
      for (const id of ids) {
        await server.writeDocument(space, id, { label: `${id} updated` });
      }
      const replaced = await server.watchSet({
        type: "session.watch.set",
        requestId: "pending-changes",
        space,
        sessionId,
        watches: [watch("of:ordinary")],
        views: [view()],
        holdings: holdings.upserts.map(({ id, seq }) => ({ id, seq })),
      });
      expect(replaced.error).toBeUndefined();
      expect(replaced.ok?.sync.upserts.map((entry) => entry.id).toSorted())
        .toEqual(ids);
      for (const entry of replaced.ok!.sync.upserts) {
        expect(entry.doc?.value).toEqual({ label: `${entry.id} updated` });
      }
    });
  }

  it("walks the root a replacement view adds, and retracts what the root it drops reached", async () => {
    await server.writeDocument(space, "of:screen", {
      child: { "/": { "link@1": { space, id: "of:child", path: [] } } },
    });
    await server.writeDocument(space, "of:child", { label: "child" });
    const reaching = (id: string): ViewInterest => ({
      ...view(),
      query: {
        roots: [{ id, selector: { path: [], schema: true as const } }],
      },
    });
    await set([], [reaching("of:screen")]);
    using evaluations = spy(server, "evaluateWatchSet");
    const replaced = await set([], [{ ...reaching("of:render"), revision: 1 }]);
    expect(evaluations.calls).toHaveLength(0);
    expect(replaced.upserts.map((entry) => entry.id)).toEqual(["of:render"]);
    expect(replaced.removes.map((entry) => entry.id).toSorted()).toEqual([
      "of:child",
      "of:screen",
    ]);
    expect(server.demandedInstancesForSpace(space).map((row) => row.id))
      .toEqual(["of:render"]);
    // The moved graph tracks the added root and no longer the dropped one.
    messages.length = 0;
    await server.writeDocument(space, "of:child", { label: "updated" });
    await server.writeDocument(space, "of:render", { label: "updated" });
    await server.flushSessions();
    const ids = messages.flatMap((message) =>
      message.type === "session/effect"
        ? message.effect.upserts.map((entry) => entry.id)
        : []
    );
    expect(ids).toEqual(["of:render"]);
  });

  it("walks a graph a replacement adds on another branch while keeping the view's", async () => {
    const engine = await server.engineForSpace(space);
    createBranch(engine, "feature");
    await set([], [view()]);
    const [session] = server.accessForTestingOnly.sessionsForSpace(space);
    const viewGraphs = new Map(session.graphs);
    expect(viewGraphs.size).toBeGreaterThan(0);
    using evaluations = spy(server, "evaluateWatchSet");

    const replaced = await set([{
      id: "feature-owner",
      kind: "graph",
      query: { ...query("of:ordinary"), branch: "feature" },
    }], [view()]);

    expect(evaluations.calls).toHaveLength(0);
    expect(replaced.upserts.map(({ id, branch }) => ({ id, branch })))
      .toEqual([
        { id: "of:render", branch: "" },
        { id: "of:ordinary", branch: "feature" },
      ]);
    expect(replaced.removes).toEqual([]);
    expect([...session.graphs.keys()].toSorted()).toEqual(
      [...viewGraphs.keys(), "view-demand:feature"].toSorted(),
    );
  });

  it("removes an ordinary watch from a view session without walking the rendered demand", async () => {
    await set([watch("of:ordinary")], [view()]);
    using evaluations = spy(server, "evaluateWatchSet");
    const removed = await server.watchRemove({
      type: "session.watch.remove",
      requestId: "remove-ordinary",
      space,
      sessionId,
      watchIds: ["of:ordinary"],
    });
    expect(removed.error).toBeUndefined();
    expect(evaluations.calls).toHaveLength(0);
    expect(removed.ok?.sync.removes.map((entry) => entry.id)).toEqual([
      "of:ordinary",
    ]);
    expect(removed.ok?.sync.upserts).toEqual([]);
    expect(server.demandedInstancesForSpace(space).map((row) => row.id))
      .toEqual(["of:render"]);
  });

  it("reuses an ordinary query under another watch ID while retaining visible demand", async () => {
    await set([watch("of:ordinary")], [view()]);
    const [session] = server.accessForTestingOnly.sessionsForSpace(space);
    const graphs = new Map(session.graphs);
    expect(graphs.size).toBeGreaterThan(0);
    using evaluations = spy(server, "evaluateWatchSet");
    const added = await server.watchAdd({
      type: "session.watch.add",
      requestId: "alias-watch",
      space,
      sessionId,
      watches: [{ ...watch("of:ordinary"), id: "another-owner" }],
    });
    expect(added.error).toBeUndefined();
    expect(added.ok?.sync.upserts).toEqual([]);
    expect(evaluations.calls).toHaveLength(0);
    expect(session.graphs.size).toBe(graphs.size);
    // The added watch names the root and selector the first one does, so the
    // graph tracks and delivers what it did, and the root's record keeps the
    // one walker the two watches share rather than gaining a cover.
    for (const [branch, graph] of graphs) {
      const reused = session.graphs.get(branch)!;
      expect([...reused.entities]).toEqual([...graph.entities]);
      expect([...reused.tracker]).toEqual([...graph.tracker]);
      expect(reused.coveredBy.size).toBe(0);
      const rootRecords = [...reused.trackedBy].filter(([entry]) =>
        entry.includes("/of:ordinary\0")
      );
      expect(rootRecords.map(([, referrers]) => referrers.size)).toEqual([1]);
    }
    expect(server.viewInterestsForSpace(space)).toHaveLength(1);
    expect(
      server.demandedInstancesForSpace(space).map((row) => row.id).toSorted(),
    ).toEqual(["of:ordinary", "of:render"]);
  });

  describe("a view's first selection", () => {
    /** The document reads the space's engine has served. */
    const reads = () => {
      const cache = server.documentCachesDiagnostics().spaces[space];
      return cache.hits + cache.heldHits + cache.misses;
    };
    const effects = () =>
      messages.flatMap((message) =>
        message.type === "session/effect" ? [message.effect] : []
      );
    const selection = (...ids: string[]) => ids.map((id) => query(id));

    // The session committed the seeded documents itself, and a pass leaves
    // its own writes out of the frame that settles them. Settling them here
    // leaves every later frame to carry each document it adds.
    beforeEach(async () => {
      await server.flushSessions();
    });

    it("delivers the selected support in the next pass, reading no document again", async () => {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      messages.length = 0;
      using evaluations = spy(server, "evaluateWatchSet");
      expect(
        await server.setViewSelection(space, handle, {
          generation: 1,
          delivery: selection("of:support"),
        }),
      ).toBe(true);
      // The one evaluation resolves the selection before it is accepted.
      expect(evaluations.calls).toHaveLength(1);
      const before = reads();
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(1);
      expect(reads() - before).toBe(0);
      expect(effects()).toHaveLength(1);
      expect(effects()[0].upserts.map((entry) => entry.id)).toEqual([
        "of:support",
      ]);
      expect(effects()[0].removes).toEqual([]);
      expect(effects()[0].viewPlans?.[0].generation).toBe(1);
    });

    it("sends the plans alone for a selection of what the view's demand delivers", async () => {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      messages.length = 0;
      using evaluations = spy(server, "evaluateWatchSet");
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: selection("of:render"),
      });
      const before = reads();
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(1);
      expect(reads() - before).toBe(0);
      expect(effects()).toHaveLength(1);
      expect(effects()[0].upserts).toEqual([]);
      expect(effects()[0].removes).toEqual([]);
      expect(effects()[0].viewPlans?.[0].generation).toBe(1);
    });

    it("keeps delivering the demand a narrower selection leaves out", async () => {
      await set([watch("of:ordinary")], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      messages.length = 0;
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: [],
      });
      await server.flushSessions();
      expect(effects().flatMap((effect) => effect.upserts)).toEqual([]);
      expect(effects().flatMap((effect) => effect.removes)).toEqual([]);
      messages.length = 0;
      for (const id of ["of:ordinary", "of:render"]) {
        await server.writeDocument(space, id, { label: "updated" });
      }
      await server.flushSessions();
      expect(
        effects().flatMap((effect) => effect.upserts.map((entry) => entry.id))
          .toSorted(),
      ).toEqual(["of:ordinary", "of:render"]);
    });

    it("delivers only what a wider selection adds to the demand", async () => {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      messages.length = 0;
      using evaluations = spy(server, "evaluateWatchSet");
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: selection("of:render", "of:support", "of:ordinary"),
      });
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(1);
      expect(
        effects().flatMap((effect) => effect.upserts.map((entry) => entry.id))
          .toSorted(),
      ).toEqual(["of:ordinary", "of:support"]);
      expect(server.demandedInstancesForSpace(space).map((row) => row.id))
        .toEqual(["of:render"]);
      // The support graph tracks what it added from here on.
      messages.length = 0;
      await server.writeDocument(space, "of:ordinary", { label: "updated" });
      await server.flushSessions();
      expect(
        effects().flatMap((effect) => effect.upserts.map((entry) => entry.id)),
      ).toEqual(["of:ordinary"]);
    });

    it("delivers the current documents when a commit lands between the selection and its pass", async () => {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      await server.writeDocument(space, "of:support", { label: "earlier" });
      messages.length = 0;
      using evaluations = spy(server, "evaluateWatchSet");
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: selection("of:support", "of:ordinary"),
      });
      for (const id of ["of:render", "of:support"]) {
        await server.writeDocument(space, id, { label: "later" });
      }
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(1);
      const upserts = effects().flatMap((effect) => effect.upserts);
      expect(upserts.map((entry) => entry.id).toSorted()).toEqual([
        "of:ordinary",
        "of:render",
        "of:support",
      ]);
      for (const entry of upserts) {
        expect(entry.doc?.value).toEqual({
          label: entry.id === "of:ordinary" ? "of:ordinary" : "later",
        });
      }
      // Each document reaches the session once.
      messages.length = 0;
      await server.flushSessions();
      expect(effects().flatMap((effect) => effect.upserts)).toEqual([]);
    });

    it("answers a watch replacement that arrives before the pass with the selected support, evaluating nothing again", async () => {
      await set([watch("of:ordinary")], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      using evaluations = spy(server, "evaluateWatchSet");
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: selection("of:support"),
      });
      const before = reads();
      const removed = await server.watchRemove({
        type: "session.watch.remove",
        requestId: "remove-before-pass",
        space,
        sessionId,
        watchIds: ["of:ordinary"],
      });
      expect(removed.error).toBeUndefined();
      expect(evaluations.calls).toHaveLength(1);
      expect(reads() - before).toBe(0);
      expect(removed.ok?.sync.upserts.map((entry) => entry.id)).toEqual([
        "of:support",
      ]);
      expect(removed.ok?.sync.removes.map((entry) => entry.id)).toEqual([
        "of:ordinary",
      ]);
      expect(removed.ok?.sync.viewPlans?.[0].generation).toBe(1);
      messages.length = 0;
      await server.flushSessions();
      expect(effects().flatMap((effect) => effect.upserts)).toEqual([]);
    });

    it("delivers the selected support with its plans in the answer to an ordinary watch added before the pass", async () => {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      messages.length = 0;
      using evaluations = spy(server, "evaluateWatchSet");
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: selection("of:support"),
      });
      const before = reads();
      const added = await server.watchAdd({
        type: "session.watch.add",
        requestId: "add-before-pass",
        space,
        sessionId,
        watches: [watch("of:ordinary")],
      });
      expect(added.ok?.sync.viewPlans?.[0].generation).toBe(1);
      expect(added.ok?.sync.upserts.map((entry) => entry.id).toSorted())
        .toEqual(["of:ordinary", "of:support"]);
      // The added watch's document is the one read.
      expect(reads() - before).toBe(1);
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(1);
      expect(effects().flatMap((effect) => effect.upserts)).toEqual([]);
      await server.writeDocument(space, "of:support", { label: "updated" });
      await server.flushSessions();
      expect(
        effects().flatMap((effect) => effect.upserts.map((entry) => entry.id)),
      ).toEqual(["of:support"]);
    });

    it("delivers nothing of a selection whose view is removed before the pass", async () => {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: selection("of:support"),
      });
      const unmounted = await set([], []);
      expect(unmounted.upserts).toEqual([]);
      messages.length = 0;
      await server.writeDocument(space, "of:support", { label: "updated" });
      await server.flushSessions();
      expect(effects().flatMap((effect) => effect.upserts)).toEqual([]);
    });

    it("retracts the selected support when the view is removed after the pass", async () => {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: selection("of:support"),
      });
      await server.flushSessions();
      const holdings = await set([], [view()]);
      expect(holdings.upserts.map((entry) => entry.id).toSorted()).toEqual([
        "of:render",
        "of:support",
      ]);
      const unmounted = await server.watchSet({
        type: "session.watch.set",
        requestId: "unmount",
        space,
        sessionId,
        watches: [],
        views: [],
        holdings: holdings.upserts.map(({ id, seq }) => ({ id, seq })),
      });
      expect(unmounted.ok?.sync.removes.map((entry) => entry.id).toSorted())
        .toEqual(["of:render", "of:support"]);
      messages.length = 0;
      await server.writeDocument(space, "of:support", { label: "updated" });
      await server.flushSessions();
      expect(effects().flatMap((effect) => effect.upserts)).toEqual([]);
    });

    it("retracts the support a later selection drops", async () => {
      await set([], [view()]);
      const [{ handle }] = server.viewInterestsForSpace(space);
      await server.setViewSelection(space, handle, {
        generation: 1,
        delivery: selection("of:support", "of:ordinary"),
      });
      await server.flushSessions();
      messages.length = 0;
      await server.setViewSelection(space, handle, {
        generation: 2,
        delivery: selection("of:ordinary"),
      });
      await server.flushSessions();
      expect(
        effects().flatMap((effect) => effect.removes.map((entry) => entry.id)),
      ).toEqual(["of:support"]);
    });

    it("delivers two views' first selections in one pass, reading again only the delivery the later resolution did not walk", async () => {
      const panel: ViewInterest = {
        ...view(),
        id: "panel",
        query: query("of:render"),
      };
      await set([], [view(), panel]);
      const handles = server.viewInterestsForSpace(space).map((interest) =>
        interest.handle
      );
      messages.length = 0;
      await server.setViewSelection(
        space,
        handles.find((handle) => handle.viewId === "screen")!,
        { generation: 1, delivery: selection("of:support") },
      );
      await server.setViewSelection(
        space,
        handles.find((handle) => handle.viewId === "panel")!,
        { generation: 1, delivery: selection("of:ordinary") },
      );
      const before = reads();
      await server.flushSessions();
      // The session keeps the graphs of the later resolution, so the pass
      // walks the earlier selection's one root and no other.
      expect(reads() - before).toBe(1);
      expect(
        effects().flatMap((effect) => effect.upserts.map((entry) => entry.id))
          .toSorted(),
      ).toEqual(["of:ordinary", "of:support"]);
      expect(
        effects().at(-1)?.viewPlans?.map((plan) => [plan.id, plan.generation]),
      ).toEqual([["screen", 1], ["panel", 1]]);
      // Both selections' documents are tracked from here on.
      messages.length = 0;
      for (const id of ["of:ordinary", "of:support"]) {
        await server.writeDocument(space, id, { label: "updated" });
      }
      await server.flushSessions();
      expect(
        effects().flatMap((effect) => effect.upserts.map((entry) => entry.id))
          .toSorted(),
      ).toEqual(["of:ordinary", "of:support"]);
    });

    it("extends the support graph for a second view's first selection without evaluating the first view's again", async () => {
      const panel: ViewInterest = {
        ...view(),
        id: "panel",
        query: query("of:ordinary"),
      };
      await set([], [view(), panel]);
      const handles = server.viewInterestsForSpace(space).map((interest) =>
        interest.handle
      );
      const screen = handles.find((handle) => handle.viewId === "screen")!;
      const second = handles.find((handle) => handle.viewId === "panel")!;
      await server.setViewSelection(space, screen, {
        generation: 1,
        delivery: selection("of:render"),
      });
      await server.flushSessions();
      messages.length = 0;
      using evaluations = spy(server, "evaluateWatchSet");
      await server.setViewSelection(space, second, {
        generation: 1,
        delivery: selection("of:support"),
      });
      await server.flushSessions();
      expect(evaluations.calls).toHaveLength(1);
      expect(
        effects().flatMap((effect) => effect.upserts.map((entry) => entry.id)),
      ).toEqual(["of:support"]);
      expect(
        effects().at(-1)?.viewPlans?.map((plan) => [plan.id, plan.generation]),
      ).toEqual([["screen", 1], ["panel", 1]]);
    });
  });

  describe("a space no serving loop serves", () => {
    const effects = () =>
      messages.flatMap((message) =>
        message.type === "session/effect" ? [message.effect] : []
      );

    // Settles the seeded documents, so that a later frame carries only what
    // the case changes.
    beforeEach(async () => {
      await server.flushSessions();
    });

    it("carries the reason in the plan the registration of a view on it returns", async () => {
      server.setSpaceUnserved(space, "heap-limit");

      const sync = await set([], [view()]);

      expect(sync.viewPlans?.map((plan) => plan.unserved)).toEqual([
        "heap-limit",
      ]);
    });

    it("sends a view on the space its plan with the reason once marked, and without it once the mark is cleared", async () => {
      await set([], [view()]);
      await server.flushSessions();
      messages.length = 0;

      server.setSpaceUnserved(space, "heap-limit");
      await server.flushSessions();
      expect(effects()).toHaveLength(1);
      expect(effects()[0].upserts).toEqual([]);
      expect(effects()[0].viewPlans?.map((plan) => plan.unserved)).toEqual([
        "heap-limit",
      ]);

      messages.length = 0;
      server.setSpaceUnserved(space, undefined);
      await server.flushSessions();
      expect(effects()).toHaveLength(1);
      expect(effects()[0].viewPlans).toHaveLength(1);
      expect(effects()[0].viewPlans?.[0]).not.toHaveProperty("unserved");
    });

    it("sends nothing for a mark that does not change", async () => {
      await set([], [view()]);
      server.setSpaceUnserved(space, "heap-limit");
      await server.flushSessions();
      messages.length = 0;

      server.setSpaceUnserved(space, "heap-limit");
      await server.flushSessions();

      expect(effects()).toEqual([]);
    });

    it("sends nothing to a session that holds no view", async () => {
      await set([watch("of:ordinary")]);
      await server.flushSessions();
      messages.length = 0;

      server.setSpaceUnserved(space, "heap-limit");
      await server.flushSessions();

      expect(effects()).toEqual([]);
    });

    it("leaves the plans of a view on another space without the reason", async () => {
      server.setSpaceUnserved("did:key:z6Mk-view-other-space", "heap-limit");

      const sync = await set([], [view()]);

      expect(sync.viewPlans).toHaveLength(1);
      expect(sync.viewPlans?.[0]).not.toHaveProperty("unserved");
    });
  });
});

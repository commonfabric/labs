import { expect } from "@std/expect";
import { spy } from "@std/testing/mock";

import {
  createLocalJobApi,
  LOCAL_BROWSER_RESULT_MAX_BYTES,
} from "../../src/local-jobs/api.ts";
import { LocalJobBrowserHost } from "../../src/local-jobs/browser-host.ts";
import type { LocalJobProfile } from "../../src/local-jobs/profiles.ts";
import {
  LocalJobStore,
  type LocalJobWantChange,
} from "../../src/local-jobs/store.ts";
import { describe, it } from "@commonfabric/test-support/test";

const TOKEN = "t0ken";

/** The `ask` profile requests name. */
const ASK: LocalJobProfile = {
  tools: ["loom_search", "run_command"],
  maxModelTurns: 24,
  taskRole: "direct-command",
  retry: "never",
};

/** What a job whose browser host keeps sessions declares. */
const SESSIONS = { browserHost: { sessions: true } };

/** The profiles, with one that admits a browser host. */
const HOSTED = new Map([["ask", { ...ASK, browserHost: true }]]);

/** A valid enqueue body. */
const BODY = {
  caller: "cfs:weaver",
  profile: "ask",
  idempotencyKey: "weaver-ask:1",
  task: "Make me a loom about Saturn.",
  instructions: "Answer briefly.",
  context: { screen: ["Saturn — loom"] },
  resultSchema: { type: "object" },
  tools: ["loom_search"],
  maxModelTurns: 12,
};

/** Helper for tests, which builds the API over an in-memory store. */
const apiWith = (
  options: {
    profiles?: Map<string, LocalJobProfile>;
    fabricLane?: () => boolean;
    heartbeatMs?: number;
    browserHost?: (id: string) => LocalJobBrowserHost | undefined;
    store?: LocalJobStore;
  } = {},
) => {
  const store = options.store ??
    LocalJobStore.open(":memory:");
  const kicked: string[] = [];
  const cancelled: string[] = [];
  const changes: LocalJobWantChange[] = [];
  const stopping = new AbortController();
  const api = createLocalJobApi({
    store,
    profiles: new Map([["ask", ASK]]),
    token: TOKEN,
    kick: () => kicked.push("kick"),
    cancel: (id) => {
      cancelled.push(id);
      return store.requestCancel(id);
    },
    wantChanged: (change) => changes.push(change),
    stopping: stopping.signal,
    ...options,
  });
  const call = (
    path: string,
    init: RequestInit & { token?: string | null } = {},
  ) => {
    const headers = new Headers(init.headers);
    if (init.token !== null) {
      headers.set("authorization", `Bearer ${init.token ?? TOKEN}`);
    }
    return api(new Request(`http://runner${path}`, { ...init, headers }));
  };
  const post = (path: string, body: unknown) =>
    call(path, {
      method: "POST",
      body: typeof body === "string" ? body : JSON.stringify(body),
    });
  return { store, call, post, kicked, cancelled, changes, stopping };
};

/** Helper for tests, which reads an event stream's frames until it ends. */
const frames = async (response: Response, stopAfter?: number) => {
  const reader = response.body!.pipeThrough(new TextDecoderStream())
    .getReader();
  let text = "";
  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    text += value;
    if (stopAfter !== undefined && text.split("\n\n").length > stopAfter) {
      await reader.cancel();
      break;
    }
  }
  return text.split("\n\n").filter((frame) => frame !== "");
};

describe("local-jobs/api", () => {
  describe("authorization", () => {
    it("returns 401 for a request without the token, or with another one", async () => {
      const { call } = apiWith();
      for (const token of [null, "other"]) {
        const response = await call("/health", { token });
        expect(response.status).toBe(401);
        expect(await response.json()).toMatchObject({
          ok: false,
          code: "unauthorized",
        });
      }
    });

    it("starts the jobs held since the runner started once the command host says it sent what it owed, and on no other request", async () => {
      const declared = LocalJobStore.open(":memory:");
      declared.enqueue("cfs:weaver", "ask", "held", {
        task: "Buy socks.",
        ...SESSIONS,
        context: { person: "did:key:zPerson" },
      });
      declared.recover(new Set(), true);
      const { call, post, kicked } = apiWith({ store: declared });

      await call("/health");
      await post("/wants/want_1/changed", {
        person: "did:key:zPerson",
        live: true,
        grant: null,
      });
      const refused = [
        await post("/wants/delivered", { early: true }),
        await post("/wants/delivered", "not json"),
        await post("/wants/delivered", []),
      ];
      const before = [...kicked];
      const delivered = await post("/wants/delivered", {});
      const again = await post("/wants/delivered", {});

      expect(before).toEqual([]);
      expect(refused.map(({ status }) => status)).toEqual([400, 400, 400]);
      expect([delivered.status, again.status]).toEqual([200, 200]);
      expect(await delivered.json()).toEqual({ ok: true });
      expect(kicked).toEqual(["kick"]);
      expect(declared.claimNext()?.idempotencyKey).toBe("held");
    });
  });

  describe("GET /health", () => {
    it("returns the lanes that are running", async () => {
      const off = await apiWith().call("/health");
      const on = await apiWith({ fabricLane: () => true }).call("/health");

      expect(await off.json()).toEqual({
        ok: true,
        lanes: { local: true, fabric: false },
      });
      expect((await on.json()).lanes.fabric).toBe(true);
    });
  });

  describe("POST /jobs", () => {
    it("replays an interactive request and returns `409 idempotency_conflict` when its flag changes", async () => {
      const { post, store } = apiWith();
      try {
        const body = { ...BODY, interactive: true };
        const response = await post("/jobs", body);
        expect(response.status).toBe(201);
        const { job } = await response.json();
        expect(job.request.interactive).toBe(true);
        const replay = await post("/jobs", body);
        expect(replay.status).toBe(200);
        expect((await replay.json()).job).toEqual(job);
        const conflict = await post("/jobs", { ...body, interactive: false });
        expect(conflict.status).toBe(409);
        expect((await conflict.json()).code).toBe("idempotency_conflict");
      } finally {
        store.close();
      }
    });

    it("returns `400 invalid_request` for a browsing scope that is not a nonempty string of at most 200 characters, and accepts one that is", async () => {
      const { post, store } = apiWith();
      try {
        for (
          const browsingScope of ["", 7, null, ["want-1"], "w".repeat(201)]
        ) {
          const response = await post("/jobs", {
            ...BODY,
            idempotencyKey: `scope-${JSON.stringify(browsingScope)}`,
            context: { browsingScope },
          });
          expect(response.status).toBe(400);
          expect((await response.json()).code).toBe("invalid_request");
        }
        expect(store.list(10)).toEqual([]);
        const accepted = await post("/jobs", {
          ...BODY,
          context: { browsingScope: "w".repeat(200) },
        });
        expect(accepted.status).toBe(201);
      } finally {
        store.close();
      }
    });

    it("returns `400 invalid_request` for a non-boolean interactive flag", async () => {
      const { post, store, kicked } = apiWith();
      try {
        for (const interactive of ["yes", 1, null, {}, []]) {
          const response = await post("/jobs", { ...BODY, interactive });
          expect(response.status).toBe(400);
          expect((await response.json()).code).toBe("invalid_request");
        }
        expect(store.list(10)).toEqual([]);
        expect(kicked).toEqual([]);
      } finally {
        store.close();
      }
    });

    it("retains the interactive flag on a follow-up request", async () => {
      const { post, store } = apiWith();
      try {
        const response = await post("/jobs", { ...BODY, interactive: true });
        const { job } = await response.json();
        store.claimNext();
        store.finish(job.id, { state: "completed", recordedRun: true });
        const followUp = await post(`/jobs/${job.id}/messages`, {
          caller: BODY.caller,
          idempotencyKey: "interactive-follow-up",
          message: "Continue",
        });
        expect(followUp.status).toBe(201);
        expect((await followUp.json()).job.request.interactive).toBe(true);
      } finally {
        store.close();
      }
    });

    it("accepts inline image bytes and binds them to idempotency without granting host paths", async () => {
      const { post, store } = apiWith();
      const image = { mediaType: "image/png", base64: "iVBORw0KGgo=" };
      try {
        const response = await post("/jobs", {
          ...BODY,
          imageAttachments: [image],
        });
        expect(response.status).toBe(201);
        expect((await response.json()).job.request.imageAttachments).toEqual([
          image,
        ]);
        expect((await post("/jobs", { ...BODY, imageAttachments: [] })).status)
          .toBe(409);
      } finally {
        store.close();
      }
    });

    it("refuses malformed images, undeclared host paths and too many images before enqueue", async () => {
      const image = { mediaType: "image/png", base64: "iVBORw0KGgo=" };
      for (
        const imageAttachments of [
          {},
          [null],
          [{ ...image, mediaType: "image/jpeg" }],
          [{ ...image, base64: "not base64!" }],
          [{ ...image, base64: "" }],
          [{ ...image, hostPath: "/private/owner/image.png" }],
          [{ ...image, base64: "iVBORw0KGgo=\n" }],
          Array(9).fill(image),
        ]
      ) {
        const { post, store, kicked } = apiWith();
        try {
          expect((await post("/jobs", { ...BODY, imageAttachments })).status)
            .toBe(400);
          expect(store.list(10)).toEqual([]);
          expect(kicked).toEqual([]);
        } finally {
          store.close();
        }
      }
    });

    it("retains valid caller model limits and rejects invalid bounds before enqueue", async () => {
      const { post, store } = apiWith();
      try {
        const response = await post("/jobs", {
          ...BODY,
          maxInputBytes: 65536,
          maxOutputTokens: 8192,
        });
        expect(response.status).toBe(201);
        expect((await response.json()).job.request).toMatchObject({
          maxInputBytes: 65536,
          maxOutputTokens: 8192,
        });
        for (const bad of [0, -1, 1.5, "8192", Number.MAX_SAFE_INTEGER + 1]) {
          expect((await post("/jobs", { ...BODY, maxInputBytes: bad })).status)
            .toBe(400);
          expect(
            (await post("/jobs", { ...BODY, maxOutputTokens: bad })).status,
          ).toBe(400);
        }
        expect(store.list(10)).toHaveLength(1);
      } finally {
        store.close();
      }
    });

    it("accepts a body of exactly 1 MiB and refuses the next UTF-8 byte", async () => {
      const { post, store, kicked } = apiWith();
      const empty = JSON.stringify({ ...BODY, task: "" });
      const limit = 1024 * 1024;
      const task = "é".repeat(
        Math.floor((limit - new TextEncoder().encode(empty).length) / 2),
      );
      const body = JSON.stringify({ ...BODY, task });
      const exact = body +
        " ".repeat(limit - new TextEncoder().encode(body).length);
      try {
        expect(new TextEncoder().encode(exact).byteLength).toBe(limit);
        const accepted = await post("/jobs", exact);
        expect(accepted.status).toBe(201);
        const refused = await post("/jobs", exact + " ");
        expect(refused.status).toBe(413);
        expect(await refused.json()).toMatchObject({ code: "too_large" });
        expect(store.list(10)).toHaveLength(1);
        expect(kicked).toEqual(["kick"]);
      } finally {
        store.close();
      }
    });

    it("stops an oversized chunked body before parsing JSON even when its declared length is small", async () => {
      const { call, store, kicked } = apiWith();
      let cancelled = false;
      const body = new ReadableStream<Uint8Array>({
        start(controller) {
          controller.enqueue(new Uint8Array(1024 * 1024 + 1));
          controller.enqueue(new TextEncoder().encode("unread"));
          controller.close();
        },
        cancel() {
          cancelled = true;
        },
      });
      const parse = spy(JSON, "parse");
      try {
        const response = await call("/jobs", {
          method: "POST",
          headers: { "content-length": "1" },
          body,
        });
        expect(response.status).toBe(413);
        expect(parse.calls).toHaveLength(0);
        expect(cancelled).toBe(true);
        expect(store.list(10)).toEqual([]);
        expect(kicked).toEqual([]);
      } finally {
        parse.restore();
        store.close();
      }
    });

    it("returns 201 with a new job and starts the lane, then 200 with the same job for the same request", async () => {
      const { post, kicked } = apiWith();

      const first = await post("/jobs", BODY);
      const again = await post("/jobs", BODY);

      expect(first.status).toBe(201);
      const { job } = await first.json();
      expect(job).toMatchObject({
        caller: "cfs:weaver",
        profile: "ask",
        idempotencyKey: "weaver-ask:1",
        state: "queued",
        request: {
          task: BODY.task,
          instructions: BODY.instructions,
          context: BODY.context,
          tools: ["loom_search"],
          maxModelTurns: 12,
        },
      });
      expect(again.status).toBe(200);
      expect((await again.json()).job.id).toBe(job.id);
      expect(kicked).toEqual(["kick"]);
    });

    it("keeps the depth a request names on its job, and refuses a reasoning effort its profile does not set", async () => {
      const { post } = apiWith();

      const deep = await post("/jobs", { ...BODY, depth: "deep" });
      const effort = await post("/jobs", {
        ...BODY,
        idempotencyKey: "weaver-ask:2",
        reasoningEffort: "high",
      });

      expect(deep.status).toBe(201);
      expect((await deep.json()).job.request.depth).toBe("deep");
      expect(effort.status).toBe(400);
      expect(await effort.json()).toMatchObject({
        code: "beyond_profile",
        error:
          "The profile sets no reasoning effort, so a request may not name one.",
      });
    });

    it("keeps the tags and domains a request names on its job, an empty list of domains among them", async () => {
      const { post } = apiWith();

      const response = await post("/jobs", {
        ...BODY,
        tags: ["find", "find"],
        domains: [],
      });

      expect(response.status).toBe(201);
      expect((await response.json()).job.request).toMatchObject({
        tags: ["find"],
        domains: [],
      });
    });

    it("returns 409 for a key that names a different request", async () => {
      const { post } = apiWith();
      await post("/jobs", BODY);

      const response = await post("/jobs", { ...BODY, task: "Another." });

      expect(response.status).toBe(409);
      expect((await response.json()).code).toBe("idempotency_conflict");
    });

    it("returns 400 for an unknown profile, and for a request beyond its profile", async () => {
      const { post } = apiWith();

      const unknown = await post("/jobs", { ...BODY, profile: "admin" });
      const beyond = await post("/jobs", { ...BODY, tools: ["bash"] });

      expect(unknown.status).toBe(400);
      expect((await unknown.json()).code).toBe("unknown_profile");
      expect(beyond.status).toBe(400);
      expect(await beyond.json()).toMatchObject({
        code: "beyond_profile",
        error: "The profile does not allow `bash`.",
      });
    });

    const invalid: [string, unknown][] = [
      ["a body that is not JSON", "{"],
      ["a body that is not an object", [1]],
      ["a missing caller", { ...BODY, caller: undefined }],
      ["an empty profile", { ...BODY, profile: "" }],
      ["an overlong key", { ...BODY, idempotencyKey: "k".repeat(201) }],
      ["an empty task", { ...BODY, task: "" }],
      ["instructions that are not text", { ...BODY, instructions: 1 }],
      ["a result schema that is not a schema", { ...BODY, resultSchema: "x" }],
      ["tools that are not names", { ...BODY, tools: [1] }],
      ["a turn count below one", { ...BODY, maxModelTurns: 0 }],
      ["a fractional turn count", { ...BODY, maxModelTurns: 1.5 }],
      ["a depth it does not know", { ...BODY, depth: "medium" }],
      ["tags that are not a list", { ...BODY, tags: "find" }],
      ["a tag it does not know", { ...BODY, tags: ["research"] }],
      ["an empty list of tags", { ...BODY, tags: [] }],
      ["a domain it does not know", { ...BODY, domains: ["email"] }],
      [
        "a reasoning effort it does not know",
        { ...BODY, reasoningEffort: "extreme" },
      ],
      ["inputs that are not an object", { ...BODY, inputs: ["/of:x"] }],
      ["an input that is not an address", { ...BODY, inputs: { focus: 1 } }],
      [
        "foreign spaces that are not a map of hosts",
        { ...BODY, foreignSpaces: { "did:key:z6Mk": 1 } },
      ],
    ];
    for (const [what, body] of invalid) {
      it(`returns 400 for ${what}`, async () => {
        const response = await apiWith().post("/jobs", body);

        expect(response.status).toBe(400);
        expect((await response.json()).code).toBe("invalid_request");
      });
    }

    it("returns 400 for inputs under a profile with no fabric session", async () => {
      const response = await apiWith().post("/jobs", {
        ...BODY,
        inputs: { focus: `/of:fid1:${"A".repeat(43)}` },
      });

      expect(response.status).toBe(400);
      expect(await response.json()).toMatchObject({
        code: "beyond_profile",
        error: "The profile has no fabric session, so it can hold no inputs.",
      });
    });

    it("accepts a boolean result schema and a request that narrows nothing", async () => {
      const response = await apiWith().post("/jobs", {
        caller: "cfs:weaver",
        profile: "ask",
        idempotencyKey: "k",
        task: "t",
        resultSchema: true,
      });

      expect(response.status).toBe(201);
      expect((await response.json()).job.request).toEqual({
        task: "t",
        resultSchema: true,
      });
    });

    describe("after the host's profiles change", () => {
      // A job was accepted under a Codex pin, with a bound only a Codex
      // run can hold; the host then pins the profile to the gateway, or
      // drops it.

      const CODEX: LocalJobProfile = { ...ASK, modelProvider: "openai-codex" };
      const GATEWAY: LocalJobProfile = {
        ...ASK,
        modelProvider: "openai-compatible-gateway",
      };
      const BOUNDED = { ...BODY, maxOutputTokens: 64 };

      const acceptedThenRepinned = async (
        now: Map<string, LocalJobProfile>,
      ) => {
        const before = apiWith({ profiles: new Map([["ask", CODEX]]) });
        const accepted = await before.post("/jobs", BOUNDED);
        expect(accepted.status).toBe(201);
        const { job } = await accepted.json();
        return { job, after: apiWith({ profiles: now, store: before.store }) };
      };

      it("answers the identical request with the job it accepted", async () => {
        const { job, after } = await acceptedThenRepinned(
          new Map([["ask", GATEWAY]]),
        );
        const again = await after.post("/jobs", BOUNDED);

        expect(again.status).toBe(200);
        expect((await again.json()).job.id).toBe(job.id);
        expect(after.kicked).toEqual([]);
      });

      it("answers the identical request with its job when the host names its profile no more", async () => {
        const { job, after } = await acceptedThenRepinned(new Map());
        const again = await after.post("/jobs", BOUNDED);

        expect(again.status).toBe(200);
        expect((await again.json()).job.id).toBe(job.id);
      });

      it("returns 409 for another request under the accepted key", async () => {
        const { after } = await acceptedThenRepinned(
          new Map([["ask", GATEWAY]]),
        );
        const other = await after.post("/jobs", { ...BOUNDED, task: "Other" });

        expect(other.status).toBe(409);
        expect((await other.json()).code).toBe("idempotency_conflict");
      });

      it("returns 400 beyond_profile for the bounded request under a new key", async () => {
        const { after } = await acceptedThenRepinned(
          new Map([["ask", GATEWAY]]),
        );
        const fresh = await after.post("/jobs", {
          ...BOUNDED,
          idempotencyKey: "weaver-ask:2",
        });

        expect(fresh.status).toBe(400);
        expect((await fresh.json()).code).toBe("beyond_profile");
        expect(after.store.list(10)).toHaveLength(1);
      });
    });
  });

  describe("POST /jobs/<id>/messages", () => {
    it("accepts a running job's message without a capability switch", async () => {
      const { post, store } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        store.claimNext();
        const response = await post(`/jobs/${job.id}/messages`, {
          caller: BODY.caller,
          idempotencyKey: "always-steer",
          message: "Continue.",
        });
        expect(response.status).toBe(201);
        expect((await response.json()).message.delivery).toBe("pending");
      } finally {
        store.close();
      }
    });

    const MESSAGE = {
      caller: BODY.caller,
      idempotencyKey: "message-1",
      message: "Use April.",
    };

    describe("a declared prompt label", () => {
      const OWNER = "https://cfc.test/atom/owner";
      const HEALTH = "https://cfc.test/atom/facet/health";

      it("keeps a job's label, and refuses one that is not a list of confidentiality clauses, recording nothing", async () => {
        const { post, store } = apiWith();
        try {
          for (const bad of ["owner", [7], [[OWNER, { anyOf: 3 }]]]) {
            const refused = await post("/jobs", {
              ...BODY,
              promptConfidentiality: bad,
            });
            expect(refused.status).toBe(400);
            expect((await refused.json()).error).toContain(
              "`promptConfidentiality` must be a list of CFC confidentiality clauses: ",
            );
          }
          expect(store.list(10)).toEqual([]);
          const { job } = await (await post("/jobs", {
            ...BODY,
            promptConfidentiality: [OWNER],
          })).json();
          expect(store.get(job.id)?.request.promptConfidentiality).toEqual([
            OWNER,
          ]);
          // An atom shaped like a card number is kept as declared: a label
          // the store rewrote would not be the one the caller claimed.
          const carded = [{ anyOf: ["urn:test:4111111111111111", OWNER] }];
          const { job: cardedJob } = await (await post("/jobs", {
            ...BODY,
            idempotencyKey: "weaver-ask:carded",
            promptConfidentiality: carded,
          })).json();
          expect(store.get(cardedJob.id)?.request.promptConfidentiality)
            .toEqual(carded);
          const { job: unlabelled } = await (await post("/jobs", {
            ...BODY,
            idempotencyKey: "weaver-ask:unlabelled",
          })).json();
          expect("promptConfidentiality" in unlabelled.request).toBe(false);
        } finally {
          store.close();
        }
      });

      it("refuses a retry of a job under another label as a conflict, and answers one under the same label with the first job", async () => {
        const { post, store } = apiWith();
        try {
          const first = await post("/jobs", {
            ...BODY,
            promptConfidentiality: [OWNER],
          });
          const { job } = await first.json();
          for (
            const other of [{}, { promptConfidentiality: [] }, {
              promptConfidentiality: [OWNER, HEALTH],
            }]
          ) {
            const retried = await post("/jobs", { ...BODY, ...other });
            expect(retried.status).toBe(409);
            expect((await retried.json()).code).toBe("idempotency_conflict");
          }
          const same = await post("/jobs", {
            ...BODY,
            promptConfidentiality: [OWNER],
          });
          expect(same.status).toBe(200);
          expect((await same.json()).job.id).toBe(job.id);
          expect(store.list(10)).toHaveLength(1);
        } finally {
          store.close();
        }
      });

      it("takes a message to a running job only under the conversation's label", async () => {
        const { post, store } = apiWith();
        try {
          const { job } = await (await post("/jobs", {
            ...BODY,
            promptConfidentiality: [OWNER],
          })).json();
          store.claimNext();
          const { job: plain } = await (await post("/jobs", {
            ...BODY,
            idempotencyKey: "weaver-ask:plain",
          })).json();
          const refusals = [
            [job.id, {}],
            [job.id, { promptConfidentiality: [OWNER, HEALTH] }],
            [job.id, { promptConfidentiality: [] }],
            [plain.id, { promptConfidentiality: [] }],
          ] as const;
          for (const [i, [id, label]] of refusals.entries()) {
            const refused = await post(`/jobs/${id}/messages`, {
              ...MESSAGE,
              idempotencyKey: `refused-${i}`,
              ...label,
            });
            expect(refused.status).toBe(409);
            expect((await refused.json()).code).toBe("prompt_label_mismatch");
          }
          expect(
            (await post(`/jobs/${job.id}/messages`, {
              ...MESSAGE,
              promptConfidentiality: [OWNER],
            })).status,
          ).toBe(201);
          // Declaring the label does not make it a follow-up: the running
          // job takes it at its next turn.
          expect(store.takeMessages(job.id, 1)).toEqual([MESSAGE.message]);
          // A retry under another label is another request.
          const retried = await post(`/jobs/${job.id}/messages`, MESSAGE);
          expect(retried.status).toBe(409);
          expect((await retried.json()).code).toBe("idempotency_conflict");
          expect(
            (await post(`/jobs/${plain.id}/messages`, {
              ...MESSAGE,
              idempotencyKey: "plain-1",
            })).status,
          ).toBe(201);
        } finally {
          store.close();
        }
      });

      it("opens a follow-up under the conversation's label, and refuses one declared under another", async () => {
        const { post, store } = apiWith();
        try {
          const { job } = await (await post("/jobs", {
            ...BODY,
            promptConfidentiality: [OWNER],
          })).json();
          store.claimNext();
          store.finish(job.id, { state: "completed", recordedRun: true });
          const refused = await post(`/jobs/${job.id}/messages`, MESSAGE);
          expect(refused.status).toBe(409);
          expect((await refused.json()).code).toBe("prompt_label_mismatch");
          const followUp = await post(`/jobs/${job.id}/messages`, {
            ...MESSAGE,
            idempotencyKey: "follow-up",
            promptConfidentiality: [OWNER],
          });
          expect(followUp.status).toBe(201);
          expect((await followUp.json()).job.request.promptConfidentiality)
            .toEqual([OWNER]);
        } finally {
          store.close();
        }
      });
    });

    it("refuses a non-object quoted snapshot on a job or follow-up", async () => {
      const { post, store } = apiWith();
      try {
        const bad = { quotedContext: ["unexpected list"] };
        const initial = await post("/jobs", { ...BODY, ...bad });
        expect(initial.status).toBe(400);
        const { job } = await (await post("/jobs", BODY)).json();
        const followUp = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          ...bad,
        });
        expect(followUp.status).toBe(400);
        for (const response of [initial, followUp]) {
          expect((await response.json()).error).toBe(
            "`quotedContext` must be a JSON object.",
          );
        }
      } finally {
        store.close();
      }
    });

    it("refuses a message whose attachments are malformed, recording nothing under its key", async () => {
      const { post, store } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        store.claimNext();
        const refused = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          inputs: { notes: 7 },
        });
        const accepted = await post(`/jobs/${job.id}/messages`, MESSAGE);

        expect(refused.status).toBe(400);
        expect((await refused.json()).error).toBe(
          "`inputs` must map names to piece addresses.",
        );
        expect(accepted.status).toBe(201);
      } finally {
        store.close();
      }
    });

    it("reads no consent of a job's or a message's context whose host keeps no sessions, as before sessions", async () => {
      const { post, store } = apiWith();
      try {
        const context = {
          authorizedBy: "intent_1",
          directCommand: "anything",
          person: 7,
        };
        const enqueued = await post("/jobs", { ...BODY, context });
        const { job } = await enqueued.json();
        const sent = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          context,
        });

        expect(enqueued.status).toBe(201);
        expect(sent.status).toBe(201);
        expect(store.get(job.id)?.request.context).toEqual(context);
        expect(store.get(job.id)?.authorizedBy).toBeUndefined();
      } finally {
        store.close();
      }
    });

    it("mints an intent over a message the host says the person typed, and refuses a context of any other shape, recording nothing under its key", async () => {
      const { post, store } = apiWith({ profiles: HOSTED });
      try {
        const { job } = await (await post("/jobs", {
          ...BODY,
          ...SESSIONS,
          context: { person: "did:key:zPerson" },
        })).json();
        store.claimNext();
        const refused = await Promise.all([
          post(`/jobs/${job.id}/messages`, {
            ...MESSAGE,
            context: { directCommand: { person: "alice" } },
          }),
          post(`/jobs/${job.id}/messages`, { ...MESSAGE, context: "screen" }),
          post(`/jobs/${job.id}/messages`, {
            ...MESSAGE,
            context: {
              authorizedBy: "intent_0123456789abcdef01234567",
              person: "did:key:zPerson",
            },
          }),
          post(`/jobs/${job.id}/messages`, {
            ...MESSAGE,
            context: {
              directCommand: { person: "did:key:zPerson" },
              standingGrants: [{ want: "want-1", text: "anything" }],
            },
          }),
          post(`/jobs/${job.id}/messages`, {
            ...MESSAGE,
            context: {
              directCommand: { person: "did:key:zPerson" },
              browsingScope: "want-1",
            },
          }),
        ]);
        const accepted = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          context: { directCommand: { person: "did:key:zPerson" } },
        });
        const empty = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          idempotencyKey: "empty",
          context: {},
        });
        const someoneElse = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          idempotencyKey: "someone-else",
          context: { directCommand: { person: "did:key:zSomeoneElse" } },
        });

        for (const response of refused) {
          expect(response.status).toBe(400);
          expect((await response.json()).error).toBe(
            "`context` must be an object holding only `directCommand: { person }`, a DID.",
          );
        }
        expect(accepted.status).toBe(201);
        expect(empty.status).toBe(201);
        expect(someoneElse.status).toBe(403);
        expect((await someoneElse.json()).code).toBe("another_person");
        const [taken] = store.takeMessages(job.id, 2, () => true);
        expect(taken).toEqual({
          content: MESSAGE.message,
          authorizedBy: expect.stringMatching(/^intent_[0-9a-f]{24}$/),
        });
        const intent = typeof taken === "string"
          ? undefined
          : taken.authorizedBy;
        expect(store.intent(intent ?? "")?.person).toBe("did:key:zPerson");
      } finally {
        store.close();
      }
    });

    it("stores the context of a job whose host keeps sessions but whose context names nobody as it is, reading no consent in it", async () => {
      const { post, store } = apiWith({ profiles: HOSTED });
      try {
        for (
          const [key, context] of [
            ["k-1", { authorizedBy: "intent_0123456789abcdef01234567" }],
            ["k-2", { directCommand: "anything" }],
            ["k-3", { directCommand: { person: "alice" } }],
          ] as const
        ) {
          const response = await post("/jobs", {
            ...BODY,
            ...SESSIONS,
            idempotencyKey: key,
            context,
          });
          const { job } = await response.json();

          expect(response.status).toBe(201);
          expect(store.get(job.id)?.request.context).toEqual(context);
          expect(store.get(job.id)).not.toHaveProperty("authorizedBy");
          expect(store.get(job.id)).not.toHaveProperty("readsConsent");
        }
      } finally {
        store.close();
      }
    });

    it("refuses a job whose context names an intent or a malformed direct command, and mints one for a well-formed command", async () => {
      const { post, store } = apiWith({ profiles: HOSTED });
      try {
        const refused = await Promise.all([
          post("/jobs", {
            ...BODY,
            ...SESSIONS,
            ...SESSIONS,
            idempotencyKey: "k-1",
            context: {
              authorizedBy: "intent_0123456789abcdef01234567",
              person: "did:key:zPerson",
            },
          }),
          post("/jobs", {
            ...BODY,
            ...SESSIONS,
            ...SESSIONS,
            idempotencyKey: "k-2",
            context: {
              directCommand: { person: "did:key:zPerson", extra: 1 },
              person: "did:key:zPerson",
            },
          }),
          post("/jobs", {
            ...BODY,
            ...SESSIONS,
            ...SESSIONS,
            idempotencyKey: "k-4",
            context: {
              directCommand: { person: "did:key:zPerson" },
              person: "did:key:zSomeoneElse",
            },
          }),
        ]);
        const accepted = await post("/jobs", {
          ...BODY,
          ...SESSIONS,
          idempotencyKey: "k-3",
          context: { directCommand: { person: "did:key:zPerson" } },
        });

        for (const response of refused) {
          expect(response.status).toBe(400);
        }
        expect(accepted.status).toBe(201);
        const { job } = await accepted.json();
        expect(job.authorizedBy).toMatch(/^intent_[0-9a-f]{24}$/);
      } finally {
        store.close();
      }
    });

    it("returns a pending record and streams delivery at the run's turn", async () => {
      const { post, store, call } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        store.claimNext();
        const read = frames(await call(`/jobs/${job.id}/events`));
        const response = await post(`/jobs/${job.id}/messages`, MESSAGE);
        expect(response.status).toBe(201);
        expect(await response.json()).toMatchObject({
          message: {
            key: MESSAGE.idempotencyKey,
            target: job.id,
            message: MESSAGE.message,
            acceptedAt: expect.any(String),
            delivery: "pending",
            jobId: job.id,
          },
          job: { id: job.id, state: "running" },
        });
        expect(store.takeMessages(job.id, 2)).toEqual([MESSAGE.message]);
        store.finish(job.id, { state: "completed", recordedRun: true });
        const sent = await read;
        expect(
          sent.filter((frame) => frame.includes("event: message")).map((
            frame,
          ) => JSON.parse(frame.split("data: ")[1])),
        ).toMatchObject([
          { key: MESSAGE.idempotencyKey, delivery: "pending" },
          { key: MESSAGE.idempotencyKey, delivery: "delivered", turn: 2 },
        ]);
        expect((await (await call(`/jobs/${job.id}`)).json()).job.messages)
          .toMatchObject([{ delivery: "delivered", turn: 2, jobId: job.id }]);
      } finally {
        store.close();
      }
    });

    it("opens a finished head's follow-up, inherits or replaces instructions, and routes to the head", async () => {
      const { post, store, call } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        store.claimNext();
        store.finish(job.id, { state: "completed", recordedRun: true });
        const events = store.events(job.id);
        const first = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          instructions: "Use metric.",
        });
        expect(first.status).toBe(201);
        const opened = await first.json();
        expect(opened).toMatchObject({
          message: {
            delivery: "follow-up",
            jobId: opened.job.id,
            instructions: "Use metric.",
          },
          job: {
            state: "queued",
            continues: job.id,
            idempotencyKey: MESSAGE.idempotencyKey,
            request: {
              task: MESSAGE.message,
              instructions: "Use metric.",
              tools: BODY.tools,
              resultSchema: BODY.resultSchema,
              maxModelTurns: BODY.maxModelTurns,
              context: BODY.context,
            },
          },
        });
        // The request itself excludes the enqueue identity fields.
        expect(opened.job.request.caller).toBeUndefined();
        expect(store.events(job.id)).toEqual(events);
        expect((await (await call(`/jobs/${job.id}`)).json()).job.continuedBy)
          .toBe(opened.job.id);
        expect(opened.job.openedBy).toEqual(opened.message);
        const head = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          idempotencyKey: "steer",
          message: "And May.",
        });
        expect((await head.json()).message).toMatchObject({
          target: job.id,
          jobId: opened.job.id,
          delivery: "pending",
        });
        store.claimNext();
        store.takeMessages(opened.job.id, 1);
        store.finish(opened.job.id, { state: "completed", recordedRun: true });
        const inherited = await (await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          idempotencyKey: "next",
        })).json();
        expect(inherited.job.request.instructions).toBe("Use metric.");
      } finally {
        store.close();
      }
    });

    it("accepts post-cancel messages and finished-head follow-ups", async () => {
      const { post, store } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        store.claimNext();
        store.requestCancel(job.id);
        const response = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          instructions: "New framing.",
        });
        expect(response.status).toBe(201);
        expect((await response.json()).message.delivery).toBe("pending");
        store.finish(job.id, { state: "cancelled", recordedRun: true });
        const followUp = store.get(job.id)!.continuedBy!;
        store.claimNext();
        store.finish(followUp, { state: "completed", recordedRun: true });
        const next = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          idempotencyKey: "next",
        });
        expect(next.status).toBe(201);
        expect(await next.json()).toMatchObject({
          message: { delivery: "follow-up" },
          job: { state: "queued", continues: followUp },
        });
      } finally {
        store.close();
      }
    });

    it("replays the current record before head refusals and writes no events", async () => {
      const { post, store } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        store.claimNext();
        expect((await post(`/jobs/${job.id}/messages`, MESSAGE)).status).toBe(
          201,
        );
        for (const phase of ["pending", "follow-up", "dropped"] as const) {
          if (phase === "follow-up") {
            store.finish(job.id, { state: "completed", recordedRun: true });
          }
          if (phase === "dropped") {
            store.claimNext();
            store.recover();
          }
          const before = store.list(10).map((job) => store.events(job.id));
          const replay = await post(`/jobs/${job.id}/messages`, MESSAGE);
          expect(replay.status).toBe(200);
          const body = await replay.json();
          expect(body.message.delivery).toBe(
            phase === "pending" ? "pending" : "follow-up",
          );
          expect(body.job.state).toBe(
            phase === "pending"
              ? "running"
              : phase === "follow-up"
              ? "queued"
              : "interrupted",
          );
          expect(store.list(10).map((job) => store.events(job.id))).toEqual(
            before,
          );
        }
        const dropped = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          idempotencyKey: "unusable",
        });
        expect((await dropped.json()).code).toBe("not_continuable");
      } finally {
        store.close();
      }
    });

    it("refuses conflicting message fingerprints and keys in either route's namespace", async () => {
      const { post, store } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        const { job: other } =
          await (await post("/jobs", { ...BODY, idempotencyKey: "other" }))
            .json();
        expect((await post(`/jobs/${job.id}/messages`, MESSAGE)).status).toBe(
          201,
        );
        for (
          const [target, body] of [
            [job.id, { ...MESSAGE, message: "Changed." }],
            [job.id, { ...MESSAGE, instructions: "Added." }],
            [other.id, MESSAGE],
            [job.id, { ...MESSAGE, idempotencyKey: BODY.idempotencyKey }],
          ] as const
        ) {
          const response = await post(`/jobs/${target}/messages`, body);
          expect(response.status).toBe(409);
          expect(await response.json()).toMatchObject({
            ok: false,
            code: "idempotency_conflict",
          });
        }
        const enqueue = await post("/jobs", {
          ...BODY,
          idempotencyKey: MESSAGE.idempotencyKey,
        });
        expect(enqueue.status).toBe(409);
        expect((await enqueue.json()).code).toBe("idempotency_conflict");
        store.claimNext();
        store.takeMessages(job.id, 1);
        store.finish(job.id, { state: "completed", recordedRun: true });
        const opened = await (await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          idempotencyKey: "framed",
          instructions: "One.",
        })).json();
        const changed = await post(`/jobs/${job.id}/messages`, {
          ...MESSAGE,
          idempotencyKey: "framed",
          instructions: "Two.",
        });
        expect(changed.status).toBe(409);
        const asJob = await post("/jobs", {
          ...BODY,
          ...opened.job.request,
          idempotencyKey: "framed",
        });
        expect((await asJob.json()).code).toBe("idempotency_conflict");
      } finally {
        store.close();
      }
    });

    for (
      const [name, status, code] of [
        ["missing", 404, "not_found"],
        ["caller", 403, "not_callers"],
        ["interrupted", 409, "not_continuable"],
        ["profile failure", 409, "not_continuable"],
        ["queued cancellation", 409, "not_continuable"],
        ["instructions", 409, "follow_up_only"],
        ["retired profile", 400, "unknown_profile"],
      ] as const
    ) {
      it(`returns ${status} ${code} for ${name}`, async () => {
        const profiles = new Map([["ask", ASK]]);
        const { post, store } = apiWith({ profiles });
        try {
          const { job } = await (await post("/jobs", BODY)).json();
          if (name === "interrupted") {
            store.claimNext();
            store.recover();
          }
          if (name === "profile failure") {
            store.claimNext();
            store.finish(job.id, {
              state: "failed",
              errorCode: "PROFILE_UNAVAILABLE",
            });
          }
          if (name === "queued cancellation") store.requestCancel(job.id);
          if (name === "retired profile") {
            store.claimNext();
            store.finish(job.id, { state: "completed", recordedRun: true });
            profiles.clear();
          }
          const response = await post(
            `/jobs/${name === "missing" ? "absent" : job.id}/messages`,
            {
              ...MESSAGE,
              ...(name === "caller" ? { caller: "someone-else" } : {}),
              ...(name === "instructions" ? { instructions: "New." } : {}),
            },
          );
          expect(response.status).toBe(status);
          expect(await response.json()).toMatchObject({
            ok: false,
            code,
            error: expect.any(String),
          });
        } finally {
          store.close();
        }
      });
    }

    for (
      const body of [
        "bad JSON",
        "[]",
        {},
        { ...MESSAGE, caller: 1 },
        { ...MESSAGE, idempotencyKey: "" },
        { ...MESSAGE, message: "" },
        { ...MESSAGE, message: 1 },
        { ...MESSAGE, instructions: null },
      ]
    ) {
      it(`returns 400 invalid_request for ${JSON.stringify(body)}`, async () => {
        const { post, store } = apiWith();
        try {
          const { job } = await (await post("/jobs", BODY)).json();
          const response = await post(`/jobs/${job.id}/messages`, body);
          expect(response.status).toBe(400);
          expect((await response.json()).code).toBe("invalid_request");
        } finally {
          store.close();
        }
      });
    }

    it("returns 413 too_large for declared, streamed and multibyte bodies", async () => {
      const { post, call, store } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        const path = `/jobs/${job.id}/messages`;
        const bodies = [
          {
            headers: { "content-length": String(1024 * 1024 + 1) },
            body: "{}",
          },
          { body: "é".repeat(512 * 1024 + 1) },
          {
            body: new ReadableStream({
              start(controller) {
                controller.enqueue(new Uint8Array(1024 * 1024 + 1));
                controller.close();
              },
            }),
          },
        ];
        for (const init of bodies) {
          const response = await call(path, { method: "POST", ...init });
          expect(response.status).toBe(413);
          expect((await response.json()).code).toBe("too_large");
        }
      } finally {
        store.close();
      }
    });
    it("returns 400 invalid_request for a message body that cannot be read, accepting no message", async () => {
      const { post, call, store } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        const events = [...store.events(job.id, 0)];
        const response = await call(`/jobs/${job.id}/messages`, {
          method: "POST",
          body: new ReadableStream({
            start(controller) {
              controller.error(new Error("the connection dropped"));
            },
          }),
        });

        expect(response.status).toBe(400);
        expect(await response.json()).toMatchObject({
          code: "invalid_request",
          error: "The body could not be read.",
        });
        expect([...store.events(job.id, 0)]).toEqual(events);
      } finally {
        store.close();
      }
    });
  });

  describe("GET /jobs", () => {
    it("returns the newest jobs, twenty unless a limit is named", async () => {
      const { post, call } = apiWith();
      for (const key of ["a", "b", "c"]) {
        await post("/jobs", { ...BODY, idempotencyKey: key });
      }

      const all = await (await call("/jobs")).json();
      const two = await (await call("/jobs?limit=2")).json();

      expect(all.jobs).toHaveLength(3);
      expect(
        two.jobs.map((job: { idempotencyKey: string }) => job.idempotencyKey),
      ).toEqual(["c", "b"]);
    });

    it("returns 400 for a limit outside 1 to 100", async () => {
      const { call } = apiWith();
      for (const limit of ["0", "101", "x"]) {
        expect((await call(`/jobs?limit=${limit}`)).status).toBe(400);
      }
    });

    it("keeps the caller and profile named, and the limit counts the jobs kept", async () => {
      const { post, call } = apiWith({
        profiles: new Map([["ask", ASK], ["carry", ASK]]),
      });
      for (
        const [caller, profile, idempotencyKey] of [
          ["cfs:weaver", "carry", "a"],
          ["loom-preparation", "ask", "b"],
          ["cfs:weaver", "ask", "c"],
          ["cfs:weaver", "carry", "d"],
          ["loom-preparation", "carry", "e"],
        ]
      ) {
        const response = await post("/jobs", {
          ...BODY,
          caller,
          profile,
          idempotencyKey,
        });
        expect(response.status).toBe(201);
      }
      const keys = async (path: string) =>
        ((await (await call(path)).json()).jobs as {
          idempotencyKey: string;
        }[]).map((job) => job.idempotencyKey);

      expect(await keys("/jobs?caller=cfs%3Aweaver&profile=carry")).toEqual([
        "d",
        "a",
      ]);
      expect(await keys("/jobs?caller=cfs:weaver&profile=carry&limit=1"))
        .toEqual(["d"]);
      expect(await keys("/jobs?caller=loom-preparation")).toEqual(["e", "b"]);
      expect(await keys("/jobs?profile=ask")).toEqual(["c", "b"]);
      expect(await keys("/jobs")).toEqual(["e", "d", "c", "b", "a"]);
    });

    it("finds retained context references before limiting and pages without repeating jobs", async () => {
      const { post, call, store } = apiWith();
      try {
        for (let index = 0; index < 108; index++) {
          await post("/jobs", {
            ...BODY,
            idempotencyKey: `history-${index}`,
            context: {
              refs: index < 2
                ? ["target", "another"]
                : index === 2
                ? "target"
                : index === 107
                ? { nested: "target" }
                : ["unrelated"],
            },
          });
        }
        const query =
          "/jobs?caller=cfs%3Aweaver&profile=ask&contextKey=refs&contextValue=target&limit=2";
        const first = await (await call(query)).json();
        expect(
          first.jobs.map((job: { idempotencyKey: string }) =>
            job.idempotencyKey
          ),
        )
          .toEqual(["history-2", "history-1"]);
        expect(first.nextCursor).toBe(first.jobs[1].id);
        await post("/jobs", {
          ...BODY,
          idempotencyKey: "new",
          context: { refs: ["target"] },
        });
        const last = await (await call(`${query}&before=${first.nextCursor}`))
          .json();
        expect(
          last.jobs.map((job: { idempotencyKey: string }) =>
            job.idempotencyKey
          ),
        )
          .toEqual(["history-0"]);
        expect(last.nextCursor).toBeNull();
        const missing = await (await call(query.replace("target", "absent")))
          .json();
        expect(missing.jobs).toEqual([]);
        expect(missing.nextCursor).toBeNull();
      } finally {
        store.close();
      }
    });

    for (const length of [0, 201, 4096]) {
      it(`matches a context string of length ${length} exactly`, async () => {
        const { post, call, store } = apiWith();
        const value = "v".repeat(length);
        try {
          for (
            const [key, refs] of [
              ["scalar", value],
              ["array", [value]],
              ["different", `${value}x`],
            ] as const
          ) {
            expect(
              (await post("/jobs", {
                ...BODY,
                idempotencyKey: key,
                context: { refs },
              })).status,
            ).toBe(201);
          }
          const response = await call(
            `/jobs?contextKey=refs&contextValue=${encodeURIComponent(value)}`,
          );
          expect(response.status).toBe(200);
          const result = await response.json();
          expect(
            result.jobs.map((job: { idempotencyKey: string }) =>
              job.idempotencyKey
            ),
          ).toEqual(["array", "scalar"]);
          expect(result.nextCursor).toBeNull();
        } finally {
          store.close();
        }
      });
    }

    it("refuses incomplete context filters and unknown history cursors", async () => {
      const { call, store } = apiWith();
      try {
        for (
          const query of [
            "contextKey=refs",
            "contextValue=target",
            "contextKey=x.y&contextValue=z",
            "contextKey=&contextValue=z",
            "contextKey=refs&contextValue=a&contextValue=b",
            `contextKey=refs&contextValue=${"v".repeat(4097)}`,
            "before=unknown",
          ]
        ) {
          expect((await call(`/jobs?${query}`)).status).toBe(400);
        }
      } finally {
        store.close();
      }
    });

    it("returns 400 for a caller or profile named empty, twice or too long", async () => {
      const { call } = apiWith();
      for (
        const query of [
          "caller=",
          "profile=",
          "caller=a&caller=b",
          `profile=${"p".repeat(201)}`,
        ]
      ) {
        const response = await call(`/jobs?${query}`);
        expect(response.status).toBe(400);
        expect((await response.json()).code).toBe("invalid_request");
      }
    });
  });

  describe("one job", () => {
    it("returns refused command details in the job snapshot and event stream", async () => {
      const { store, post, call } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        store.claimNext();
        const command = {
          command: "loom.compose",
          ok: false,
          code: "bad-args",
          error: "components must contain between 1 and 100 references",
        };
        store.report(job.id, "command", command);
        store.finish(job.id, { state: "completed", result: { answer: "x" } });

        const snapshot = await (await call(`/jobs/${job.id}`)).json();
        expect(snapshot.job.commands).toEqual([command]);
        const sent = await frames(await call(`/jobs/${job.id}/events?after=2`));
        expect(sent[0]).toBe(
          `id: 3\nevent: command\ndata: ${
            JSON.stringify({
              seq: 3,
              at: store.events(job.id, 2)[0].at,
              ...command,
            })
          }`,
        );
      } finally {
        store.close();
      }
    });

    it("hands out no payment card number the person wrote, in a running job's view, a list, or its events, and other text as it is", async () => {
      const { store, post, call } = apiWith();
      try {
        const card = "4111 1111 1111 1111";
        const { job } = await (await post("/jobs", {
          ...BODY,
          task: `buy socks with ${card}`,
          quotedContext: { form: [`card ${card}`] },
        })).json();
        await post("/jobs", {
          ...BODY,
          idempotencyKey: "weaver-ask:screen",
          context: { screen: [`card ${card}`] },
        });
        store.claimNext();
        store.report(job.id, "text", { turn: 1, text: `paid with ${card}` });
        const described =
          "[the payment card number the person wrote, ending 1111]";

        const answers = [
          await (await call(`/jobs/${job.id}`)).text(),
          await (await call("/jobs?limit=5")).text(),
          (await frames(await call(`/jobs/${job.id}/events`), 3)).join("\n"),
        ];

        expect(store.asWritten(store.get(job.id)!).request.task).toContain(
          card,
        );
        for (const answer of answers) expect(answer).not.toMatch(/4111 ?1111/);
        expect(answers[0]).toContain(`buy socks with ${described}`);
        expect(answers[0]).toContain(`card ${described}`);
        expect(answers[1]).toContain(
          JSON.stringify({ screen: [`card ${described}`] }),
        );
        expect(answers[0]).toContain(BODY.instructions);
        expect(answers[2]).toContain(`paid with ${described}`);
      } finally {
        store.close();
      }
    });

    it("hands out an id, a token, an intent and a digest shaped like a payment card number as they are, and a number in the person's words, a context or a model's described", async () => {
      const shaped = "4242424242424242";
      const store = LocalJobStore.open(":memory:", {
        newId: () => `job-${shaped}`,
      });
      const { post, call } = apiWith({ store });
      try {
        const card = "4111 1111 1111 1111";
        const described =
          "[the payment card number the person wrote, ending 1111]";
        const { job } = await (await post("/jobs", {
          ...BODY,
          task: `buy socks with ${card}`,
          context: { order: shaped },
          quotedContext: { form: "socks" },
        })).json();
        store.claimNext();
        const passage = { ref: `passage_${shaped}`, text: "socks" };
        const receipt = {
          consent: `intent_${shaped}`,
          actionDigest: `${shaped}${shaped}`,
        };
        store.report(job.id, "passage", passage);
        store.report(job.id, "receipt", receipt);
        store.report(job.id, "text", { turn: 1, text: `paid with ${card}` });
        store.finish(job.id, {
          state: "completed",
          result: { answer: `paid with ${card}` },
        });

        const snapshot = (await (await call(`/jobs/${job.id}`)).json()).job;
        const events = (await frames(await call(`/jobs/${job.id}/events`)))
          .join("\n");

        expect(job.id).toBe(`job-${shaped}`);
        expect(snapshot).toMatchObject({
          id: `job-${shaped}`,
          request: {
            task: `buy socks with ${described}`,
            context: {
              order: "[the payment card number the person wrote, ending 4242]",
            },
          },
          passages: [passage],
          receipts: [receipt],
          result: { answer: `paid with ${described}` },
        });
        expect(events).toContain(JSON.stringify(passage).slice(1, -1));
        expect(events).toContain(JSON.stringify(receipt).slice(1, -1));
        expect(events).toContain(`paid with ${described}`);
        expect(events).not.toContain(card);
      } finally {
        store.close();
      }
    });

    it("hands out a payment card number in a command's outputs and error and in the error a job ended with described, in its view and its events, and a child run's id shaped like one as it is", async () => {
      const { store, post, call } = apiWith();
      try {
        const card = "4111 1111 1111 1111";
        const shaped = "4242424242424242";
        const described =
          "[the payment card number the person wrote, ending 1111]";
        const { job } = await (await post("/jobs", BODY)).json();
        store.claimNext();
        const child = { childRunId: `run-${shaped}`, depth: 1 };
        store.report(job.id, "command", {
          command: "loom.compose",
          ok: true,
          child,
          outputs: { note: { text: `paid with ${card}` }, cards: [card] },
        });
        store.report(job.id, "command", {
          command: "loom.compose",
          ok: false,
          code: "bad-args",
          error: `no card ${card}`,
        });
        store.finish(job.id, {
          state: "failed",
          errorCode: "INVALID_RESULT",
          errorDetail: `result names ${card}`,
        });

        const snapshot = (await (await call(`/jobs/${job.id}`)).json()).job;
        const events = (await frames(await call(`/jobs/${job.id}/events`)))
          .join("\n");

        expect(snapshot.commands).toEqual([
          {
            command: "loom.compose",
            ok: true,
            child,
            outputs: {
              note: { text: `paid with ${described}` },
              cards: [described],
            },
          },
          {
            command: "loom.compose",
            ok: false,
            code: "bad-args",
            error: `no card ${described}`,
          },
        ]);
        expect(snapshot.errorDetail).toBe(`result names ${described}`);
        expect(events).toContain(`paid with ${described}`);
        expect(events).toContain(`no card ${described}`);
        expect(events).toContain(`result names ${described}`);
        expect(events).toContain(`run-${shaped}`);
        expect(events).not.toContain(card);
      } finally {
        store.close();
      }
    });

    it("returns the job, and 404 for one it does not hold", async () => {
      const { post, call } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();

      expect((await (await call(`/jobs/${job.id}`)).json()).job.id).toBe(
        job.id,
      );
      const missing = await call("/jobs/job-404");
      expect(missing.status).toBe(404);
      expect((await missing.json()).code).toBe("not_found");
    });

    it("asks a job to stop", async () => {
      const { post, call, cancelled } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();

      const response = await call(`/jobs/${job.id}/cancel`, {
        method: "POST",
      });

      expect(cancelled).toEqual([job.id]);
      expect((await response.json()).job.state).toBe("cancelled");
    });
  });

  describe("POST /wants/<id>/changed", () => {
    /** A well-formed change, less the want's id. */
    const CHANGE = {
      person: "did:key:z6Mkperson",
      live: true,
      grant: "reorder socks every month",
    };

    it("hands on the change with its want and answers ok, as often as it is sent, with words or with none", async () => {
      const { post, changes } = apiWith();

      const ended = { ...CHANGE, live: false, grant: null };
      for (const body of [CHANGE, CHANGE, ended]) {
        const response = await post("/wants/want_abc/changed", body);
        expect(response.status).toBe(200);
        expect(await response.json()).toEqual({ ok: true });
      }
      expect(changes).toEqual([
        { want: "want_abc", ...CHANGE },
        { want: "want_abc", ...CHANGE },
        { want: "want_abc", ...ended },
      ]);
    });

    it("returns 400 for a malformed body or want, and hands on nothing", async () => {
      const { post, changes } = apiWith();
      const { live: _live, ...noLive } = CHANGE;
      const bodies: [string, unknown][] = [
        ["want_1", "not json"],
        ["want_1", [CHANGE]],
        ["want_1", noLive],
        ["want_1", { person: CHANGE.person, live: true }],
        ["want_1", { ...CHANGE, extra: 1 }],
        ["want_1", { ...CHANGE, person: "person" }],
        ["want_1", { ...CHANGE, live: "true" }],
        ["want_1", { ...CHANGE, grant: true }],
        ["want_1", { ...CHANGE, browsingScope: "want_1" }],
        ["w".repeat(201), CHANGE],
      ];
      for (const [want, body] of bodies) {
        const response = await post(`/wants/${want}/changed`, body);
        expect(response.status).toBe(400);
        expect((await response.json()).code).toBe("invalid_request");
      }
      expect(changes).toEqual([]);
    });

    it("returns 413 for a body over 1 MiB, and hands on a grant of any words within it", async () => {
      const { post, changes } = apiWith();

      const long = { ...CHANGE, grant: "s".repeat(100_000) };
      const accepted = await post("/wants/want_1/changed", long);
      const response = await post("/wants/want_1/changed", {
        ...CHANGE,
        grant: "s".repeat(1 << 20),
      });

      expect(accepted.status).toBe(200);
      expect(response.status).toBe(413);
      expect(changes).toEqual([{ want: "want_1", ...long }]);
    });

    it("returns 401 without the token and 404 for another method, handing on nothing", async () => {
      const { call, changes } = apiWith();

      const body = JSON.stringify(CHANGE);
      expect(
        (await call("/wants/want_1/changed", {
          method: "POST",
          body,
          token: null,
        })).status,
      ).toBe(401);
      expect((await call("/wants/want_1/changed")).status).toBe(404);
      expect(
        (await call("/wants/want_1", { method: "POST", body })).status,
      ).toBe(404);
      expect(changes).toEqual([]);
    });
  });

  describe("routing", () => {
    it("returns 404 for another route, and 405 for another method on `/jobs`", async () => {
      const { call, post } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();

      expect((await call("/other")).status).toBe(404);
      expect((await call(`/jobs/${job.id}/other`)).status).toBe(404);
      expect((await call(`/jobs/${job.id}`, { method: "DELETE" })).status)
        .toBe(404);
      const wrong = await call("/jobs", { method: "PUT" });
      expect(wrong.status).toBe(405);
      expect((await wrong.json()).code).toBe("method_not_allowed");
    });
  });

  describe("GET /jobs/<id>/events", () => {
    for (const ending of ["terminal", "cancel", "request abort"] as const) {
      it(`removes the service abort listener on ${ending}`, async () => {
        const { store, post, call, stopping } = apiWith();
        const added = spy(stopping.signal, "addEventListener");
        const removed = spy(stopping.signal, "removeEventListener");
        const request = new AbortController();
        let response: Response | undefined;
        try {
          const { job } = await (await post("/jobs", BODY)).json();
          store.claimNext();
          response = await call(`/jobs/${job.id}/events`, {
            signal: request.signal,
          });
          expect(added.calls).toHaveLength(1);
          if (ending === "terminal") {
            store.finish(job.id, { state: "completed" });
            await response.text();
          } else if (ending === "cancel") {
            await response.body!.cancel();
          } else {
            request.abort();
            await response.text();
          }
          expect(stopping.signal.aborted).toBe(false);
          expect(
            removed.calls.some((call) =>
              call.args[0] === "abort" &&
              call.args[1] === added.calls[0].args[1]
            ),
          ).toBe(true);
        } finally {
          stopping.abort();
          if (response && !response.bodyUsed) await response.body!.cancel();
          added.restore();
          removed.restore();
          store.close();
        }
      });
    }

    it("streams the stored events, then new ones, and ends after the job's terminal state", async () => {
      const { store, post, call } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();
      store.claimNext();

      const response = await call(`/jobs/${job.id}/events`);
      expect(response.headers.get("content-type")).toBe("text/event-stream");
      const read = frames(response);
      store.report(job.id, "step", { turn: 1, tool: "loom_search" });
      store.finish(job.id, { state: "completed", result: { answer: "x" } });

      const sent = await read;
      expect(sent).toHaveLength(4);
      expect(sent[0]).toBe(
        `id: 1\nevent: state\ndata: ${
          JSON.stringify({
            seq: 1,
            at: store.events(job.id)[0].at,
            state: "queued",
          })
        }`,
      );
      expect(sent.map((frame) => frame.split("\n")[1])).toEqual([
        "event: state",
        "event: state",
        "event: step",
        "event: state",
      ]);
    });

    it("resumes after `after`, or after `Last-Event-ID`", async () => {
      const { store, post, call } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();
      store.claimNext();
      store.finish(job.id, { state: "failed", errorCode: "LIMIT_REACHED" });

      const afterParam = await frames(
        await call(`/jobs/${job.id}/events?after=2`),
      );
      const afterHeader = await frames(
        await call(`/jobs/${job.id}/events`, {
          headers: { "last-event-id": "1" },
        }),
      );

      expect(afterParam.map((frame) => frame.split("\n")[0])).toEqual([
        "id: 3",
      ]);
      expect(afterHeader.map((frame) => frame.split("\n")[0])).toEqual([
        "id: 2",
        "id: 3",
      ]);
    });

    it("ends at once for an ended job read past its end", async () => {
      const { store, post, call } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();
      store.requestCancel(job.id);

      expect(await frames(await call(`/jobs/${job.id}/events?after=9`)))
        .toEqual([]);
    });

    it("does not replay job events to a request that was already cancelled", async () => {
      const { store, post, call } = apiWith();
      try {
        const { job } = await (await post("/jobs", BODY)).json();
        store.requestCancel(job.id);
        const cancellation = new AbortController();
        cancellation.abort();
        expect(
          await frames(
            await call(`/jobs/${job.id}/events`, {
              signal: cancellation.signal,
            }),
          ),
        ).toEqual([]);
        expect(store.get(job.id)?.state).toBe("cancelled");
      } finally {
        store.close();
      }
    });

    it("returns 400 for an `after` that is not a whole number", async () => {
      const { post, call } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();

      expect((await call(`/jobs/${job.id}/events?after=-1`)).status).toBe(400);
    });

    it("says it is alive while the job is quiet, and ends when the service stops", async () => {
      const { post, call, stopping } = apiWith({ heartbeatMs: 1 });
      const { job } = await (await post("/jobs", BODY)).json();

      const response = await call(`/jobs/${job.id}/events`);
      const first = await frames(response.clone(), 2);
      stopping.abort();

      expect(first).toContain(": heartbeat");
      expect(await frames(response)).toContain(first[0]);
    });

    it("ends once, whatever stops it after its terminal event", async () => {
      const { store, post, call, stopping } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();
      store.claimNext();
      const read = frames(await call(`/jobs/${job.id}/events`));
      store.finish(job.id, { state: "completed" });

      const sent = await read;
      stopping.abort();

      expect(sent.at(-1)).toContain('"state":"completed"');
    });

    it("ends quietly when the service stops after its reader went away", async () => {
      const { post, call, stopping, store } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();

      await frames(await call(`/jobs/${job.id}/events`), 0);
      stopping.abort();
      store.claimNext();

      expect(store.get(job.id)?.state).toBe("running");
    });

    it("stops sending when its reader goes away", async () => {
      const { store, post, call } = apiWith();
      const { job } = await (await post("/jobs", BODY)).json();

      await frames(await call(`/jobs/${job.id}/events`), 0);
      store.claimNext();

      expect(store.get(job.id)?.state).toBe("running");
    });
  });

  describe("the browser host routes", () => {
    /** Helper for tests, which builds the API with one host per job. */
    const browsing = (heartbeatMs?: number) => {
      const hosts = new Map<string, LocalJobBrowserHost>();
      const api = apiWith({
        browserHost: (id) => hosts.get(id),
        ...(heartbeatMs !== undefined ? { heartbeatMs } : {}),
      });
      const declare = async () => {
        const { job } = await (await api.post("/jobs", BODY)).json();
        const host = new LocalJobBrowserHost();
        hosts.set(job.id, host);
        return { id: job.id as string, host };
      };
      return { ...api, declare };
    };

    it("refuses a browser host field that is not an object", async () => {
      const { post } = apiWith();
      const response = await post("/jobs", { ...BODY, browserHost: true });
      expect(response.status).toBe(400);
      expect((await response.json()).error).toBe(
        "`browserHost` must be an object.",
      );
    });

    it("refuses a browser host the profile does not admit", async () => {
      const { post } = apiWith();
      const response = await post("/jobs", { ...BODY, browserHost: {} });
      expect(response.status).toBe(400);
      expect(await response.json()).toMatchObject({
        code: "beyond_profile",
        error: "The profile does not admit a browser host.",
      });
    });

    it("answers 409 for a job that declared no host", async () => {
      const { post, call } = browsing();
      const { job } = await (await post("/jobs", BODY)).json();
      for (
        const response of [
          await call(`/jobs/${job.id}/browser/stream`),
          await post(`/jobs/${job.id}/browser/result`, { id: "1" }),
        ]
      ) {
        expect(response.status).toBe(409);
        expect((await response.json()).code).toBe("no_browser_host");
      }
    });

    it("takes a detach, ending every operation as session-ended, and takes it again", async () => {
      const { call, post, declare } = browsing();
      const { id, host } = await declare();
      const opened = host.perform({
        session: "a",
        operation: { action: "open", url: "https://a.test" },
      });
      await frames(await call(`/jobs/${id}/browser/stream`), 1);

      const detached = await post(`/jobs/${id}/browser/detach`, {});
      const again = await post(`/jobs/${id}/browser/detach`, {});

      expect(detached.status).toBe(200);
      expect(await detached.json()).toEqual({ ok: true });
      expect(again.status).toBe(200);
      expect(await opened).toEqual({
        status: "session-ended",
        message: "the browser host detached",
      });
      expect((await (await call(`/jobs/${id}`)).json()).job.browser)
        .toMatchObject({ state: "closed", outstanding: 0 });
    });

    it("takes a detach for a job that declared no host, and changes nothing", async () => {
      const { post, call } = browsing();
      const { job } = await (await post("/jobs", BODY)).json();

      const detached = await post(`/jobs/${job.id}/browser/detach`, {});

      expect(detached.status).toBe(200);
      expect(await detached.json()).toEqual({ ok: true });
      expect((await (await call(`/jobs/${job.id}`)).json()).job.browser)
        .toBeUndefined();
    });

    it("streams operations, takes their answers, and shows the host on the job", async () => {
      const { call, post, declare } = browsing();
      const { id, host } = await declare();
      const opened = host.perform({
        operation: { action: "open", url: "https://a.test" },
      });
      const read = frames(await call(`/jobs/${id}/browser/stream`), 1);
      expect(await read).toEqual([
        'event: request\ndata: {"id":"1","operation":{"action":"open","url":"https://a.test"}}',
      ]);
      expect((await (await call(`/jobs/${id}`)).json()).job.browser)
        .toMatchObject({
          state: "open",
          outstanding: 1,
          withdrawn: 0,
        });

      const result = {
        status: "ok",
        page: { url: "https://a.test/", title: "A" },
      };
      const answered = await post(`/jobs/${id}/browser/result`, {
        id: "1",
        result,
      });
      expect(answered.status).toBe(200);
      expect(await answered.json()).toEqual({ ok: true });
      expect(await opened).toEqual(result);
      const again = await post(`/jobs/${id}/browser/result`, {
        id: "1",
        result,
      });
      expect(await again.json()).toEqual({ ok: true, duplicate: true });
    });

    it("refuses an unknown operation, a non-result, a body that is not an object, and an oversized result", async () => {
      const { call, post, declare } = browsing();
      const { id, host } = await declare();
      const snapshot = host.perform({
        operation: { action: "snapshot", interactive: true },
      });
      await frames(await call(`/jobs/${id}/browser/stream`), 1);

      const unknown = await post(`/jobs/${id}/browser/result`, {
        id: "7",
        result: {},
      });
      expect(unknown.status).toBe(404);
      expect((await unknown.json()).code).toBe("unknown_operation");
      for (const body of ["[]", "not json"]) {
        const response = await post(`/jobs/${id}/browser/result`, body);
        expect(response.status).toBe(400);
        expect((await response.json()).code).toBe("invalid_request");
      }
      const declared = await call(`/jobs/${id}/browser/result`, {
        method: "POST",
        headers: {
          "content-length": String(LOCAL_BROWSER_RESULT_MAX_BYTES + 1),
        },
        body: "{}",
      });
      expect(declared.status).toBe(413);
      const oversized = await post(
        `/jobs/${id}/browser/result`,
        "x".repeat(LOCAL_BROWSER_RESULT_MAX_BYTES + 1),
      );
      expect(oversized.status).toBe(413);

      // Counted in bytes as they arrive, whatever length is declared: a
      // two-byte character each counts twice.
      const multibyte = await post(
        `/jobs/${id}/browser/result`,
        "\u00e9".repeat(LOCAL_BROWSER_RESULT_MAX_BYTES / 2 + 1),
      );
      expect(multibyte.status).toBe(413);
      const streamed = await call(`/jobs/${id}/browser/result`, {
        method: "POST",
        body: new ReadableStream({
          start(controller) {
            const chunk = new Uint8Array(1024 * 1024).fill(0x20);
            for (
              let i = 0;
              i <= LOCAL_BROWSER_RESULT_MAX_BYTES / chunk.length;
              i++
            ) {
              controller.enqueue(chunk);
            }
            controller.close();
          },
        }),
      });
      expect(streamed.status).toBe(413);

      const empty = await call(`/jobs/${id}/browser/result`, {
        method: "POST",
      });
      expect(empty.status).toBe(400);
      expect((await empty.json()).code).toBe("invalid_request");
      const broken = await call(`/jobs/${id}/browser/result`, {
        method: "POST",
        body: new ReadableStream({
          start(controller) {
            controller.error(new Error("the connection dropped"));
          },
        }),
      });
      expect(broken.status).toBe(400);
      expect((await broken.json()).error).toBe("The body could not be read.");

      const invalid = await post(`/jobs/${id}/browser/result`, {
        id: "1",
        result: { status: "fine" },
      });
      expect(invalid.status).toBe(400);
      expect((await invalid.json()).code).toBe("invalid_result");
      expect((await snapshot).status).toBe("failed");
    });

    it("answers 404 for another method or route under browser", async () => {
      const { call, declare } = browsing();
      const { id } = await declare();
      expect(
        (await call(`/jobs/${id}/browser/stream`, { method: "POST" }))
          .status,
      ).toBe(404);
      expect((await call(`/jobs/${id}/browser/elsewhere`)).status).toBe(404);
    });

    it("says it is alive on a quiet stream, and ends it, leaving the host open, when the service stops", async () => {
      const { call, declare, stopping } = browsing(5);
      const { id, host } = await declare();
      const response = await call(`/jobs/${id}/browser/stream`);
      const reader = response.body!.pipeThrough(new TextDecoderStream())
        .getReader();
      expect((await reader.read()).value).toContain(": heartbeat");
      stopping.abort();
      for (;;) {
        if ((await reader.read()).done) break;
      }
      expect(host.view().state).toBe("open");
    });

    it("ends a stream whose request is already aborted", async () => {
      const { call, declare, stopping } = browsing();
      const { id } = await declare();
      stopping.abort();
      expect(await frames(await call(`/jobs/${id}/browser/stream`))).toEqual(
        [],
      );
    });

    it("says close on a closed host's stream and ends it", async () => {
      const { call, declare } = browsing();
      const { id, host } = await declare();
      const read = frames(await call(`/jobs/${id}/browser/stream`));
      host.close();
      expect(await read).toEqual(["event: close\ndata: {}"]);
    });
  });
});

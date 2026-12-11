import { expect } from "@std/expect";
import { afterEach, describe, it } from "@std/testing/bdd";

import { CompiledRuntimeDemoApp, type DemoSocket } from "../../demo/server.ts";
import {
  evaluateUiCondExpr,
  evaluateUiValueExpr,
  type UiActionSpec,
  type UiNode,
} from "../../src/index.ts";

class MockDemoSocket implements DemoSocket {
  readyState = 1;
  readonly sentFrames: string[] = [];
  readonly #openListeners: Array<(event: Event) => void> = [];
  readonly #closeListeners: Array<(event: Event) => void> = [];
  readonly #messageListeners: Array<(event: MessageEvent) => void> = [];

  send(data: string): void {
    this.sentFrames.push(data);
  }

  close(): void {
    this.readyState = 3;
    const ev = new Event("close");
    for (const fn of this.#closeListeners) {
      fn(ev);
    }
  }

  emitOpen(): void {
    const ev = new Event("open");
    for (const fn of this.#openListeners) {
      fn(ev);
    }
  }

  emitClientMessage(payload: unknown): void {
    const ev = new MessageEvent("message", {
      data: JSON.stringify(payload),
    });
    for (const fn of this.#messageListeners) {
      fn(ev);
    }
  }

  addEventListener(
    type: "open" | "close" | "error" | "message",
    listener: ((event: Event) => void) | ((event: MessageEvent) => void),
  ): void {
    if (type === "open") {
      this.#openListeners.push(listener as (event: Event) => void);
    } else if (type === "close") {
      this.#closeListeners.push(listener as (event: Event) => void);
    } else if (type === "message") {
      this.#messageListeners.push(listener as (event: MessageEvent) => void);
    }
  }
}

const CUSTOM_NOTES_PATTERN_TSX = `
import {
  bindUiState,
  defineConfClass,
  defineHandler,
  defineRelation,
  defineView,
  pattern,
  scan,
  setUiState,
  UI,
  uiState,
} from "../src/stdlib/pattern-dsl.ts";

const VipClass = defineConfClass(1, ["vip-atom"]);

const Notes = defineRelation("Notes", {
  primaryKey: "noteId",
  skipPolicy: "audited",
  sharedPartitionMaxExistenceConfId: VipClass,
  writeAuthorizedPrincipals: ["*"],
  columns: {
    noteId: "utf8",
    title: "utf8",
    points: "i64",
    secret: "bool",
  },
});

const rankedNotes = defineView(
  "rankedNotes",
  scan(Notes).topK("points", "desc", 20),
);

const addNote = defineHandler(
  "addNote",
  {
    params: [
      { name: "noteId", kind: "utf8" },
      { name: "title", kind: "utf8" },
      { name: "points", kind: "i64" },
      { name: "secret", kind: "bool" },
    ],
    returnType: "i64",
  },
  (args) => {
    if (args.secret) {
      Notes.set(
        args.noteId,
        {
          noteId: args.noteId,
          title: args.title,
          points: args.points,
          secret: args.secret,
        },
        VipClass,
      );
    } else {
      Notes.set(args.noteId, {
        noteId: args.noteId,
        title: args.title,
        points: args.points,
        secret: args.secret,
      });
    }
    return args.points;
  },
);

export default pattern(() => ({
  rankedNotes,
  addNote,
  [UI]: (
    <div className="notes-board">
      <input
        placeholder="Note title"
        value={uiState("draftTitle", "")}
        onInput={bindUiState("draftTitle")}
      />
      <button
        onClick={addNote(
          {
            noteId: uiState("draftId", "n-ui"),
            title: uiState("draftTitle", "Untitled"),
            points: 10,
            secret: false,
          },
          { clearUiState: ["draftTitle"] },
        )}
      >
        Save Note
      </button>
      <button onClick={setUiState({ filterTag: "starred" })}>
        Filter Starred
      </button>
      <cf-each view={rankedNotes} key="noteId">
        {(row) => (
          <div className="note-row">
            <span>{row.title}</span>
            <strong>{row.points}</strong>
          </div>
        )}
      </cf-each>
    </div>
  ),
}));
`;

describe("CompiledRuntimeDemoApp", () => {
  const openApps: CompiledRuntimeDemoApp[] = [];

  afterEach(() => {
    while (openApps.length > 0) {
      const app = openApps.pop();
      if (app !== undefined) {
        app.close();
      }
    }
  });

  it("serves syntactically valid browser JS on GET / and architecture explainer HTML on GET /explainer", async () => {
    // Every inline <script> emitted by renderDemoHtml() must parse cleanly via
    // new Function(...) so client interaction handlers never fail to boot.

    const app = await CompiledRuntimeDemoApp.create({
      spaces: [
        {
          spaceId: "notes",
          title: "Custom Notes",
          sourceText: CUSTOM_NOTES_PATTERN_TSX,
        },
      ],
      seedFn: null,
    });
    openApps.push(app);

    const rootRes = await app.handleRequest(new Request("http://demo.local/"));
    expect(rootRes.status).toBe(200);
    const html = await rootRes.text();
    expect(html).toContain(
      '<script type="module" src="/assets/cf-ui.js?v=es2022">',
    );
    const scriptMatches = [
      ...html.matchAll(/<script[^>]*>([\s\S]*?)<\/script>/g),
    ];
    expect(scriptMatches.length).toBeGreaterThanOrEqual(2);
    for (const match of scriptMatches) {
      expect(() => new Function(match[1])).not.toThrow();
    }

    const explainerRes = await app.handleRequest(
      new Request("http://demo.local/explainer"),
    );
    expect(explainerRes.status).toBe(200);
    const explainerHtml = await explainerRes.text();
    expect(explainerHtml).toContain("<!DOCTYPE html>");
    expect(explainerHtml).toContain(
      "compiled-row-runtime-10481-explainer.html",
    );

    const explainer10481Res = await app.handleRequest(
      new Request("http://demo.local/explainer-10481"),
    );
    expect(explainer10481Res.status).toBe(200);
    const explainer10481Html = await explainer10481Res.text();
    expect(explainer10481Html).toContain("The compiled row runtime, explained");
    expect(explainer10481Html).toContain("15-search.md");

    const canonicalSpecExplainerRes = await app.handleRequest(
      new Request(
        "http://demo.local/docs/specs/compiled-row-runtime/explainer.html",
      ),
    );
    expect(canonicalSpecExplainerRes.status).toBe(200);

    const explainer10531Res = await app.handleRequest(
      new Request("http://demo.local/explainer-10531"),
    );
    expect(explainer10531Res.status).toBe(200);

    const specModuleRedirectRes = await app.handleRequest(
      new Request(
        "http://demo.local/docs/specs/compiled-row-runtime/15-search.md",
      ),
    );
    expect(specModuleRedirectRes.status).toBe(302);
    expect(specModuleRedirectRes.headers.get("location")).toBe(
      "https://github.com/commonfabric/labs/blob/claude/compiled-row-runtime-explainer/docs/specs/compiled-row-runtime/15-search.md",
    );

    const relative10481Res = await app.handleRequest(
      new Request(
        "http://demo.local/compiled-row-runtime-10481-explainer.html",
      ),
    );
    expect(relative10481Res.status).toBe(200);
  });

  it("lazily serves and caches the Common UI v2 custom-element bundle on GET /assets/cf-ui.js", async () => {
    // Verifies GET /assets/cf-ui.js returns valid JavaScript registering Common
    // UI v2 cf-* custom elements and serves subsequent requests from memory.

    const app = await CompiledRuntimeDemoApp.create({
      spaces: [
        {
          spaceId: "notes",
          title: "Custom Notes",
          sourceText: CUSTOM_NOTES_PATTERN_TSX,
        },
      ],
      seedFn: null,
    });
    openApps.push(app);

    const firstRes = await app.handleRequest(
      new Request("http://demo.local/assets/cf-ui.js"),
    );
    expect(firstRes.status).toBe(200);
    expect(firstRes.headers.get("content-type")).toContain(
      "application/javascript",
    );
    const bundleText = await firstRes.text();
    expect(bundleText.length).toBeGreaterThan(1024);
    expect(
      () => new Function(`return async () => {\n${bundleText}\n}`),
    ).not.toThrow();
    expect(bundleText).toContain("customElements.define");
    for (
      const tag of [
        "cf-theme",
        "cf-screen",
        "cf-vstack",
        "cf-hstack",
        "cf-card",
        "cf-button",
        "cf-input",
        "cf-textarea",
        "cf-checkbox",
        "cf-select",
        "cf-badge",
        "cf-chip",
        "cf-avatar",
        "cf-profile-badge",
        "cf-markdown",
      ]
    ) {
      expect(bundleText).toContain(tag);
    }

    const secondRes = await app.handleRequest(
      new Request("http://demo.local/assets/cf-ui.js"),
    );
    expect(secondRes.status).toBe(200);
    expect(await secondRes.text()).toBe(bundleText);
  });

  it("mounts an arbitrary custom .tsx pattern, dispatches .wasm handlers, enforces viewer CFC clearance, and broadcasts viewer-isolated WebSocket frames", async () => {
    // Proves CompiledRuntimeDemoApp and SpaceHost are completely pattern-agnostic:
    // mounting a brand-new .tsx pattern requires zero server or UI changes.

    const vipDid = "did:key:z6MkVipViewer";
    const guestDid = "did:key:z6MkGuestViewer";

    const app = await CompiledRuntimeDemoApp.create({
      identities: [
        {
          key: "vip",
          did: vipDid,
          label: "VIP Viewer",
          role: "Cleared",
          clearanceAtoms: ["vip-atom"],
        },
        {
          key: "guest",
          did: guestDid,
          label: "Guest Viewer",
          role: "Public Only",
          clearanceAtoms: [],
        },
      ],
      spaces: [
        {
          spaceId: "custom-notes",
          title: "Custom Notes Space",
          sourceText: CUSTOM_NOTES_PATTERN_TSX,
        },
      ],
      seedFn: null,
    });
    openApps.push(app);

    const bootRes = await app.handleRequest(
      new Request("http://demo.local/api/bootstrap"),
    );
    expect(bootRes.status).toBe(200);
    const bootJson = await bootRes.json();
    expect(bootJson.ok).toBe(true);
    expect(bootJson.compilationStats).toHaveLength(1);
    expect(bootJson.compilationStats[0].spaceId).toBe("custom-notes");
    expect(bootJson.compilationStats[0].allFunctionsVerified).toBe(true);
    expect(bootJson.compilationStats[0].legacyNodeCount).toBe(0);

    const vipSocket = new MockDemoSocket();
    const guestSocket = new MockDemoSocket();
    app.attachSocket(vipSocket, {
      spaceId: "custom-notes",
      viewerDid: vipDid,
      rowMode: "cleared",
    });
    app.attachSocket(guestSocket, {
      spaceId: "custom-notes",
      viewerDid: guestDid,
      rowMode: "cleared",
    });
    vipSocket.emitOpen();
    guestSocket.emitOpen();
    expect(app.webSocketClientCount).toBe(2);

    // Commit one public note and one VIP-confidential note through .wasm.
    const pubPost = await app.handleRequest(
      new Request(
        "http://demo.local/api/spaces/custom-notes/handlers/addNote",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            callerDid: vipDid,
            rowMode: "cleared",
            args: {
              noteId: "n-public",
              title: "Public Launch Note",
              points: 15,
              secret: false,
            },
          }),
        },
      ),
    );
    expect(pubPost.status).toBe(200);
    const pubJson = await pubPost.json();
    expect(pubJson.ok).toBe(true);
    expect(pubJson.dispatch.returnValue).toBe(15);

    const vipPost = await app.handleRequest(
      new Request(
        "http://demo.local/api/spaces/custom-notes/handlers/addNote",
        {
          method: "POST",
          headers: { "content-type": "application/json" },
          body: JSON.stringify({
            callerDid: vipDid,
            rowMode: "cleared",
            args: {
              noteId: "n-secret",
              title: "Classified Roadmap",
              points: 99,
              secret: true,
            },
          }),
        },
      ),
    );
    expect(vipPost.status).toBe(200);

    // VIP viewer sees both rows ordered by points desc; Guest sees only public
    // under rowMode=cleared and is refused under strict rowMode=fail.
    const vipSurfaceRes = await app.handleRequest(
      new Request(
        `http://demo.local/api/spaces/custom-notes/surface?viewer=${
          encodeURIComponent(vipDid)
        }&rowMode=cleared`,
      ),
    );
    expect(vipSurfaceRes.status).toBe(200);
    const vipSurface = await vipSurfaceRes.json();
    expect(vipSurface.snapshot.views.rankedNotes.records).toHaveLength(2);
    expect(vipSurface.snapshot.views.rankedNotes.records[0].title).toBe(
      "Classified Roadmap",
    );
    expect(vipSurface.snapshot.views.rankedNotes.records[0].points).toBe(99);
    expect(vipSurface.snapshot.uiTree).toBeDefined();

    const guestClearedRes = await app.handleRequest(
      new Request(
        `http://demo.local/api/spaces/custom-notes/surface?viewer=${
          encodeURIComponent(guestDid)
        }&rowMode=cleared`,
      ),
    );
    expect(guestClearedRes.status).toBe(200);
    const guestCleared = await guestClearedRes.json();
    expect(guestCleared.snapshot.views.rankedNotes.records).toHaveLength(1);
    expect(guestCleared.snapshot.views.rankedNotes.records[0].title).toBe(
      "Public Launch Note",
    );
    expect(
      guestCleared.snapshot.skipAuditRecords.length,
    ).toBeGreaterThanOrEqual(1);

    // Verify WebSocket broadcasts remained viewer-isolated on the secret write.
    const lastVipFrame = JSON.parse(
      vipSocket.sentFrames[vipSocket.sentFrames.length - 1],
    );
    const lastGuestFrame = JSON.parse(
      guestSocket.sentFrames[guestSocket.sentFrames.length - 1],
    );
    expect(lastVipFrame.payload.snapshot.views.rankedNotes.records)
      .toHaveLength(2);
    expect(lastGuestFrame.payload.snapshot.views.rankedNotes.records)
      .toHaveLength(1);
  });

  it("compiles and .wasm-verifies ad-hoc pattern snippets through POST /api/compile", async () => {
    // Exercises the live compiler & safe-Rust PlanVerifier inspector endpoint.

    const app = await CompiledRuntimeDemoApp.create({
      spaces: [
        {
          spaceId: "notes",
          title: "Custom Notes",
          sourceText: CUSTOM_NOTES_PATTERN_TSX,
        },
      ],
      seedFn: null,
    });
    openApps.push(app);

    const compileRes = await app.handleRequest(
      new Request("http://demo.local/api/compile", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          file: "patterns/playground.tsx",
          sourceText: CUSTOM_NOTES_PATTERN_TSX,
        }),
      }),
    );
    expect(compileRes.status).toBe(200);
    const compiled = await compileRes.json();
    expect(compiled.ok).toBe(true);
    expect(compiled.bundle.legacyNodes).toEqual([]);
    expect(
      compiled.verifications.every((v: { readonly ok: boolean }) => v.ok),
    ).toBe(true);
  });

  it("boots all four default pure-TSX spaces, seeds starter records via .wasm handlers, and evaluates live surfaces with CFC isolation", async () => {
    // Exercises the default DEMO_PATTERN_SPACES (profiles, fabrichat, topics,
    // lunch-poll) end-to-end through HTTP routes without any custom overrides.

    const app = await CompiledRuntimeDemoApp.create({
      preloadLocalTopicsSnapshot: false,
    });
    openApps.push(app);

    const bootRes = await app.handleRequest(
      new Request("http://demo.local/api/bootstrap"),
    );
    expect(bootRes.status).toBe(200);
    const boot = await bootRes.json();
    expect(boot.compilationStats).toHaveLength(4);
    for (const stat of boot.compilationStats) {
      expect(stat.allFunctionsVerified).toBe(true);
      expect(stat.legacyNodeCount).toBe(0);
    }

    // 1. Profiles: Bob sees his private inbox offer; Alice sees 0 inbox offers.
    const bobProfiles = await (
      await app.handleRequest(
        new Request(
          "http://demo.local/api/spaces/profiles/surface?viewer=bob&rowMode=cleared",
        ),
      )
    ).json();
    expect(bobProfiles.ok).toBe(true);
    expect(bobProfiles.snapshot.views.allProfilesView.records).toHaveLength(3);
    expect(bobProfiles.snapshot.views.inboxView.records).toHaveLength(1);

    const aliceProfiles = await (
      await app.handleRequest(
        new Request(
          "http://demo.local/api/spaces/profiles/surface?viewer=alice&rowMode=cleared",
        ),
      )
    ).json();
    expect(aliceProfiles.snapshot.views.inboxView.records).toHaveLength(0);

    // 2. Topics: Alice (team-eng) sees 3 topics; Charlie sees only 2 public topics.
    const aliceTopics = await (
      await app.handleRequest(
        new Request(
          "http://demo.local/api/spaces/topics/surface?viewer=alice&rowMode=cleared",
        ),
      )
    ).json();
    expect(aliceTopics.snapshot.views.activeTopicsWindow.records).toHaveLength(
      3,
    );

    const charlieTopics = await (
      await app.handleRequest(
        new Request(
          "http://demo.local/api/spaces/topics/surface?viewer=charlie&rowMode=cleared",
        ),
      )
    ).json();
    expect(
      charlieTopics.snapshot.views.activeTopicsWindow.records,
    ).toHaveLength(2);

    // 3. LunchPoll: Ranked options and winner computed purely by DemandIvmEngine.
    const pollSurface = await (
      await app.handleRequest(
        new Request(
          "http://demo.local/api/spaces/lunch-poll/surface?viewer=alice&rowMode=cleared",
        ),
      )
    ).json();
    expect(pollSurface.snapshot.views.rankedOptionsView.records).toHaveLength(
      3,
    );
    expect(pollSurface.snapshot.views.rankedOptionsView.records[0].title).toBe(
      "Hinode Ramen Bar",
    );
    expect(pollSurface.snapshot.views.pollWinnerView.records[0].title).toBe(
      "Hinode Ramen Bar",
    );

    // 4. FabriChat: Alice sees both General + Core Security rooms; Charlie sees only General.
    const aliceChat = await (
      await app.handleRequest(
        new Request(
          "http://demo.local/api/spaces/fabrichat/surface?viewer=alice&rowMode=cleared",
        ),
      )
    ).json();
    expect(aliceChat.snapshot.views.visibleRoomsView.records).toHaveLength(2);
    expect(
      aliceChat.snapshot.views.roomMainMessagesView.records.length,
    ).toBeGreaterThanOrEqual(2);

    const charlieChat = await (
      await app.handleRequest(
        new Request(
          "http://demo.local/api/spaces/fabrichat/surface?viewer=charlie&rowMode=cleared",
        ),
      )
    ).json();
    expect(charlieChat.snapshot.views.visibleRoomsView.records).toHaveLength(1);

    // 5. Verify compiled JSX `.length` condition (FabriChat reaction badges) and
    // boolean comparison argument lowering (`submitTopic` `isTeamOnly`).
    const findActionByHandler = (
      node: UiNode | null | undefined,
      handlerName: string,
    ):
      | Extract<UiActionSpec, { readonly kind: "dispatchHandler" }>
      | undefined => {
      if (!node) return undefined;
      if (node.kind === "element") {
        for (const act of [node.onClick, node.onSubmit]) {
          if (
            act?.kind === "dispatchHandler" &&
            act.handlerName === handlerName
          ) {
            return act;
          }
        }
        for (const child of node.children) {
          const found = findActionByHandler(child, handlerName);
          if (found) return found;
        }
      } else if (node.kind === "cond") {
        for (
          const child of [
            ...(node.thenChildren ?? []),
            ...(node.elseChildren ?? []),
          ]
        ) {
          const found = findActionByHandler(child, handlerName);
          if (found) return found;
        }
      } else if (node.kind === "repeat") {
        for (
          const child of [
            ...(node.children ?? []),
            ...(node.emptyChildren ?? []),
          ]
        ) {
          const found = findActionByHandler(child, handlerName);
          if (found) return found;
        }
      }
      return undefined;
    };

    const submitTopicAction = findActionByHandler(
      aliceTopics.snapshot.uiTree,
      "submitTopic",
    );
    expect(submitTopicAction).toBeDefined();
    const uiEvalCtx = {
      uiState: {
        newTopicTitle: "UI Lowered Topic",
        newTopicBody: "Testing bool arg lowering",
        newTopicTeamOnly: "false",
      },
    };
    const loweredArgs: Record<string, unknown> = {};
    for (const [k, expr] of Object.entries(submitTopicAction!.args)) {
      loweredArgs[k] = evaluateUiValueExpr(expr, uiEvalCtx);
    }
    expect(loweredArgs.isTeamOnly).toBe(false);

    const submitRes = await app.handleRequest(
      new Request("http://demo.local/api/spaces/topics/handlers/submitTopic", {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({
          callerDid: "alice",
          rowMode: "cleared",
          args: loweredArgs,
        }),
      }),
    );
    expect(submitRes.status).toBe(200);

    const reactedMsg = aliceChat.snapshot.views.roomMainMessagesView.records
      .find(
        (r: { readonly reactionsSummary?: string }) =>
          typeof r.reactionsSummary === "string" &&
          r.reactionsSummary.length > 0,
      );
    expect(reactedMsg).toBeDefined();
    expect(
      evaluateUiCondExpr(
        {
          kind: "cmp",
          op: "gt",
          lhs: {
            kind: "length",
            target: { kind: "field", itemVar: "m", field: "reactionsSummary" },
          },
          rhs: { kind: "literal", value: 0 },
        },
        { uiState: {}, items: { m: reactedMsg } },
      ),
    ).toBe(true);
  });
});

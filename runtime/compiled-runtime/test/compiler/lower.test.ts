import { expect } from "@std/expect";
import { describe, it } from "@std/testing/bdd";

import { compilePatternSource } from "../../src/compiler/mod.ts";
import {
  bindUiState,
  callerHasClearance,
  defineConfClass,
  defineHandler,
  defineRelation,
  defineView,
  defineWishRelation,
  f64ToI64,
  i64ToF64,
  regexMatch,
  scan,
  setUiState,
  strCodepointSlice,
  strGraphemeAt,
  strGraphemeCount,
  strIndexOf,
  strReplaceAll,
  uiState,
  viewCount,
} from "../../src/stdlib/pattern-dsl.ts";
import type { CapabilityRef, StoredTuple } from "../../src/types.ts";
import {
  encodeBinaryTuple,
  isCapabilityRef,
  WasmCoreEngine,
} from "../../src/vm/mod.ts";

describe("lower", () => {
  describe("compilePatternSource()", () => {
    it("lowers relations, aspects, query operators, SSA functions, surfaces, and rules into a deterministic PlanBundle", () => {
      const source = `
        interface Task {
          id: string;
          title: string;
          priority: bigint;
          done: boolean;
          avatarUrl: string;
          ownerCap: CapabilityRef;
        }

        const Tasks = defineRelation<Task>("tasks", {
          primaryKey: "id",
        });

        const AuditedNotes = defineAspect("audited_notes", {
          skipPolicy: "audited",
          sharedPartitionMaxExistenceConfId: 2,
          columns: {
            note: "utf8",
            score: "i64",
          },
        });

        const activeTasks = scan(Tasks)
          .filter((t) => t.id === "root")
          .withAspects([AuditedNotes], {
            cardinality: "one",
            acceptScope: "spaceOwner",
            rowMode: "cleared",
          })
          .topK({ orderBy: "priority", direction: "desc", limit: 25 });

        const noteCounts = scan(Tasks)
          .withAspect(AuditedNotes, { rowMode: "cleared" })
          .aggregate({ groupBy: ["done"], op: "count", rowMode: "cleared" });

        const upsertTask = handler((ev) => {
          const existing = Tasks.get(ev.id);
          const seq = existing.priority + 1;
          if (existing.done) {
            Tasks.set(ev.id, { title: ev.title, priority: seq });
          } else {
            Tasks.set(ev.id, { title: "fallback", priority: seq });
          }
          return seq;
        });

        defineRule("sync_rule", {
          sponsorDid: "did:key:alice",
          trigger: activeTasks,
          wakeMode: "coalesce",
          handler: upsertTask,
          maxHops: 4,
          fuelBudgetPerWindow: 8000,
        });

        export default pattern(() => {
          return (
            <TrustedSurface id="task-board" source={activeTasks}>
              <img src={activeTasks.avatarUrl} />
              <span>{activeTasks.title}</span>
              <input $value={draftTitle} />
              <Companion edge="profile" space="did:key:bob" source={noteCounts} />
            </TrustedSurface>
          );
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/task-board.tsx",
        sourceText: source,
      });
      const bundleAgain = compilePatternSource({
        file: "patterns/examples/task-board.tsx",
        sourceText: source,
      });

      expect(bundle.planHash).toMatch(/^blake3:[0-9a-f]{64}$/);
      expect(bundle.planHash).toBe(bundleAgain.planHash);
      expect(bundle.patternName).toBe("task-board");
      expect(bundle.relations.length).toBe(2);
      expect(bundle.relations[0].tableKind).toBe("relation");
      expect(bundle.relations[0].skipPolicy).toBe("forbidden");
      expect(bundle.relations[1].tableKind).toBe("statement");
      expect(bundle.relations[1].skipPolicy).toBe("audited");
      expect(bundle.relations[1].sharedPartitionMaxExistenceConfId).toBe(2);

      const opKinds = bundle.operators.map((op) => op.kind);
      expect(opKinds).toContain("scan");
      expect(opKinds).toContain("filter");
      expect(opKinds).toContain("left_aspect_join");
      expect(opKinds).toContain("top_k");
      expect(opKinds).toContain("aggregate");

      const handlerFn = bundle.functions.find((fn) => fn.name === "upsertTask");
      expect(handlerFn).toBeDefined();
      expect(handlerFn?.role).toBe("handler");
      expect(handlerFn?.declaredReadRelations).toEqual([1]);
      expect(handlerFn?.declaredWriteRelations).toEqual([1]);

      const ops = handlerFn?.instructions.map((ins) => ins.op) ?? [];
      expect(ops).toContain("read_tuple");
      expect(ops).toContain("tuple_get");
      expect(ops).toContain("add_i64");
      expect(ops).toContain("write_tuple");
      expect(ops).toContain("pc_push");
      expect(ops).toContain("pc_pop");
      expect(ops).toContain("ret");

      const trustedSurface = bundle.surfaces.find((s) => s.trusted);
      expect(trustedSurface).toBeDefined();
      expect(trustedSurface?.surfaceId).toBe("task-board");
      expect(trustedSurface?.htmlTemplate).toContain("data-cf-slot");
      expect(trustedSurface?.slotBindings.map((b) => b.sinkClass)).toEqual([
        "remote_load",
        "display",
      ]);
      expect(trustedSurface?.userInputSlots).toEqual(["draftTitle"]);
      expect(trustedSurface?.firstScreenCompanionEdges.length).toBe(1);
      expect(trustedSurface?.firstScreenCompanionEdges[0].edgeName).toBe(
        "profile",
      );

      expect(bundle.rules.length).toBe(1);
      expect(bundle.rules[0].handlerFn).toBe("upsertTask");
      expect(bundle.rules[0].sponsorDid).toBe("did:key:alice");

      expect(bundle.diagnostics.filter((d) => d.severity === "error")).toEqual(
        [],
      );
    });

    it("emits UNSAFE_SKIP_POLICY error when cleared rowMode targets a forbidden aspect", () => {
      const source = `
        const Items = defineRelation("items", {
          primaryKey: "id",
          columns: { id: "utf8", owner: "cap" },
        });
        const SecretTags = defineAspect("secret_tags", {
          skipPolicy: "forbidden",
          columns: { tag: "utf8" },
        });

        const view = scan(Items).withAspect(SecretTags, { rowMode: "cleared" });
        const countCleared = scan(Items)
          .withAspect(SecretTags, { rowMode: "fail" })
          .clearedCount();
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/unsafe-skip.ts",
        sourceText: source,
      });

      const unsafe = bundle.diagnostics.filter(
        (d) => d.code === "UNSAFE_SKIP_POLICY",
      );
      expect(unsafe.length).toBe(2);
      for (const diag of unsafe) {
        expect(diag.severity).toBe("error");
      }
    });

    it("emits REACTIVE_WRITE_FORBIDDEN error when a computed callback mutates a cell", () => {
      const source = `
        const Tasks = defineRelation("tasks", {
          primaryKey: "id",
          columns: { id: "utf8", title: "utf8" },
        });
        const badDerived = computed(() => {
          Tasks.set("1", { title: "oops" });
          return 1;
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/reactive-write.ts",
        sourceText: source,
      });

      const writeDiags = bundle.diagnostics.filter(
        (d) => d.code === "REACTIVE_WRITE_FORBIDDEN",
      );
      expect(writeDiags.length).toBe(1);
      expect(writeDiags[0].severity).toBe("error");
    });

    it("emits UNBOUNDED_RESULT and UNINDEXED_SCAN cost-opt-in diagnostics", () => {
      const source = `
        const Tasks = defineRelation("tasks", {
          primaryKey: "id",
          columns: { id: "utf8", status: "utf8", title: "utf8" },
        });
        const unindexed = scan(Tasks).filter((t) => t.status === "open");
        const fullSort = scan(Tasks).orderBy("title", "asc");
        export default pattern(() => <ul>{unindexed.map((t) => <li>{t.title}</li>)}</ul>);
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/cost-diags.tsx",
        sourceText: source,
      });

      const unindexedDiags = bundle.diagnostics.filter(
        (d) => d.code === "UNINDEXED_SCAN",
      );
      const unboundedDiags = bundle.diagnostics.filter(
        (d) => d.code === "UNBOUNDED_RESULT",
      );
      expect(unindexedDiags.length).toBe(1);
      expect(unindexedDiags[0].severity).toBe("cost-opt-in");
      expect(unboundedDiags.length).toBeGreaterThanOrEqual(2);
      for (const diag of unboundedDiags) {
        expect(diag.severity).toBe("cost-opt-in");
      }
    });

    it("wraps unlowerable dynamic callbacks in LegacyCompartmentNode with LEGACY_COMPARTMENT diagnostic", () => {
      const source = `
        const Tasks = defineRelation("tasks", {
          primaryKey: "id",
          columns: { id: "utf8", score: "f64" },
        });
        const rollScore = action((ev) => {
          Tasks.set(ev.id, { score: Math.random() });
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/legacy-wrap.ts",
        sourceText: source,
      });

      expect(bundle.legacyNodes.length).toBe(1);
      expect(bundle.legacyNodes[0].reason).toBe("math-random");
      expect(bundle.legacyNodes[0].inputRelations).toEqual([1]);
      expect(bundle.legacyNodes[0].outputRelations).toEqual([1]);

      const legacyDiags = bundle.diagnostics.filter(
        (d) => d.code === "LEGACY_COMPARTMENT",
      );
      expect(legacyDiags.length).toBe(1);
      expect(legacyDiags[0].severity).toBe("cost-opt-in");
    });

    it("compiles real Common Fabric pattern<Input, Output> schemas, wish edges, handlers, and reviewed cf-* surfaces into WASM-verified bundles", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const cfSource = `
        import {
          action,
          computed,
          Default,
          handler,
          NAME,
          WriteAuthorizedBy,
          pattern,
          PerSession,
          UI,
          wish,
          Writable,
        } from "commonfabric";

        export const REVIEWED_SURFACE = "ReviewedPanelSurface";
        export const REVIEWED_ACTION = "ReviewedSave";

        export interface PollItem {
          id: string;
          title: string;
          updatedAt: number;
        }

        export interface CrossrefItem {
          id: string;
          sourceId: string;
          targetId: string;
        }

        export interface DemoPatternInput {
          bio: WriteAuthorizedBy<Writable<string | Default<string, "">>>;
          items: Writable<PollItem[] | Default<PollItem[], []>>;
          crossrefs: Statement<CrossrefItem[] | Default<CrossrefItem[], []>>;
          draftTitle: PerSession<string | Default<string, "">>;
        }

        export interface DemoPatternOutput {
          items: PollItem[];
          topItems: PollItem[];
        }

        const saveBio = handler<{ bio: string }, { bio: Writable<string> }>(
          (event, state) => {
            state.bio.set(event.bio.trim());
          },
        );

        const addItem = action<{ id: string; title: string }, void>((event) => {
          const ts = Date.now();
          items.push({
            id: event.id,
            title: event.title.trim(),
            updatedAt: ts,
          });
        });

        export default pattern<DemoPatternInput, DemoPatternOutput>(({
          bio,
          items,
          crossrefs,
          draftTitle,
        }) => {
          const profileWish = wish({ query: "#profile" });
          const topItems = computed(() =>
            items
              .get()
              .filter((row) => row.title.length > 0)
              .sort((a, b) => b.updatedAt - a.updatedAt)
              .slice(0, 20)
          );

          return {
            [NAME]: "DemoPattern",
            [UI]: (
              <cf-theme>
                <cf-screen
                  data-ui-pattern={REVIEWED_SURFACE}
                  data-ui-action={REVIEWED_ACTION}
                >
                  <cf-profile-badge $profile={profileWish.result} />
                  <cf-input $value={draftTitle} />
                  <cf-textarea $value={bio} />
                  <cf-button onClick={saveBio({ bio })}>Save</cf-button>
                  <cf-button onClick={addItem({ id: "i1", title: draftTitle })}>
                    Add
                  </cf-button>
                  <div>
                    {topItems.map((row) => (
                      <cf-card>
                        <span>{row.title}</span>
                      </cf-card>
                    ))}
                  </div>
                </cf-screen>
              </cf-theme>
            ),
            items,
            topItems,
          };
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/examples/cf-demo.tsx",
        sourceText: cfSource,
      });

      expect(bundle.diagnostics.filter((d) => d.severity === "error")).toEqual(
        [],
      );

      const bioRel = bundle.relations.find((r) => r.name === "bio");
      expect(bioRel?.tableKind).toBe("relation");
      expect(bioRel?.writeAuthorizedPrincipals).toEqual(["owner"]);

      const crossrefsRel = bundle.relations.find((r) => r.name === "crossrefs");
      expect(crossrefsRel?.tableKind).toBe("statement");
      expect(crossrefsRel?.skipPolicy).toBe("audited");

      expect(bundle.relations.some((r) => r.name === "draftTitle")).toBe(false);

      const opKinds = bundle.operators.map((op) => op.kind);
      expect(opKinds).toContain("scan");
      expect(opKinds).toContain("filter");
      expect(opKinds).toContain("top_k");

      const infoDateNow = bundle.diagnostics.filter(
        (d) => d.code === "NON_INCREMENTAL_FALLBACK" && d.severity === "info",
      );
      expect(infoDateNow.length).toBeGreaterThanOrEqual(1);

      expect(bundle.functions.length).toBeGreaterThanOrEqual(2);
      for (const fn of bundle.functions) {
        const verdict = wasmEngine.verifyFunction(fn);
        expect(verdict).toEqual({ ok: true });
      }

      const reviewedSurface = bundle.surfaces.find(
        (s) => s.surfaceId === "ReviewedPanelSurface",
      );
      expect(reviewedSurface).toBeDefined();
      expect(reviewedSurface?.trusted).toBe(true);
      expect(reviewedSurface?.userInputSlots).toContain("draftTitle");
      expect(
        bundle.surfaces.some((s) =>
          s.firstScreenCompanionEdges.some((e) => e.edgeName === "#profile")
        ),
      ).toBe(true);
    });

    it("lowers rich defineRelation and defineStatement metadata, statementKeyColumns, and defineConfClass ceilings", () => {
      const source = `
        const TEAM_CONF = defineConfClass(1, ["team:alpha"]);
        const OWNER_CONF = defineConfClass(2, ["principal:owner"]);

        export const TeamTopics = defineRelation("team_topics", {
          relationId: 10,
          primaryKey: ["spaceId", "id"],
          sharedPartitionMaxExistenceConfId: TEAM_CONF,
          writeAuthorizedPrincipals: ["team:alpha"],
          ownerColumn: "ownerDid",
          recipientColumn: "reviewerDid",
          stampAuthoredByCaller: true,
          stampRepresentsCaller: true,
          columns: {
            spaceId: { kind: "utf8", fieldUid: 101 },
            id: { kind: "utf8", fieldUid: 102 },
            ownerDid: {
              kind: "utf8",
              fieldUid: 103,
              requiredIntegFloor: ["represents-caller"],
            },
            reviewerDid: { kind: "utf8", nullable: true, fieldUid: 104 },
            title: { kind: "utf8", defaultValue: "Untitled", fieldUid: 105 },
            votes: { kind: "i64", defaultValue: 0, fieldUid: 106 },
            pinned: { kind: "bool", defaultValue: false, fieldUid: 107 },
            secretNote: {
              kind: "utf8",
              nullable: true,
              declaredConfId: OWNER_CONF,
              fieldUid: 108,
            },
          },
        });

        export const PrivateInbox = defineRelation("private_inbox", {
          primaryKey: "offerId",
          sharedPartitionMaxExistenceConfId: OWNER_CONF,
          ownerPrincipalSlot: 1,
          recipientPrincipalSlot: 2,
          columns: {
            offerId: "utf8",
            fromDid: "utf8",
            toDid: "utf8",
          },
        });

        export const Crossrefs = defineStatement("crossrefs", {
          relationId: 25,
          primaryKey: "stmtId",
          skipPolicy: "audited",
          announcedAcrossSpaces: true,
          statementKeyColumns: {
            subject: "subjectCap",
            target: "targetCap",
            issuer: "issuerDid",
            id: "stmtId",
            payload: "excerpt",
          },
          columns: {
            stmtId: "utf8",
            subjectCap: "cap",
            targetCap: "cap_compare",
            issuerDid: "utf8",
            excerpt: { kind: "utf8", nullable: true },
          },
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/apps/rich-schema.tsx",
        sourceText: source,
      });

      expect(bundle.legacyNodes).toEqual([]);
      expect(bundle.diagnostics).toEqual([]);
      expect(bundle.confClasses).toEqual([
        { id: 1, atoms: ["team:alpha"] },
        { id: 2, atoms: ["principal:owner"] },
      ]);
      expect(bundle.relations.length).toBe(3);

      const topics = bundle.relations[0];
      expect(topics.relationId).toBe(10);
      expect(topics.tableKind).toBe("relation");
      expect(topics.primaryKeyFieldUids).toEqual([101, 102]);
      expect(topics.sharedPartitionMaxExistenceConfId).toBe(1);
      expect(topics.writeAuthorizedPrincipals).toEqual(["team:alpha"]);
      expect(topics.ownerPrincipalSlot).toBe(2);
      expect(topics.recipientPrincipalSlot).toBe(3);
      expect(topics.stampAuthoredByCaller).toBe(true);
      expect(topics.stampRepresentsCaller).toBe(true);
      expect(topics.columns[2].requiredIntegFloor).toEqual([
        "represents-caller",
      ]);
      expect(topics.columns[4].defaultValue).toBe("Untitled");
      expect(topics.columns[5].defaultValue).toBe(0);
      expect(topics.columns[6].defaultValue).toBe(false);
      expect(topics.columns[7].declaredConfId).toBe(2);
      expect(topics.columns[7].nullable).toBe(true);

      const inbox = bundle.relations[1];
      expect(inbox.relationId).toBe(11);
      expect(inbox.sharedPartitionMaxExistenceConfId).toBe(2);
      expect(inbox.ownerPrincipalSlot).toBe(1);
      expect(inbox.recipientPrincipalSlot).toBe(2);

      const crossrefs = bundle.relations[2];
      expect(crossrefs.relationId).toBe(25);
      expect(crossrefs.tableKind).toBe("statement");
      expect(crossrefs.skipPolicy).toBe("audited");
      expect(crossrefs.announcedAcrossSpaces).toBe(true);
      expect(crossrefs.statementKeyLayout).toEqual({
        subjectSlot: 1,
        targetSlot: 2,
        issuerSlot: 3,
        idSlot: 0,
        payloadSlot: 4,
      });
    });

    it("lowers defineHandler manifests, optional args, let mutations across branches and loops, assertions, tuple ops, and capabilities into WASM-executed TypedSSA", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const source = `
        const PUBLISH_SURFACE = "TopicsPublishSurface";
        const PUBLISH_ACTION = "PublishTopic";
        const WRITER_CONF = defineConfClass(1, ["board:writer"]);

        const Meta = defineRelation("meta", {
          relationId: 1,
          primaryKey: "key",
          columns: {
            key: "utf8",
            adminDid: "utf8",
          },
        });

        const RoomMembers = defineRelation("room_members", {
          relationId: 2,
          primaryKey: "id",
          columns: {
            id: "utf8",
            roomId: "utf8",
            memberDid: "utf8",
            role: "utf8",
          },
        });

        const Counters = defineRelation("counters", {
          relationId: 3,
          primaryKey: "key",
          columns: {
            key: "utf8",
            nextVal: "i64",
          },
        });

        const Topics = defineRelation("topics", {
          relationId: 4,
          primaryKey: "id",
          stampAuthoredByCaller: true,
          columns: {
            id: "utf8",
            shortId: "utf8",
            title: "utf8",
            subtitle: { kind: "utf8", nullable: true },
            body: "utf8",
            authorDid: "utf8",
            authorTag: "utf8",
            mentionCount: "i64",
            cellCap: "cap",
            deletedAt: { kind: "utf8", nullable: true },
          },
        });

        const Crossrefs = defineStatement("crossrefs", {
          relationId: 5,
          primaryKey: "id",
          skipPolicy: "audited",
          columns: {
            id: "utf8",
            sourceCap: "cap",
            targetShortId: "utf8",
            targetNum: "i64",
          },
        });

        const Reactions = defineStatement("reactions", {
          relationId: 6,
          primaryKey: "id",
          skipPolicy: "audited",
          columns: {
            id: "utf8",
            topicId: "utf8",
            emoji: "utf8",
            steps: "i64",
          },
        });

        export const publishTopic = defineHandler(
          "publishTopic",
          {
            params: [
              { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
              { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
              { name: "title", kind: "utf8" },
              { name: "body", kind: "utf8" },
              { name: "subtitle", kind: "utf8", optional: true },
              { name: "agentName", kind: "utf8", optional: true },
            ],
            returnType: "utf8",
            maxFuel: 30000,
            trustedSurface: {
              surfaceId: PUBLISH_SURFACE,
              actionId: PUBLISH_ACTION,
            },
            requiredIntegFloor: ["verified-caller"],
            requiredClearanceConfId: WRITER_CONF,
            authoredByTupleChecks: [
              { relation: Topics, keyParam: "callerDid" },
            ],
            ownerKeyParam: "callerDid",
          },
          ({ callerDid, spaceDid, title, body, subtitle, agentName }) => {
            const cleanTitle = strTrim(title);
            assert(cleanTitle.length > 0, "EMPTY_TITLE", "Topic title required");

            let seqNum = 1;
            if (Counters.has("topic_seq")) {
              const cur = Counters.get("topic_seq");
              seqNum = cur.nextVal + 1;
            }
            Counters.set("topic_seq", { key: "topic_seq", nextVal: seqNum });

            const shortNumText = i64ToUtf8(seqNum);
            const shortId = "top/" + shortNumText;

            const writeCap = mintCap(spaceDid, "topic", "write");
            const readCap = capNarrow(writeCap, "read");
            const cmpCap = capNarrow(readCap, "compare");
            assert(capEq(writeCap, cmpCap), "CAP_MISMATCH", "Capability identity mismatch");
            assert(
              capTargetSpace(readCap) === spaceDid,
              "SPACE_MISMATCH",
              "Capability target space mismatch",
            );
            const entityId = capHandleId(writeCap);

            let resolvedAuthor = callerDid;
            let authorTag = "person:" + callerDid;
            if (!isNull(agentName)) {
              authorTag = "agent:" + agentName.trim().toLowerCase();
            }

            const allMentions = regexExtractAll(body, "/@top\\\\/[0-9]+/g");
            const totalMentions = strSplitCount(allMentions, "\\n");
            let mentionCount = 0;
            for (let i = 0; i < totalMentions; i++) {
              const rawMention = strSplitAt(allMentions, "\\n", i);
              const numPart = rawMention.slice(5);
              const parsedTargetNum = utf8ToI64(numPart);
              const edgeId = entityId + ":ref:" + i64ToUtf8(i);
              Crossrefs.set(edgeId, {
                id: edgeId,
                sourceCap: cmpCap,
                targetShortId: "top/" + numPart,
                targetNum: parsedTargetNum,
              });
              mentionCount += 1;
            }

            if (subtitle !== null) {
              Topics.set(entityId, {
                id: entityId,
                shortId,
                title: cleanTitle,
                subtitle: subtitle.trim(),
                body,
                authorDid: resolvedAuthor,
                authorTag,
                mentionCount,
                cellCap: readCap,
              });
            } else {
              Topics.set(entityId, {
                id: entityId,
                shortId,
                title: cleanTitle,
                body,
                authorDid: resolvedAuthor,
                authorTag,
                mentionCount,
                cellCap: readCap,
              });
            }

            return shortId;
          },
        );

        export const reactToTopic = defineHandler(
          "reactToTopic",
          {
            params: [
              { name: "callerDid", kind: "utf8", systemBinding: "callerDid" },
              { name: "topicKey", kind: "utf8" },
              { name: "emoji", kind: "utf8" },
              { name: "retract", kind: "bool" },
            ],
            returnType: "utf8",
          },
          (callerDid, topicKey, emoji, retract) => {
            if (
              !(
                strGraphemeCount(emoji) === 1 &&
                regexMatch(emoji, "^\\\\p{Extended_Pictographic}")
              )
            ) {
              throw new Error("INVALID_EMOJI: single emoji required");
            }
            assert(Topics.has(topicKey), "TOPIC_NOT_FOUND", "Unknown topic");
            const row = Topics.get(topicKey);
            assert(isNull(row.deletedAt), "TOPIC_DELETED", "Topic was deleted");

            let label = "no-sub";
            if (row.subtitle !== null) {
              label = row.subtitle;
            }

            let steps = 0;
            while (steps < 3) {
              steps = steps + 1;
            }

            const reactionId = topicKey + ":" + callerDid + ":" + emoji;
            if (retract) {
              Reactions.delete(reactionId);
              return "retracted:" + label;
            }
            Reactions.set(reactionId, {
              id: reactionId,
              topicId: topicKey,
              emoji,
              steps,
            });
            return "reacted:" + label + ":" + i64ToUtf8(steps);
          },
        );
      `;

      const bundle = compilePatternSource({
        file: "patterns/apps/topics-handlers.tsx",
        sourceText: source,
      });

      expect(bundle.legacyNodes).toEqual([]);
      expect(bundle.diagnostics).toEqual([]);
      expect(bundle.handlers?.length).toBe(2);

      const publishManifest = bundle.handlers?.find((h) =>
        h.name === "publishTopic"
      );
      expect(publishManifest).toEqual({
        name: "publishTopic",
        ssaFunctionName: "publishTopic",
        params: [
          {
            name: "callerDid",
            kind: "utf8",
            optional: false,
            systemBinding: "callerDid",
          },
          {
            name: "spaceDid",
            kind: "utf8",
            optional: false,
            systemBinding: "spaceDid",
          },
          { name: "title", kind: "utf8", optional: false },
          { name: "body", kind: "utf8", optional: false },
          { name: "subtitle", kind: "utf8", optional: true },
          { name: "agentName", kind: "utf8", optional: true },
        ],
        trustedSurface: {
          surfaceId: "TopicsPublishSurface",
          actionId: "PublishTopic",
        },
        requiredIntegFloor: ["verified-caller"],
        requiredClearanceConfId: 1,
        authoredByTupleChecks: [{ relationId: 4, keyParam: "callerDid" }],
        ownerKeyParam: "callerDid",
      });

      for (const fn of bundle.functions) {
        expect(wasmEngine.verifyFunction(fn)).toEqual({ ok: true });
      }

      const publishFn = bundle.functions.find((f) =>
        f.name === "publishTopic"
      )!;
      expect(publishFn.role).toBe("handler");
      expect(publishFn.maxFuel).toBe(30000);
      expect(publishFn.declaredReadRelations).toEqual([3]);
      expect(publishFn.declaredWriteRelations).toEqual([3, 4, 5]);

      // 1. Blank title fails precondition via `assert_true` with zero side effects.
      const blankOut = wasmEngine.executeFunction({
        func: publishFn,
        eventId: "ev-blank",
        commitSeq: 1,
        args: [
          { confId: 0, integId: 1, value: "did:key:alice" },
          { confId: 0, integId: 1, value: "did:key:space-1" },
          { confId: 0, integId: 1, value: "   " },
          { confId: 0, integId: 1, value: "Body" },
          { confId: 0, integId: 1, value: null },
          { confId: 0, integId: 1, value: null },
        ],
      });
      expect(blankOut.ok).toBe(false);
      expect(blankOut.fault).toEqual({
        code: "EMPTY_TITLE",
        message: "Topic title required",
      });
      expect(blankOut.writtenTuples).toEqual([]);

      // 2. First publish with omitted optional params (`null`) allocates `top/1`,
      // mints capability, deduplicates `@top/N` mentions, and fills nullable slots.
      const store = new Map<string, StoredTuple>();
      const firstPub = wasmEngine.executeFunction({
        func: publishFn,
        eventId: "ev-pub-1",
        commitSeq: 10,
        args: [
          { confId: 0, integId: 7, value: "did:key:alice" },
          { confId: 0, integId: 1, value: "did:key:space-1" },
          { confId: 0, integId: 7, value: "  First Topic  " },
          {
            confId: 0,
            integId: 7,
            value: "References @top/4 and @top/12 plus duplicate @top/4.",
          },
          { confId: 0, integId: 7, value: null },
          { confId: 0, integId: 7, value: null },
        ],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(firstPub.ok).toBe(true);
      expect(firstPub.returnValue?.value).toBe("top/1");
      for (const written of firstPub.writtenTuples) {
        store.set(`${written.relationId}:${written.primaryKey}`, written);
      }

      const topicTuples = firstPub.writtenTuples.filter((t) =>
        t.relationId === 4
      );
      expect(topicTuples.length).toBe(1);
      const topic1 = topicTuples[0];
      expect(topic1.primaryKey).toMatch(/^of:fid1:[0-9a-f]{32}$/);
      expect(topic1.values.length).toBe(10);
      expect(topic1.values[0]).toBe(topic1.primaryKey);
      expect(topic1.values[1]).toBe("top/1");
      expect(topic1.values[2]).toBe("First Topic");
      expect(topic1.values[3]).toBeNull();
      expect(topic1.values[5]).toBe("did:key:alice");
      expect(topic1.values[6]).toBe("person:did:key:alice");
      expect(topic1.values[7]).toBe(2n);
      expect(isCapabilityRef(topic1.values[8])).toBe(true);
      expect((topic1.values[8] as CapabilityRef).right).toBe("read");
      expect((topic1.values[8] as CapabilityRef).handleId).toBe(
        topic1.primaryKey,
      );
      expect(topic1.values[9]).toBeNull();
      // Caller integrity (`7`) is preserved through `let resolvedAuthor` copy.
      expect(topic1.slots[5].integId).toBe(7);

      const crossrefTuples = firstPub.writtenTuples.filter((t) =>
        t.relationId === 5
      );
      expect(crossrefTuples.length).toBe(2);
      expect(crossrefTuples[0].values[2]).toBe("top/4");
      expect(crossrefTuples[0].values[3]).toBe(4n);
      expect(crossrefTuples[1].values[2]).toBe("top/12");
      expect(crossrefTuples[1].values[3]).toBe(12n);

      // 3. Second publish with populated optional params reads persisted counter via
      // `tupleResolver` (`NeedsTuple` -> `top/2`).
      const secondPub = wasmEngine.executeFunction({
        func: publishFn,
        eventId: "ev-pub-2",
        commitSeq: 11,
        args: [
          { confId: 0, integId: 7, value: "did:key:bob" },
          { confId: 0, integId: 1, value: "did:key:space-1" },
          { confId: 0, integId: 7, value: "Second Topic" },
          { confId: 0, integId: 7, value: "No mentions here." },
          { confId: 0, integId: 7, value: "  Architecture RFC  " },
          { confId: 0, integId: 7, value: "  ReviewBot  " },
        ],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(secondPub.ok).toBe(true);
      expect(secondPub.returnValue?.value).toBe("top/2");
      for (const written of secondPub.writtenTuples) {
        store.set(`${written.relationId}:${written.primaryKey}`, written);
      }
      const topic2 = secondPub.writtenTuples.find((t) => t.relationId === 4)!;
      expect(topic2.values[3]).toBe("Architecture RFC");
      expect(topic2.values[5]).toBe("did:key:bob");
      expect(topic2.values[6]).toBe("agent:reviewbot");
      expect(topic2.values[7]).toBe(0n);

      // 4. `reactToTopic` checks `isSingleEmoji`, `tuple_slot_is_null` on `null` vs
      // non-`null` slots without `CapabilityViolation`, `while` loop, and `delete_tuple`.
      const reactFn = bundle.functions.find((f) => f.name === "reactToTopic")!;

      const badEmoji = wasmEngine.executeFunction({
        func: reactFn,
        eventId: "ev-react-bad",
        commitSeq: 12,
        args: [
          { confId: 0, integId: 1, value: "did:key:bob" },
          { confId: 0, integId: 1, value: topic1.primaryKey },
          { confId: 0, integId: 1, value: "thumbsup" },
          { confId: 0, integId: 1, value: false },
        ],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(badEmoji.ok).toBe(false);
      expect(badEmoji.fault).toEqual({
        code: "INVALID_EMOJI",
        message: "single emoji required",
      });

      const reactOnNullSubtitle = wasmEngine.executeFunction({
        func: reactFn,
        eventId: "ev-react-1",
        commitSeq: 13,
        args: [
          { confId: 0, integId: 1, value: "did:key:bob" },
          { confId: 0, integId: 1, value: topic1.primaryKey },
          { confId: 0, integId: 1, value: "👍🏽" },
          { confId: 0, integId: 1, value: false },
        ],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(reactOnNullSubtitle.ok).toBe(true);
      expect(reactOnNullSubtitle.returnValue?.value).toBe(
        "reacted:no-sub:3",
      );
      expect(reactOnNullSubtitle.writtenTuples[0].values[3]).toBe(3n);

      const retractOnPopulatedSubtitle = wasmEngine.executeFunction({
        func: reactFn,
        eventId: "ev-react-2",
        commitSeq: 14,
        args: [
          { confId: 0, integId: 1, value: "did:key:alice" },
          { confId: 0, integId: 1, value: topic2.primaryKey },
          { confId: 0, integId: 1, value: "🎉" },
          { confId: 0, integId: 1, value: true },
        ],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(retractOnPopulatedSubtitle.ok).toBe(true);
      expect(retractOnPopulatedSubtitle.returnValue?.value).toBe(
        "retracted:Architecture RFC",
      );
      expect(retractOnPopulatedSubtitle.deletedKeys).toEqual([
        {
          relationId: 6,
          primaryKey: `${topic2.primaryKey}:did:key:alice:🎉`,
        },
      ]);
    });

    it("lowers defineView pipelines with filter, makeTuple map_project, withAspect, topK, join, aggregate, and distinct into WASM-executed kernels", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const source = `
        const Users = defineRelation("users", {
          relationId: 1,
          primaryKey: "id",
          columns: {
            id: "utf8",
            displayName: "utf8",
          },
        });

        const Messages = defineRelation("messages", {
          relationId: 2,
          primaryKey: "id",
          columns: {
            id: "utf8",
            authorDid: "utf8",
            body: "utf8",
            wordCount: "i64",
            sentAt: "i64",
            msgCap: "cap",
            deletedAt: { kind: "utf8", nullable: true },
          },
        });

        const MessageCards = defineRelation("message_cards", {
          relationId: 3,
          primaryKey: "id",
          columns: {
            id: "utf8",
            authorDid: "utf8",
            preview: "utf8",
            sentAt: "i64",
          },
        });

        const Reactions = defineStatement("reactions", {
          relationId: 4,
          primaryKey: "id",
          skipPolicy: "audited",
          columns: {
            id: "utf8",
            targetCap: "cap",
            emoji: "utf8",
          },
        });

        export const recentCards = defineView(
          "recentCards",
          scan(Messages)
            .filter((row) => isNull(row.deletedAt) && row.body.length > 0)
            .map((row) =>
              makeTuple(MessageCards, row.id, {
                id: row.id,
                authorDid: row.authorDid,
                preview: strToLower(row.body.trim()).slice(0, 11),
                sentAt: row.sentAt,
              })
            )
            .withAspect(Reactions, {
              leftCapColumn: "msgCap",
              cardinality: "many",
              acceptScope: "anySpaceMember",
              rowMode: "cleared",
            })
            .topK("sentAt", "desc", 25),
          {
            keyLookupColumn: "id",
          },
        );

        export const messagesWithUsers = defineView(
          "messagesWithUsers",
          scan(Messages).join(Users, "authorDid", "id"),
        );

        export const authorWordTotals = defineView(
          "authorWordTotals",
          scan(Messages).aggregate({
            groupBy: ["authorDid"],
            kind: "sum_i64",
            valueColumn: "wordCount",
            rowMode: "fail",
          }),
        );

        export const distinctAuthors = defineView(
          "distinctAuthors",
          scan(Messages).distinct(["authorDid"]),
        );

        export default pattern(() => {
          const seedMessage = defineHandler(
            "seedMessage",
            {
              params: [
                { name: "spaceDid", kind: "utf8", systemBinding: "spaceDid" },
                { name: "authorDid", kind: "utf8" },
                { name: "body", kind: "utf8" },
                { name: "wordCount", kind: "i64" },
                { name: "sentAt", kind: "i64" },
                { name: "deletedAt", kind: "utf8", optional: true },
              ],
              returnType: "utf8",
            },
            ({ spaceDid, authorDid, body, wordCount, sentAt, deletedAt }) => {
              const cap = mintCap(spaceDid, "msg", "read");
              const id = capHandleId(cap);
              if (!isNull(deletedAt)) {
                Messages.set(id, {
                  id,
                  authorDid,
                  body,
                  wordCount,
                  sentAt,
                  msgCap: cap,
                  deletedAt,
                });
              } else {
                Messages.set(id, {
                  id,
                  authorDid,
                  body,
                  wordCount,
                  sentAt,
                  msgCap: cap,
                });
              }
              return id;
            },
          );

          return (
            <TrustedSurface id="chat-cards" source={recentCards}>
              <span>{recentCards.preview}</span>
            </TrustedSurface>
          );
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/system/chat-views.tsx",
        sourceText: source,
      });

      expect(bundle.legacyNodes).toEqual([]);
      expect(bundle.diagnostics).toEqual([]);
      expect(bundle.handlers?.length).toBe(1);
      expect(bundle.views?.length).toBe(4);

      for (const fn of bundle.functions) {
        expect(wasmEngine.verifyFunction(fn)).toEqual({ ok: true });
      }

      const cardsView = bundle.views?.find((v) => v.name === "recentCards")!;
      expect(cardsView.baseRelationId).toBe(2);
      expect(cardsView.outputColumns.map((c) => c.name)).toEqual([
        "id",
        "authorDid",
        "preview",
        "sentAt",
      ]);
      expect(cardsView.keyLookupSlot).toBe(0);

      const joinedView = bundle.views?.find((v) =>
        v.name === "messagesWithUsers"
      )!;
      expect(joinedView.baseRelationId).toBe(2);
      expect(joinedView.outputColumns.map((c) => c.name)).toEqual([
        "id",
        "authorDid",
        "body",
        "wordCount",
        "sentAt",
        "msgCap",
        "deletedAt",
        "users_id",
        "displayName",
      ]);

      const aggView = bundle.views?.find((v) => v.name === "authorWordTotals")!;
      expect(aggView.outputColumns.map((c) => c.name)).toEqual([
        "authorDid",
        "sum",
      ]);
      const aggOp = bundle.operators.find((op) =>
        op.operatorId === aggView.rootOperatorId
      );
      expect(aggOp).toMatchObject({
        kind: "aggregate",
        groupBySlots: [1],
        aggKind: "sum_i64",
        valueSlot: 3,
        rowMode: "fail",
      });

      const distinctView = bundle.views?.find((v) =>
        v.name === "distinctAuthors"
      )!;
      expect(distinctView.outputColumns.map((c) => c.name)).toEqual([
        "authorDid",
      ]);

      const surface = bundle.surfaces.find((s) => s.surfaceId === "chat-cards");
      expect(surface?.sourceOperatorId).toBe(cardsView.rootOperatorId);
      expect(surface?.slotBindings[0].slotId).toBe(2);

      // Produce live and soft-deleted `Messages` tuples via WASM `seedMessage`,
      // then execute the `.filter` and `.map` `TypedSsaFunction` kernels on them!
      const seedFn = bundle.functions.find((f) => f.name === "seedMessage")!;
      const liveSeed = wasmEngine.executeFunction({
        func: seedFn,
        eventId: "ev-msg-live",
        commitSeq: 1,
        args: [
          { confId: 0, integId: 1, value: "did:key:room" },
          { confId: 0, integId: 1, value: "did:key:alice" },
          { confId: 0, integId: 1, value: "  HELLO WORLD FROM WASM  " },
          { confId: 0, integId: 1, value: 4n },
          { confId: 0, integId: 1, value: 1000n },
          { confId: 0, integId: 0, value: null },
        ],
      });
      expect(liveSeed.ok).toBe(true);
      const liveTuple = liveSeed.writtenTuples[0];

      const deletedSeed = wasmEngine.executeFunction({
        func: seedFn,
        eventId: "ev-msg-del",
        commitSeq: 2,
        args: [
          { confId: 0, integId: 1, value: "did:key:room" },
          { confId: 0, integId: 1, value: "did:key:bob" },
          { confId: 0, integId: 1, value: "Tombstoned message" },
          { confId: 0, integId: 1, value: 2n },
          { confId: 0, integId: 1, value: 1001n },
          { confId: 0, integId: 1, value: "2026-12-09T12:00:00Z" },
        ],
      });
      expect(deletedSeed.ok).toBe(true);
      const deletedTuple = deletedSeed.writtenTuples[0];

      const emptyBodySeed = wasmEngine.executeFunction({
        func: seedFn,
        eventId: "ev-msg-empty",
        commitSeq: 3,
        args: [
          { confId: 0, integId: 1, value: "did:key:room" },
          { confId: 0, integId: 1, value: "did:key:alice" },
          { confId: 0, integId: 1, value: "" },
          { confId: 0, integId: 1, value: 0n },
          { confId: 0, integId: 1, value: 1002n },
          { confId: 0, integId: 0, value: null },
        ],
      });
      expect(emptyBodySeed.ok).toBe(true);
      const emptyTuple = emptyBodySeed.writtenTuples[0];

      const filterOp = bundle.operators.find((op) => op.kind === "filter")!;
      const mapOp = bundle.operators.find((op) => op.kind === "map_project")!;
      if (filterOp.kind !== "filter" || mapOp.kind !== "map_project") {
        throw new Error("Expected filter and map_project operators");
      }
      const predFn = bundle.functions.find((f) =>
        f.name === filterOp.predicateFn
      )!;
      const projFn = bundle.functions.find((f) => f.name === mapOp.projectFn)!;
      expect(predFn.role).toBe("kernel");
      expect(predFn.paramTypes).toEqual(["tuple"]);
      expect(predFn.returnType).toBe("bool");
      expect(projFn.role).toBe("kernel");
      expect(projFn.paramTypes).toEqual(["tuple"]);
      expect(projFn.returnType).toBe("tuple");

      const livePredOut = wasmEngine.executeFunction({
        func: predFn,
        eventId: "ev-pred-1",
        args: [{ confId: 0, integId: 1, value: liveTuple }],
      });
      expect(livePredOut.ok).toBe(true);
      expect(livePredOut.returnValue?.value).toBe(true);

      const deletedPredOut = wasmEngine.executeFunction({
        func: predFn,
        eventId: "ev-pred-2",
        args: [{ confId: 0, integId: 1, value: deletedTuple }],
      });
      expect(deletedPredOut.ok).toBe(true);
      expect(deletedPredOut.returnValue?.value).toBe(false);

      const emptyPredOut = wasmEngine.executeFunction({
        func: predFn,
        eventId: "ev-pred-3",
        args: [{ confId: 0, integId: 1, value: emptyTuple }],
      });
      expect(emptyPredOut.ok).toBe(true);
      expect(emptyPredOut.returnValue?.value).toBe(false);

      const projOut = wasmEngine.executeFunction({
        func: projFn,
        eventId: "ev-proj-1",
        args: [{ confId: 0, integId: 1, value: liveTuple }],
      });
      expect(projOut.ok).toBe(true);
      const projectedTuple = projOut.returnValue?.value as StoredTuple;
      expect(projectedTuple.relationId).toBe(3);
      expect(projectedTuple.primaryKey).toBe(liveTuple.primaryKey);
      expect(projectedTuple.values).toEqual([
        liveTuple.primaryKey,
        "did:key:alice",
        "hello world",
        1000n,
      ]);
    });

    it("tracks PC confidentiality labels across ternary, short-circuit && / ||, and loops with break/continue/return", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const source = `
        const SECRET_CONF = defineConfClass(1, ["secret:vault"]);

        const Secrets = defineRelation("secrets", {
          relationId: 1,
          primaryKey: "id",
          sharedPartitionMaxExistenceConfId: SECRET_CONF,
          columns: {
            id: "utf8",
            flag: { kind: "bool", declaredConfId: SECRET_CONF },
            limit: { kind: "i64", declaredConfId: SECRET_CONF },
          },
        });

        const PublicLog = defineRelation("public_log", {
          relationId: 2,
          primaryKey: "id",
          sharedPartitionMaxExistenceConfId: 0,
          columns: {
            id: "utf8",
            note: "utf8",
          },
        });

        export const seedSecret = defineHandler(
          "seedSecret",
          {
            params: [
              { name: "id", kind: "utf8" },
              { name: "flag", kind: "bool" },
              { name: "limit", kind: "i64" },
            ],
            returnType: "utf8",
          },
          ({ id, flag, limit }) => {
            Secrets.set(id, { id, flag, limit });
            return id;
          },
        );

        export const leakViaTernary = defineHandler(
          "leakViaTernary",
          {
            params: [{ name: "id", kind: "utf8" }],
            returnType: "utf8",
          },
          ({ id }) => {
            const s = Secrets.get(id);
            const out = s.flag
              ? PublicLog.set("t1", { id: "t1", note: "leaked" })
              : "";
            return out;
          },
        );

        export const leakViaShortCircuitAnd = defineHandler(
          "leakViaShortCircuitAnd",
          {
            params: [{ name: "id", kind: "utf8" }],
            returnType: "bool",
          },
          ({ id }) => {
            const s = Secrets.get(id);
            const ran = s.flag &&
              PublicLog.set("t2", { id: "t2", note: "leaked" }) === "";
            return ran;
          },
        );

        export const leakViaShortCircuitOr = defineHandler(
          "leakViaShortCircuitOr",
          {
            params: [{ name: "id", kind: "utf8" }],
            returnType: "bool",
          },
          ({ id }) => {
            const s = Secrets.get(id);
            const ran = s.flag ||
              PublicLog.set("t3", { id: "t3", note: "leaked" }) === "";
            return ran;
          },
        );

        export const computeSecretLabelAndBalancedLoops = defineHandler(
          "computeSecretLabelAndBalancedLoops",
          {
            params: [
              { name: "id", kind: "utf8" },
              { name: "earlyStop", kind: "bool" },
            ],
            returnType: "utf8",
          },
          ({ id, earlyStop }) => {
            const s = Secrets.get(id);
            const tag = s.flag ? "hot" : "cold";

            let acc = 0;
            for (let i = 0; i < 6; i++) {
              if (i === 1) {
                continue;
              }
              if (earlyStop && i === 4) {
                return tag + ":early:" + i64ToUtf8(acc);
              }
              if (i === 5) {
                break;
              }
              acc += i;
            }

            let w = 0;
            while (w < 4) {
              w += 1;
              if (w === 2) continue;
              if (w === 3) break;
              acc += 10;
            }

            let d = 0;
            do {
              d += 1;
              if (d === 1) continue;
              acc += 100;
              if (d >= 2) break;
            } while (d < 5);

            return tag + ":" + i64ToUtf8(acc);
          },
        );
      `;

      const bundle = compilePatternSource({
        file: "patterns/system/pc-labels.ts",
        sourceText: source,
      });

      expect(bundle.legacyNodes).toEqual([]);
      expect(bundle.diagnostics).toEqual([]);
      for (const fn of bundle.functions) {
        expect(wasmEngine.verifyFunction(fn)).toEqual({ ok: true });
      }

      const ternaryFn = bundle.functions.find((f) =>
        f.name === "leakViaTernary"
      )!;
      const andFn = bundle.functions.find((f) =>
        f.name === "leakViaShortCircuitAnd"
      )!;
      const orFn = bundle.functions.find((f) =>
        f.name === "leakViaShortCircuitOr"
      )!;
      for (const fn of [ternaryFn, andFn, orFn]) {
        const ops = fn.instructions.map((ins) => ins.op);
        expect(ops).toContain("pc_push");
        expect(ops).toContain("pc_pop");
      }

      const seedFn = bundle.functions.find((f) => f.name === "seedSecret")!;
      const seededTrue = wasmEngine.executeFunction({
        func: seedFn,
        eventId: "ev-seed-true",
        commitSeq: 1,
        args: [
          { confId: 0, integId: 1, value: "s-true" },
          { confId: 1, integId: 1, value: true },
          { confId: 1, integId: 1, value: 3n },
        ],
      });
      expect(seededTrue.ok).toBe(true);
      const seededFalse = wasmEngine.executeFunction({
        func: seedFn,
        eventId: "ev-seed-false",
        commitSeq: 2,
        args: [
          { confId: 0, integId: 1, value: "s-false" },
          { confId: 1, integId: 1, value: false },
          { confId: 1, integId: 1, value: 3n },
        ],
      });
      expect(seededFalse.ok).toBe(true);

      const store = new Map<string, StoredTuple>([
        ["1:s-true", seededTrue.writtenTuples[0]],
        ["1:s-false", seededFalse.writtenTuples[0]],
      ]);

      // Secret ternary attempting to write to a public relation is blocked by
      // elevated PC confidentiality (`ConfidentialControlFlowLeak`), never `UnprotectedSecretBranch`.
      const ternaryLeak = wasmEngine.executeFunction({
        func: ternaryFn,
        eventId: "ev-leak-ternary",
        commitSeq: 3,
        args: [{ confId: 0, integId: 1, value: "s-true" }],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(ternaryLeak.ok).toBe(false);
      expect(ternaryLeak.fault?.code).toBe("ConfidentialControlFlowLeak");
      expect(ternaryLeak.writtenTuples).toEqual([]);

      // Secret `&&` attempting to write to a public relation is blocked too.
      const andLeak = wasmEngine.executeFunction({
        func: andFn,
        eventId: "ev-leak-and",
        commitSeq: 4,
        args: [{ confId: 0, integId: 1, value: "s-true" }],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(andLeak.ok).toBe(false);
      expect(andLeak.fault?.code).toBe("ConfidentialControlFlowLeak");
      expect(andLeak.writtenTuples).toEqual([]);

      // Secret `||` attempting to write to a public relation when `s.flag === false`
      // also runs under `s.flag`'s PC label and is blocked.
      const orLeak = wasmEngine.executeFunction({
        func: orFn,
        eventId: "ev-leak-or",
        commitSeq: 5,
        args: [{ confId: 0, integId: 1, value: "s-false" }],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(orLeak.ok).toBe(false);
      expect(orLeak.fault?.code).toBe("ConfidentialControlFlowLeak");
      expect(orLeak.writtenTuples).toEqual([]);

      // Pure secret ternary propagates `confId: 1` to the returned value, and
      // `for` / `while` / `do..while` with `break`, `continue`, and `return` execute cleanly.
      const loopFn = bundle.functions.find((f) =>
        f.name === "computeSecretLabelAndBalancedLoops"
      )!;
      const fullLoopOut = wasmEngine.executeFunction({
        func: loopFn,
        eventId: "ev-loop-full",
        commitSeq: 6,
        args: [
          { confId: 0, integId: 1, value: "s-true" },
          { confId: 0, integId: 1, value: false },
        ],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(fullLoopOut.ok).toBe(true);
      // for: i=0 (+0), i=1 (continue), i=2 (+2), i=3 (+3), i=4 (+4), i=5 (break) => 9
      // while: w=1 (+10), w=2 (continue), w=3 (break) => 19
      // do..while: d=1 (continue), d=2 (+100, break) => 119
      expect(fullLoopOut.returnValue?.value).toBe("hot:119");
      expect(fullLoopOut.returnValue?.confId).toBe(1);

      const earlyOut = wasmEngine.executeFunction({
        func: loopFn,
        eventId: "ev-loop-early",
        commitSeq: 7,
        args: [
          { confId: 0, integId: 1, value: "s-false" },
          { confId: 0, integId: 1, value: true },
        ],
        tupleResolver: (relId, pk) => store.get(`${relId}:${pk}`),
      });
      expect(earlyOut.ok).toBe(true);
      expect(earlyOut.returnValue?.value).toBe("cold:early:5");
      expect(earlyOut.returnValue?.confId).toBe(1);

      // Verify `??`, `&&=`, `||=`, and `do..while` iteration 2+ carry secret PC
      // confidentiality and block public state writes with ConfidentialControlFlowLeak.
      const extraPcSource = `
        const SECRET_CONF = defineConfClass(1, ["user:alice"]);
        const Secrets = defineRelation("secrets", {
          relationId: 1,
          primaryKey: "id",
          columns: {
            id: "utf8",
            flag: { kind: "bool", declaredConf: SECRET_CONF },
            optNote: { kind: "utf8", nullable: true, declaredConf: SECRET_CONF },
          },
        });
        const PublicLog = defineRelation("public_log", {
          relationId: 2,
          primaryKey: "id",
          sharedPartitionMaxExistenceConfId: 0,
          columns: {
            id: "utf8",
            note: "utf8",
          },
        });

        export const leakViaNullishCoalesce = defineHandler(
          "leakViaNullishCoalesce",
          { params: [{ name: "id", kind: "utf8" }], returnType: "utf8" },
          ({ id }) => {
            const s = Secrets.get(id);
            return s.optNote ??
              PublicLog.set("coalesce", { id: "coalesce", note: "leaked" });
          },
        );

        export const leakViaDoWhileSecondIter = defineHandler(
          "leakViaDoWhileSecondIter",
          { params: [{ name: "id", kind: "utf8" }], returnType: "i64" },
          ({ id }) => {
            const s = Secrets.get(id);
            let step = 0;
            do {
              if (step === 1) {
                PublicLog.set("do-iter-2", { id: "do-iter-2", note: "leaked" });
              }
              step = step + 1;
            } while (s.flag && step < 2);
            return step;
          },
        );
      `;
      const extraPcBundle = compilePatternSource({
        file: "patterns/system/pc-extra-guards.ts",
        sourceText: extraPcSource,
      });
      expect(
        extraPcBundle.diagnostics.filter((d) => d.severity === "error"),
      ).toEqual([]);
      for (const fn of extraPcBundle.functions) {
        expect(wasmEngine.verifyFunction(fn)).toEqual({ ok: true });
      }

      const secretNullLogical: Omit<StoredTuple, "encodedBytes"> = {
        relationId: 1,
        descriptorId: 1,
        primaryKey: "s-null",
        createdSeq: 1,
        opIdx: 0,
        updatedSeq: 1,
        header: {
          declaredConfId: 1,
          declaredIntegId: 1,
          derivedConfId: 1,
          derivedIntegId: 1,
          shapeConfId: 0,
          linkCarriedConfId: 0,
        },
        slots: [
          { slotId: 0, confId: 0, integId: 1, lastSlotWriteSeq: 1 },
          { slotId: 1, confId: 1, integId: 1, lastSlotWriteSeq: 1 },
          { slotId: 2, confId: 1, integId: 1, lastSlotWriteSeq: 1 },
        ],
        values: ["s-null", true, null],
      };
      const secretNullRow: StoredTuple = {
        ...secretNullLogical,
        encodedBytes: encodeBinaryTuple(secretNullLogical),
      };
      const coalesceFn = extraPcBundle.functions.find(
        (f) => f.name === "leakViaNullishCoalesce",
      )!;
      const coalesceOut = wasmEngine.executeFunction({
        func: coalesceFn,
        eventId: "ev-pc-coalesce",
        commitSeq: 10,
        args: [{ confId: 0, integId: 1, value: "s-null" }],
        tupleResolver: () => secretNullRow,
      });
      expect(coalesceOut.ok).toBe(false);
      expect(coalesceOut.fault?.code).toBe("ConfidentialControlFlowLeak");
      expect(coalesceOut.writtenTuples).toEqual([]);

      const doWhileFn = extraPcBundle.functions.find(
        (f) => f.name === "leakViaDoWhileSecondIter",
      )!;
      const doWhileOut = wasmEngine.executeFunction({
        func: doWhileFn,
        eventId: "ev-pc-dowhile",
        commitSeq: 11,
        args: [{ confId: 0, integId: 1, value: "s-null" }],
        tupleResolver: () => secretNullRow,
      });
      expect(doWhileOut.ok).toBe(false);
      expect(doWhileOut.fault?.code).toBe("ConfidentialControlFlowLeak");
      expect(doWhileOut.writtenTuples).toEqual([]);
    });

    it("lowers modulo % / %= (rem_i64) and mixed i64/f64 promotion (i64_to_f64, lt_f64, le_f64, eq) into WASM-executed TypedSSA", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const source = `
        export const evalMixedMath = defineHandler(
          "evalMixedMath",
          {
            params: [
              { name: "whole", kind: "i64" },
              { name: "frac", kind: "f64" },
            ],
            returnType: "i64",
          },
          ({ whole, frac }) => {
            assert(1 + 0.5 === 1.5, "ADD_MIXED", "1 + 0.5 must equal 1.5");
            assert(5 - 1.25 === 3.75, "SUB_MIXED", "5 - 1.25 must equal 3.75");
            assert(3 * 1.5 === 4.5, "MUL_MIXED", "3 * 1.5 must equal 4.5");
            assert(9 / 2.0 === 4.5, "DIV_MIXED", "9 / 2.0 must equal 4.5");
            assert(whole + frac > 10.2, "GT_F64", "Expected sum > 10.2");
            assert(whole <= frac * 5, "LE_F64", "Expected whole <= frac * 5");

            let rem = whole % 4;
            rem += 10;
            rem %= 7;
            const converted = f64ToI64(i64ToF64(rem) + frac);
            return converted;
          },
        );
      `;

      const bundle = compilePatternSource({
        file: "patterns/system/mixed-math.ts",
        sourceText: source,
      });

      expect(bundle.legacyNodes).toEqual([]);
      expect(bundle.diagnostics).toEqual([]);
      const mathFn = bundle.functions.find((f) => f.name === "evalMixedMath")!;
      expect(wasmEngine.verifyFunction(mathFn)).toEqual({ ok: true });

      const ops = mathFn.instructions.map((ins) => ins.op);
      expect(ops).toContain("rem_i64");
      expect(ops).toContain("i64_to_f64");
      expect(ops).toContain("f64_to_i64");
      expect(ops).toContain("lt_f64");
      expect(ops).toContain("le_f64");

      const execOut = wasmEngine.executeFunction({
        func: mathFn,
        eventId: "ev-math-1",
        commitSeq: 1,
        args: [
          { confId: 0, integId: 1, value: 9n },
          { confId: 0, integId: 1, value: 2.5 },
        ],
      });
      expect(execOut.ok).toBe(true);
      // whole = 9 -> 9 % 4 = 1 -> +10 = 11 -> 11 % 7 = 4 -> 4.0 + 2.5 = 6.5 -> f64ToI64 = 6n
      expect(execOut.returnValue?.value).toBe(6n);
    });

    it("lowers defineWishRelation, Rel.keys, Rel.authorOf, callerHasClearance, Unicode string opcodes, and viewerDid/tzOffsetMin systemBindings", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const source = `
        const EXEC_CONF = defineConfClass(2, ["role:exec"]);

        const WishedDirectory = defineWishRelation("wished_directory", {
          relationId: 1,
          spaceAlias: "orgDirectory",
          wishQuery: "#org-directory",
          viewName: "activeMembers",
          primaryKey: "did",
          columns: {
            did: "utf8",
            handle: "utf8",
          },
        });

        const Notes = defineRelation("notes", {
          relationId: 2,
          primaryKey: "id",
          stampAuthoredByCaller: true,
          columns: {
            id: "utf8",
            text: "utf8",
          },
        });

        export const directoryView = defineView(
          "directoryView",
          scan(WishedDirectory).topK("did", "asc", 20),
        );

        export const inspectAndFormat = defineHandler(
          "inspectAndFormat",
          {
            params: [
              { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
              { name: "tzOffsetMin", kind: "i64", systemBinding: "tzOffsetMin" },
              { name: "rawText", kind: "utf8" },
            ],
            returnType: "utf8",
          },
          ({ viewerDid, tzOffsetMin, rawText }) => {
            const hasExec = callerHasClearance(EXEC_CONF);
            const hasProfile = WishedDirectory.has(viewerDid);
            let handle = "anon";
            let vouchIssuer = "none";
            if (hasProfile) {
              const prof = WishedDirectory.get(viewerDid);
              handle = prof.handle;
              vouchIssuer = WishedDirectory.authorOf(viewerDid);
            }

            const keyList = Notes.keys("note:", 25);
            const keyCount = strSplitCount(keyList, "\\n");
            let firstAuthor = "";
            if (keyCount > 0) {
              const firstKey = strSplitAt(keyList, "\\n", 0);
              firstAuthor = Notes.authorOf(firstKey);
            }

            const cleaned = strReplaceAll(rawText, "--", ":");
            const colonPos = strIndexOf(cleaned, ":");
            const prefix = colonPos >= 0
              ? strCodepointSlice(cleaned, 0, colonPos)
              : cleaned;
            const gCount = strGraphemeCount(prefix);
            const firstGrapheme = strGraphemeAt(prefix, 0);
            const startsEmoji = regexMatch(
              firstGrapheme,
              "^\\\\p{Extended_Pictographic}",
            );

            return (
              handle +
              "|" +
              vouchIssuer +
              "|" +
              (hasExec ? "exec" : "std") +
              "|tz=" +
              i64ToUtf8(tzOffsetMin) +
              "|keys=" +
              i64ToUtf8(keyCount) +
              "|by=" +
              firstAuthor +
              "|g=" +
              i64ToUtf8(gCount) +
              "|first=" +
              firstGrapheme +
              "|emoji=" +
              (startsEmoji ? "1" : "0")
            );
          },
        );
      `;

      const bundle = compilePatternSource({
        file: "patterns/apps/wish-and-intrinsics.ts",
        sourceText: source,
      });

      expect(bundle.legacyNodes).toEqual([]);
      expect(bundle.diagnostics).toEqual([]);
      expect(bundle.confClasses).toEqual([{ id: 2, atoms: ["role:exec"] }]);
      expect(bundle.wishBindings).toEqual([
        { alias: "orgDirectory", query: "#org-directory" },
      ]);

      const wishRel = bundle.relations.find((r) =>
        r.name === "wished_directory"
      )!;
      expect(wishRel.foreignSource).toEqual({
        spaceAlias: "orgDirectory",
        viewName: "activeMembers",
      });
      expect(wishRel.writeAuthorizedPrincipals).toEqual([]);

      const handlerManifest = bundle.handlers?.find((h) =>
        h.name === "inspectAndFormat"
      )!;
      expect(handlerManifest.params[0].systemBinding).toBe("viewerDid");
      expect(handlerManifest.params[1].systemBinding).toBe("tzOffsetMin");

      for (const fn of bundle.functions) {
        expect(wasmEngine.verifyFunction(fn)).toEqual({ ok: true });
      }

      // Build seed tuples via a helper bundle so binary tuple encoding is exact.
      const seedBundle = compilePatternSource({
        file: "patterns/apps/seed-helper.ts",
        sourceText: `
          const Dir = defineRelation("dir", {
            relationId: 1,
            primaryKey: "did",
            columns: { did: "utf8", handle: "utf8" },
          });
          const Notes = defineRelation("notes", {
            relationId: 2,
            primaryKey: "id",
            columns: { id: "utf8", text: "utf8" },
          });
          export const seed = defineHandler(
            "seed",
            {
              params: [
                { name: "did", kind: "utf8" },
                { name: "handle", kind: "utf8" },
              ],
            },
            ({ did, handle }) => {
              Dir.set(did, { did, handle });
              Notes.set("note:1", { id: "note:1", text: "hello" });
            },
          );
        `,
      });
      const seedOut = wasmEngine.executeFunction({
        func: seedBundle.functions[0],
        eventId: "ev-seed-dir",
        commitSeq: 1,
        callerDid: "did:key:admin",
        args: [
          { confId: 0, integId: 1, value: "did:key:viewer" },
          { confId: 0, integId: 1, value: "alice" },
        ],
      });
      expect(seedOut.ok).toBe(true);
      const dirDraft = {
        ...seedOut.writtenTuples[0],
        issuerDid: "did:key:directory-owner",
      };
      const dirTuple: StoredTuple = {
        ...dirDraft,
        encodedBytes: encodeBinaryTuple(dirDraft),
      };
      const noteDraft = {
        ...seedOut.writtenTuples[1],
        issuerDid: "did:key:note-author",
      };
      const noteTuple: StoredTuple = {
        ...noteDraft,
        encodedBytes: encodeBinaryTuple(noteDraft),
      };

      const inspectFn = bundle.functions.find((f) =>
        f.name === "inspectAndFormat"
      )!;
      const runOut = wasmEngine.executeFunction({
        func: inspectFn,
        eventId: "ev-inspect-1",
        commitSeq: 2,
        callerDid: "did:key:viewer",
        clearedConfIds: [2],
        baseTuples: [dirTuple, noteTuple],
        relationKeyScans: [
          {
            relationId: 2,
            prefix: "note:",
            limit: 25,
            keys: ["note:1", "note:2"],
          },
        ],
        args: [
          { confId: 0, integId: 1, value: "did:key:viewer" },
          { confId: 0, integId: 1, value: -480n },
          { confId: 0, integId: 1, value: "🚀👍🏽Hi--world" },
        ],
      });
      expect(runOut.ok).toBe(true);
      expect(runOut.returnValue?.value).toBe(
        "alice|did:key:directory-owner|exec|tz=-480|keys=2|by=did:key:note-author|g=4|first=🚀|emoji=1",
      );

      // Attempting to mutate a read-only `defineWishRelation` emits compile-time error diagnostics.
      const badWriteBundle = compilePatternSource({
        file: "patterns/apps/bad-wish-write.ts",
        sourceText: `
          const Wished = defineWishRelation("wished", {
            spaceAlias: "remote",
            viewName: "rows",
            primaryKey: "id",
            columns: { id: "utf8" },
          });
          export const badMutate = defineHandler("badMutate", {}, () => {
            Wished.set("x", { id: "x" });
            Wished.delete("x");
          });
        `,
      });
      const errors = badWriteBundle.diagnostics.filter((d) =>
        d.severity === "error"
      );
      expect(errors.length).toBe(2);
    });

    it("lowers leftJoin with rightPrefix, multi-measure aggregate, parameterized defineView, and plain-object .map() projections", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const source = `
        const Profiles = defineWishRelation("profiles", {
          relationId: 1,
          spaceAlias: "profileSpace",
          wishQuery: "#profile",
          viewName: "profilesView",
          primaryKey: "did",
          columns: {
            did: "utf8",
            displayName: { kind: "utf8", defaultValue: "Guest" },
            karma: "i64",
            score: "f64",
            verified: "bool",
            bio: { kind: "utf8", nullable: true },
            badgeCap: "cap",
          },
        });

        const Posts = defineRelation("posts", {
          relationId: 2,
          primaryKey: "id",
          columns: {
            id: "utf8",
            roomId: "utf8",
            authorDid: "utf8",
            body: "utf8",
            words: "i64",
            sentAt: "i64",
          },
        });

        export const roomStats = defineView(
          "roomStats",
          scan(Posts).aggregate({
            groupBy: ["roomId"],
            measures: [
              { name: "postCount", kind: "count" },
              { name: "totalWords", kind: "sum_i64", valueColumn: "words" },
              { name: "earliestAt", kind: "min_i64", valueColumn: "sentAt" },
              { name: "latestAt", kind: "max_i64", valueColumn: "sentAt" },
              {
                name: "authorsCsv",
                kind: "string_agg",
                valueColumn: "authorDid",
                separator: ", ",
                distinct: true,
              },
            ],
            rowMode: "fail",
          }),
        );

        export const roomFeed = defineView(
          "roomFeed",
          {
            keyLookupColumn: "id",
            params: [
              { name: "roomId", kind: "utf8" },
              { name: "minWords", kind: "i64" },
              { name: "tagFilter", kind: "utf8", optional: true },
              { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
            ],
          },
          (env) =>
            scan(Posts)
              .filter(
                (p) =>
                  p.roomId === env.roomId &&
                  p.words >= env.minWords &&
                  (isNull(env.tagFilter) || p.body.includes(env.tagFilter)),
              )
              .leftJoin(Profiles, "authorDid", "did", { rightPrefix: "author" })
              .map((row) => ({
                id: row.id,
                headline: row.authorDisplayName + ": " + row.body,
                isViewer: row.authorDid === env.viewerDid,
                sentAt: row.sentAt,
              }))
              .topK("sentAt", "desc", 20),
        );

        export const seedPost = defineHandler(
          "seedPost",
          {
            params: [
              { name: "id", kind: "utf8" },
              { name: "roomId", kind: "utf8" },
              { name: "authorDid", kind: "utf8" },
              { name: "body", kind: "utf8" },
              { name: "words", kind: "i64" },
              { name: "sentAt", kind: "i64" },
            ],
          },
          ({ id, roomId, authorDid, body, words, sentAt }) => {
            Posts.set(id, { id, roomId, authorDid, body, words, sentAt });
          },
        );
      `;

      const bundle = compilePatternSource({
        file: "patterns/apps/relational-views.ts",
        sourceText: source,
      });

      expect(bundle.legacyNodes).toEqual([]);
      expect(bundle.diagnostics).toEqual([]);
      expect(bundle.relations.length).toBe(2);
      for (const fn of bundle.functions) {
        expect(wasmEngine.verifyFunction(fn)).toEqual({ ok: true });
      }

      // 1. Multi-measure aggregate operator and schema
      const statsView = bundle.views?.find((v) => v.name === "roomStats")!;
      expect(
        statsView.outputColumns.map((c) => ({
          name: c.name,
          kind: c.kind,
          nullable: c.nullable,
        })),
      ).toEqual([
        { name: "roomId", kind: "utf8", nullable: false },
        { name: "postCount", kind: "i64", nullable: false },
        { name: "totalWords", kind: "i64", nullable: false },
        { name: "earliestAt", kind: "i64", nullable: true },
        { name: "latestAt", kind: "i64", nullable: true },
        { name: "authorsCsv", kind: "utf8", nullable: false },
      ]);
      const aggOp = bundle.operators.find((op) =>
        op.operatorId === statsView.rootOperatorId
      );
      expect(aggOp).toMatchObject({
        kind: "aggregate",
        groupBySlots: [1],
        aggKind: "count",
        rowMode: "fail",
        measures: [
          { name: "postCount", kind: "count" },
          { name: "totalWords", kind: "sum_i64", valueSlot: 4 },
          { name: "earliestAt", kind: "min_i64", valueSlot: 5 },
          { name: "latestAt", kind: "max_i64", valueSlot: 5 },
          {
            name: "authorsCsv",
            kind: "string_agg",
            valueSlot: 2,
            separator: ", ",
            distinct: true,
          },
        ],
      });

      // 2. `left_join` defaults and parameterized view kernels + plain-object `.map`
      const leftJoinOp = bundle.operators.find((op) =>
        op.kind === "left_join"
      )!;
      if (leftJoinOp.kind !== "left_join") {
        throw new Error("Expected left_join operator");
      }
      expect(leftJoinOp.leftKeySlot).toBe(2);
      expect(leftJoinOp.rightKeySlot).toBe(0);
      expect(leftJoinOp.rightColumnDefaults).toEqual([
        "",
        "Guest",
        0n,
        0,
        false,
        null,
        null,
      ]);

      const feedView = bundle.views?.find((v) => v.name === "roomFeed")!;
      expect(feedView.baseRelationId).toBe(2);
      expect(feedView.keyLookupSlot).toBe(0);
      expect(feedView.params).toEqual([
        { name: "roomId", kind: "utf8", optional: false },
        { name: "minWords", kind: "i64", optional: false },
        { name: "tagFilter", kind: "utf8", optional: true },
        {
          name: "viewerDid",
          kind: "utf8",
          optional: false,
          systemBinding: "viewerDid",
        },
      ]);
      expect(
        feedView.outputColumns.map((c) => ({ name: c.name, kind: c.kind })),
      ).toEqual([
        { name: "id", kind: "utf8" },
        { name: "headline", kind: "utf8" },
        { name: "isViewer", kind: "bool" },
        { name: "sentAt", kind: "i64" },
      ]);

      const filterOp = bundle.operators.find((op) => op.kind === "filter")!;
      const mapOp = bundle.operators.find((op) => op.kind === "map_project")!;
      if (filterOp.kind !== "filter" || mapOp.kind !== "map_project") {
        throw new Error("Expected filter and map_project operators");
      }
      const predFn = bundle.functions.find((f) =>
        f.name === filterOp.predicateFn
      )!;
      const projFn = bundle.functions.find((f) => f.name === mapOp.projectFn)!;
      expect(predFn.paramTypes).toEqual([
        "tuple",
        "utf8",
        "i64",
        "utf8",
        "utf8",
      ]);
      expect(projFn.paramTypes).toEqual([
        "tuple",
        "utf8",
        "i64",
        "utf8",
        "utf8",
      ]);

      // Execute parameterized `.filter` kernel with both `null` and non-`null` optional param.
      const seedFn = bundle.functions.find((f) => f.name === "seedPost")!;
      const seededPost = wasmEngine.executeFunction({
        func: seedFn,
        eventId: "ev-seed-post",
        commitSeq: 1,
        args: [
          { confId: 0, integId: 1, value: "p1" },
          { confId: 0, integId: 1, value: "eng" },
          { confId: 0, integId: 1, value: "did:key:alice" },
          { confId: 0, integId: 1, value: "Ship #wasm release" },
          { confId: 0, integId: 1, value: 3n },
          { confId: 0, integId: 1, value: 500n },
        ],
      });
      expect(seededPost.ok).toBe(true);
      const postTuple = seededPost.writtenTuples[0];

      const matchNoTag = wasmEngine.executeFunction({
        func: predFn,
        eventId: "ev-pred-param-1",
        args: [
          { confId: 0, integId: 1, value: postTuple },
          { confId: 0, integId: 1, value: "eng" },
          { confId: 0, integId: 1, value: 2n },
          { confId: 0, integId: 0, value: null },
          { confId: 0, integId: 1, value: "did:key:alice" },
        ],
      });
      expect(matchNoTag.ok).toBe(true);
      expect(matchNoTag.returnValue?.value).toBe(true);

      const missTag = wasmEngine.executeFunction({
        func: predFn,
        eventId: "ev-pred-param-2",
        args: [
          { confId: 0, integId: 1, value: postTuple },
          { confId: 0, integId: 1, value: "eng" },
          { confId: 0, integId: 1, value: 2n },
          { confId: 0, integId: 1, value: "#other" },
          { confId: 0, integId: 1, value: "did:key:alice" },
        ],
      });
      expect(missTag.ok).toBe(true);
      expect(missTag.returnValue?.value).toBe(false);
    });

    it("lowers declarative JSX [UI] trees into UiSurfaceManifest.uiTree and initialUiState with 0 legacyNodes", async () => {
      const wasmEngine = await WasmCoreEngine.create();
      const source = `
        const SEND_SURFACE = "ChatComposeSurface";
        const SEND_ACTION = "SendChatMessage";

        const Messages = defineRelation("messages", {
          relationId: 1,
          primaryKey: "id",
          columns: {
            id: "utf8",
            roomId: "utf8",
            authorName: "utf8",
            body: "utf8",
            pinned: "bool",
            sentAt: "i64",
          },
        });

        const roomMessagesView = defineView(
          "roomMessages",
          {
            keyLookupColumn: "id",
            params: [{ name: "roomId", kind: "utf8" }],
          },
          ({ roomId }) =>
            scan(Messages)
              .filter((m) => m.roomId === roomId)
              .topK("sentAt", "desc", 50),
        );

        const pinnedView = defineView(
          "pinnedMessages",
          scan(Messages)
            .filter((m) => m.pinned)
            .topK("sentAt", "desc", 10),
        );

        const onSend = defineHandler(
          "sendMessage",
          {
            params: [
              { name: "roomId", kind: "utf8" },
              { name: "body", kind: "utf8" },
            ],
            trustedSurface: {
              surfaceId: SEND_SURFACE,
              actionId: SEND_ACTION,
            },
          },
          ({ roomId, body }) => {
            const id = roomId + ":" + body;
            Messages.set(id, {
              id,
              roomId,
              authorName: "Alice",
              body,
              pinned: false,
              sentAt: 1,
            });
          },
        );

        export default pattern(() => {
          return {
            [NAME]: "DeclarativeChat",
            [UI]: (
              <div class="chat-app">
                <header>
                  <button onClick={setUiState({ room: "general" })}>
                    General
                  </button>
                  <select
                    value={uiState("room", "general")}
                    onChange={bindUiState("room")}
                  >
                    <option value="general">general</option>
                    <option value="random">random</option>
                  </select>
                  {viewCount(roomMessagesView) > 0
                    ? <span>{\`Total: \${viewCount(roomMessagesView)}\`}</span>
                    : <span>Empty room</span>}
                </header>

                {uiState("banner") && (
                  <aside class="banner">{uiState("banner") || "Notice"}</aside>
                )}

                <cf-each
                  view={roomMessagesView}
                  params={{ roomId: uiState("room", "general") }}
                  key="id"
                  empty={<p class="empty">No messages yet</p>}
                >
                  {(msg) => (
                    <article class={msg.pinned ? "msg pinned" : "msg"}>
                      <strong>{msg.authorName}</strong>
                      <p>{msg.body}</p>
                    </article>
                  )}
                </cf-each>

                <div class="pins">
                  {pinnedView.map((pin) => (
                    <span key={pin.id}>{pin.body}</span>
                  ))}
                </div>

                <TrustedSurface id={SEND_SURFACE}>
                  <form
                    onSubmit={onSend(
                      {
                        roomId: uiState("room", "general"),
                        body: uiState("draft", ""),
                      },
                      {
                        clearUiState: ["draft"],
                        setUiStateAfter: { lastRoom: uiState("room", "general") },
                      },
                    )}
                  >
                    <input
                      type="text"
                      placeholder="Write a message"
                      value={uiState("draft", "")}
                    />
                    <button type="submit">Send</button>
                  </form>
                </TrustedSurface>
              </div>
            ),
          };
        });
      `;

      const bundle = compilePatternSource({
        file: "patterns/apps/declarative-chat.tsx",
        sourceText: source,
      });

      expect(bundle.legacyNodes).toEqual([]);
      expect(bundle.diagnostics).toEqual([]);
      for (const fn of bundle.functions) {
        expect(wasmEngine.verifyFunction(fn)).toEqual({ ok: true });
      }

      const rootSurface = bundle.surfaces.find((s) => s.uiTree !== undefined)!;
      expect(rootSurface).toBeDefined();
      expect(rootSurface.htmlTemplate).toContain("chat-app");
      expect(rootSurface.initialUiState).toEqual({
        room: "general",
        draft: "",
      });

      const tree = rootSurface.uiTree!;
      expect(tree.kind).toBe("element");
      if (tree.kind !== "element") throw new Error("Expected root element");
      expect(tree.tag).toBe("div");
      expect(tree.attrs).toEqual({
        class: { kind: "literal", value: "chat-app" },
      });

      // Header children: button (setUiState), select (uiStateBindKey + bindUiState), cond (viewCount > 0)
      const header = tree.children[0];
      if (header.kind !== "element") throw new Error("Expected header");
      const switchBtn = header.children[0];
      if (switchBtn.kind !== "element") throw new Error("Expected button");
      expect(switchBtn.onClick).toEqual({
        kind: "setUiState",
        updates: {
          room: { kind: "literal", value: "general" },
        },
      });

      const roomSelect = header.children[1];
      if (roomSelect.kind !== "element") throw new Error("Expected select");
      expect(roomSelect.uiStateBindKey).toBe("room");
      expect(roomSelect.onChangeSetUiStateKey).toBe("room");

      const countCond = header.children[2];
      expect(countCond).toMatchObject({
        kind: "cond",
        cond: {
          kind: "cmp",
          op: "gt",
          lhs: { kind: "viewCount", viewName: "roomMessages" },
          rhs: { kind: "literal", value: 0 },
        },
      });

      // Short-circuit `{uiState("banner") && <aside>...}` -> `cond`
      const bannerCond = tree.children[1];
      expect(bannerCond).toMatchObject({
        kind: "cond",
        cond: {
          kind: "truthy",
          value: { kind: "uiState", key: "banner" },
        },
      });

      // `<cf-each view={roomMessagesView} ...>` -> `repeat` with resolved `ViewManifest.name`
      const repeatMessages = tree.children[2];
      expect(repeatMessages).toMatchObject({
        kind: "repeat",
        viewName: "roomMessages",
        viewParams: {
          roomId: { kind: "uiState", key: "room", fallback: "general" },
        },
        itemVar: "msg",
        keyField: "id",
        emptyChildren: [
          {
            kind: "element",
            tag: "p",
            attrs: { class: { kind: "literal", value: "empty" } },
            children: [
              {
                kind: "text",
                value: { kind: "literal", value: "No messages yet" },
              },
            ],
          },
        ],
      });

      // `{pinnedView.map((pin) => ...)}` -> `repeat` with resolved `ViewManifest.name`
      const pinsWrapper = tree.children[3];
      if (pinsWrapper.kind !== "element") throw new Error("Expected pins div");
      expect(pinsWrapper.children[0]).toMatchObject({
        kind: "repeat",
        viewName: "pinnedMessages",
        itemVar: "pin",
        keyField: "id",
      });

      // `<TrustedSurface>` form -> `dispatchHandler` with `sendMessage`, `surfaceId`, `actionId`,
      // `clearUiStateKeys`, `setUiStateAfter`, and bound `<input>`
      const trustedWrapper = tree.children[4];
      if (trustedWrapper.kind !== "element") {
        throw new Error("Expected trusted wrapper");
      }
      const composeForm = trustedWrapper.children[0];
      if (composeForm.kind !== "element") throw new Error("Expected form");
      expect(composeForm.onSubmit).toEqual({
        kind: "dispatchHandler",
        handlerName: "sendMessage",
        surfaceId: "ChatComposeSurface",
        actionId: "SendChatMessage",
        args: {
          roomId: { kind: "uiState", key: "room", fallback: "general" },
          body: { kind: "uiState", key: "draft", fallback: "" },
        },
        clearUiStateKeys: ["draft"],
        setUiStateAfter: {
          lastRoom: { kind: "uiState", key: "room", fallback: "general" },
        },
      });

      const draftInput = composeForm.children[0];
      if (draftInput.kind !== "element") throw new Error("Expected input");
      expect(draftInput.uiStateBindKey).toBe("draft");
      expect(draftInput.onChangeSetUiStateKey).toBe("draft");
    });

    it("typechecks all generalized Pattern DSL signatures without app-specific hooks", () => {
      const _verifyDslSurface = () => {
        const teamConf = defineConfClass(1, ["team:core"]);
        const WishedUsers = defineWishRelation("wished_users", {
          spaceAlias: "users",
          wishQuery: "#users",
          viewName: "directory",
          primaryKey: "did",
          columns: {
            did: "utf8",
            name: "utf8",
          },
        });
        const Items = defineRelation("items", {
          primaryKey: "id",
          sharedPartitionMaxExistenceConfId: teamConf,
          columns: {
            id: "utf8",
            ownerDid: "utf8",
            points: "i64",
          },
        });

        const feed = defineView(
          "feed",
          {
            keyLookupColumn: "id",
            params: [
              { name: "minPoints", kind: "i64" },
              { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
            ],
          },
          (env) =>
            scan(Items)
              .filter((row) => row.points >= env.minPoints)
              .leftJoin(WishedUsers, "ownerDid", "did", {
                rightPrefix: "owner",
              })
              .aggregate({
                groupBy: ["ownerName"],
                measures: [
                  { name: "itemCount", kind: "count" },
                  { name: "sumPoints", kind: "sum_i64", valueColumn: "points" },
                ],
              }),
        );

        const mutate = defineHandler(
          "mutate",
          {
            requiredClearanceConfId: teamConf,
            params: [
              { name: "viewerDid", kind: "utf8", systemBinding: "viewerDid" },
              {
                name: "tzOffsetMin",
                kind: "i64",
                systemBinding: "tzOffsetMin",
              },
              { name: "id", kind: "utf8" },
            ],
            returnType: "utf8",
          },
          ({ viewerDid, tzOffsetMin, id }) => {
            const keys = Items.keys("item:", 10);
            const author = WishedUsers.authorOf(viewerDid);
            const ok = callerHasClearance(teamConf) &&
              regexMatch(id, "^item:") &&
              strGraphemeCount(strGraphemeAt(id, 0)) === 1;
            const sliced = strCodepointSlice(
              strReplaceAll(keys, "\n", ","),
              0,
              strIndexOf(id, ":") + f64ToI64(i64ToF64(tzOffsetMin)),
            );
            return ok ? author + sliced : "";
          },
        );

        const _uiHelpers = [
          uiState("draft", ""),
          bindUiState("draft"),
          setUiState({ draft: "" }),
          viewCount(feed),
          feed.map((row) => row.ownerName),
          mutate(
            { id: "item:1" },
            {
              clearUiState: ["draft"],
              setUiStateAfter: { sent: "1" },
              surfaceId: "MainSurface",
              actionId: "MutateAction",
            },
          ),
        ];
        return _uiHelpers;
      };

      expect(typeof _verifyDslSurface).toBe("function");
    });

    it("emits `UNRESOLVED_SECURITY_POLICY` and `UNSUPPORTED_TYPE_POLICY_WRAPPER` errors instead of silently omitting policies", () => {
      const unresolvedPolicySource = `
        declare const DYNAMIC_SURFACE: { surfaceId: string; actionId: string };
        declare const DYNAMIC_FLOOR: string[];
        declare const DYNAMIC_CONF: number;
        declare const DYNAMIC_PRINCIPALS: string[];
        declare const DYNAMIC_CHECKS: unknown;
        declare const DYNAMIC_SKIP: "audited" | "forbidden";

        const Docs = defineRelation("docs", {
          primaryKey: "id",
          skipPolicy: DYNAMIC_SKIP,
          declaredConfId: DYNAMIC_CONF,
          sharedPartitionMaxExistenceConfId: DYNAMIC_CONF,
          writeAuthorizedPrincipals: DYNAMIC_PRINCIPALS,
          ownerColumn: "missingOwnerCol",
          recipientColumn: "missingRecipientCol",
          columns: {
            id: "utf8",
            secret: {
              kind: "utf8",
              declaredConfId: DYNAMIC_CONF,
              requiredIntegFloor: DYNAMIC_FLOOR,
            },
          },
        });

        export const updateDoc = defineHandler(
          "updateDoc",
          {
            trustedSurface: DYNAMIC_SURFACE,
            requiredIntegFloor: DYNAMIC_FLOOR,
            requiredClearanceConfId: DYNAMIC_CONF,
            authoredByTupleChecks: DYNAMIC_CHECKS,
            params: [{ name: "id", kind: "utf8" }],
            returnType: "utf8",
          },
          ({ id }) => {
            Docs.set(id, { id, secret: "x" });
            return id;
          },
        );
      `;

      const policyBundle = compilePatternSource({
        file: "patterns/examples/unresolved-policies.ts",
        sourceText: unresolvedPolicySource,
      });
      const policyErrors = policyBundle.diagnostics.filter(
        (d) =>
          d.code === "UNRESOLVED_SECURITY_POLICY" && d.severity === "error",
      );
      expect(policyErrors.length).toBeGreaterThanOrEqual(10);

      const wrapperSource = `
        interface WrappedInput {
          secretBio: Confidential<Writable<string>>;
          verifiedTag: RequiresIntegrity<Writable<string>>;
          gatedNotes: Cfc<Writable<string>>;
          policyItems: WritePolicyAnyOf<Writable<string>>;
          trustedFlag: TrustedActionWrite<Writable<boolean>>;
        }

        export default pattern<WrappedInput, { ok: boolean }>(() => ({
          ok: true,
        }));
      `;

      const wrapperBundle = compilePatternSource({
        file: "patterns/examples/type-policy-wrappers.ts",
        sourceText: wrapperSource,
      });
      const wrapperErrors = wrapperBundle.diagnostics.filter(
        (d) =>
          d.code === "UNSUPPORTED_TYPE_POLICY_WRAPPER" &&
          d.severity === "error",
      );
      expect(wrapperErrors.length).toBe(5);
    });

    it("produces identical counter behavior across renamed user helpers and reordered relations and flags unsupported syntax in `counter.tsx`", async () => {
      const makeCounterPattern = (
        helperName: string,
        counterRelFirst: boolean,
      ) => {
        const itemsDecl = `
          const Items = defineRelation("items", {
            relationId: 10,
            primaryKey: "id",
            writeAuthorizedPrincipals: ["*"],
            columns: { id: "utf8", seq: "i64" },
          });
        `;
        const ledgerDecl = `
          const SequenceLedger = defineRelation("sequenceLedger", {
            relationId: 20,
            primaryKey: "bucket",
            writeAuthorizedPrincipals: ["*"],
            columns: { bucket: "utf8", current: "i64" },
          });
        `;
        return `
          ${counterRelFirst ? ledgerDecl + itemsDecl : itemsDecl + ledgerDecl}
          function ${helperName}(bucket: string) {
            const next = SequenceLedger.has(bucket)
              ? SequenceLedger.get(bucket).current + 1
              : 1;
            SequenceLedger.set(bucket, { bucket, current: next });
            return next;
          }
          export const add = defineHandler(
            "add",
            {
              params: [{ name: "id", kind: "utf8" }],
              returnType: "i64",
            },
            ({ id }) => {
              const s = ${helperName}("orders");
              Items.set(id, { id, seq: s });
              return s;
            },
          );
        `;
      };

      const bundleA = compilePatternSource({
        file: "patterns/examples/counter-order-a.ts",
        sourceText: makeCounterPattern("mintTicketNumber", true),
      });
      const bundleB = compilePatternSource({
        file: "patterns/examples/counter-order-b.ts",
        sourceText: makeCounterPattern("advanceOrdinalSlot", false),
      });
      expect(bundleA.diagnostics).toEqual([]);
      expect(bundleB.diagnostics).toEqual([]);
      expect(bundleA.functions[0].instructions).toEqual(
        bundleB.functions[0].instructions,
      );

      // Verify `patterns/examples/counter/counter.tsx` emits diagnostics and legacyNodes
      // instead of silently compiling `value.increment(1)` / `ordinal()` to no-ops.
      const counterUrl = new URL(
        "../../../../patterns/examples/counter/counter.tsx",
        import.meta.url,
      );
      const counterSource = await Deno.readTextFile(counterUrl);
      const counterBundle = compilePatternSource({
        file: "patterns/examples/counter/counter.tsx",
        sourceText: counterSource,
      });
      const unsupportedDiags = counterBundle.diagnostics.filter(
        (d) => d.code === "UNSUPPORTED_SYNTAX" && d.severity === "error",
      );
      expect(unsupportedDiags.length).toBeGreaterThanOrEqual(2);
      expect(counterBundle.legacyNodes.length).toBeGreaterThanOrEqual(2);
    });

    it("pushes top_k below 1-to-(0..1) primary-key left_join and lowers scan -> filter indexEqDisjuncts into WASM-verified kernels", async () => {
      // Verifies automatic compiler `top_k` pushdown past primary-key
      // `left_join` (while refusing non-PK or right-ordered joins) and
      // `.wasm`-verified `indexEqDisjuncts` extraction on `scan -> filter`.

      const source = `
        import {
          defineRelation,
          defineView,
          defineWishRelation,
          scan,
          strTrim,
        } from "../src/stdlib/pattern-dsl.ts";

        const Profiles = defineWishRelation("profiles", {
          spaceAlias: "#profile",
          wishQuery: "#profile",
          viewName: "faces",
          primaryKey: "principalDid",
          columns: {
            profileId: "utf8",
            principalDid: "utf8",
            displayName: "utf8",
            rankHint: "i64",
          },
        });

        const Tags = defineRelation("tags", {
          primaryKey: "tagId",
          columns: {
            tagId: "utf8",
            itemEntityId: "utf8",
            label: "utf8",
          },
        });

        const Aliases = defineRelation("aliases", {
          primaryKey: "shortCode",
          columns: {
            shortCode: "utf8",
            entityId: "utf8",
          },
        });

        const Items = defineRelation("items", {
          primaryKey: "entityId",
          columns: {
            entityId: "utf8",
            shortCode: "utf8",
            authorDid: "utf8",
            title: "utf8",
            archived: "bool",
            activitySeq: "i64",
          },
        });

        function resolveAlias(raw: string): string {
          let out = "";
          const t = strTrim(raw);
          if (t.length > 0 && Aliases.has(t)) {
            out = Aliases.get(t).entityId;
          }
          return out;
        }

        export const boardWindow = defineView(
          "boardWindow",
          scan(Items)
            .filter((r) => !r.archived)
            .leftJoin(Profiles, "authorDid", "principalDid", {
              rightPrefix: "author",
            })
            .map((r) => ({
              entityId: r.entityId,
              title: r.title,
              authorLabel: r.authorDisplayName.length > 0
                ? r.authorDisplayName
                : r.authorDid,
              activitySeq: r.activitySeq,
            }))
            .topK("activitySeq", "desc", 50),
        );

        export const nonPkJoinWindow = defineView(
          "nonPkJoinWindow",
          scan(Items)
            .leftJoin(Tags, "entityId", "itemEntityId")
            .map((r) => ({
              entityId: r.entityId,
              tagLabel: r.label,
              activitySeq: r.activitySeq,
            }))
            .topK("activitySeq", "desc", 20),
        );

        export const rightOrderedJoinWindow = defineView(
          "rightOrderedJoinWindow",
          scan(Items)
            .leftJoin(Profiles, "authorDid", "principalDid")
            .map((r) => ({
              entityId: r.entityId,
              rankHint: r.rankHint,
            }))
            .topK("rankHint", "desc", 20),
        );

        export const itemDetailView = defineView(
          "itemDetailView",
          { params: [{ name: "queryId", kind: "utf8" }] },
          (env) =>
            scan(Items)
              .filter((r) => {
                const q = strTrim(env.queryId);
                const resolved = resolveAlias(q);
                return (
                  r.entityId === q ||
                  "itm/" + r.shortCode === q ||
                  (resolved.length > 0 && r.entityId === resolved)
                );
              })
              .topK("activitySeq", "desc", 1),
        );

        export const itemTagsView = defineView(
          "itemTagsView",
          { params: [{ name: "entityId", kind: "utf8" }] },
          (env) =>
            scan(Tags)
              .filter((r) => r.itemEntityId === env.entityId)
              .topK("tagId", "asc", 50),
        );
      `;

      const bundle = compilePatternSource({
        file: "patterns/pushdown-check.ts",
        sourceText: source,
      });
      const bundleRepeat = compilePatternSource({
        file: "patterns/pushdown-check.ts",
        sourceText: source,
      });
      expect(bundle.diagnostics).toEqual([]);
      expect(bundle.planHash).toBe(bundleRepeat.planHash);

      const wasm = await WasmCoreEngine.create();
      for (const fn of bundle.functions) {
        const verdict = wasm.verifyFunction(fn);
        expect(verdict.ok).toBe(true);
      }

      const opById = new Map(bundle.operators.map((o) => [o.operatorId, o]));
      const views = bundle.views ?? [];

      // 1. `boardWindow` pushes a pre-join `top_k(50)` below `left_join(Profiles)`
      // while preserving the outer `top_k(50)` root.
      const boardManifest = views.find((v) => v.name === "boardWindow")!;
      const boardOuterTopK = opById.get(boardManifest.rootOperatorId)!;
      expect(boardOuterTopK.kind).toBe("top_k");
      if (boardOuterTopK.kind === "top_k") {
        expect(boardOuterTopK.limit).toBe(50);
        const mapOp = opById.get(boardOuterTopK.inputId)!;
        expect(mapOp.kind).toBe("map_project");
        if (mapOp.kind === "map_project") {
          const joinOp = opById.get(mapOp.inputId)!;
          expect(joinOp.kind).toBe("left_join");
          if (joinOp.kind === "left_join") {
            const preTopK = opById.get(joinOp.leftInputId)!;
            expect(preTopK.kind).toBe("top_k");
            if (preTopK.kind === "top_k") {
              expect(preTopK.limit).toBe(50);
              expect(preTopK.direction).toBe("desc");
              expect(preTopK.orderBySlot).toBe(5);
              const filterOp = opById.get(preTopK.inputId)!;
              expect(filterOp.kind).toBe("filter");
              if (filterOp.kind === "filter") {
                expect(filterOp.indexEqDisjuncts).toBeUndefined();
              }
            }
          }
        }
      }

      // 2. Non-PK `left_join` and right-column-ordered `left_join` do NOT push down.
      for (const viewName of ["nonPkJoinWindow", "rightOrderedJoinWindow"]) {
        const manifest = views.find((v) => v.name === viewName)!;
        const outer = opById.get(manifest.rootOperatorId)!;
        expect(outer.kind).toBe("top_k");
        if (outer.kind === "top_k") {
          const mapOp = opById.get(outer.inputId)!;
          expect(mapOp.kind).toBe("map_project");
          if (mapOp.kind === "map_project") {
            const joinOp = opById.get(mapOp.inputId)!;
            expect(joinOp.kind).toBe("left_join");
            if (joinOp.kind === "left_join") {
              expect(opById.get(joinOp.leftInputId)?.kind).toBe("scan");
            }
          }
        }
      }

      // 3. `itemDetailView` lowers 3 `indexEqDisjuncts` (PK slot 0, prefix-stripped
      // slot 1, and indirect-lookup PK slot 0) with no leading `tuple` param.
      const detailManifest = views.find(
        (v) => v.name === "itemDetailView",
      )!;
      const detailTopK = opById.get(detailManifest.rootOperatorId)!;
      expect(detailTopK.kind).toBe("top_k");
      if (detailTopK.kind === "top_k") {
        const detailFilter = opById.get(detailTopK.inputId)!;
        expect(detailFilter.kind).toBe("filter");
        if (detailFilter.kind === "filter") {
          expect(detailFilter.indexEqDisjuncts).toHaveLength(3);
          expect(detailFilter.indexEqDisjuncts![0]).toMatchObject({
            slot: 0,
            primaryKeyIsSlot0: true,
          });
          expect(detailFilter.indexEqDisjuncts![1]).toMatchObject({
            slot: 1,
          });
          expect(detailFilter.indexEqDisjuncts![2]).toMatchObject({
            slot: 0,
            primaryKeyIsSlot0: true,
          });
          for (const disj of detailFilter.indexEqDisjuncts!) {
            const keyFn = bundle.functions.find((f) => f.name === disj.keyFn)!;
            expect(keyFn.role).toBe("kernel");
            expect(keyFn.paramTypes).toEqual(["utf8"]);
            expect(keyFn.returnType).toBe("utf8");
          }
        }
      }

      // 4. `itemTagsView` lowers a single non-PK `indexEqDisjuncts` on slot 1.
      const tagsManifest = views.find((v) => v.name === "itemTagsView")!;
      const tagsTopK = opById.get(tagsManifest.rootOperatorId)!;
      if (tagsTopK.kind === "top_k") {
        const tagsFilter = opById.get(tagsTopK.inputId)!;
        if (tagsFilter.kind === "filter") {
          expect(tagsFilter.indexEqDisjuncts).toHaveLength(1);
          expect(tagsFilter.indexEqDisjuncts![0].slot).toBe(1);
          expect(tagsFilter.indexEqDisjuncts![0].primaryKeyIsSlot0)
            .toBeUndefined();
        }
      }
    });
  });
});

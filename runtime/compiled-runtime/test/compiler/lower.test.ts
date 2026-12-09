import { expect } from "@std/expect";
import { describe, it } from "@std/testing/bdd";

import { compilePatternSource } from "../../src/compiler/mod.ts";
import type { CapabilityRef, StoredTuple } from "../../src/types.ts";
import { isCapabilityRef, WasmCoreEngine } from "../../src/vm/mod.ts";

describe("lower", () => {
  describe("compilePatternSource()", () => {
    it("lowers relations, aspects, query operators, SSA functions, surfaces, and rules into a deterministic PlanBundle", () => {
      const source = `
        interface Task {
          id: string;
          title: string;
          priority: number;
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
          const seq = allocateSeq("task_seq");
          const existing = Tasks.get(ev.id);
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
          OwnerProtectedProfileWrite,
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
          bio: OwnerProtectedProfileWrite<Writable<string | Default<string, "">>>;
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

    it("lowers rich defineRelation and defineStatement metadata, statementKeyColumns, and confidentiality ceilings", () => {
      const source = `
        export const TeamTopics = defineRelation("team_topics", {
          relationId: 10,
          primaryKey: ["spaceId", "id"],
          confidentiality: "team-eng",
          writeAuthorizedPrincipals: ["team-eng"],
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
              declaredConfId: 2,
              fieldUid: 108,
            },
          },
        });

        export const PrivateInbox = defineRelation("private_inbox", {
          primaryKey: "offerId",
          confidentiality: "owner-private",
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
      expect(bundle.relations.length).toBe(3);

      const topics = bundle.relations[0];
      expect(topics.relationId).toBe(10);
      expect(topics.tableKind).toBe("relation");
      expect(topics.primaryKeyFieldUids).toEqual([101, 102]);
      expect(topics.sharedPartitionMaxExistenceConfId).toBe(1);
      expect(topics.writeAuthorizedPrincipals).toEqual(["team-eng"]);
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
            adminMetaCheck: {
              relation: Meta,
              metaKey: "board_config",
              slot: "adminDid",
            },
            spaceAccessCheck: {
              memberRelation: RoomMembers,
              roomIdParam: "spaceDid",
              accessSlot: "role",
              minLevel: "WRITE",
            },
            authoredByTupleChecks: [
              { relation: Topics, keyParam: "callerDid" },
            ],
            ownerKeyParam: "callerDid",
            representsCallerCheck: {
              companionProfileSpace: "#profile",
            },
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
            if (!isSingleEmoji(emoji)) {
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
        adminMetaCheck: {
          relationId: 1,
          metaKey: "board_config",
          slotId: 1,
        },
        spaceAccessCheck: {
          memberRelationId: 2,
          roomIdParam: "spaceDid",
          accessSlotId: 3,
          minLevel: "WRITE",
        },
        authoredByTupleChecks: [{ relationId: 4, keyParam: "callerDid" }],
        ownerKeyParam: "callerDid",
        representsCallerCheck: { companionProfileSpace: "#profile" },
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
          { confId: 0, integId: 0, value: null },
          { confId: 0, integId: 0, value: null },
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
            companionProfileSlots: [
              { didOrCapColumn: "authorDid", targetPrefix: "author" },
            ],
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
      expect(cardsView.companionProfileSlots).toEqual([
        { didOrCapSlot: 1, targetPrefix: "author" },
      ]);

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
  });
});

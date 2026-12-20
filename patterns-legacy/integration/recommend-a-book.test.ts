/** The authored book pair publishes a shelf within one dedicated space. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";

import { cfcAtom } from "@commonfabric/api/cfc";
import { defer } from "@commonfabric/async/defer";
import { entityRefToString } from "@commonfabric/data-model/cell-rep";
import type { VDomOp } from "@commonfabric/html/vdom-ops";
import { WorkerReconciler } from "@commonfabric/html/worker";
import { Identity } from "@commonfabric/identity";
import { CHECKOUT_ROOT } from "@commonfabric/integration/pattern-coverage";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import {
  type Cell,
  cellRuntime,
  isCell,
  parseLink,
  PATTERN_COVERAGE_INTEGRATION_TEST_NAME,
  PatternCoverageCollector,
  profileOwnership,
  Runtime,
  UI,
  writePatternCoverageLcov,
} from "@commonfabric/runner";
import { defaultDisplayCeiling } from "@commonfabric/runner/cfc/default-display-ceiling";
import { resolveLocalProgram } from "@commonfabric/runner/local-program.deno";
import { rendererVDOMSchema } from "@commonfabric/runner/schemas";
import { StorageManager } from "@commonfabric/runner/storage/cache.deno";
import { describe, it } from "@commonfabric/test-support/test";

import { hostGestureProvenance } from "../../runtime/runner/src/cfc/host-review.ts";
import {
  commitSnapshotShare,
  prepareSnapshotShare,
} from "../../runtime/runner/src/cfc/share-snapshot.ts";
import { markRendererTrustedEvent } from "../../runtime/runner/src/cfc/ui-contract.ts";
import { seedHomeAgentQueue } from "../../runtime/runner/test/support/agent-queue.ts";
import { writeOwnProfile } from "./own-profile-fixture.ts";

const ROOT = fromFileUrl(new URL("../", import.meta.url));

/** Reads the native component bindings from the compiled invitation surface. */
async function elementProps(
  node: unknown,
  tag: string,
  text?: string,
): Promise<Cell<unknown> | undefined> {
  if (isCell(node)) {
    await node.pull();
    return elementProps(node.get(), tag, text);
  }
  const value = node;
  if (Array.isArray(value)) {
    for (const child of value) {
      const found = await elementProps(child, tag, text);
      if (found) return found;
    }
    return undefined;
  }
  if (typeof value !== "object" || value === null) return undefined;
  const element = value as Record<string, unknown>;
  if ("$UI" in element) return elementProps(element.$UI, tag, text);
  const name = isCell(element.name) ? element.name.get() : element.name;
  if (
    name === tag &&
    (text === undefined || (await childText(element.children)).includes(text))
  ) {
    return isCell(element.props) ? element.props : undefined;
  }
  return elementProps(element.children, tag, text);
}

/** Reads rendered text to identify the invitation's navigation button. */
async function childText(value: unknown): Promise<string> {
  if (isCell(value)) {
    await value.pull();
    return childText(value.get());
  }
  if (Array.isArray(value)) {
    return (await Promise.all(value.map(childText))).join(" ");
  }
  return typeof value === "string" ? value : "";
}

/** Resolves a native binding through the renderer's raw-link preference. */
function binding(props: Cell<unknown>, name: string): Cell<unknown> {
  const prop = props.key(name).asSchema(true);
  if (name.startsWith("on")) return prop.resolveAsCell();
  const raw = props.getRawUntyped({ frozen: false }) as Record<string, unknown>;
  const link = parseLink(raw[name], props.getAsNormalizedFullLink());
  return link?.id && link.space
    ? cellRuntime(props).getCellFromLink(link)
    : prop.resolveAsCell();
}

/**
 * Renders `view` for `viewer` under the shell's display ceiling and returns
 * the text on the page once every one of `awaited` is among it, each with the
 * tag of the element holding it.
 */
async function renderedText(
  view: Cell<unknown>,
  viewer: string,
  awaited: string[],
): Promise<[string, string][]> {
  const tags = new Map<number, string>();
  const parents = new Map<number, number>();
  const texts = new Map<number, string>();
  const removed = new Set<number>();
  const shown = defer<void>();
  const cancel = new WorkerReconciler({
    onOps: (ops: VDomOp[]) => {
      for (const op of ops) {
        if (op.op === "create-element") tags.set(op.nodeId, op.tagName);
        if (op.op === "create-text") texts.set(op.nodeId, op.text);
        if (op.op === "update-text") texts.set(op.nodeId, op.text);
        if (op.op === "remove-node") removed.add(op.nodeId);
        if (op.op === "insert-child") parents.set(op.childId, op.parentId);
      }
      const present = new Set(texts.values());
      if (awaited.every((text) => present.has(text))) shown.resolve();
    },
    renderConfidentialityCeiling: defaultDisplayCeiling(viewer),
  }).mount(view as Cell<never>);
  await shown.promise;
  cancel();
  const live = (nodeId: number): boolean => {
    for (
      let id: number | undefined = nodeId;
      id !== undefined;
      id = parents.get(id)
    ) {
      if (removed.has(id)) return false;
    }
    return true;
  };
  const held: [string, string][] = [];
  for (const [nodeId, text] of texts) {
    const parent = parents.get(nodeId);
    if (parent !== undefined && live(nodeId)) {
      held.push([tags.get(parent) ?? "", text]);
    }
  }
  return held;
}

/** Marks the trusted host action that the native confirmation sends. */
function shareClick() {
  const event = {
    type: "click",
    provenance: hostGestureProvenance("ShareSnapshot"),
  };
  markRendererTrustedEvent(event);
  return event;
}

describe("personalized book invitation", () => {
  it("seeds the library and publishes a reviewed invitation in the same space", async () => {
    const identity = await Identity.fromPassphrase(
      "book invitation originator",
    );
    const storage = StorageManager.emulate({ as: identity });
    const coverageDir = Deno.env.get("CF_PATTERN_COVERAGE_DIR");
    const coverage = coverageDir ? new PatternCoverageCollector() : undefined;
    const navigations: string[] = [];
    const runtime = new Runtime({
      navigateCallback: (target) => {
        navigations.push(entityRefToString(target.entityId));
      },
      patternCoverage: coverage,
      apiUrl: new URL("https://fabric.example/"),
      storageManager: storage,
      experimental: { agentBuiltin: true, serverExecution: false },
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    try {
      const program = await resolveLocalProgram(
        (request) => runtime.harness.resolve(request),
        { main: `${ROOT}apps/recommend-a-book/library/main.tsx`, root: ROOT },
      );
      const profileSpace = await Identity.fromPassphrase(
        "book originator profile",
      );
      const profile = await writeOwnProfile(
        runtime,
        profileSpace.did(),
        "reader-profile",
        "Originator",
      );
      // The library's `#profile` wish finds only the reader's own profile.
      const ownership = runtime.edit();
      expect(profileOwnership(runtime, profile, identity.did(), ownership))
        .toBe("own");
      ownership.abort();
      const tx = runtime.edit();
      const factory = await runtime.patternManager.compilePattern(program, {
        space: identity.did(),
        tx,
      });
      const resultSchema = factory.resultSchema as {
        properties: {
          invitation: { $ref: string };
          invitations: { items: { $ref: string } };
        };
        $defs: Record<string, { required: string[] }>;
      };
      expect(resultSchema.properties.invitation.$ref).not.toBe(
        resultSchema.properties.invitations.items.$ref,
      );
      const invitationDefinition = resultSchema.properties.invitation.$ref
        .split("/").at(-1)!;
      expect(resultSchema.$defs[invitationDefinition].required).toContain(
        "library",
      );
      expect(resultSchema.$defs[invitationDefinition].required).not.toContain(
        "publish",
      );
      seedHomeAgentQueue(runtime, identity.did(), tx);
      const home = runtime.getCell(
        identity.did(),
        "test-home-default-pattern",
        undefined,
        tx,
      );
      home.key("profiles").set([profile]);
      home.key("defaultProfile").set({ profile });
      const library = runtime.run(
        tx,
        factory,
        {},
        runtime.getCell(
          identity.did(),
          "personal-library",
          factory.resultSchema,
          tx,
        ),
      );
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();
      const run = library.key("seeding", "run");
      await waitForCellValue(runtime, run, (value) => value !== undefined, {
        stuckLabel: "the personal library submits its seeding request",
      });
      const complete = runtime.edit();
      const seed = runtime.getCell(identity.did(), "library-seed-result", {
        type: "object",
        ifc: { confidentiality: [cfcAtom.user(identity.did())] },
      }, complete);
      seed.set({
        books: [{ title: "Kindred", author: "Octavia E. Butler" }],
        favoriteAuthors: ["Ursula K. Le Guin"],
      });
      run.withTx(complete).key("result").set(seed);
      run.withTx(complete).key("state").set("completed");
      expect((await complete.commit().settled).error).toBeUndefined();
      await waitForCellValue(
        runtime,
        library.key("reading", "books"),
        (value) => Array.isArray(value) && value.length === 1,
        {
          stuckLabel: "the agent result seeds the visible reading list",
        },
      );
      await runtime.editWithRetry((tx) =>
        library.withTx(tx).key("addBook").send({
          title: "Solaris",
          author: "Stanisław Lem",
        })
      );
      await waitForCellValue(
        runtime,
        library.key("reading", "books"),
        (value) => Array.isArray(value) && value.length === 2,
        {
          stuckLabel: "the reader adds a book to the seeded list",
        },
      );
      // The reader's shelf is on a Shelf, which shows a value only when
      // nobody but its viewer can read it, so each book and author appearing
      // there says the stored value is the reader's alone.
      const shelved = await renderedText(
        library.key(UI).asSchema(rendererVDOMSchema),
        identity.did(),
        ["Kindred", "Solaris", "Ursula K. Le Guin"],
      );
      const shelvedText = shelved.map(([, text]) => text);
      expect(shelvedText).toContain("Kindred");
      expect(shelvedText).toContain("Solaris");
      expect(shelvedText).toContain("Ursula K. Le Guin");
      expect(shelved.filter(([tag]) => tag === "cf-cfc-blocked")).toEqual([]);
      await runtime.editWithRetry((tx) =>
        library.withTx(tx).key("createInvitation").send()
      );
      await waitForCellValue(
        runtime,
        library.key("invitationReady"),
        (value) => value === true,
        {
          stuckLabel: "the create action makes the invitation available",
        },
      );
      const invitation = library.key("invitation");
      expect(invitation.getAsNormalizedFullLink().space).toBe(identity.did());
      await invitation.sync();
      const view = library.key(UI).asSchema(rendererVDOMSchema);
      const shareProps = await elementProps(view, "cf-share-snapshot");
      expect(shareProps).toBeDefined();
      if (!shareProps) throw new Error("The native sharing surface is absent");
      const rawShareProps = shareProps.getRawUntyped({
        frozen: false,
      }) as Record<string, unknown>;
      expect(rawShareProps.audienceKind).toBe("space");
      const source = binding(shareProps, "$source");
      const recipient = binding(shareProps, "$recipient");
      const sharedResult = binding(shareProps, "$result");
      expect(source.equals(library.key("reading").resolveAsCell())).toBe(true);
      expect(recipient.equals(invitation.resolveAsCell())).toBe(true);
      expect(sharedResult.equals(
        library.key("publishedLibrary", "value").resolveAsCell(),
      )).toBe(true);
      const prepared = prepareSnapshotShare(source, { space: recipient });
      expect(prepared.audience).toEqual(cfcAtom.space(
        invitation.getAsNormalizedFullLink().space,
      ));
      const shared = await commitSnapshotShare(prepared.consent, shareClick());
      const committed = await runtime.commitUiCellWrite(
        sharedResult,
        shared.getAsLink(),
        { blind: true },
      );
      expect(committed.error).toBeUndefined();
      await runtime.idle();
      expect(invitation.key("library", "value", "books").get()).toEqual([
        { title: "Kindred", author: "Octavia E. Butler" },
        { title: "Solaris", author: "Stanisław Lem" },
      ]);
      expect(invitation.key("library", "value", "favoriteAuthors").get())
        .toEqual(["Ursula K. Le Guin"]);
      const publicPointer = invitation.key("library", "value").resolveAsCell();
      expect(publicPointer.equals(library.key("reading"))).toBe(false);
      expect(library.key("reading", "books").get()).toEqual([
        { title: "Kindred", author: "Octavia E. Butler" },
        { title: "Solaris", author: "Stanisław Lem" },
      ]);
      const openProps = await elementProps(
        view,
        "cf-button",
        "Open recommendation invitation",
      );
      expect(openProps).toBeDefined();
      if (!openProps) throw new Error("The invitation needs an open action");
      const open = binding(openProps, "onClick");
      open.send({});
      await runtime.settled();
      expect(navigations).toEqual([
        entityRefToString(invitation.resolveAsCell().entityId),
      ]);
    } finally {
      if (coverage && coverageDir) {
        await writePatternCoverageLcov(
          coverage,
          join(
            coverageDir,
            "recommend-a-book-integration.pattern-coverage.lcov",
          ),
          {
            root: ROOT,
            checkoutRoot: CHECKOUT_ROOT,
            testName: PATTERN_COVERAGE_INTEGRATION_TEST_NAME,
          },
        );
      }
      await runtime.dispose();
    }
  });

  it("shows a first book on the reader's Shelf before any suggestion arrives", async () => {
    const identity = await Identity.fromPassphrase("book shelf first reader");
    const storage = StorageManager.emulate({ as: identity });
    const runtime = new Runtime({
      apiUrl: new URL("https://fabric.example/"),
      storageManager: storage,
      experimental: { agentBuiltin: true, serverExecution: false },
      cfcEnforcementMode: "enforce-strict",
      cfcFlowLabels: "persist",
    });
    try {
      const program = await resolveLocalProgram(
        (request) => runtime.harness.resolve(request),
        { main: `${ROOT}apps/recommend-a-book/library/main.tsx`, root: ROOT },
      );
      const tx = runtime.edit();
      const factory = await runtime.patternManager.compilePattern(program, {
        space: identity.did(),
        tx,
      });
      seedHomeAgentQueue(runtime, identity.did(), tx);
      const library = runtime.run(
        tx,
        factory,
        {},
        runtime.getCell(
          identity.did(),
          "first-book-library",
          factory.resultSchema,
          tx,
        ),
      );
      runtime.prepareTxForCommit(tx);
      expect((await tx.commit().settled).error).toBeUndefined();
      await runtime.editWithRetry((tx) =>
        library.withTx(tx).key("addBook").send({
          title: "Solaris",
          author: "Stanisław Lem",
        })
      );
      await runtime.editWithRetry((tx) =>
        library.withTx(tx).key("addAuthor").send({ name: "Octavia E. Butler" })
      );
      const shelved = await renderedText(
        library.key(UI).asSchema(rendererVDOMSchema),
        identity.did(),
        ["Solaris", "Octavia E. Butler"],
      );
      expect(shelved).toContainEqual(["strong", "Solaris"]);
      expect(shelved).toContainEqual(["cf-chip", "Octavia E. Butler"]);
      expect(shelved.filter(([tag]) => tag === "cf-cfc-blocked")).toEqual([]);
    } finally {
      await runtime.dispose();
    }
  });
});

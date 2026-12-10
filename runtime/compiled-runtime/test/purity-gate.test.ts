import { expect } from "@std/expect";
import { fromFileUrl, join, relative } from "@std/path";
import { describe, it } from "@std/testing/bdd";

import { compilePatternSource } from "@commonfabric/compiled-runtime";

const PACKAGE_ROOT = fromFileUrl(new URL("..", import.meta.url));

/**
 * Tokens that must never appear anywhere in `rust/`, `src/`, `demo/server.ts`,
 * or `demo/ui-html.ts`. Any match means use-case-specific logic has crept into
 * the generic host runtime, compiler, VM, server, or UI renderer.
 */
const FORBIDDEN_HOST_TOKENS = [
  // Pattern and legacy host-wrapper names
  "LunchPoll",
  "lunch-poll",
  "lunchPoll",
  "FabriChat",
  "fabrichat",
  "ProfileHome",
  "profile-home",
  "TopicsBoard",
  "topic-detail",
  "CompiledLunchPollWorkspace",
  "CompiledTopicsWorkspace",
  "CompiledFabriChatWorkspace",
  "CompiledProfileWorkspace",
  // Former host-side derived view / sorting / tallying / rendering helpers
  "rankOptionTallies",
  "summarizePlaces",
  "reactionTalliesOf",
  "viewPlaces",
  "renderLunchPoll",
  "renderTopics",
  "renderFabriChat",
  "renderProfiles",
  "cardRowsByActivity",
  "mentionableIndex",
  "crossrefTable",
  // Former app-specific compiler, VM, and runtime hooks
  "is_single_emoji",
  "isSingleEmoji",
  "adminMetaCheck",
  "spaceAccessCheck",
  "representsCallerCheck",
  "companionProfileSlots",
  "CF_STATEMENT_FIELD_NAMES",
  "LunchProfileCell",
  "ManagerProfileCell",
  "OwnerProtectedProfileWrite",
  "allocateSeq",
  '"team-eng"',
  "'team-eng'",
  '"owner-private"',
  "'owner-private'",
  // Former app-specific HTTP routes
  "/api/poll",
  "/api/topics",
  "/api/chat",
  "/api/profile",
] as const;

/**
 * Tokens forbidden in `demo/seed.ts` so seed configuration remains limited to
 * starter demo identities, pattern `.tsx` pointers, and initial seed tuples /
 * handler calls without derived-view computation.
 */
const FORBIDDEN_SEED_DERIVATION_TOKENS = [
  "rankOptionTallies",
  "summarizePlaces",
  "reactionTalliesOf",
  "viewPlaces",
  "renderLunchPoll",
  "renderTopics",
  "renderFabriChat",
  "renderProfiles",
  "CompiledLunchPollWorkspace",
  "CompiledTopicsWorkspace",
  "CompiledFabriChatWorkspace",
  "CompiledProfileWorkspace",
] as const;

async function collectSourceFiles(dirPath: string): Promise<string[]> {
  const results: string[] = [];
  for await (const entry of Deno.readDir(dirPath)) {
    const fullPath = join(dirPath, entry.name);
    if (entry.isDirectory) {
      for (const child of await collectSourceFiles(fullPath)) {
        results.push(child);
      }
    } else if (
      entry.isFile &&
      (entry.name.endsWith(".ts") ||
        entry.name.endsWith(".tsx") ||
        entry.name.endsWith(".js") ||
        entry.name.endsWith(".rs"))
    ) {
      results.push(fullPath);
    }
  }
  results.sort();
  return results;
}

describe("compiled-runtime host purity gate", () => {
  it("forbids src/patterns and src/slices directories inside the generic runtime tree", async () => {
    // Pattern source modules live exclusively in patterns/*.tsx and scenario
    // benchmarks live in benchmarks/, never inside src/.

    await expect(
      Deno.stat(join(PACKAGE_ROOT, "src", "patterns")),
    ).rejects.toBeInstanceOf(Deno.errors.NotFound);
    await expect(
      Deno.stat(join(PACKAGE_ROOT, "src", "slices")),
    ).rejects.toBeInstanceOf(Deno.errors.NotFound);
  });

  it("keeps rust/, src/, demo/server.ts, and demo/ui-html.ts free of use-case-specific identifiers", async () => {
    // Every file in the Rust VM, TypeScript runtime/compiler, generic demo
    // server, and generic UI client must remain 100% pattern-agnostic.

    const hostFiles = [
      ...await collectSourceFiles(join(PACKAGE_ROOT, "rust")),
      ...await collectSourceFiles(join(PACKAGE_ROOT, "src")),
      join(PACKAGE_ROOT, "demo", "server.ts"),
      join(PACKAGE_ROOT, "demo", "ui-html.ts"),
    ];

    const violations: string[] = [];
    for (const filePath of hostFiles) {
      const content = await Deno.readTextFile(filePath);
      const relPath = relative(PACKAGE_ROOT, filePath);
      for (const token of FORBIDDEN_HOST_TOKENS) {
        if (content.includes(token)) {
          violations.push(`${relPath}: contains forbidden app token ${token}`);
        }
      }
    }

    expect(violations).toEqual([]);
  });

  it("restricts demo/seed.ts to identity config, pattern file pointers, and starter data", async () => {
    // Seed configuration may point at patterns/*.tsx and create starter demo
    // identities/tuples, but must never compute derived views or render UI.

    const seedPath = join(PACKAGE_ROOT, "demo", "seed.ts");
    const content = await Deno.readTextFile(seedPath);
    const violations: string[] = [];
    for (const token of FORBIDDEN_SEED_DERIVATION_TOKENS) {
      if (content.includes(token)) {
        violations.push(`demo/seed.ts: contains forbidden helper ${token}`);
      }
    }

    expect(violations).toEqual([]);
  });

  it("compiles every patterns/*.tsx module with zero errors and zero legacy compartment fallbacks", async () => {
    // All pattern logic must lower cleanly into PlanBundle GraphIr + TypedSsa
    // + declarative UiSurfaceManifest.uiTree without legacy host fallbacks.

    const patternsDir = join(PACKAGE_ROOT, "patterns");
    const patternFiles = await collectSourceFiles(patternsDir);
    expect(patternFiles.length).toBeGreaterThanOrEqual(6);

    for (const filePath of patternFiles) {
      const sourceText = await Deno.readTextFile(filePath);
      const relPath = relative(PACKAGE_ROOT, filePath);
      const bundle = compilePatternSource({
        file: relPath,
        sourceText,
      });
      const errorDiagnostics = bundle.diagnostics.filter(
        (diag) => diag.severity === "error",
      );
      expect(
        errorDiagnostics.map((d) => `${relPath}: ${d.code} ${d.message}`),
      ).toEqual([]);
      expect(bundle.legacyNodes).toEqual([]);
    }
  });
});

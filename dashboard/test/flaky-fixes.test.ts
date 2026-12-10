import { expect } from "@std/expect";
import { stub } from "@std/testing/mock";
import {
  type Disagreement,
  type Manifest,
  sampleEntry,
  sampleManifest,
  type TestFailure,
  type TestIdentity,
  testIdentityKey,
} from "@commonfabric/test-support/records";
import { afterEach, beforeEach, describe, it } from "@commonfabric/test-support/test";

import { type Contains, containsOnGitHub, FlakyFixes } from "../flaky-fixes.ts";
import { flakyFixesPath, flakyTestsJsonPath } from "../flaky-tests-json.ts";
import { testSelectionPage } from "../test-selection-page.ts";
import { makeTestFlakes } from "../tiles/test-flakes.ts";
import { makeTestSelection } from "../tiles/test-selection.ts";
import type { Ctx, TileView } from "../types.ts";
import { CFS_DATASET, LABS_DATASET, REPO } from "../config.ts";

const NOW = Date.parse("2026-08-20T04:00:00.000Z");
const NEXT_MANIFEST = "2026-08-20T07:00:00.000Z";
const FIX = "f".repeat(40);
const NEXT_FIX = "e".repeat(40);

const FIRST: TestIdentity = { k: "unit", s: "memory", n: "space > writes" };
const SECOND: TestIdentity = { k: "unit", s: "shell", n: "login", v: "opposite" };
const FIRST_NAMES = {
  kind: "unit",
  member: "memory",
  name: "space > writes",
  variant: null,
};
const SECOND_NAMES = {
  kind: "unit",
  member: "shell",
  name: "login",
  variant: "opposite",
};

/** A failure on main at `commit`. */
function failureAt(commit: string, day = "2026-08-19"): TestFailure {
  return {
    day,
    commit,
    failed: {
      place: "main",
      ci: { runId: "1001", runAttempt: 1, job: "Test (3/8)" },
    },
  };
}

/** What a manifest carries of one held-back test. */
interface Held {
  test: TestIdentity;
  mainFailures?: TestFailure[];
  disagreements?: Disagreement[];
}

/** A manifest holding back each of `held`, and one steady test besides. */
function holding(...held: Held[]): Manifest {
  return holdingAt("2026-08-20T03:00:00.000Z", ...held);
}

/** Like `holding()`, except for a manifest made at `generatedAt`. */
function holdingAt(generatedAt: string, ...held: Held[]): Manifest {
  const entries = held.map(({ test, ...failures }) =>
    sampleEntry(test, { flakeRate: 0.42, ...failures })
  );
  return sampleManifest({
    generatedAt,
    entries: [...entries, sampleEntry({ k: "unit", s: "memory", n: "steady" })],
    withheld: entries.map(({ test, suite }) => ({
      test,
      suite,
      reason: "flaky" as const,
    })),
  });
}

describe("flaky-fixes", () => {
  // `containing` holds the commits that contain a fix, `main` among them, and
  // `asked` each question put to GitHub. A commit in `unreachable` cannot be
  // asked about, and GitHub does not hold one in `absent`.

  let file: string;
  let containing: Set<string>;
  let unreachable: Set<string>;
  let absent: Set<string>;
  let asked: string[];
  let manifest: Manifest | undefined;

  const contains: Contains = (commit, fix) => {
    asked.push(`${fix.slice(0, 1)} in ${commit}`);
    return unreachable.has(commit)
      ? Promise.reject(new Error("HTTP 502"))
      : Promise.resolve(absent.has(commit) ? undefined : containing.has(commit));
  };
  const fixesHere = () => new FlakyFixes(LABS_DATASET, { file, contains, now: () => NOW });

  beforeEach(async () => {
    file = `${await Deno.makeTempDir()}/fixes.json`;
    containing = new Set(["main"]);
    unreachable = new Set();
    absent = new Set();
    asked = [];
    manifest = holding({ test: FIRST }, { test: SECOND });
  });

  afterEach(async () => {
    await Deno.remove(file.slice(0, file.lastIndexOf("/")), {
      recursive: true,
    });
  });

  describe("FlakyFixes", () => {
    describe("instance members", () => {
      /** The status of `test` against `held`. */
      const statusIn = async (
        fixes: FlakyFixes,
        held: Manifest,
        test = FIRST,
      ) => (await fixes.states(held)).get(testIdentityKey(test))?.status;

      describe("states()", () => {
        it("returns nothing for tests nobody has marked", async () => {
          expect((await fixesHere().states(manifest!)).size).toBe(0);
          expect(asked).toEqual([]);
        });

        it("returns the marked test as tentatively fixed, and not another", async () => {
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const states = await fixes.states(manifest!);
          expect([...states]).toEqual([[testIdentityKey(FIRST), {
            commit: FIX,
            markedAt: "2026-08-20T04:00:00.000Z",
            status: "tentative",
          }]]);
        });

        it("tells a variant from the test without it", async () => {
          const fixes = fixesHere();
          await fixes.mark([SECOND], FIX, manifest!);
          const { v: _, ...plain } = SECOND;
          const held = holding({ test: plain }, { test: SECOND });
          expect(await statusIn(fixes, held, SECOND)).toBe("tentative");
          expect(await statusIn(fixes, held, plain)).toBeUndefined();
        });

        it("leaves a test failing only without the fix tentatively fixed", async () => {
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const held = holding({
            test: FIRST,
            mainFailures: [failureAt("before")],
            disagreements: [failureAt("stale-branch")],
          });
          expect(await statusIn(fixes, held)).toBe("tentative");
          expect(asked).toEqual(["f in before", "f in stale-branch"]);
        });

        for (const kind of ["mainFailures", "disagreements"] as const) {
          it(`returns the newest of \`${kind}\` at a commit containing the fix`, async () => {
            containing.add("after").add("later");
            const fixes = fixesHere();
            await fixes.mark([FIRST], FIX, manifest!);
            const later = failureAt("later", "2026-08-20");
            const held = holding({
              test: FIRST,
              [kind]: [failureAt("before"), failureAt("after"), later],
            });
            expect((await fixes.states(held)).get(testIdentityKey(FIRST)))
              .toEqual({
                commit: FIX,
                markedAt: "2026-08-20T04:00:00.000Z",
                status: "failed",
                failure: later,
              });
          });
        }

        it("remembers a failure that a later manifest no longer carries", async () => {
          containing.add("after");
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const failure = failureAt("after");
          await fixes.states(holding({ test: FIRST, mainFailures: [failure] }));
          const states = await fixesHere().states(holding({ test: FIRST }));
          expect(states.get(testIdentityKey(FIRST))).toMatchObject({
            status: "failed",
            failure,
          });
        });

        it("cannot say while GitHub cannot, and asks again once it can", async () => {
          using errors = stub(console, "error");
          unreachable.add("sometime");
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const held = holding({
            test: FIRST,
            mainFailures: [failureAt("sometime")],
          });
          expect(await statusIn(fixes, held)).toBe("unchecked");
          expect(errors.calls.length).toBe(1);
          unreachable.clear();
          expect(await statusIn(fixes, held)).toBe("tentative");
        });

        it("lets a failure with the fix outweigh one that cannot be placed", async () => {
          using _errors = stub(console, "error");
          containing.add("after");
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const placed = { test: FIRST, mainFailures: [failureAt("after")] };
          unreachable.add("after");
          expect(await statusIn(fixes, holding(placed))).toBe("unchecked");
          unreachable.clear();
          unreachable.add("sometime");
          const both = holding({
            test: FIRST,
            mainFailures: [failureAt("after"), failureAt("sometime")],
          });
          await statusIn(fixes, both);
          expect(await statusIn(fixes, both)).toBe("failed");
        });

        it("names the newer of two failures on one day", async () => {
          containing.add("earlier").add("later");
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const states = await fixes.states(holding({
            test: FIRST,
            mainFailures: [failureAt("earlier"), failureAt("later")],
          }));
          expect(states.get(testIdentityKey(FIRST))?.failure?.commit).toBe(
            "later",
          );
        });

        it("cannot say for a commit GitHub does not hold, and asks of it once", async () => {
          absent.add("gone");
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const held = holding({
            test: FIRST,
            mainFailures: [failureAt("gone")],
          });
          expect(await statusIn(fixes, held)).toBe("unchecked");
          expect(await statusIn(fixes, held)).toBe("unchecked");
          expect(asked).toEqual(["f in gone"]);
        });

        it("leaves out what failed on a workstation, which may hold edits", async () => {
          containing.add("after");
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const held = holding({
            test: FIRST,
            disagreements: [{
              ...failureAt("after"),
              failed: { place: "local" },
            }],
          });
          expect(await statusIn(fixes, held)).toBe("tentative");
        });

        it("puts the questions of several tests together, stopping at the first GitHub cannot answer", async () => {
          using errors = stub(console, "error");
          for (let at = 0; at < 30; at++) unreachable.add(`commit ${at}`);
          const fixes = fixesHere();
          await fixes.mark([FIRST, SECOND], FIX, manifest!);
          await fixes.states(holding(
            ...[FIRST, SECOND].map((test, index) => ({
              test,
              mainFailures: Array.from(
                { length: 15 },
                (_, at) => failureAt(`commit ${index * 15 + at}`),
              ),
            })),
          ));
          expect(asked.length).toBeLessThan(30);
          expect(errors.calls.length).toBe(1);
        });

        it("asks once of each commit, however often it is read", async () => {
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          const held = holding({
            test: FIRST,
            mainFailures: [failureAt("before")],
            disagreements: [failureAt("before")],
          });
          await Promise.all([fixes.states(held), fixes.states(held)]);
          await fixes.states(held);
          expect(asked).toEqual(["f in before"]);
        });

        it("forgets the mark of a test a newer manifest no longer holds back", async () => {
          const fixes = fixesHere();
          await fixes.mark([FIRST, SECOND], FIX, manifest!);
          await fixes.states(holdingAt(NEXT_MANIFEST, { test: SECOND }));
          const states = await fixesHere().states(manifest!);
          expect([...states.keys()]).toEqual([testIdentityKey(SECOND)]);
        });

        it("keeps a mark whose test an older manifest did not hold back", async () => {
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          await fixes.states(
            holdingAt("2026-08-19T23:00:00.000Z", { test: SECOND }),
          );
          expect(await statusIn(fixes, manifest!)).toBe("tentative");
        });

        it("keeps every mark through a manifest with no tests", async () => {
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          await fixes.states({
            ...holdingAt(NEXT_MANIFEST),
            entries: [],
          });
          expect(await statusIn(fixes, manifest!)).toBe("tentative");
        });

        it("keeps a mark made while another test's failure was looked into", async () => {
          containing.add("after");
          const looking = Promise.withResolvers<void>();
          const gate = Promise.withResolvers<void>();
          const fixes = new FlakyFixes(LABS_DATASET, {
            file,
            now: () => NOW,
            contains: async (commit, fix) => {
              looking.resolve();
              await gate.promise;
              return contains(commit, fix);
            },
          });
          await fixes.mark([FIRST], FIX, manifest!);
          const settling = fixes.states(holdingAt(
            NEXT_MANIFEST,
            { test: FIRST, mainFailures: [failureAt("after")] },
          ));
          await looking.promise;
          await fixes.mark([SECOND], FIX, manifest!);
          gate.resolve();
          await settling;
          expect((await fixesHere().states(manifest!)).size).toBe(2);
        });

        it("keeps a mark for a held-back test the corpus lacks", async () => {
          const fixes = fixesHere();
          await fixes.mark([FIRST], FIX, manifest!);
          expect(await statusIn(fixes, { ...manifest!, entries: [] }))
            .toBe("tentative");
        });

        it("keeps a mark made while an earlier one's failure was looked into", async () => {
          containing.add("after");
          const looking = Promise.withResolvers<void>();
          const gate = Promise.withResolvers<void>();
          const fixes = new FlakyFixes(LABS_DATASET, {
            file,
            now: () => NOW,
            contains: async (commit, fix) => {
              looking.resolve();
              await gate.promise;
              return contains(commit, fix);
            },
          });
          await fixes.mark([FIRST], FIX, manifest!);
          const settling = fixes.states(
            holding({ test: FIRST, mainFailures: [failureAt("after")] }),
          );
          await looking.promise;
          await fixes.mark([FIRST], NEXT_FIX, manifest!);
          gate.resolve();
          await settling;
          expect(
            (await fixes.states(manifest!)).get(testIdentityKey(FIRST)),
          ).toMatchObject({ commit: NEXT_FIX, status: "tentative" });
        });

        it("throws for a file that does not hold marks", async () => {
          await Deno.writeTextFile(file, '{"marks":[{"commit":1}]}');
          await expect(fixesHere().states(manifest!)).rejects.toThrow();
          await Deno.writeTextFile(file, "not JSON");
          await expect(fixesHere().states(manifest!)).rejects.toThrow();
        });

        it("throws for a mark holding something other than a failure", async () => {
          await Deno.writeTextFile(
            file,
            JSON.stringify({
              marks: [{
                test: FIRST,
                commit: FIX,
                markedAt: "2026-08-20T04:00:00.000Z",
                manifestAt: "2026-08-20T03:00:00.000Z",
                failure: { day: "someday" },
              }],
            }),
          );
          await expect(fixesHere().states(manifest!)).rejects.toThrow(
            "not a failure",
          );
        });
      });

      describe("mark()", () => {
        it("replaces the mark a test has, a failure against it included", async () => {
          containing.add("after");
          const fixes = fixesHere();
          await fixes.mark([FIRST, SECOND], FIX, manifest!);
          const held = holding(
            { test: FIRST, mainFailures: [failureAt("after")] },
            { test: SECOND },
          );
          await fixes.states(held);
          containing.delete("after");
          await fixes.mark([FIRST], NEXT_FIX, manifest!);
          const states = await fixes.states(held);
          expect(states.get(testIdentityKey(FIRST))).toMatchObject({
            commit: NEXT_FIX,
            status: "tentative",
          });
          expect(states.get(testIdentityKey(SECOND))?.commit).toBe(FIX);
        });

        it("keeps fields of the file that it does not know", async () => {
          await Deno.writeTextFile(
            file,
            JSON.stringify({
              kept: 1,
              marks: [{
                test: SECOND,
                commit: FIX,
                markedAt: "2026-08-20T04:00:00.000Z",
                manifestAt: "2026-08-20T03:00:00.000Z",
                alsoKept: 2,
              }],
            }),
          );
          await fixesHere().mark([FIRST], FIX, manifest!);
          expect(JSON.parse(await Deno.readTextFile(file))).toMatchObject({
            kept: 1,
            marks: [{ test: SECOND, alsoKept: 2 }, { test: FIRST }],
          });
        });

        it("keeps one mark for a test named twice", async () => {
          await fixesHere().mark([FIRST, { ...FIRST }], FIX, manifest!);
          expect(JSON.parse(await Deno.readTextFile(file)).marks.length).toBe(1);
        });

        it("keeps every mark made at the same time", async () => {
          const fixes = fixesHere();
          await Promise.all([
            fixes.mark([FIRST], FIX, manifest!),
            fixesHere().mark([SECOND], FIX, manifest!),
          ]);
          expect((await fixesHere().states(manifest!)).size).toBe(2);
        });
      });

      describe("withdraw()", () => {
        it("removes the mark of each named test, and of no other", async () => {
          const fixes = fixesHere();
          await fixes.mark([FIRST, SECOND], FIX, manifest!);
          await fixes.withdraw([FIRST]);
          expect([...(await fixes.states(manifest!)).keys()]).toEqual([
            testIdentityKey(SECOND),
          ]);
        });
      });

      describe("isOnMain()", () => {
        it("returns whether `main` contains the commit", async () => {
          expect(await fixesHere().isOnMain(FIX)).toBe(true);
          containing.delete("main");
          expect(await fixesHere().isOnMain(FIX)).toBe(false);
          absent.add("main");
          expect(await fixesHere().isOnMain(FIX)).toBe(false);
        });
      });
    });
  });

  describe("containsOnGitHub()", () => {
    /** What it returns when GitHub answers with `answer`. */
    async function given(answer: Response) {
      const urls: string[] = [];
      using _token = stub(
        Deno.env,
        "get",
        (name) => name === "GH_TOKEN" ? "test-token" : undefined,
      );
      using _fetch = stub(globalThis, "fetch", (input) => {
        urls.push(input instanceof Request ? input.url : String(input));
        return Promise.resolve(answer);
      });
      const result = await containsOnGitHub(REPO, "head", FIX);
      return { result, urls };
    }

    for (
      const [status, expected] of [
        ["ahead", true],
        ["identical", true],
        ["behind", false],
        ["diverged", false],
      ] as const
    ) {
      it(`returns \`${expected}\` for a commit that is ${status}`, async () => {
        const { result, urls } = await given(Response.json({ status }));
        expect(result).toBe(expected);
        expect(urls[0]).toContain(
          `/repos/commonfabric/labs/compare/${FIX}...head?`,
        );
      });
    }

    it("returns `undefined` for a commit GitHub does not hold", async () => {
      const { result } = await given(new Response("{}", { status: 404 }));
      expect(result).toBeUndefined();
    });

    it("throws for an answer that is not a comparison", async () => {
      await expect(given(Response.json({ status: "elsewhere" }))).rejects
        .toThrow("status");
    });

    it("throws when GitHub cannot say", async () => {
      using _errors = stub(console, "error");
      await expect(given(new Response("down", { status: 502 }))).rejects
        .toThrow("502");
    });

    it("is what a repository's marks ask about that repository's commits", async () => {
      const urls: string[] = [];
      using _token = stub(
        Deno.env,
        "get",
        (name) => name === "GH_TOKEN" ? "test-token" : undefined,
      );
      using _fetch = stub(globalThis, "fetch", (input) => {
        urls.push(input instanceof Request ? input.url : String(input));
        return Promise.resolve(Response.json({ status: "ahead" }));
      });
      expect(await new FlakyFixes(CFS_DATASET).isOnMain(FIX))
        .toBe(true);
      expect(await new FlakyFixes(LABS_DATASET).isOnMain(FIX))
        .toBe(true);
      expect(urls.map((url) => new URL(url).pathname)).toEqual([
        `/repos/${CFS_DATASET.repo}/compare/${FIX}...main`,
        `/repos/${LABS_DATASET.repo}/compare/${FIX}...main`,
      ]);
    });
  });

  describe("what the dashboard shows", () => {
    const source = () => ({
      latest: () => Promise.resolve(manifest),
      history: () => Promise.resolve({ samples: [], errors: [] }),
    });

    /** The tile's view, which needs nothing of the context. */
    function tileView(fixes: FlakyFixes): Promise<TileView> {
      const tile = makeTestFlakes(LABS_DATASET, { source: source(), fixes, now: () => NOW });
      const ctx: Ctx = {
        runs: () => Promise.resolve([]),
        runsFor: () => Promise.resolve([]),
        env: () => undefined,
      };
      return tile.collect(ctx);
    }

    /** The response of the tile's route at `path`. */
    function served(fixes: FlakyFixes, path: string, init?: RequestInit) {
      const url = new URL(`http://dashboard${path}`);
      const route = makeTestFlakes(LABS_DATASET, { source: source(), fixes, now: () => NOW })
        .routes?.find((held) => held.path === path);
      if (route === undefined) throw new Error(`no route at ${path}`);
      return Promise.resolve(route.handler(new Request(url, init), url));
    }

    /** The response to a request to the fixes path holding `body`. */
    const request = (fixes: FlakyFixes, method: string, body: unknown) =>
      served(fixes, flakyFixesPath(LABS_DATASET), {
        method,
        body: JSON.stringify(body),
      });

    describe("the flaky tests tile", () => {
      it("counts only the tests not tentatively fixed, and says how many are", async () => {
        const fixes = fixesHere();
        await fixes.mark([FIRST], FIX, manifest!);
        expect(await tileView(fixes)).toMatchObject({
          status: "warn",
          value: "1 flaky test",
          sub: "1 tentatively fixed · 1h old",
          href: "/labs/test-selection#flaky",
        });
      });

      it("is good once every test is tentatively fixed", async () => {
        const fixes = fixesHere();
        await fixes.mark([FIRST, SECOND], FIX, manifest!);
        expect(await tileView(fixes)).toMatchObject({
          status: "good",
          value: "no unfixed flakes",
          sub: "2 tentatively fixed · 1h old",
          href: "/labs/test-selection#tentatively-fixed",
        });
      });

      it("counts a test again once it fails with the fix", async () => {
        containing.add("after");
        manifest = holding({
          test: FIRST,
          mainFailures: [failureAt("after")],
        });
        const fixes = fixesHere();
        await fixes.mark([FIRST], FIX, manifest!);
        expect(await tileView(fixes)).toMatchObject({
          status: "warn",
          value: "1 flaky test",
          sub: "60 days of runs · 1h old",
        });
      });

      it("counts a test whose failures cannot be placed", async () => {
        using _errors = stub(console, "error");
        unreachable.add("sometime");
        manifest = holding({
          test: FIRST,
          mainFailures: [failureAt("sometime")],
        });
        const fixes = fixesHere();
        await fixes.mark([FIRST], FIX, manifest!);
        expect((await tileView(fixes)).status).toBe("warn");
      });

      it("turns red by the tests not tentatively fixed alone", async () => {
        const tests = Array.from({ length: 10 }, (_, at) => ({
          test: { k: "unit", s: "memory", n: `test ${at}` },
        }));
        manifest = holding(...tests);
        const fixes = fixesHere();
        expect((await tileView(fixes)).status).toBe("bad");
        await fixes.mark([tests[0]!.test], FIX, manifest!);
        expect((await tileView(fixes)).status).toBe("warn");
      });

      it("is gray when the marks cannot be read", async () => {
        await Deno.writeTextFile(file, "not JSON");
        using errors = stub(console, "error");
        expect(await tileView(fixesHere())).toMatchObject({
          status: "unknown",
          value: "—",
          sub: "marks of fixes unreadable",
        });
        expect(errors.calls.length).toBe(1);
      });
    });

    describe("the test selection page", () => {
      /** The page's markup. */
      const page = async (fixes: FlakyFixes) =>
        testSelectionPage(LABS_DATASET, manifest, NOW, await fixes.states(manifest!)).body;

      it("lists the tentatively fixed apart from the rest, with the fix", async () => {
        const fixes = fixesHere();
        await fixes.mark([SECOND], FIX, manifest!);
        const body = await page(fixes);
        const [rest, tentative] = body.split('id="tentatively-fixed"');
        expect(rest).toContain("Held back as flaky · 1");
        expect(rest).toContain("space &gt; writes");
        expect(rest).toContain("2 (1 tentatively fixed)");
        expect(tentative).toContain("login");
        expect(tentative).not.toContain("space &gt; writes");
        expect(tentative).toContain(
          `<a href="https://github.com/commonfabric/labs/commit/${FIX}">fffffff</a> · marked 0m ago`,
        );
      });

      it("has no section of tentatively fixed tests when there are none", async () => {
        const body = await page(fixesHere());
        expect(body).not.toContain('id="tentatively-fixed"');
        expect(body).not.toContain("tentatively fixed)");
      });

      it("says which run a test failed in again, beside the rest", async () => {
        containing.add("after");
        manifest = holding({
          test: FIRST,
          mainFailures: [failureAt("after")],
        });
        const fixes = fixesHere();
        await fixes.mark([FIRST], FIX, manifest!);
        const body = await page(fixes);
        expect(body).not.toContain('id="tentatively-fixed"');
        expect(body).toContain(
          "fffffff</a> · failed again yesterday · " +
            '<a href="https://github.com/commonfabric/labs/actions/runs/1001/attempts/1">Test (3/8)</a>',
        );
      });

      it("says so of a test whose failures cannot be placed", async () => {
        using _errors = stub(console, "error");
        unreachable.add("sometime");
        manifest = holding({
          test: FIRST,
          mainFailures: [failureAt("sometime")],
        });
        const fixes = fixesHere();
        await fixes.mark([FIRST], FIX, manifest!);
        expect(await page(fixes)).toContain("failures unchecked");
      });

      it("is served with the marks", async () => {
        const fixes = fixesHere();
        await fixes.mark([FIRST], FIX, manifest!);
        const url = new URL("http://dashboard/labs/test-selection");
        const [route] = makeTestSelection(LABS_DATASET, { source: source(), fixes }).routes!;
        const response = await route!.handler(new Request(url), url);
        expect(await response.text()).toContain('id="tentatively-fixed"');
      });
    });

    describe("marks that cannot be read", () => {
      beforeEach(() => Deno.writeTextFile(file, "not JSON"));

      it("leave the page listing every test, and saying so", async () => {
        using _errors = stub(console, "error");
        const url = new URL("http://dashboard/labs/test-selection");
        const [route] = makeTestSelection(LABS_DATASET, {
          source: source(),
          fixes: fixesHere(),
        }).routes!;
        const response = await route!.handler(new Request(url), url);
        expect(response.status).toBe(200);
        const body = await response.text();
        expect(body).toContain("could not be read, so every test is listed");
        expect(body).toContain("Held back as flaky · 2");
      });

      it("are answered with 503 wherever marks are asked for or changed", async () => {
        using _errors = stub(console, "error");
        const fixes = fixesHere();
        const responses = await Promise.all([
          served(fixes, flakyTestsJsonPath(LABS_DATASET)),
          request(fixes, "PUT", { commit: FIX, tests: [FIRST_NAMES] }),
          request(fixes, "DELETE", { tests: [FIRST_NAMES] }),
        ]);
        expect(responses.map(({ status }) => status)).toEqual([503, 503, 503]);
      });
    });

    describe("flaky.json", () => {
      it("says how to mark a test as fixed", async () => {
        const { marking } =
          await (await served(fixesHere(), flakyTestsJsonPath(LABS_DATASET))).json();
        expect(marking).toContain(`PUT to ${flakyFixesPath(LABS_DATASET)}`);
      });

      it("gives the fix of a marked test, and `null` for another", async () => {
        const fixes = fixesHere();
        await fixes.mark([FIRST], FIX, manifest!);
        const { tests } =
          await (await served(fixes, flakyTestsJsonPath(LABS_DATASET))).json();
        expect(tests).toMatchObject([
          {
            name: "space > writes",
            fix: {
              commit: FIX,
              url: `https://github.com/commonfabric/labs/commit/${FIX}`,
              markedAt: "2026-08-20T04:00:00.000Z",
              status: "tentative",
              failure: null,
            },
          },
          { name: "login", fix: null },
        ]);
      });

      it("gives the failures on main, newest first, and the one with the fix", async () => {
        containing.add("after");
        manifest = holding({
          test: FIRST,
          mainFailures: [failureAt("before"), failureAt("after")],
        });
        const fixes = fixesHere();
        await fixes.mark([FIRST], FIX, manifest!);
        const { tests } =
          await (await served(fixes, flakyTestsJsonPath(LABS_DATASET))).json();
        const failed = {
          place: "main",
          runId: "1001",
          runAttempt: 1,
          job: "Test (3/8)",
          url:
            "https://github.com/commonfabric/labs/actions/runs/1001/attempts/1",
        };
        const after = { day: "2026-08-19", commit: "after", seed: null, failed };
        expect(tests[0].mainFailures).toEqual([
          after,
          { ...after, commit: "before" },
        ]);
        expect(tests[0].fix).toMatchObject({ status: "failed", failure: after });
      });
    });

    describe("a request to mark tests", () => {
      it("marks each test it names, as `flaky.json` names them, and reports them", async () => {
        const fixes = fixesHere();
        const { tests } =
          await (await served(fixes, flakyTestsJsonPath(LABS_DATASET))).json();
        const response = await request(fixes, "PUT", { commit: FIX, tests });
        expect(response.status).toBe(200);
        expect(await response.json()).toMatchObject({
          tests: [
            { ...FIRST_NAMES, fix: { commit: FIX, status: "tentative" } },
            { ...SECOND_NAMES, fix: { commit: FIX, status: "tentative" } },
          ],
        });
        expect((await tileView(fixes)).status).toBe("good");
      });

      it("reports only the tests it names", async () => {
        const fixes = fixesHere();
        await fixes.mark([SECOND], FIX, manifest!);
        const response = await request(fixes, "PUT", {
          commit: FIX,
          tests: [FIRST_NAMES],
        });
        expect((await response.json()).tests.length).toBe(1);
      });

      it("reports a test that has already failed with the fix", async () => {
        containing.add("after");
        manifest = holding({
          test: FIRST,
          mainFailures: [failureAt("after")],
        });
        const response = await request(fixesHere(), "PUT", {
          commit: FIX,
          tests: [FIRST_NAMES],
        });
        expect((await response.json()).tests[0].fix.status).toBe("failed");
      });

      it("marks none when one is not held back, and names that one", async () => {
        const fixes = fixesHere();
        const steady = { kind: "unit", member: "memory", name: "steady" };
        const response = await request(fixes, "PUT", {
          commit: FIX,
          tests: [FIRST_NAMES, steady],
        });
        expect(response.status).toBe(404);
        expect((await response.json()).tests).toEqual([
          { ...steady, variant: null },
        ]);
        expect((await fixes.states(manifest!)).size).toBe(0);
      });

      it("marks none while there is no manifest", async () => {
        manifest = undefined;
        const response = await request(fixesHere(), "PUT", {
          commit: FIX,
          tests: [FIRST_NAMES],
        });
        expect(response.status).toBe(404);
      });

      it("marks none for a commit that is not on main", async () => {
        containing.delete("main");
        const fixes = fixesHere();
        const response = await request(fixes, "PUT", {
          commit: FIX,
          tests: [FIRST_NAMES],
        });
        expect(response.status).toBe(409);
        expect((await fixes.states(manifest!)).size).toBe(0);
      });

      it("marks none while GitHub cannot say whether the commit is on main", async () => {
        using _errors = stub(console, "error");
        unreachable.add("main");
        const fixes = fixesHere();
        const response = await request(fixes, "PUT", {
          commit: FIX,
          tests: [FIRST_NAMES],
        });
        expect(response.status).toBe(503);
        expect((await fixes.states(manifest!)).size).toBe(0);
      });

      for (
        const [what, body] of [
          ["no commit", { tests: [FIRST_NAMES] }],
          ["a shortened commit", { commit: "abc1234", tests: [FIRST_NAMES] }],
          ["no tests", { commit: FIX, tests: [] }],
          ["part of a name", { commit: FIX, tests: [{ name: "login" }] }],
        ] as const
      ) {
        it(`refuses a body holding ${what}`, async () => {
          const response = await request(fixesHere(), "PUT", body);
          expect(response.status).toBe(400);
          expect((await response.json()).error).not.toBe("");
        });
      }

      it("refuses a body that is not JSON", async () => {
        const response = await served(fixesHere(), flakyFixesPath(LABS_DATASET), {
          method: "PUT",
          body: "not JSON",
        });
        expect(response.status).toBe(400);
      });

      it("refuses, and gives no permission for, the methods another site's page may send", async () => {
        for (const method of ["GET", "POST", "OPTIONS"]) {
          const response = await served(fixesHere(), flakyFixesPath(LABS_DATASET), {
            method,
          });
          expect(response.status).toBe(405);
          expect([...response.headers.keys()].join()).not.toContain(
            "access-control",
          );
          expect(response.headers.get("allow")).toBe("PUT, DELETE");
        }
      });
    });

    describe("a request to withdraw marks", () => {
      it("withdraws the mark of each test it names", async () => {
        const fixes = fixesHere();
        await fixes.mark([FIRST, SECOND], FIX, manifest!);
        const response = await request(fixes, "DELETE", {
          tests: [FIRST_NAMES],
        });
        expect(response.status).toBe(204);
        expect([...(await fixes.states(manifest!)).keys()]).toEqual([
          testIdentityKey(SECOND),
        ]);
      });

      it("refuses a body naming no tests", async () => {
        const response = await request(fixesHere(), "DELETE", {});
        expect(response.status).toBe(400);
      });
    });
  });
});

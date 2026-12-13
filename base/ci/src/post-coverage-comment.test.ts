import { expect } from "@std/expect";
import * as path from "@std/path";
import { describe, it } from "@commonfabric/test-support/test";
import { COVERAGE_SUGGESTION_MARKER } from "./ci-check-lib.ts";
import { gateComment } from "./coverage-gate.ts";
import { main } from "./post-coverage-comment.ts";

/** The repository the poster is handed. */
const BAKERY = "commonfabric/bakery";

/** The head commit the run that wrote a payload tested. */
const TESTED = "a".repeat(40);

/** A request the poster made that changes the pull request. */
interface Write {
  method: string;
  url: string;
  body: string;
}

/** What one run of the poster did and said. */
interface Run {
  /** The status it returned. */
  status: number;

  writes: Write[];
  /** The address of each request, in the order made. */
  requested: string[];
  /** The `Authorization` header of each request, in the order made. */
  authorizations: string[];
  logged: string[];
  errors: string[];
  warnings: string[];
}

/** How GitHub and the environment answer one run of the poster. */
interface RunOptions {
  /** The bodies of the comments already on the pull request. */
  existing?: readonly string[];

  /** The login those comments are written under; a workflow's by default. */
  author?: string;

  /** The status the comment listing answers with. */
  listingStatus?: number;

  /** The head commit the pull request reports. */
  head?: string;

  /** `HEAD_SHA`, or `null` to leave it unset. */
  tested?: string | null;

  /** The token the poster is given to write with. */
  token?: string;

  /** `GITHUB_REPOSITORY`, or `null` to leave it unset. */
  hosted?: string | null;

  /** The command line. */
  args?: readonly string[];

  /** Where the run records its writes, for a caller reading a run that throws. */
  writes?: Write[];
}

/** Runs the poster against a payload file holding `contents`. */
async function run(
  contents: string | undefined,
  {
    existing = [],
    author = "github-actions[bot]",
    listingStatus = 200,
    head = TESTED,
    tested = TESTED,
    token = "token",
    hosted = null,
    args = [],
    writes = [],
  }: RunOptions = {},
): Promise<Run> {
  const dir = await Deno.makeTempDir({ prefix: "coverage-comment-test-" });
  const file = path.join(dir, "coverage-comment.json");
  if (contents !== undefined) await Deno.writeTextFile(file, contents);

  const result: Run = {
    status: -1,
    writes,
    requested: [],
    authorizations: [],
    logged: [],
    errors: [],
    warnings: [],
  };
  const originals = {
    fetch: globalThis.fetch,
    log: console.log,
    error: console.error,
    warn: console.warn,
  };
  const text = (args: unknown[]) => args.map(String).join(" ");
  console.log = (...args) => result.logged.push(text(args));
  console.error = (...args) => result.errors.push(text(args));
  console.warn = (...args) => result.warnings.push(text(args));
  globalThis.fetch = (input, init) => {
    const url = input instanceof Request ? input.url : String(input);
    const method = init?.method ?? "GET";
    result.requested.push(url);
    result.authorizations.push(
      new Headers(init?.headers).get("Authorization") ?? "",
    );
    if (method !== "GET") {
      result.writes.push({
        method,
        url,
        body: JSON.parse(String(init?.body)).body,
      });
      return Promise.resolve(new Response('{"id":1}', { status: 200 }));
    }
    if (/\/pulls\/\d+$/.test(url)) {
      return Promise.resolve(
        new Response(JSON.stringify({ head: { sha: head } }), { status: 200 }),
      );
    }
    // A 404 is not retried, so a lookup answered with one fails at once.
    if (listingStatus !== 200) {
      return Promise.resolve(new Response("nope", { status: listingStatus }));
    }
    const comments = existing.map((body, index) => ({
      id: index + 1,
      body,
      user: { login: author },
    }));
    return Promise.resolve(
      new Response(JSON.stringify(comments), { status: 200 }),
    );
  };
  const env: Record<string, string> = {
    GITHUB_TOKEN: token,
    COVERAGE_COMMENT_FILE: file,
    ...tested === null ? {} : { HEAD_SHA: tested },
    ...hosted === null ? {} : { GITHUB_REPOSITORY: hosted },
  };
  try {
    result.status = await main(args, {
      repository: { name: BAKERY },
      env: (name) => env[name],
    });
  } finally {
    globalThis.fetch = originals.fetch;
    console.log = originals.log;
    console.error = originals.error;
    console.warn = originals.warn;
    await Deno.remove(dir, { recursive: true });
  }
  return result;
}

const COMMENTS_URL =
  `https://api.github.com/repos/${BAKERY}/issues/4211/comments`;
const FIRST_COMMENT_URL =
  `https://api.github.com/repos/${BAKERY}/issues/comments/1`;

const regressed = gateComment(4211, false, ["| runtime/bakery | rose |"]);
const resolved = gateComment(4211, true, ["| runtime/bakery | no rise |"]);

describe("post-coverage-comment", () => {
  describe("main()", () => {
    it("posts the comment when no marked comment exists", async () => {
      const { status, writes } = await run(JSON.stringify(regressed), {
        existing: ["a review comment"],
      });
      expect(status).toBe(0);
      expect(writes).toEqual([
        { method: "POST", url: COMMENTS_URL, body: regressed.body },
      ]);
    });

    it("returns 2 with a usage line, reaching nothing, when given an argument", async () => {
      const { status, requested, errors } = await run(
        JSON.stringify(regressed),
        { args: ["--dry-run"] },
      );
      expect(status).toBe(2);
      expect(requested).toEqual([]);
      expect(errors).toEqual(["post-coverage-comment takes no arguments."]);
    });

    it("refuses a payload naming a pull request the run did not test", async () => {
      // The payload comes from the pull request's own code, and this posts
      // with a write token, so a payload naming another pull request's
      // number, or an issue's, posts nothing there.
      const { writes, errors } = await run(JSON.stringify(regressed), {
        head: "b".repeat(40),
      });
      expect(writes).toEqual([]);
      expect(errors.join("\n")).toContain("nothing is posted");
    });

    it("reads and writes the pull request in the repository hosting the run", async () => {
      // A fork's own runs are hosted in the fork, and its pull requests are
      // there.

      const { writes, requested } = await run(JSON.stringify(regressed), {
        hosted: "someone/bakery-fork",
      });
      expect(writes).toEqual([{
        method: "POST",
        url:
          "https://api.github.com/repos/someone/bakery-fork/issues/4211/comments",
        body: regressed.body,
      }]);
      // The reads named it as well as the write.
      expect(requested).toHaveLength(3);
      for (const url of requested) {
        expect(url).toMatch(
          /^https:\/\/api\.github\.com\/repos\/someone\/bakery-fork\//,
        );
      }
    });

    it("reads and writes the pull request in the repository it is handed where no host is named", async () => {
      for (const hosted of [null, ""]) {
        const { requested } = await run(JSON.stringify(regressed), { hosted });
        expect(requested).toEqual([
          `https://api.github.com/repos/${BAKERY}/pulls/4211`,
          `${COMMENTS_URL}?per_page=100&page=1`,
          COMMENTS_URL,
        ]);
      }
    });

    it("throws, posting nothing, when it is not told which commit the run tested", async () => {
      const writes: Write[] = [];
      await expect(
        run(JSON.stringify(regressed), { tested: null, writes }),
      ).rejects.toThrow("`HEAD_SHA` is required");
      expect(writes).toEqual([]);
    });

    it("sends the token it is given with every request, reading and writing", async () => {
      const posted = await run(JSON.stringify(regressed), { token: "given" });
      const updated = await run(JSON.stringify(regressed), {
        existing: [`${COVERAGE_SUGGESTION_MARKER}\nstale`],
        token: "given",
      });
      expect(posted.writes.map((write) => write.method)).toEqual(["POST"]);
      expect(updated.writes.map((write) => write.method)).toEqual(["PATCH"]);
      expect(posted.authorizations).toEqual(Array(3).fill("Bearer given"));
      expect(updated.authorizations).toEqual(Array(3).fill("Bearer given"));
    });

    it("throws, posting nothing, when it is given no token to write with", async () => {
      const writes: Write[] = [];
      await expect(
        run(JSON.stringify(regressed), { token: "", writes }),
      ).rejects.toThrow("`GITHUB_TOKEN` is required");
      expect(writes).toEqual([]);
    });

    it("throws on an empty `HEAD_SHA` even with no payload to post", async () => {
      await expect(run(undefined, { tested: "" })).rejects.toThrow(
        "`HEAD_SHA` is required",
      );
    });

    it("updates the marked comment in place", async () => {
      const { writes } = await run(JSON.stringify(regressed), {
        existing: [
          "a review comment",
          `${COVERAGE_SUGGESTION_MARKER}\nwhat an earlier run found`,
        ],
      });
      expect(writes).toEqual([{
        method: "PATCH",
        url: `https://api.github.com/repos/${BAKERY}/issues/comments/2`,
        body: regressed.body,
      }]);
    });

    it("never edits a comment somebody else wrote, though it quotes the marker", async () => {
      const existing = [
        `> ${COVERAGE_SUGGESTION_MARKER}\nwhat does this mean?`,
      ];
      for (const author of ["octocat", "review-app[bot]"]) {
        const posted = await run(JSON.stringify(regressed), {
          existing,
          author,
        });
        expect(posted.writes.map((write) => write.method)).toEqual(["POST"]);
        const left = await run(JSON.stringify(resolved), { existing, author });
        expect(left.writes).toEqual([]);
      }
    });

    it("leaves a marked comment that already says the same untouched", async () => {
      const { writes, logged } = await run(JSON.stringify(regressed), {
        existing: [regressed.body],
      });
      expect(writes).toEqual([]);
      expect(logged).toEqual([
        "Coverage comment on PR #4211 already up to date.",
      ]);
    });

    it("replaces the marked comment's body with a resolved one", async () => {
      const { writes } = await run(JSON.stringify(resolved), {
        existing: [regressed.body],
      });
      expect(writes).toEqual([
        { method: "PATCH", url: FIRST_COMMENT_URL, body: resolved.body },
      ]);
      expect(writes[0]?.body).toContain("<details>");
      expect(writes[0]?.body).toContain("coverage gate in the <strong>Status");
    });

    it("posts nothing for a resolved gate when no marked comment exists", async () => {
      const { writes, logged } = await run(JSON.stringify(resolved), {
        existing: ["a review comment"],
      });
      expect(writes).toEqual([]);
      expect(logged).toEqual([
        "No coverage comment on PR #4211; nothing to resolve.",
      ]);
    });

    it("leaves an already-resolved comment untouched", async () => {
      const { writes } = await run(JSON.stringify(resolved), {
        existing: [resolved.body],
      });
      expect(writes).toEqual([]);
    });

    it("logs a failed comment lookup rather than throwing", async () => {
      const { writes, warnings } = await run(JSON.stringify(regressed), {
        listingStatus: 404,
      });
      expect(writes).toEqual([]);
      expect(warnings).toHaveLength(1);
      expect(warnings[0]).toContain(
        "could not post or update coverage comment on PR #4211",
      );
    });

    it("reports an absent payload file", async () => {
      const { writes, logged } = await run(undefined);
      expect(writes).toEqual([]);
      expect(logged).toHaveLength(1);
      expect(logged[0]).toMatch(/^No .*coverage-comment\.json present/);
    });

    it("reports a payload that is not JSON", async () => {
      const { writes, errors } = await run("{not json");
      expect(writes).toEqual([]);
      expect(errors).toHaveLength(1);
      expect(errors[0]).toMatch(/^Could not parse .*coverage-comment\.json: /);
    });

    describe("payloads it skips", () => {
      // Each differs from a payload the poster does post, which the last case
      // pins, so a case passes only where that difference turned it away.

      const cases: [string, unknown][] = [
        ["a payload that is not an object", "regressed"],
        ["a payload with no body", { prNumber: 4211, state: "regressed" }],
        ["a pull request that is not a number", {
          ...regressed,
          prNumber: "1",
        }],
        ["a pull request that is not a positive whole number", {
          ...regressed,
          prNumber: 0,
        }],
        ["a state it does not know", { ...regressed, state: "ungated" }],
        ["a body that does not open with the marker", {
          ...regressed,
          body: "Cover these lines.",
        }],
      ];
      for (const [what, payload] of cases) {
        it(`skips ${what}`, async () => {
          const { writes, errors } = await run(JSON.stringify(payload));
          expect(writes).toEqual([]);
          expect(errors).toHaveLength(1);
          expect(errors[0]).toMatch(/^Invalid coverage comment payload in /);
        });
      }

      it("posts the payload those cases each differ from", async () => {
        const { writes } = await run(JSON.stringify(regressed));
        expect(writes).toHaveLength(1);
      });
    });
  });
});

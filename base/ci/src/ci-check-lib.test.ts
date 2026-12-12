import {
  assertEquals,
  assertExists,
  assertFalse,
  assertRejects,
  assertThrows,
} from "@std/assert";
import { expect } from "@std/expect";
import {
  acceptedCoverageDebt,
  type Artifact,
  coverageGroupsForChangedFiles,
  downloadAndExtractArtifact,
  fetchArtifactsForRun,
  fetchIssueComments,
  githubGet,
  githubPatch,
  githubPost,
  hostRepository,
  isNotFound,
} from "./ci-check-lib.ts";
import { dirname, join } from "@std/path";
import { buildZipForTestingOnly } from "./for-testing-only.ts";
import { test } from "@commonfabric/test-support/test";

/** The repository every request in these cases is about. */
const BAKERY = "commonfabric/bakery";

test("hostRepository names the repository Actions hosts the run in", () => {
  const env = (name: string) =>
    name === "GITHUB_REPOSITORY" ? "someone/bakery-fork" : undefined;
  assertEquals(hostRepository(BAKERY, env), "someone/bakery-fork");
});

test("hostRepository names the repository itself where no run says", () => {
  assertEquals(hostRepository(BAKERY, () => undefined), BAKERY);
  assertEquals(hostRepository(BAKERY, () => ""), BAKERY);
});

test("acceptedCoverageDebt reads a name's line increment", () => {
  assertEquals(
    acceptedCoverageDebt(
      "ACCEPT_COVERAGE_DEBT: runtime/runner  +123 lines\n" +
        "ACCEPT_COVERAGE_DEBT: workspace +7 lines",
    ),
    new Map([["runtime/runner", 123], ["workspace", 7]]),
  );
});

test("acceptedCoverageDebt reads a one-line increment", () => {
  assertEquals(
    acceptedCoverageDebt("ACCEPT_COVERAGE_DEBT: tasks +1 line"),
    new Map([["tasks", 1]]),
  );
});

test("acceptedCoverageDebt rejects a total in place of an increment", () => {
  // An acceptance naming a total says nothing about how much debt the pull
  // request adds, and means something different against every baseline, so it
  // is rejected rather than read as though it were an increment.

  assertThrows(
    () =>
      acceptedCoverageDebt("ACCEPT_COVERAGE_DEBT: runtime/runner = 123 lines"),
    Error,
    "<member> +N lines",
  );
});

test("acceptedCoverageDebt rejects a metric name in place of a name", () => {
  assertThrows(
    () =>
      acceptedCoverageDebt(
        "ACCEPT_COVERAGE_DEBT: coverage-debt: runtime/runner uncovered lines +7 lines",
      ),
    Error,
    "<member> +N lines",
  );
});

test("acceptedCoverageDebt rejects a name nothing could measure", () => {
  // A member is a name or a path of names, so an empty step or a character
  // no path holds names none.
  for (const name of ["runtime//runner", "/runtime/runner", "runtime:runner"]) {
    assertThrows(
      () => acceptedCoverageDebt(`ACCEPT_COVERAGE_DEBT: ${name} +7 lines`),
      Error,
      "name a member, as a name or a path of names",
    );
  }
});

test("acceptedCoverageDebt reads a path below any top-level directory as written", () => {
  // Which names a measured set scores is the coverage gate's question, and
  // it reports an acceptance naming none of them.
  assertEquals(
    acceptedCoverageDebt("ACCEPT_COVERAGE_DEBT: tasks/foo +7 lines"),
    new Map([["tasks/foo", 7]]),
  );
});

test("two acceptances of one name are refused", () => {
  // The author meant one number and would be given the other, with
  // nothing saying which.
  assertThrows(
    () =>
      acceptedCoverageDebt(
        "ACCEPT_COVERAGE_DEBT: runtime/runner +12 lines\n" +
          "ACCEPT_COVERAGE_DEBT: runtime/runner +3 lines",
      ),
    Error,
    "Two ACCEPT_COVERAGE_DEBT acceptances",
  );
});

test("acceptedCoverageDebt reads a workspace member nested below its package's directory", () => {
  const name = "connectors/github/connector";
  assertEquals(
    acceptedCoverageDebt(`ACCEPT_COVERAGE_DEBT: ${name} +7 lines`).get(name),
    7,
  );
});

test("acceptedCoverageDebt reads only a marker starting a line", () => {
  // A description explaining the mechanism carries no acceptance, and is not a
  // malformed one either.
  const prose =
    "Rebasing changes what an ACCEPT_COVERAGE_DEBT: total means, so it " +
    "accepts a rise instead.";
  assertEquals(acceptedCoverageDebt(prose).size, 0);

  // An indented example of the marker is an example, and accepts nothing by
  // showing the form.
  assertEquals(
    acceptedCoverageDebt(
      "Accept a rise above the baseline instead:\n\n" +
        "    ACCEPT_COVERAGE_DEBT: runtime/runner +12 lines\n",
    ).size,
    0,
  );

  // Flush against the left margin, the same line is an acceptance.
  assertEquals(
    acceptedCoverageDebt(
      "Accepting the flapping lines:\n\nACCEPT_COVERAGE_DEBT: tasks +3 lines\n",
    ),
    new Map([["tasks", 3]]),
  );
});

test("coverageGroupsForChangedFiles names the source group of each changed source file", () => {
  // What the repository says each path it counts belongs to; the rest it
  // does not count.
  const groupOf = new Map([
    ["runtime/runner/src/cell.ts", "runtime/runner"],
    ["runtime/ui/src/button.test.tsx", "runtime/ui"],
    ["tasks/coverage-gate.ts", "tasks"],
  ]);
  const groups = coverageGroupsForChangedFiles([
    "runtime/runner/src/cell.ts",
    "patterns/README.md",
    "runtime/ui/src/button.test.tsx",
    "tasks\\coverage-gate.ts",
    "scripts/build.ts",
  ], (path) => groupOf.get(path));

  assertEquals([...groups].sort(), ["runtime/runner", "runtime/ui", "tasks"]);
});

test("fetchIssueComments reads every page of a pull request's comments", async () => {
  const originalFetch = globalThis.fetch;
  const requestedUrls: string[] = [];
  try {
    // A full page means there may be another, so the reader asks for one more.
    // The second page comes back short and ends the walk. The comment with a
    // null body is what the GitHub API returns for a comment whose text was
    // deleted, and it reads back as empty rather than as null.
    const firstPage = Array.from({ length: 100 }, (_, index) => ({
      id: index + 1,
      body: `comment ${index + 1}`,
    }));
    const secondPage = [{ id: 101, body: null }];

    globalThis.fetch = ((input, _init) => {
      const url = input instanceof Request ? input.url : String(input);
      requestedUrls.push(url);
      // Read the page from the query rather than by searching the whole URL:
      // `per_page=100` carries `page=1` inside it.
      const page = new URL(url).searchParams.get("page");
      return Promise.resolve(
        new Response(
          JSON.stringify(page === "1" ? firstPage : secondPage),
          { status: 200, headers: { "content-type": "application/json" } },
        ),
      );
    }) as typeof fetch;

    const comments = await fetchIssueComments(BAKERY, 5727);

    assertEquals(comments.length, 101);
    assertEquals(comments[0], { id: 1, body: "comment 1" });
    assertEquals(comments[100], { id: 101, body: "" });
    assertEquals(requestedUrls, [
      "https://api.github.com/repos/commonfabric/bakery/issues/5727/comments?per_page=100&page=1",
      "https://api.github.com/repos/commonfabric/bakery/issues/5727/comments?per_page=100&page=2",
    ]);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("githubGet retries transient GitHub responses", async () => {
  const originalFetch = globalThis.fetch;
  let calls = 0;
  try {
    globalThis.fetch = ((input, _init) => {
      calls++;
      if (calls < 3) {
        return Promise.resolve(
          new Response("temporary GitHub timeout", {
            status: 504,
            headers: { "retry-after": "0" },
          }),
        );
      }

      const requestedUrl = input instanceof Request ? input.url : String(input);
      return Promise.resolve(
        new Response(JSON.stringify({ ok: requestedUrl }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );
    }) as typeof fetch;

    assertEquals(
      await githubGet<{ ok: string }>("/repos/commonfabric/bakery/actions"),
      { ok: "https://api.github.com/repos/commonfabric/bakery/actions" },
    );
    assertEquals(calls, 3);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("githubGet does not retry non-transient GitHub responses", async () => {
  const originalFetch = globalThis.fetch;
  let calls = 0;
  try {
    globalThis.fetch = ((_input, _init) => {
      calls++;
      return Promise.resolve(new Response("not found", { status: 404 }));
    }) as typeof fetch;

    let rejected = false;
    try {
      await githubGet("/repos/commonfabric/bakery/missing");
    } catch {
      rejected = true;
    }

    assertEquals(rejected, true);
    assertEquals(calls, 1);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

/**
 * Runs `callback` against a `fetch` answering every request with `response()`,
 * and reports how many requests it made.
 */
async function withFetchAnswering(
  response: () => Response,
  callback: () => Promise<void>,
): Promise<number> {
  const originalFetch = globalThis.fetch;
  let calls = 0;
  globalThis.fetch = ((_input, _init) => {
    calls++;
    return Promise.resolve(response());
  }) as typeof fetch;
  try {
    await callback();
    return calls;
  } finally {
    globalThis.fetch = originalFetch;
  }
}

/** GitHub's answer when the token has spent its hourly request window. */
function primaryRateLimitResponse(): Response {
  return new Response('{"message":"API rate limit exceeded for user"}', {
    status: 403,
    statusText: "Forbidden",
    headers: {
      "x-ratelimit-remaining": "0",
      "x-ratelimit-reset": "1789856877",
    },
  });
}

test("githubGet reports a spent request window as a rate limit, not a refusal", async () => {
  // The refusal is worded in the response body, which is cancelled unread, so
  // the headers are the only thing that can tell this from a permission error.
  const calls = await withFetchAnswering(primaryRateLimitResponse, async () => {
    const error = await assertRejects(
      () => githubGet("/repos/commonfabric/bakery/actions/runs"),
      Error,
      "(rate limit)",
    );
    assertEquals(
      error.message,
      "GitHub API GET 403 Forbidden (rate limit): /repos/commonfabric/bakery/actions/runs",
    );
  });

  // A window that is spent does not refill inside one job, so it is not retried.
  assertEquals(calls, 1);
});

test("githubGet reports a secondary rate limit once its retries are spent", async () => {
  const calls = await withFetchAnswering(
    () =>
      new Response("slow down", {
        status: 429,
        statusText: "Too Many Requests",
        headers: { "retry-after": "0", "x-ratelimit-remaining": "42" },
      }),
    async () => {
      await assertRejects(
        () => githubGet("/repos/commonfabric/bakery/actions/runs"),
        Error,
        "(rate limit)",
      );
    },
  );

  // A secondary limit often clears within the job, so the whole attempt budget
  // is spent before it is called one.
  assertEquals(calls, 4);
});

test("githubGet stops retrying a spent window answered as a busy signal", async () => {
  // 429 is the status a slow-down is retried for, and the spent window is the
  // one case behind it that no retry inside this job can clear.
  const calls = await withFetchAnswering(
    () =>
      new Response("slow down", {
        status: 429,
        statusText: "Too Many Requests",
        headers: { "retry-after": "0", "x-ratelimit-remaining": "0" },
      }),
    async () => {
      await assertRejects(
        () => githubGet("/repos/commonfabric/bakery/actions/runs"),
        Error,
        "(rate limit)",
      );
    },
  );

  assertEquals(calls, 1);
});

test("githubGet reads a busy signal carrying no headers as a rate limit", async () => {
  // GitHub documents the rate-limit headers as optional, and 429 means too
  // many requests whatever it sends beside it. Read as an ordinary failure it
  // would reach the coverage walk as a run that measured nothing.
  const calls = await withFetchAnswering(
    () =>
      new Response("slow down", {
        status: 429,
        statusText: "Too Many Requests",
      }),
    async () => {
      await assertRejects(
        () => githubGet("/repos/commonfabric/bakery/actions/runs"),
        Error,
        "(rate limit)",
      );
    },
  );

  assertEquals(calls, 4);
});

test("githubGet waits out a secondary limit that arrives as a refusal", async () => {
  // The same condition spelled 403 rather than 429. Retrying is what can still
  // hold the pull request to its baseline, so the status it arrives under must
  // not decide whether the wait is observed.
  const calls = await withFetchAnswering(
    () =>
      new Response("slow down", {
        status: 403,
        statusText: "Forbidden",
        headers: { "retry-after": "0", "x-ratelimit-remaining": "42" },
      }),
    async () => {
      await assertRejects(
        () => githubGet("/repos/commonfabric/bakery/actions/runs"),
        Error,
        "(rate limit)",
      );
    },
  );

  assertEquals(calls, 4);
});

test("githubGet reads a secondary limit out of a refusal that sends no headers", async () => {
  // GitHub documents a secondary limit as arriving with neither rate-limit
  // header, and its message as what tells it from a permission failure. Read
  // as a permission failure it would reach the coverage walk as absent data.
  const calls = await withFetchAnswering(
    () =>
      new Response(
        '{"message":"You have exceeded a secondary rate limit. Please wait a few minutes before you try again."}',
        { status: 403, statusText: "Forbidden" },
      ),
    async () => {
      const error = await assertRejects(
        () => githubGet("/repos/commonfabric/bakery/actions/runs"),
        Error,
        "(rate limit)",
      );
      // The body classified the refusal and stayed out of what is reported.
      assertEquals(
        error.message,
        "GitHub API GET 403 Forbidden (rate limit): /repos/commonfabric/bakery/actions/runs",
      );
    },
  );

  // A wait to observe, so the attempts are spent before it is called a limit.
  assertEquals(calls, 4);
});

test("githubGet classifies a refusal that carries no body from its headers", async () => {
  // Nothing to read, so the headers are the whole of the evidence — and they
  // are enough here.
  const calls = await withFetchAnswering(
    () =>
      new Response(null, {
        status: 403,
        statusText: "Forbidden",
        headers: { "x-ratelimit-remaining": "0" },
      }),
    async () => {
      await assertRejects(
        () => githubGet("/repos/commonfabric/bakery/actions/runs"),
        Error,
        "(rate limit)",
      );
    },
  );

  assertEquals(calls, 1);
});

test("githubGet reports the status when a refusal's body fails mid-read", async () => {
  // Reading the body is how a refusal is classified, never how it is
  // reported, so a body that breaks costs the classification its evidence and
  // the failure nothing.
  await withFetchAnswering(
    () =>
      new Response(
        new ReadableStream({
          start(controller) {
            controller.error(new Error("the body failed"));
          },
        }),
        { status: 404, statusText: "Not Found" },
      ),
    async () => {
      const error = await assertRejects(
        () => githubGet("/repos/commonfabric/bakery/missing"),
        Error,
      );
      assertEquals(
        error.message,
        "GitHub API GET 404 Not Found: /repos/commonfabric/bakery/missing",
      );
    },
  );
});

test("githubGet does not call an ordinary refusal a rate limit", async () => {
  await withFetchAnswering(
    () => new Response("forbidden", { status: 403, statusText: "Forbidden" }),
    async () => {
      const error = await assertRejects(
        () => githubGet("/repos/commonfabric/bakery/actions/runs"),
        Error,
      );
      assertFalse(error.message.includes("rate limit"));
    },
  );
});

test("downloadAndExtractArtifact raises a rate limit rather than reporting no artifact", async () => {
  // Reported as `null` the limit would read as an artifact that is not
  // there, which is a claim about the run rather than about GitHub.
  const calls = await withFetchAnswering(primaryRateLimitResponse, async () => {
    await assertRejects(
      () => downloadAndExtractArtifact(BAKERY, 123, "rate-limited-artifact-"),
      Error,
      "GitHub artifact download 403 Forbidden: " +
        "/repos/commonfabric/bakery/actions/artifacts/123/zip (rate limit)",
    );
  });

  assertEquals(calls, 1);
});

test("GitHub REST errors include status text and omit response bodies", async (t) => {
  const responseBody =
    "upstream request: data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAAB";
  const cases: {
    name: string;
    status: number;
    statusText: string;
    expectedMessage: string;
    request: () => Promise<unknown>;
  }[] = [
    {
      name: "GET 503",
      status: 503,
      statusText: "Service Unavailable",
      expectedMessage:
        "GitHub API GET 503 Service Unavailable: /repos/commonfabric/bakery/actions/runs/123/jobs",
      request: () =>
        githubGet("/repos/commonfabric/bakery/actions/runs/123/jobs"),
    },
    {
      name: "POST 422",
      status: 422,
      statusText: "Unprocessable Content",
      expectedMessage:
        "GitHub API POST 422 Unprocessable Content: /repos/commonfabric/bakery/issues/123/comments",
      request: () =>
        githubPost("/repos/commonfabric/bakery/issues/123/comments", {
          body: "comment",
        }),
    },
    {
      name: "PATCH 500",
      status: 500,
      statusText: "Internal Server Error",
      expectedMessage:
        "GitHub API PATCH 500 Internal Server Error: /repos/commonfabric/bakery/issues/comments/456",
      request: () =>
        githubPatch("/repos/commonfabric/bakery/issues/comments/456", {
          body: "updated comment",
        }),
    },
  ];

  for (const testCase of cases) {
    await t.step(testCase.name, async () => {
      const originalFetch = globalThis.fetch;
      try {
        globalThis.fetch = ((_input, _init) =>
          Promise.resolve(
            new Response(responseBody, {
              status: testCase.status,
              statusText: testCase.statusText,
              headers: { "retry-after": "0" },
            }),
          )) as typeof fetch;

        const error = await assertRejects(testCase.request, Error);
        assertEquals(error.message, testCase.expectedMessage);
        assertFalse(error.message.includes(responseBody));
      } finally {
        globalThis.fetch = originalFetch;
      }
    });
  }
});

test("GitHub REST errors do not wait for response cancellation", async () => {
  const originalFetch = globalThis.fetch;
  try {
    globalThis.fetch = ((_input, _init) =>
      Promise.resolve(
        new Response(
          new ReadableStream({
            cancel() {
              return new Promise(() => {});
            },
          }),
          { status: 404, statusText: "Not Found" },
        ),
      )) as typeof fetch;

    const error = await assertRejects(
      () => githubGet("/repos/commonfabric/bakery/missing"),
      Error,
    );
    assertEquals(
      error.message,
      "GitHub API GET 404 Not Found: /repos/commonfabric/bakery/missing",
    );
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("fetchArtifactsForRun reads every artifact page", async () => {
  const originalFetch = globalThis.fetch;
  const requestedPages: string[] = [];
  const artifact = (id: number, name: string): Artifact => ({
    id,
    name,
    size_in_bytes: 1,
    expired: false,
  });
  try {
    globalThis.fetch = ((input, _init) => {
      const url = new URL(input instanceof Request ? input.url : String(input));
      requestedPages.push(
        `${url.searchParams.get("per_page")}:${url.searchParams.get("page")}`,
      );
      const page = Number(url.searchParams.get("page"));
      const artifacts = page === 1
        ? [artifact(1, "coverage-profile-workspace")]
        : [artifact(2, "coverage-profile-generated-patterns-1")];

      return Promise.resolve(
        new Response(JSON.stringify({ total_count: 2, artifacts }), {
          status: 200,
          headers: { "content-type": "application/json" },
        }),
      );
    }) as typeof fetch;

    const artifacts = await fetchArtifactsForRun(BAKERY, 123);
    assertEquals(
      artifacts.map((artifact) => artifact.name),
      [
        "coverage-profile-workspace",
        "coverage-profile-generated-patterns-1",
      ],
    );
    assertEquals(requestedPages, ["100:1", "100:2"]);
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("fetchArtifactsForRun stops at a short or an empty page when GitHub gives no total", async () => {
  const artifacts = (count: number): Artifact[] =>
    Array.from({ length: count }, (_, index) => ({
      id: index + 1,
      name: `artifact-${index + 1}`,
      size_in_bytes: 1,
      expired: false,
    }));
  const originalFetch = globalThis.fetch;
  try {
    for (
      const [pages, read, requested] of [
        [[artifacts(3)], 3, 1],
        [[artifacts(100), []], 100, 2],
      ] as const
    ) {
      let requests = 0;
      globalThis.fetch = (() =>
        Promise.resolve(
          new Response(JSON.stringify({ artifacts: pages[requests++] }), {
            status: 200,
          }),
        )) as typeof fetch;
      assertEquals((await fetchArtifactsForRun(BAKERY, 123)).length, read);
      assertEquals(requests, requested);
    }
  } finally {
    globalThis.fetch = originalFetch;
  }
});

test("isNotFound tells a thing that is not there from an interface that could not answer", () => {
  assertEquals(
    isNotFound(new Error("GitHub API GET 404 Not Found: /repos/o/r/pulls/1")),
    true,
  );
  assertEquals(
    isNotFound(
      new Error("GitHub API GET 500 Server Error: /repos/o/r/pulls/1"),
    ),
    false,
  );
  // A path may hold the digits of a status, and a message about
  // something else may hold the word.
  assertEquals(
    isNotFound(new Error("GitHub API GET 500 Error: /repos/o/r/runs/404")),
    false,
  );
  assertEquals(isNotFound("404"), false);
});

test("downloadAndExtractArtifact retries transient artifact downloads", async () => {
  const originalFetch = globalThis.fetch;
  const originalWarn = console.warn;
  const warnings: string[] = [];
  let calls = 0;
  try {
    console.warn = (...args: unknown[]) => {
      warnings.push(args.join(" "));
    };
    globalThis.fetch = ((_input, _init) => {
      calls++;
      if (calls < 4) {
        return Promise.resolve(
          new Response("temporary artifact backend error", {
            status: 503,
            headers: { "retry-after": "0" },
          }),
        );
      }
      return Promise.resolve(new Response("gone", { status: 410 }));
    }) as typeof fetch;

    assertEquals(
      await downloadAndExtractArtifact(BAKERY, 123, "artifact-test-"),
      null,
    );
    assertEquals(calls, 4);
    assertEquals(
      warnings.some((warning) =>
        warning.includes("GitHub artifact download 410")
      ),
      true,
    );
    assertEquals(
      warnings.some((warning) =>
        warning.includes("attempt 1: GitHub artifact download 503") &&
        warning.includes("attempt 4: GitHub artifact download 410")
      ),
      true,
    );
    assertEquals(
      warnings.some((warning) =>
        warning.includes("temporary artifact backend error") ||
        warning.includes("gone")
      ),
      false,
    );
  } finally {
    globalThis.fetch = originalFetch;
    console.warn = originalWarn;
  }
});

/** Runs `read` with every artifact download answering with `zip`. */
async function withArtifactZip<T>(
  zip: Uint8Array,
  read: () => Promise<T>,
): Promise<T> {
  const originalFetch = globalThis.fetch;
  globalThis.fetch = (() =>
    Promise.resolve(
      new Response(new Uint8Array(zip), { status: 200 }),
    )) as typeof fetch;
  try {
    return await read();
  } finally {
    globalThis.fetch = originalFetch;
  }
}

test("downloadAndExtractArtifact unpacks the artifact it downloads", async () => {
  const zip = await buildZipForTestingOnly(
    "records.json",
    new TextEncoder().encode('{"ok":true}'),
    0,
  );
  const directory = await withArtifactZip(
    zip,
    () => downloadAndExtractArtifact(BAKERY, 7, "artifact-unpack-test-"),
  );
  assertExists(directory);
  try {
    assertEquals(
      await Deno.readTextFile(`${directory}/records.json`),
      '{"ok":true}',
    );
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

/**
 * Runs `fn` with every `fetch` answered by `answer`, which is handed the
 * number of the call, counting from 1, and returns `fn`'s result with the
 * number of calls made and the warnings printed.
 */
async function withFetch<T>(
  answer: (call: number) => Promise<Response>,
  fn: () => Promise<T>,
): Promise<{ result: T; calls: number; warnings: string[] }> {
  const originalFetch = globalThis.fetch;
  const originalWarn = console.warn;
  const warnings: string[] = [];
  let calls = 0;
  globalThis.fetch = () => answer(++calls);
  console.warn = (...args: unknown[]) => {
    warnings.push(args.join(" "));
  };
  try {
    return { result: await fn(), calls, warnings };
  } finally {
    globalThis.fetch = originalFetch;
    console.warn = originalWarn;
  }
}

/** A `sleep` that records each delay it is asked to wait out, and waits none. */
function recordingSleep(): {
  delays: number[];
  sleep: (ms: number) => Promise<void>;
} {
  const delays: number[] = [];
  return {
    delays,
    sleep: (ms) => {
      delays.push(ms);
      return Promise.resolve();
    },
  };
}

function okJson(body: unknown): Promise<Response> {
  return Promise.resolve(
    new Response(JSON.stringify(body), {
      status: 200,
      headers: { "content-type": "application/json" },
    }),
  );
}

test("githubGet retries a request that fails to send, doubling the delay each time", async () => {
  const { delays, sleep } = recordingSleep();
  const { result, calls } = await withFetch(
    (call) =>
      call < 3 ? Promise.reject(new TypeError("reset")) : okJson({ n: call }),
    () => githubGet<{ n: number }>("/repos/a/b", { sleep }),
  );
  assertEquals(result, { n: 3 });
  assertEquals(calls, 3);
  assertEquals(delays, [250, 500]);
});

test("githubGet throws the send failure once its attempts are spent", async () => {
  const { delays, sleep } = recordingSleep();
  const { result, calls } = await withFetch(
    () => Promise.reject(new TypeError("reset")),
    () => githubGet("/repos/a/b", { sleep }).catch((error) => error),
  );
  assertEquals(String(result), "TypeError: reset");
  assertEquals(calls, 4);
  assertEquals(delays, [250, 500, 1000]);
});

test("githubGet waits as long as a `Retry-After` date says, within the cap", async () => {
  const { delays, sleep } = recordingSleep();
  const retryAfter = [
    "Wed, 21 Oct 2015 07:28:00 GMT",
    "whenever",
    "Fri, 01 Jan 2999 00:00:00 GMT",
  ];
  const { result } = await withFetch(
    (call) =>
      call <= retryAfter.length
        ? Promise.resolve(
          new Response("busy", {
            status: 503,
            headers: { "retry-after": retryAfter[call - 1]! },
          }),
        )
        : okJson({ done: true }),
    () => githubGet("/repos/a/b", { sleep }),
  );
  assertEquals(result, { done: true });
  // A date already past waits nothing, a header that is neither seconds nor
  // a date falls back to the doubling delay, and a far date is capped.
  assertEquals(delays, [0, 500, 5000]);
});

test("downloadAndExtractArtifact retries a download that fails to send", async () => {
  const { delays, sleep } = recordingSleep();
  const { result, calls, warnings } = await withFetch(
    (call) =>
      call === 1
        ? Promise.reject(new TypeError("reset"))
        : Promise.resolve(new Response("gone", { status: 410 })),
    () =>
      downloadAndExtractArtifact(BAKERY, 5, "artifact-send-test-", { sleep }),
  );
  assertEquals(result, null);
  assertEquals(calls, 2);
  assertEquals(delays, [250]);
  assertEquals(
    warnings.some((warning) =>
      warning.includes("attempt 1: fetch failed: TypeError: reset") &&
      warning.includes("attempt 2: GitHub artifact download 410")
    ),
    true,
  );
});

test("downloadAndExtractArtifact gives up on a download that never sends", async () => {
  const { delays, sleep } = recordingSleep();
  const { result, calls, warnings } = await withFetch(
    () => Promise.reject(new TypeError("reset")),
    () =>
      downloadAndExtractArtifact(BAKERY, 5, "artifact-send-test-", { sleep }),
  );
  assertEquals(result, null);
  assertEquals(calls, 4);
  assertEquals(delays, [250, 500, 1000]);
  assertEquals(
    warnings[0],
    "  Warning: could not download/extract artifact 5 " +
      "(/repos/commonfabric/bakery/actions/artifacts/5/zip) after 4 " +
      "attempt(s): fetch failed: TypeError: reset",
  );
});

test("downloadAndExtractArtifact retries an artifact whose body breaks off", async () => {
  const { delays, sleep } = recordingSleep();
  const broken = () =>
    new Response(
      new ReadableStream({
        pull(controller) {
          controller.error(new Error("connection reset"));
        },
      }),
      { status: 200 },
    );
  const { result, calls, warnings } = await withFetch(
    () => Promise.resolve(broken()),
    () =>
      downloadAndExtractArtifact(BAKERY, 6, "artifact-broken-test-", { sleep }),
  );
  assertEquals(result, null);
  assertEquals(calls, 4);
  assertEquals(delays, [250, 500, 1000]);
  assertEquals(
    warnings[1],
    "  Artifact download attempts: " +
      [1, 2, 3, 4].map((n) => `attempt ${n}: Error: connection reset`)
        .join(" | "),
  );
});

test("downloadAndExtractArtifact retries an artifact that does not unzip", async () => {
  const { delays, sleep } = recordingSleep();
  const { result, calls, warnings } = await withFetch(
    (call) =>
      Promise.resolve(
        call === 1
          ? new Response("not a zip", { status: 200 })
          : new Response("gone", { status: 410 }),
      ),
    () =>
      downloadAndExtractArtifact(BAKERY, 8, "artifact-unzip-test-", { sleep }),
  );
  assertEquals(result, null);
  assertEquals(calls, 2);
  assertEquals(delays, [250]);
  assertEquals(
    /attempt 1: unzip failed with exit code [1-9]\d*: .+ \| attempt 2: GitHub artifact download 410/s
      .test(warnings[1] ?? ""),
    true,
  );
});

/**
 * A response whose body, when read, first does `sabotage` to each directory
 * named with `prefix` under the temporary root, then breaks off.
 */
function breakingOffAfter(
  prefix: string,
  sabotage: (directory: string) => Promise<void>,
): Response {
  return new Response(
    new ReadableStream({
      async pull(controller) {
        for (const directory of await artifactDirectories(prefix)) {
          await sabotage(directory);
        }
        controller.error(new Error("connection reset"));
      },
    }, { highWaterMark: 0 }),
    { status: 200 },
  );
}

/** The directories named with `prefix` under the temporary root. */
async function artifactDirectories(prefix: string): Promise<string[]> {
  const probe = await Deno.makeTempDir();
  await Deno.remove(probe);
  const tempRoot = dirname(probe);
  const directories: string[] = [];
  for await (const entry of Deno.readDir(tempRoot)) {
    if (entry.name.startsWith(prefix)) {
      directories.push(join(tempRoot, entry.name));
    }
  }
  return directories;
}

test("downloadAndExtractArtifact keeps only the directory of an artifact it unpacked", async () => {
  const prefix = `artifact-cleanup-test-${crypto.randomUUID()}-`;
  const { sleep } = recordingSleep();
  const { result } = await withFetch(
    () => Promise.resolve(new Response("not a zip", { status: 200 })),
    () => downloadAndExtractArtifact(BAKERY, 9, prefix, { sleep }),
  );
  assertEquals(result, null);
  assertEquals(await artifactDirectories(prefix), []);

  const directory = await withArtifactZip(
    await buildZipForTestingOnly(
      "records.json",
      new TextEncoder().encode("{}"),
      0,
    ),
    () => downloadAndExtractArtifact(BAKERY, 9, prefix),
  );
  assertExists(directory);
  try {
    assertEquals(await artifactDirectories(prefix), [directory]);
  } finally {
    await Deno.remove(directory, { recursive: true });
  }
});

test("downloadAndExtractArtifact retries a download whose directory is already gone", async () => {
  const prefix = `artifact-vanishing-test-${crypto.randomUUID()}-`;
  const { sleep } = recordingSleep();
  const { result, calls } = await withFetch(
    () =>
      Promise.resolve(
        breakingOffAfter(
          prefix,
          (directory) => Deno.remove(directory, { recursive: true }),
        ),
      ),
    () => downloadAndExtractArtifact(BAKERY, 10, prefix, { sleep }),
  );
  expect(result).toBeNull();
  expect(calls).toBe(4);
  expect(await artifactDirectories(prefix)).toEqual([]);
});

test("downloadAndExtractArtifact retries a download whose directory cannot be removed, naming both failures", async () => {
  const prefix = `artifact-unremovable-test-${crypto.randomUUID()}-`;
  const refusal = new Deno.errors.PermissionDenied("removal refused");
  const refused: string[] = [];
  const removeDirectory = (path: string) => {
    refused.push(path);
    return Promise.reject(refusal);
  };

  const { sleep } = recordingSleep();
  try {
    const { result, calls, warnings } = await withFetch(
      () => Promise.resolve(breakingOffAfter(prefix, () => Promise.resolve())),
      () =>
        downloadAndExtractArtifact(BAKERY, 11, prefix, {
          sleep,
          removeDirectory,
        }),
    );
    expect(result).toBeNull();
    expect(calls).toBe(4);
    expect(warnings.join("\n")).toMatch(
      /: Error: connection reset, and .+ could not be removed: PermissionDenied: removal refused/,
    );
    expect(refused.toSorted()).toEqual(
      (await artifactDirectories(prefix)).toSorted(),
    );
    expect(refused).toHaveLength(4);
  } finally {
    for (const directory of await artifactDirectories(prefix)) {
      await Deno.remove(directory, { recursive: true });
    }
  }
});

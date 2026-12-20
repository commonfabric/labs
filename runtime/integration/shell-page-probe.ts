import {
  getLoggerCountsBreakdown,
  getLoggerErrorMessagesBreakdown,
} from "@commonfabric/logger";
type PendingRequestDiagnostic = { msgId: number; type: string; ageMs: number };

import { describeThrown } from "./describe-thrown.ts";
import type { Page } from "./page.ts";

// How much of the document's text a probe carries back. Enough to read a
// server's error page, short enough to stay one line of a failure report.
const TEXT_LIMIT = 500;

// How many of the retained console messages a probe carries back.
const CONSOLE_TAIL_LIMIT = 40;

/**
 * How long a probe gives the worker to report its logged warnings and errors,
 * unless a caller names its own budget.
 *
 * Reading them is a round trip to the worker, and a request carries no
 * deadline of its own, so a worker that has stopped answering would hold the
 * report open for as long as the page lived. The size is the one the browser
 * load summary's `WORKER_STATS_BUDGET_MS` takes for the same read, in
 * `patterns/integration/cfc-browser-helpers.ts`, for the same reason:
 * the counts cost the worker almost nothing, so a slow answer means a busy
 * worker, and the runs a report is most needed for are loaded ones. A budget
 * of seconds would fire on those; this one is reached only by a worker that
 * has stopped.
 */
const WORKER_LOG_BUDGET_MS = 30_000;

// How many kinds of logged warning and error a report lists, for one process.
const LOG_PROBLEM_LIMIT = 20;

// How many of the selectors a wait's condition collected a report lists.
const CONDITION_ELEMENT_LIMIT = 20;

/**
 * One message a logger has recorded at `warn` or `error`, with how many times
 * it did at each.
 */
export interface LogProblem {
  /** The name of the logger that recorded it. */
  logger: string;

  /** The message key the logger counts it under. */
  message: string;

  /** How many times it was recorded at `warn`. */
  warn: number;

  /** How many times it was recorded at `error`. */
  error: number;

  /**
   * The earliest messages it was recorded with at `error`, as the logger kept
   * them. There are at most a few, however large `error` is. Absent where it
   * was never recorded at `error`, and where the process does not report them.
   */
  errorMessages?: string[];
}

/**
 * One selector a wait's condition asked the probe to collect, and what it
 * matched, which is what says whether an awaited element exists when the
 * condition itself is an opaque function.
 */
export interface ConditionElement {
  /** The selector, as the condition wrote it. */
  selector: string;

  /** How many elements match it as the report is written. */
  matched: number;

  /** How many of those are rendered, as `ProbeApi.isRendered()` decides. */
  rendered: number;

  /**
   * The most elements it matched at any check during the wait, which writing
   * the report does not count as one. `0` says the element did not exist at any
   * moment the condition looked.
   */
  mostMatched: number;
}

/**
 * What a page held at the moment a wait or a navigation against it failed.
 *
 * Read with {@link readShellPageProbe} and rendered with
 * {@link describeShellPage}. Every field answers a question an investigator
 * asks of a failed browser test: is this the shell at all, did the server
 * answer with the document that was asked for, had the shell booted far enough
 * to publish itself, what was it showing, and what was it waiting on the
 * runtime worker for. A page that is not the shell answers the first of those
 * and is described by its own text.
 */
export interface ShellPageProbe {
  /** The document's own URL, which a redirect can make differ from the one requested. */
  url: string;

  /** The document's title. */
  title: string;

  /**
   * HTTP status of the navigation response, taken from the page's navigation
   * timing entry. Absent for a document that came from no network response.
   */
  status?: number;

  /** Whether the shell's root element, `x-root-view`, is in the document. */
  rootView: boolean;

  /** Whether the shell has published itself on `globalThis.app`. */
  app: boolean;

  /** The view `globalThis.app` holds, read from its serialized state. */
  view?: unknown;

  /** Why that state could not be read, when `app` is set and reading it threw. */
  viewError?: string;

  /** The DID of the identity that state carries, where it carries one. */
  identityDid?: string;

  /**
   * Whether the page carries a runtime on `globalThis.commonfabric.rt`. Every
   * page does not: the shell builds one at login.
   */
  runtime: boolean;

  /**
   * The shell's runtime-creation task, read before a runtime is published.
   * `status` is Lit's numeric task status. `generation` identifies the latest
   * creation, and `error` carries a rejection recorded by that task.
   */
  runtimeTask?: { status: number; generation: number; error?: string };

  /** Why the runtime-creation task could not be read. */
  runtimeTaskError?: string;

  /**
   * The requests that runtime has sent its worker and has no reply to, oldest
   * first, which is the order it reports them in. Reading these needs no
   * worker round trip, so a worker that has stopped answering is named here
   * all the same. Absent where there is no runtime to ask, and where the
   * runtime is one that does not report them.
   */
  pendingRequests?: PendingRequestDiagnostic[];

  /** Why those could not be read, when reading them threw. */
  pendingRequestsError?: string;

  /**
   * The messages the runtime's worker has recorded at `warn` or `error`, most
   * errors first, then most warnings. The worker's own console does not reach
   * the page, so these counts are what a report can say about the worker's
   * trouble. Absent where there is no runtime to ask, and where the runtime is
   * one that does not report them.
   */
  workerProblems?: LogProblem[];

  /**
   * Why those could not be read, when asking threw or the worker did not
   * answer in time.
   */
  workerProblemsError?: string;

  /**
   * Why the messages behind the worker's errors could not be read, when asking
   * threw or the worker did not answer in time. The counts stand regardless.
   */
  workerErrorMessagesError?: string;

  /**
   * The selectors the condition of a running `waitForCondition` collected,
   * oldest first. Absent for a read that names no wait, which only a report of
   * such a wait does.
   */
  conditionElements?: ConditionElement[];

  /**
   * Why those could not be read. A wait installed in a document that has since
   * been replaced has no condition left to ask, and is reported here.
   */
  conditionElementsError?: string;

  /** The start of the document's rendered text. */
  text: string;

  /**
   * The console messages `Page.applyConsoleFormatter` retained in the page,
   * oldest first, each prefixed with how long before the probe it was logged.
   * Empty for a document the formatter was never applied to.
   */
  consoleTail: string[];
}

/** What a caller of {@link readShellPageProbe} may set. */
export interface ShellPageProbeOptions {
  /**
   * How long the worker is given to report its logged warnings and errors.
   * A case that wants the unanswered worker exercised asks for a short one.
   */
  workerBudgetMs?: number;
}

/** Read {@link ShellPageProbe} from the document currently in `page`. */
export async function readShellPageProbe(
  page: Page,
  options: ShellPageProbeOptions = {},
): Promise<ShellPageProbe> {
  const probe = await readPageFields(page);
  if (!probe.runtime) return probe;
  return {
    ...probe,
    ...await readWorkerProblems(
      page,
      options.workerBudgetMs ?? WORKER_LOG_BUDGET_MS,
    ),
  };
}

/**
 * Helper for {@link readShellPageProbe}, which reads everything but the
 * worker's logs. It needs no worker, so it answers whenever the page's main
 * thread does. `waiter` names the running `waitForCondition` whose collected
 * elements to read as well.
 */
async function readPageFields(
  page: Page,
  waiter?: string,
): Promise<ShellPageProbe> {
  return await page.evaluate((
    textLimit: number,
    tailLimit: number,
    waiter: string | null,
  ) => {
    const scope = globalThis as typeof globalThis & {
      __cfcWaiters?: Map<string, { elements(): ConditionElement[] }>;
      app?: {
        serialize?: () => { view?: unknown; identityDid?: string };
        accessForTestingOnly?: {
          readonly rt: { readonly status: number };
          readonly runtimeTaskError?: unknown;
          readonly runtimeGeneration: number;
        };
      };
      commonfabric?: {
        rt?: { getPendingRequests?: () => PendingRequestDiagnostic[] };
      };
      __cfConsoleTail?: Array<{ t: number; method: string; text: string }>;
    };

    const navigation = performance.getEntriesByType("navigation")[0] as
      | (PerformanceNavigationTiming & { responseStatus?: number })
      | undefined;
    const status = typeof navigation?.responseStatus === "number"
      ? navigation.responseStatus
      : undefined;

    const app = typeof scope.app?.serialize === "function";
    let view: unknown;
    let viewError: string | undefined;
    let identityDid: string | undefined;
    if (app) {
      try {
        const state = scope.app!.serialize!();
        view = state.view;
        identityDid = state.identityDid;
      } catch (error) {
        viewError = String(error);
      }
    }

    let runtimeTask: ShellPageProbe["runtimeTask"];
    let runtimeTaskError: string | undefined;
    try {
      const access = scope.app?.accessForTestingOnly;
      if (access !== undefined) {
        runtimeTask = {
          status: access.rt.status,
          generation: access.runtimeGeneration,
          error: access.runtimeTaskError === undefined
            ? undefined
            : String(access.runtimeTaskError),
        };
      }
    } catch (error) {
      runtimeTaskError = String(error);
    }

    const rt = scope.commonfabric?.rt;
    let pendingRequests: PendingRequestDiagnostic[] | undefined;
    let pendingRequestsError: string | undefined;
    if (rt?.getPendingRequests) {
      try {
        pendingRequests = rt.getPendingRequests();
      } catch (error) {
        pendingRequestsError = String(error);
      }
    }

    let conditionElements: ConditionElement[] | undefined;
    let conditionElementsError: string | undefined;
    if (waiter !== null) {
      const running = scope.__cfcWaiters?.get(waiter);
      if (running === undefined) {
        conditionElementsError = "the wait is not installed in this " +
          "document, so a navigation replaced the one it started in, unless " +
          "its condition held just as time ran out";
      } else {
        try {
          conditionElements = running.elements();
        } catch (error) {
          conditionElementsError = `reading them threw: ${String(error)}`;
        }
      }
    }

    const body = document.body;
    const text = (body?.innerText ?? body?.textContent ?? "").trim()
      .slice(0, textLimit);

    const now = Date.now();
    const consoleTail = (scope.__cfConsoleTail ?? []).slice(-tailLimit).map(
      (entry) => `${now - entry.t}ms ago [${entry.method}] ${entry.text}`,
    );

    return {
      url: location.href,
      title: document.title,
      status,
      rootView: !!document.querySelector("x-root-view"),
      app,
      view,
      viewError,
      identityDid,
      runtime: rt !== undefined,
      runtimeTask,
      runtimeTaskError,
      pendingRequests,
      pendingRequestsError,
      conditionElements,
      conditionElementsError,
      text,
      consoleTail,
    };
  }, { args: [TEXT_LIMIT, CONSOLE_TAIL_LIMIT, waiter ?? null] });
}

/** The fields of {@link ShellPageProbe} that a read of the worker's logs fills. */
type WorkerLogFields = Pick<
  ShellPageProbe,
  "workerProblems" | "workerProblemsError" | "workerErrorMessagesError"
>;

/**
 * Helper for {@link readShellPageProbe}, which asks the page's runtime for the
 * messages its worker has logged at `warn` or `error`, and for the text of those
 * at `error`. It never rejects: a worker that does not answer within `budgetMs`,
 * a runtime that refuses, a page that cannot be asked, and a page whose main
 * thread stops answering all come back as the reason.
 *
 * The page enforces `budgetMs` itself, which it cannot do once its main thread
 * has stopped, so the whole read is also bounded here, at that budget plus the
 * time {@link PROBE_READ_LIMIT_MS} gives a page to answer.
 */
async function readWorkerProblems(
  page: Page,
  budgetMs: number,
): Promise<WorkerLogFields> {
  const pageLimitMs = budgetMs + PROBE_READ_LIMIT_MS;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const unanswered = new Promise<never>((_, reject) => {
    timer = setTimeout(
      () =>
        reject(new Error(`the page did not answer within ${pageLimitMs}ms`)),
      pageLimitMs,
    );
  });
  try {
    return await Promise.race([
      readWorkerProblemsInPage(page, budgetMs),
      unanswered,
    ]);
  } catch (error) {
    return { workerProblemsError: describeThrown(error) };
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

/** Helper for {@link readWorkerProblems}, which is the read in the page. */
async function readWorkerProblemsInPage(
  page: Page,
  budgetMs: number,
): Promise<WorkerLogFields> {
  return await page.evaluate(async (budgetMs: number) => {
    type LogCountsByMessage = Record<
      string,
      number | { warn?: number; error?: number }
    >;
    const rt = (globalThis as typeof globalThis & {
      commonfabric?: {
        rt?: {
          getLoggerCounts?: () => Promise<{
            counts: Record<string, number | LogCountsByMessage>;
          }>;
          getLoggerErrorMessages?: () => Promise<
            Record<string, Record<string, string[]>>
          >;
        };
      };
    }).commonfabric?.rt;
    let workerProblems: LogProblem[] | undefined;
    let workerProblemsError: string | undefined;
    let workerErrorMessagesError: string | undefined;
    if (rt?.getLoggerCounts) {
      let timer: ReturnType<typeof setTimeout> | undefined;
      try {
        const unanswered = new Promise<never>((_, reject) => {
          timer = setTimeout(
            () =>
              reject(
                new Error(
                  `the worker did not answer within ${budgetMs}ms`,
                ),
              ),
            budgetMs,
          );
        });
        const { counts } = await Promise.race([
          rt.getLoggerCounts(),
          unanswered,
        ]);
        // `total` is reserved at both levels of the counts, as the sum of
        // what sits beside it.
        workerProblems = [];
        for (const [logger, byMessage] of Object.entries(counts)) {
          if (logger === "total" || typeof byMessage !== "object") continue;
          for (const [message, levels] of Object.entries(byMessage)) {
            if (message === "total" || typeof levels !== "object") continue;
            const warn = levels.warn ?? 0;
            const error = levels.error ?? 0;
            if (warn > 0 || error > 0) {
              workerProblems.push({ logger, message, warn, error });
            }
          }
        }
        workerProblems.sort((a, b) => b.error - a.error || b.warn - a.warn);
        if (
          rt.getLoggerErrorMessages &&
          workerProblems.some((problem) => problem.error > 0)
        ) {
          // A failure here leaves the counts standing, which are already read.
          try {
            const messages = await Promise.race([
              rt.getLoggerErrorMessages(),
              unanswered,
            ]);
            for (const problem of workerProblems) {
              problem.errorMessages = messages[problem.logger]
                ?.[problem.message];
            }
          } catch (error) {
            workerErrorMessagesError = String(error);
          }
        }
      } catch (error) {
        workerProblems = undefined;
        workerProblemsError = String(error);
      } finally {
        if (timer !== undefined) clearTimeout(timer);
      }
    }
    return { workerProblems, workerProblemsError, workerErrorMessagesError };
  }, { args: [budgetMs] });
}

/**
 * Helper for {@link describeShellPage}, which renders what the page's runtime
 * is still waiting on, one line per request.
 *
 * No runtime to ask, a runtime that does not report, a report that threw, and
 * a runtime with nothing in flight are four different diagnoses that would
 * otherwise render alike, so each says which it is.
 */
function describePendingRequests(probe: ShellPageProbe): string[] {
  if (!probe.runtime) {
    return ["  pending runtime requests: none, the page carries no runtime"];
  }
  if (probe.pendingRequestsError !== undefined) {
    return [
      "  pending runtime requests: reading them threw: " +
      probe.pendingRequestsError,
    ];
  }
  const pending = probe.pendingRequests;
  if (pending === undefined) {
    return ["  pending runtime requests: this runtime does not report them"];
  }
  if (pending.length === 0) return ["  pending runtime requests: none"];
  return [
    `  pending runtime requests (${pending.length}, oldest first):`,
    ...pending.map((request) =>
      `    ${request.type} (msgId ${request.msgId}), outstanding for ` +
      `${request.ageMs}ms`
    ),
  ];
}

/**
 * Renders `problems` under `heading`, one line per message with the text of what
 * was recorded at `error` beneath it, up to {@link LOG_PROBLEM_LIMIT}.
 */
function describeLogProblems(
  heading: string,
  problems: LogProblem[],
): string[] {
  const shown = problems.slice(0, LOG_PROBLEM_LIMIT);
  const lines = [
    `${heading} (${problems.length} ` +
    `${problems.length === 1 ? "kind" : "kinds"}, most errors first):`,
    ...shown.flatMap((problem) => [
      `    ${problem.logger} ${problem.message}: ` +
      `${problem.error} error, ${problem.warn} warn`,
      ...(problem.errorMessages ?? []).map((message, index) =>
        `      error ${index + 1} of ${problem.error}: ` +
        message.replace(/\s+/g, " ")
      ),
    ]),
  ];
  if (problems.length > shown.length) {
    lines.push(`    and ${problems.length - shown.length} more`);
  }
  return lines;
}

/**
 * Renders what the loggers of the process running the test have recorded at
 * `error`, most errors first.
 *
 * The test's own runtime logs here and not in any page's worker, so nothing else
 * in a report reads it. A logger's counts cover the whole process, so an error
 * listed here may come from an earlier test in the same file.
 */
export function describeTestProcessLoggerErrors(): string[] {
  const heading = "  test process logger errors, over its whole run";
  const messages = getLoggerErrorMessagesBreakdown();
  const problems: LogProblem[] = [];
  for (
    const [logger, byMessage] of Object.entries(getLoggerCountsBreakdown())
  ) {
    if (typeof byMessage !== "object") continue;
    for (const [message, levels] of Object.entries(byMessage)) {
      if (typeof levels !== "object" || levels.error === 0) continue;
      problems.push({
        logger,
        message,
        warn: levels.warn,
        error: levels.error,
        errorMessages: messages[logger]?.[message],
      });
    }
  }
  if (problems.length === 0) return [`${heading}: none`];
  problems.sort((a, b) => b.error - a.error || b.warn - a.warn);
  return describeLogProblems(heading, problems);
}

/**
 * Helper for {@link describeShellPage}, which renders the warnings and errors
 * the page's runtime worker has recorded, one line per message, most errors
 * first, with the text of what was recorded at `error` beneath its line.
 *
 * As with the pending requests, no runtime, a runtime that does not report, a
 * report that failed, and a worker with nothing recorded each say which they
 * are.
 */
function describeWorkerProblems(probe: ShellPageProbe): string[] {
  const heading = "  worker warnings and errors";
  if (!probe.runtime) {
    return [`${heading}: none, the page carries no runtime`];
  }
  if (probe.workerProblemsError !== undefined) {
    return [`${heading}: reading them failed: ${probe.workerProblemsError}`];
  }
  const problems = probe.workerProblems;
  if (problems === undefined) {
    return [`${heading}: this runtime does not report them`];
  }
  if (problems.length === 0) return [`${heading}: none`];
  const lines = describeLogProblems(heading, problems);
  if (probe.workerErrorMessagesError !== undefined) {
    lines.push(
      `    reading the errors' messages failed: ` +
        probe.workerErrorMessagesError,
    );
  }
  return lines;
}

/**
 * Helper for {@link describeShellPage}, which renders what the elements a wait's
 * condition collected came to, one line per selector, or nothing for a report
 * about no wait.
 *
 * Each line tells apart the element that never existed, the one that came and
 * went, and the one that exists and failed the rest of the condition. A condition
 * collecting nothing says so, because its source is then all there is to read.
 */
function describeConditionElements(probe: ShellPageProbe): string[] {
  const heading = "  elements the condition collected";
  if (probe.conditionElementsError !== undefined) {
    return [`${heading}: ${probe.conditionElementsError}`];
  }
  const elements = probe.conditionElements;
  if (elements === undefined) return [];
  if (elements.length === 0) {
    return [`${heading}: none, it asked the probe to collect nothing`];
  }
  const shown = elements.slice(0, CONDITION_ELEMENT_LIMIT);
  const lines = [
    `${heading} (${elements.length} ` +
    `${elements.length === 1 ? "selector" : "selectors"}):`,
    ...shown.map(({ selector, matched, rendered, mostMatched }) =>
      `    ${JSON.stringify(selector)}: ` +
      (matched === 0 && mostMatched === 0
        ? "no match now, or at any check during the wait"
        : `${matched} matched now, ${rendered} rendered, at most ` +
          `${mostMatched} at any check during the wait`)
    ),
  ];
  if (elements.length > shown.length) {
    lines.push(`    and ${elements.length - shown.length} more`);
  }
  return lines;
}

/**
 * Render `probe` as the indented block of detail lines that follows the first
 * line of a failure message.
 *
 * The document's text is included only when the document is not the shell.
 * For the shell it is the whole rendered application, which says less about a
 * stalled wait than the view and the console tail already do.
 */
export function describeShellPage(probe: ShellPageProbe): string {
  const lines: string[] = [
    `  document URL: ${probe.url}`,
    `  document title: ${probe.title || "(none)"}`,
  ];
  if (probe.status !== undefined) {
    lines.push(`  response status: ${probe.status}`);
  }
  lines.push(`  x-root-view: ${probe.rootView ? "present" : "absent"}`);
  if (probe.viewError !== undefined) {
    lines.push(
      `  globalThis.app: present, but reading its state threw: ${probe.viewError}`,
    );
  } else if (probe.app) {
    lines.push(
      `  globalThis.app: present, holding view ${JSON.stringify(probe.view)}` +
        ` and ${probe.identityDid ?? "no identity"}`,
    );
  } else {
    lines.push("  globalThis.app: absent");
  }
  if (probe.runtimeTaskError !== undefined) {
    lines.push(
      `  runtime creation task: reading it threw: ${probe.runtimeTaskError}`,
    );
  } else if (probe.runtimeTask !== undefined) {
    const task = probe.runtimeTask;
    lines.push(
      `  runtime creation task: status ${task.status}, generation ${task.generation}`,
    );
    if (task.error !== undefined) {
      lines.push(`  runtime creation error: ${task.error}`);
    }
  }
  for (const line of describeConditionElements(probe)) lines.push(line);
  for (const line of describePendingRequests(probe)) lines.push(line);
  for (const line of describeWorkerProblems(probe)) lines.push(line);
  if (!probe.rootView) {
    const text = probe.text.replace(/\s+/g, " ");
    lines.push(`  document text: ${text || "(empty)"}`);
  }
  if (probe.consoleTail.length === 0) {
    lines.push("  console tail: empty");
  } else {
    lines.push(`  console tail (${probe.consoleTail.length} most recent):`);
    for (const entry of probe.consoleTail) lines.push(`    ${entry}`);
  }
  return lines.join("\n");
}

// How long a failure report waits for the page to answer its probe. The probe
// runs in the page, so a wedged main thread never answers it, and a wedged main
// thread is one of the states a report is written for. This bounds the report
// and nothing a test is waiting to succeed at.
const PROBE_READ_LIMIT_MS = 10_000;

/**
 * Read `page` and render it as the detail block of a failure message,
 * reporting the reason instead when the page cannot be read.
 *
 * This is the whole of what a failure report needs from the page. A page that
 * has closed, a browser that has gone away, and a main thread that never gets
 * around to the probe must none of them replace the failure being reported
 * with a second one, or hold it back, so the read is guarded here rather than
 * at each call site. `waiter` names the running `waitForCondition` whose
 * collected elements the report is to include.
 */
export async function readAndDescribeShellPage(
  page: Page,
  waiter?: string,
): Promise<string> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    const unanswered = new Promise<never>((_, reject) => {
      timer = setTimeout(
        () =>
          reject(
            new Error(
              `the page did not answer within ${PROBE_READ_LIMIT_MS}ms`,
            ),
          ),
        PROBE_READ_LIMIT_MS,
      );
    });
    const probe = await Promise.race([
      readPageFields(page, waiter),
      unanswered,
    ]);
    // The worker read carries its own budget, which is longer than this bound,
    // and bounds itself against a page that stops answering.
    const worker = probe.runtime
      ? await readWorkerProblems(page, WORKER_LOG_BUDGET_MS)
      : {};
    return describeShellPage({ ...probe, ...worker });
  } catch (error) {
    return `  the page could not be probed: ${describeThrown(error)}`;
  } finally {
    if (timer !== undefined) clearTimeout(timer);
  }
}

/**
 * Whether the document in `page` is the shell, decided by the same
 * `x-root-view` element {@link assertShellDocument} looks for.
 */
export async function isShellDocument(page: Page): Promise<boolean> {
  return await page.evaluate(() => !!document.querySelector("x-root-view"));
}

/**
 * Fail unless the document in `page` is the shell.
 *
 * The shell's entry document carries an `x-root-view` element, so a document
 * without one came from somewhere else: the toolshed's proxy failure page when
 * it cannot reach the shell dev server, a 404 from a server that serves no
 * shell, a browser error page. Everything a shell test waits for afterwards is
 * read through `globalThis.app`, which such a document never defines, so the
 * wait runs to its bound and reports only that time ran out. Checking here
 * reports the document that arrived instead, at the moment it arrived.
 */
export async function assertShellDocument(
  page: Page,
  requestedUrl: string,
): Promise<void> {
  if (await isShellDocument(page)) return;
  const probe = await readShellPageProbe(page);
  throw new Error(
    `Navigated to ${requestedUrl}, but the document that loaded is not the ` +
      `shell: it has no x-root-view element.\n${describeShellPage(probe)}`,
  );
}

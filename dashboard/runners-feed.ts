/**
 * Feeds the runners page: holds which jobs are queued and running, from the
 * GitHub webhook relay's deliveries and from GitHub's API, and which runners
 * the organization has, and passes them to every page open over a WebSocket.
 * A socket opens with a snapshot of everything held, then carries what each
 * relay delivery about a job or a run says, as it arrives, so that the page
 * follows the same changes the server does.
 *
 * What the relay delivers is complete only from when a connection to it first
 carries anything,  and GitHub does not promise to make every delivery, so the
 * jobs under way are read from GitHub's API afresh whenever the relay does
 * not vouch for what was last read: when a page opens, on a delivery, or on
 * the server's tick while a page is open, but at most every five minutes.
 * The runners are read when a page opens, at most twice a minute, and on the
 * server's tick while a page is open, every five minutes, since no delivery
 * says when a runner comes, goes, loses its connection, or has its labels
 * changed. A tool that changes them can say so, and they are read again then,
 * or, while no reader can see a page, when one next can.
 * The feed remembers the labels of its own each runner had, so that a runner
 * whose labels are taken away, as a machine's are to take it out of service,
 * is shown where it was, out of service.
 *
 * Pages are told how many requests to GitHub's API failed in the last
 * `FAILURE_WINDOW_MS` and whether the relay is silent, rather than each
 * failure, and how late each delivery arrived after GitHub made it. They are
 * told what the controller that sizes the `cf-spot` fleet reported of each of
 * its passes, and whether the dashboard is connected to it.
 */

import { describeFailure } from "@commonfabric/js-values/describe-failure";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import {
  FAILURE_WINDOW_MS,
  isSystemLabel,
  type LargerRunner,
  type Runner,
  type RunnersMessage,
  type Trouble,
} from "./runner-board.ts";
import { jobNewsOf, JobTracker, type News, newsOf, type RecentKind, recentKindsOf, runNewsOf } from "./runner-jobs.ts";
import { runById, type RunRequest, runsUnderWay } from "./github-runs.ts";
import { CacheFile } from "./history-files.ts";
import { RunnerController } from "./runner-controller.ts";
import type { GitHubWebhooks, RelayStream } from "./github-webhooks.ts";
import type { GitHubCredential } from "./github-auth.ts";
import {
  dashboardGitHubCredential,
  github,
  GITHUB_ORGANIZATION,
  GITHUB_REQUEST_CONCURRENCY,
  GitHubAnswers,
  type GitHubPage,
  githubPage,
  GitHubStatusError,
  inParallel,
  PROCESS_ENV,
} from "./lib.ts";
import { organizationRepos } from "./organization-repos.ts";

/** A self-hosted runner as GitHub's API lists it, which says nothing of the labels it had. */
export type ListedRunner = Omit<Runner, "outOfService">;

/** What the feed reads from GitHub's API. */
export interface RunnersGitHub {
  /** Returns the repositories whose jobs to read, as "owner/name". */
  repositories(): Promise<readonly string[]>;

  /**
   * Returns the runs of `repo` under way, as GitHub describes them, looking
   * for runs long under way further down its list only when `deep`.
   */
  runsUnderWay(repo: string, deep: boolean): Promise<readonly unknown[]>;

  /** Returns run `run` of `repo`, as GitHub describes it, or `undefined` once it is deleted. */
  run(repo: string, run: number): Promise<unknown>;

  /** Returns the jobs of the latest attempt at run `run` of `repo`. */
  jobs(repo: string, run: number): Promise<readonly unknown[]>;

  /** Returns the organization's self-hosted runners. */
  runners(): Promise<readonly ListedRunner[]>;

  /** Returns the organization's larger runners. */
  largerRunners(): Promise<readonly LargerRunner[]>;
}

/** The end of a page's socket that the feed writes to. */
export interface RunnersSocket {
  /** 1 while the socket is open, as `WebSocket.OPEN` is. */
  readonly readyState: number;
  /** How many bytes sent are still waiting to go. */
  readonly bufferedAmount: number;
  send(data: string): void;
  close(): void;
}

/** How many pages may have the socket open at once. */
const MOST_SOCKETS = 64;

/** How many bytes a socket may leave waiting before it is closed. */
const MOST_BUFFERED = 64 * 1024 * 1024;

/** How old a repository's last push may be for its jobs to be read. */
const PUSHED_WITHIN_MS = 7 * 86_400_000;

/** How long a read of the runners serves the pages that open after it. */
const RUNNERS_REUSE_MS = 30_000;

/**
 * How long the runners and the jobs under way go unread at most while a page
 * is open, and at least between reads of the jobs.
 */
const REREAD_MS = 5 * 60_000;

/**
 * Returns what the feed reads from GitHub's API with the dashboard's own
 * credential: the jobs of the organization's repositories pushed to in the
 * last week, and its runners, each request conditional on the last answer
 * to it.
 */
export function dashboardRunnersGitHub(): RunnersGitHub {
  const org = GITHUB_ORGANIZATION.name;
  const finished = new Map<number, string>();
  // Every read is conditional on what the last answer to it was, so that a
  // read of what has not changed costs nothing from the rate limit.
  const answers = new GitHubAnswers();
  const request: RunRequest = (path, options) => github(path, undefined, { ...options, answers });
  const all = async (path: string, key: string): Promise<unknown[]> => {
    const items: unknown[] = [];
    let next: string | undefined = path;
    while (next !== undefined) {
      const page: GitHubPage<unknown> = await githubPage<unknown>(next, undefined, { answers });
      const list = isObjectNotArray(page.value) ? page.value[key] : undefined;
      if (!Array.isArray(list)) throw new Error(`GitHub API ${path} returned invalid data`);
      for (const item of list) items.push(item);
      next = page.next;
    }
    return items;
  };
  const number = (value: unknown) => typeof value === "number" ? value : null;
  return {
    async repositories() {
      const repos = await organizationRepos(dashboardCredential(), { answers });
      const now = Date.now();
      return repos.filter((repo) =>
        repo.pushedAt !== null && now - Date.parse(repo.pushedAt) < PUSHED_WITHIN_MS
      ).map((repo) => repo.name);
    },
    runsUnderWay: (repo, deep) => runsUnderWay(request, repo, finished, deep),
    run: (repo, run) => runById(request, repo, run),
    jobs: (repo, run) => all(`repos/${repo}/actions/runs/${run}/jobs?filter=latest&per_page=100`, "jobs"),
    async runners() {
      return (await all(`orgs/${org}/actions/runners?per_page=100`, "runners")).filter(isObjectNotArray)
        .flatMap(({ name, labels, status }) =>
          typeof name === "string"
            ? [{
              owner: org,
              name,
              labels: Array.isArray(labels)
                ? labels.filter(isObjectNotArray).flatMap((label) =>
                  typeof label.name === "string" ? [label.name] : []
                )
                : [],
              online: status === "online",
            }]
            : []
        );
    },
    async largerRunners() {
      // Each larger runner is in one runner group. Reading them group by
      // group takes the self-hosted runners permission, whereas the
      // organization's own list of them takes the administration permission.
      const groups = (await all(`orgs/${org}/actions/runner-groups?per_page=100`, "runner_groups"))
        .filter(isObjectNotArray).flatMap(({ id }) => typeof id === "number" ? [id] : []);
      const lists = await inParallel(
        GITHUB_REQUEST_CONCURRENCY / 4,
        groups.map((id) => () => all(`orgs/${org}/actions/runner-groups/${id}/hosted-runners?per_page=100`, "runners")),
      );
      return lists.flat().filter(isObjectNotArray).flatMap((runner) => {
        const name = runner.name;
        if (typeof name !== "string") return [];
        const size = isObjectNotArray(runner.machine_size_details) ? runner.machine_size_details : {};
        return [{
          owner: org,
          name,
          maximum: number(runner.maximum_runners),
          cores: number(size.cpu_cores),
          memory: number(size.memory_gb),
        }];
      });
    },
  };
}

/**
 * Helper for `dashboardRunnersGitHub()`, which returns the dashboard's
 * credential, and throws when the environment configures none.
 */
function dashboardCredential(): GitHubCredential {
  const credential = dashboardGitHubCredential(PROCESS_ENV);
  if (credential === undefined) {
    throw new Error("set `GH_TOKEN` or `GITHUB_TOKEN`, or `GH_APP_CLIENT_ID` and `GH_APP_PRIVATE_KEY`");
  }
  return credential;
}

/**
 * Returns the kinds of job that `text`, a file of them, holds, or none, and
 * says so, when it is not JSON.
 */
function decodeKinds(text: string): RecentKind[] {
  try {
    return recentKindsOf(JSON.parse(text));
  } catch (error) {
    console.error("runners page: the file of kinds of job that ran lately is not JSON:", describeFailure(error));
    return [];
  }
}

/**
 * The labels of its own each runner GitHub listed has, or last had, none
 * when none are known, by its owner and name, and when the read of the
 * runners that found them started, in milliseconds. A runner in `missed` is
 * one the read did not list, as GitHub's list, read a page at a time, can
 * leave out a runner while others come and go.
 */
interface RunnerLabels {
  readonly at: number;
  readonly labels: ReadonlyMap<string, readonly string[]>;
  readonly missed: ReadonlySet<string>;
}

/**
 * Returns the labels of its own each runner had that `text`, a file of them,
 * holds, leaving out each entry that does not have that shape, or none, and
 * says so, when it is not JSON.
 */
function decodeLabels(text: string): RunnerLabels {
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch (error) {
    console.error("runners page: the file of the runners' labels is not JSON:", describeFailure(error));
    return { at: -Infinity, labels: new Map(), missed: new Set() };
  }
  const { at, runners, missed } = isObjectNotArray(value) ? value : {};
  const labels = new Map<string, readonly string[]>();
  for (const entry of Array.isArray(runners) ? runners : []) {
    const [key, names] = Array.isArray(entry) ? entry : [];
    if (typeof key !== "string" || !Array.isArray(names)) continue;
    if (!names.every((name): name is string => typeof name === "string")) continue;
    labels.set(key, names.filter((name) => !isSystemLabel(name)));
  }
  return {
    at: typeof at === "number" ? at : -Infinity,
    labels,
    missed: new Set(Array.isArray(missed) ? missed.filter((key) => labels.has(key)) : []),
  };
}

/**
 * The jobs and runners the runners page shows, and the sockets of the pages
 * open.
 */
export class RunnersFeed {
  #github: RunnersGitHub;
  #webhooks: GitHubWebhooks;
  #controller: RunnerController;
  #version: string;
  #key = crypto.randomUUID();
  #tracker = new JobTracker();
  #sockets = new Set<RunnersSocket>();
  #hidden = new Set<RunnersSocket>();
  #opening = 0;
  #runners: readonly Runner[] = [];
  /** The labels of its own each runner GitHub lists has, or last had, by its owner and name. */
  #labels: RunnerLabels = { at: -Infinity, labels: new Map(), missed: new Set() };
  #labelsFile: CacheFile<RunnerLabels> | undefined;
  #larger: readonly LargerRunner[] = [];
  /** How many times the feed has been told that the runners changed. */
  #runnerChanges = 0;
  /** When the last read of the runners ended, and how many changes it had been told of when it started. */
  #runnersRead = { at: -Infinity, changes: -1 };
  #readingRunners: { readonly changes: number; readonly done: Promise<void> } | undefined;
  /** The requests to GitHub's API that failed, with when, the oldest first. */
  #failures: { readonly at: number; readonly what: string }[] = [];
  /** The trouble every open page was last told of, as JSON. */
  #toldTrouble = "";
  /** What every open page was last told of the controller, as JSON. */
  #toldController = "";
  #readUnder: RelayStream | undefined;
  #readAt = -Infinity;
  #triedAt = -Infinity;
  #priming: Promise<void> | undefined;
  #held: News[] | undefined;
  #watching = 0;
  #recentFile: CacheFile<RecentKind[]> | undefined;
  #loading: Promise<void> | undefined;
  #saving: Promise<void> | undefined;
  #saved = "";

  /**
   * Constructs an instance that reads from `github`, takes in what `webhooks`
   * delivers, and tells each page it serves `version`, so that a page served
   * by another version reloads. It keeps the kinds of job that ran lately in
   * `files.recent`, and the labels of the runners in `files.labels`, when
   * given. It tells pages what `controller` reports.
   */
  constructor(
    github: RunnersGitHub,
    webhooks: GitHubWebhooks,
    version: string,
    files: { readonly recent?: string; readonly labels?: string } = {},
    controller: RunnerController = new RunnerController(),
  ) {
    this.#github = github;
    this.#webhooks = webhooks;
    this.#controller = controller;
    this.#version = version;
    this.#recentFile = files.recent === undefined ? undefined : new CacheFile(files.recent);
    this.#labelsFile = files.labels === undefined ? undefined : new CacheFile(files.labels);
    webhooks.listen((delivery) => {
      this.#take(newsOf(delivery.event, delivery.payload));
      // A delivery cannot arrive before it was made, so one that seems to,
      // by the two clocks, arrived on time.
      if (delivery.made !== undefined) {
        this.#broadcast({ type: "delivery", latency: Math.max(0, Date.now() - delivery.made) });
      }
      // Any delivery shows the relay connected, which pages told it was silent
      // are told.
      this.#tellTrouble();
    });
    controller.listen(() => this.#tellController());
  }

  /** What tests read of the feed. */
  get accessForTestingOnly(): {
    readonly tracker: JobTracker;
    readonly loaded: () => Promise<void>;
    readonly saved: () => Promise<void>;
  } {
    return { tracker: this.#tracker, loaded: () => this.#load(), saved: () => this.#saving ?? Promise.resolve() };
  }

  /**
   * The key a socket's request must carry. Only a page of the dashboard's
   * own origin can read it, from `RUNNERS_KEY_PATH` in runners-paths.ts, so another site a
   * reader visits cannot open a socket and read the organization's jobs.
   */
  get key(): string {
    return this.#key;
  }

  /**
   * Upgrades `request` to the WebSocket of a runners page, which opens with
   * a snapshot, and reads from GitHub what is not current, unless `request`
   * does not carry the key, which is refused.
   */
  open(request: Request): Response {
    if (new URL(request.url).searchParams.get("key") !== this.#key) {
      return new Response("The runners socket needs the page's key.", { status: 403 });
    }
    if (this.#sockets.size + this.#opening >= MOST_SOCKETS) {
      return new Response("The runners page is open in too many places.", { status: 503 });
    }
    let upgraded: { socket: WebSocket; response: Response };
    try {
      upgraded = Deno.upgradeWebSocket(request);
    } catch (error) {
      return new Response(`Not a WebSocket request: ${describeFailure(error)}`, { status: 400 });
    }
    const { socket, response } = upgraded;
    // A socket counts against the limit from its upgrade, before it opens.
    this.#opening++;
    let opening = true;
    const opened = () => {
      if (opening) this.#opening--;
      opening = false;
    };
    socket.addEventListener("close", opened);
    socket.addEventListener("open", () => {
      opened();
      this.serve(socket).catch((error) =>
        console.error("runners page: serving a socket failed:", describeFailure(error))
      );
    });
    socket.addEventListener("message", (event) => this.receive(socket, event.data));
    socket.addEventListener("close", () => this.forget(socket));
    return response;
  }

  /**
   * Sends `socket`, newly open, a snapshot, and from then on what changes,
   * and, while a reader can see a page, reads the runners, and the jobs under
   * way unless what was last read is current or being read. Resolves once those reads are done.
   */
  async serve(socket: RunnersSocket): Promise<void> {
    // The pages already open are told what is wrong, so that every page
    // knows the same as the new one's snapshot says.
    this.#tellTrouble();
    this.#tellController();
    void this.#load();
    this.#sockets.add(socket);
    this.#send(socket, JSON.stringify(this.#snapshot()));
    if (!this.#watched) return;
    await Promise.all([this.#readRunners(RUNNERS_REUSE_MS), this.#readJobs()]);
  }

  /**
   * Stops sending to `socket`, which has closed. Once no page is open, the
   * feed forgets the jobs it holds and stops reading GitHub, since no read
   * keeps them current then, and the next page to open reads them afresh;
   * of the deliveries, it takes in only those that say a job ended, so that
   * it knows which kinds of job ran lately.
   */
  forget(socket: RunnersSocket): void {
    this.#sockets.delete(socket);
    this.#hidden.delete(socket);
    if (this.#sockets.size > 0) return;
    this.#watching++;
    this.#priming = undefined;
    this.#held = undefined;
    this.#tracker.forget();
    this.#readUnder = undefined;
    this.#readAt = -Infinity;
    this.#triedAt = -Infinity;
  }

  /**
   * Takes in `data`, a message the page of `socket` sent. A page says only
   * whether a reader can see it; anything else is not from a runners page,
   * and is ignored.
   */
  receive(socket: RunnersSocket, data: unknown): void {
    let message: unknown;
    try {
      message = typeof data === "string" ? JSON.parse(data) : undefined;
    } catch {
      return;
    }
    if (isObjectNotArray(message) && message.type === "visible" && typeof message.visible === "boolean") {
      this.see(socket, message.visible);
    }
  }

  /**
   * Notes whether a reader can see the page of `socket`, as the page says.
   * Only a page someone can see has GitHub read for it: a hidden page is
   * sent every delivery, which costs nothing, and when one becomes visible
   * while none other is, what is not current is read.
   */
  see(socket: RunnersSocket, visible: boolean): void {
    if (!this.#sockets.has(socket)) return;
    const watched = this.#watched;
    if (visible) this.#hidden.delete(socket);
    else this.#hidden.add(socket);
    if (watched || !this.#watched) return;
    Promise.all([this.#readRunners(RUNNERS_REUSE_MS), this.#readJobs()]).catch((error) =>
      console.error("runners page: catching up for a page shown again failed:", describeFailure(error))
    );
  }

  /** Helper for the methods that read GitHub, which returns whether a reader can see any page. */
  get #watched(): boolean {
    return this.#sockets.size > this.#hidden.size;
  }

  /**
   * Keeps what open pages show current where no delivery says what changed,
   * on the server's tick: tells them the server is still there, when the
   * relay falls silent, when failures stop being recent, and when the
   * controller goes quiet, and, while a
   * reader can see one, reads
   * again the jobs under way the relay no longer vouches for, and the
   * runners, each at most every `REREAD_MS`. Resolves once those reads are
   * done. Writes again the kinds of job that ran lately when writing them
   * failed, and, while no page is open, does nothing else.
   */
  async tick(): Promise<void> {
    // A write of the kinds of job that ran lately that failed is tried again.
    this.#save();
    if (this.#sockets.size === 0) return;
    this.#broadcast({ type: "ping" });
    this.#tellTrouble();
    this.#tellController();
    if (!this.#watched) return;
    await Promise.all([this.#readRunners(REREAD_MS), this.#readJobs()]);
  }

  /**
   * Helper for `serve()` and `tick()`, which resolves once the jobs under way
   * are current: at once when the relay vouches for what was last read, or
   * when that was tried within `REREAD_MS`, and otherwise once a read, the
   * one in flight or a new one, is done.
   */
  #readJobs(): Promise<void> | undefined {
    if (this.#priming) return this.#priming;
    if (this.#current || Date.now() - this.#triedAt < REREAD_MS) return undefined;
    return this.prime();
  }

  /**
   * Reads the jobs under way from GitHub's API, and starts afresh from them,
   * taking in again what the relay delivered during the read, and sends every
   * page a snapshot. Asked to read while reading, it returns the read in
   * flight. The jobs read count as current, for as long as the relay vouches
   * for them, only when every read succeeded.
   */
  prime(): Promise<void> {
    if (this.#priming) return this.#priming;
    const held: News[] = [];
    this.#held = held;
    const priming = this.#primeOnce(held).finally(() => {
      if (this.#priming !== priming) return;
      this.#priming = undefined;
      this.#held = undefined;
    });
    this.#priming = priming;
    return priming;
  }

  /**
   * Helper for `prime()`, which reads the jobs under way, of the
   * repositories `github` names and those of the jobs held, and takes in what
   * it read and then `held`, what the relay delivered since the read started,
   * over the jobs held. A job held of a run read as under way, or of a
   * repository or run that could not be read, is kept; any other is of a run
   * that ended or is gone, or of a repository that is gone, and is forgotten.
   * A read that cannot list the repositories leaves the jobs held as they
   * were.
   */
  async #primeOnce(held: readonly News[]): Promise<void> {
    const stream = this.#webhooks.stream;
    const startedAt = Date.now();
    this.#triedAt = startedAt;
    // Runs long under way are looked for further down the lists once for
    // each relay connection: after one read under it succeeds, every run
    // that has started since has been delivered.
    const deep = stream === undefined || stream !== this.#readUnder;
    const news: News[] = [];
    const problems: string[] = [];
    const watching = this.#watching;
    const unread = new Set<string>();
    const unreadRuns = new Set<number>();
    const gone = new Set<string>();
    let failed = false;
    const heldRuns = new Map<number, string>();
    const ended: News[] = [];
    for (const job of this.#tracker.jobs.values()) heldRuns.set(job.runId, `${job.owner}/${job.repository}`);
    try {
      const repositories = new Set([...await this.#github.repositories(), ...heldRuns.values()]);
      // Each repository's runs take several requests at once.
      const runs = (await inParallel(
        GITHUB_REQUEST_CONCURRENCY / 4,
        [...repositories].map((repo) => async () => {
          try {
            return (await this.#github.runsUnderWay(repo, deep)).flatMap((run) => {
              const read = runNewsOf(run);
              return read ? [{ repo, read }] : [];
            });
          } catch (error) {
            // A repository GitHub says does not exist has no runs to show. One
            // the dashboard may not read keeps its jobs, as deliveries tell of
            // them, and counts as a failure, but reading it again would be refused
            // again, so it does not keep the read from counting as current.
            if (error instanceof GitHubStatusError && !error.rateLimited && error.status === 404) {
              gone.add(repo);
              return [];
            }
            const refused = error instanceof GitHubStatusError && !error.rateLimited && error.status === 403;
            problems.push(`${repo}: ${describeFailure(error)}`);
            if (!refused) failed = true;
            unread.add(repo);
            return [];
          }
        }),
      )).flat();
      // A run held that no list named, as a list can leave out a run long
      // under way, is read again by its id.
      const named = new Set(runs.map(({ read }) => read.id));
      const missing = [...heldRuns].filter(([run, repo]) => !named.has(run) && !unread.has(repo) && !gone.has(repo));
      for (
        const found of await inParallel(
          GITHUB_REQUEST_CONCURRENCY,
          missing.map(([run, repo]) => async () => {
            try {
              const read = runNewsOf(await this.#github.run(repo, run));
              if (read?.status === "completed") ended.push(read);
              return read && read.status !== "completed" ? [{ repo, read }] : [];
            } catch (error) {
              problems.push(`${repo}: ${describeFailure(error)}`);
              failed = true;
              unreadRuns.add(run);
              return [];
            }
          }),
        )
      ) {
        for (const run of found) runs.push(run);
      }
      await inParallel(
        GITHUB_REQUEST_CONCURRENCY,
        runs.map(({ repo, read }) => async () => {
          news.push(read);
          try {
            for (const job of await this.#github.jobs(repo, read.id)) {
              const jobNews = jobNewsOf(job, repo);
              if (jobNews) news.push(jobNews);
            }
          } catch (error) {
            problems.push(`${repo}: ${describeFailure(error)}`);
            failed = true;
          }
        }),
      );
    } catch (error) {
      if (watching !== this.#watching) return;
      this.#fail([`The jobs under way could not be read: ${describeFailure(error)}`]);
      this.#tellTrouble();
      return;
    }
    // A read that ends after every page closed is of no use: the next page
    // to open reads afresh.
    if (watching !== this.#watching) return;
    // A run held that ended unseen ends its jobs as it ended, for every page.
    for (const read of ended) {
      this.#tracker.take(read);
      this.#broadcast({ type: "news", news: read });
    }
    const underWay = new Set(news.flatMap((item) => item.kind === "run" ? [item.id] : []));
    this.#tracker.forget((job) =>
      !underWay.has(job.runId) && !unreadRuns.has(job.runId) && !unread.has(`${job.owner}/${job.repository}`)
    );
    for (const item of [...news, ...held]) this.#tracker.take(item);
    this.#save();
    this.#fail(problems);
    if (!failed) {
      this.#readUnder = stream;
      this.#readAt = startedAt;
    }
    this.#broadcast(this.#snapshot());
  }

  /**
   * Helper for the methods that decide whether to read the jobs under way,
   * which returns whether the relay vouches for the last read that succeeded:
   * whether the connection it was read under is still open, has carried a
   * delivery, and has not fallen silent, and the read is younger than the
   * relay vouches for.
   */
  get #current(): boolean {
    return this.#webhooks.vouchesFor(this.#readUnder, this.#readAt);
  }

  /**
   * Notes that the organization's runners changed in a way no delivery tells
   * of, as when a tool gives a runner other labels, and, while a reader can
   * see a page, reads them again once any read that started before this call
   * is done. While none can, the next page a reader sees has them read.
   * Resolves once that read is done.
   */
  runnersChanged(): Promise<void> {
    this.#runnerChanges++;
    if (!this.#watched) return Promise.resolve();
    return this.#readRunners(RUNNERS_REUSE_MS);
  }

  /**
   * Helper for `serve()`, `tick()` and `runnersChanged()`, which reads the
   * runners unless a read that started after the last change it was told of
   * ended within `reuse` or is under way, and sends every page what it read.
   * A read under way that started before that change is followed by another
   * while a reader can see a page. A list that cannot be read is kept as it
   * was.
   */
  #readRunners(reuse: number): Promise<void> {
    const changes = this.#runnerChanges;
    const reading = this.#readingRunners;
    if (reading) {
      if (reading.changes === changes) return reading.done;
      const next = () => this.#watched ? this.#readRunners(reuse) : undefined;
      return reading.done.then(next, next);
    }
    if (this.#runnersRead.changes === changes && Date.now() - this.#runnersRead.at < reuse) return Promise.resolve();
    const done = (async () => {
      const problems: string[] = [];
      const read = async <T>(
        what: string,
        list: () => Promise<readonly T[]>,
        held: readonly T[],
      ): Promise<readonly T[]> => {
        try {
          return await list();
        } catch (error) {
          problems.push(`The organization's ${what} could not be read: ${describeFailure(error)}`);
          return held;
        }
      };
      const [runners, larger] = await Promise.all([
        read("runners", async () => {
          const at = Date.now();
          return await this.#mark(await this.#github.runners(), at);
        }, this.#runners),
        read("larger runners", () => this.#github.largerRunners(), this.#larger),
      ]);
      this.#runners = runners;
      this.#larger = larger;
      this.#fail(problems);
      this.#runnersRead = { at: Date.now(), changes };
      this.#broadcast({ type: "runners", runners, larger });
      this.#tellTrouble();
    })().finally(() => {
      this.#readingRunners = undefined;
    });
    this.#readingRunners = { changes, done };
    return done;
  }

  /**
   * Helper for `#readRunners()`, which returns `listed`, the runners GitHub
   * listed to a read that started at `at`, each marked whether it is out of
   * service, having no labels of its own now but some before, and, when it
   * is, given those it last had. Remembers the labels of its own each has,
   * keeping those a runner had when it has none, and forgetting those of a
   * runner once two reads in turn have not listed it. With a file of them,
   * it holds the file's lock, and starts from what the file holds unless
   * what it remembers itself was found later. Whichever was found by the
   * read that started later stands, as one by another process sharing the
   * file can be, but nothing found in the future does, as when the clock was
   * set back, and nor does this read when the clock was set back during it;
   * a runner that read listed with no labels known keeps those this read
   * found. The file is written unless what stands is unchanged,
   * so at nearly every read, since its time is what orders reads.
   */
  async #mark(listed: readonly ListedRunner[], at: number): Promise<Runner[]> {
    const keyOf = (runner: ListedRunner) => `${runner.owner}/${runner.name}`;
    const ownOf = (runner: ListedRunner) => runner.labels.filter((label) => !isSystemLabel(label));
    // When what is held was found, with what was found in the future, as
    // when the clock was set back, found before anything.
    const when = (held: RunnerLabels) => held.at <= Date.now() ? held.at : -Infinity;
    const update = (held: RunnerLabels): RunnerLabels => {
      if (when(held) >= at || at > Date.now()) {
        const found = listed.filter((runner) =>
          held.labels.get(keyOf(runner))?.length === 0 && ownOf(runner).length > 0
        );
        if (found.length === 0) return held;
        const labels = new Map(held.labels);
        for (const runner of found) labels.set(keyOf(runner), ownOf(runner));
        return { ...held, labels };
      }
      const labels = new Map<string, readonly string[]>();
      for (const runner of listed) {
        const own = ownOf(runner);
        labels.set(keyOf(runner), own.length > 0 ? own : held.labels.get(keyOf(runner)) ?? []);
      }
      const missed = new Set<string>();
      for (const [key, had] of held.labels) {
        if (labels.has(key) || held.missed.has(key)) continue;
        labels.set(key, had);
        missed.add(key);
      }
      return { at, labels, missed };
    };
    const file = this.#labelsFile;
    let updated = false;
    try {
      await file?.locked(async () => {
        const stored = await file.read(decodeLabels);
        const fromFile = stored !== undefined && when(stored) >= when(this.#labels);
        const next = this.#labels = update(fromFile ? stored : this.#labels);
        updated = true;
        if (next !== stored) {
          await file.write(JSON.stringify({ at: next.at, runners: [...next.labels], missed: [...next.missed] }), next);
        }
      });
    } catch (error) {
      console.error("runners page: remembering the runners' labels failed:", describeFailure(error));
    }
    if (!updated) this.#labels = update(this.#labels);
    return listed.map((runner) => {
      const had = this.#labels.labels.get(keyOf(runner)) ?? [];
      const outOfService = ownOf(runner).length === 0 && had.length > 0;
      return { ...runner, labels: outOfService ? [...runner.labels, ...had] : runner.labels, outOfService };
    });
  }

  /**
   * Helper for the constructor's listener, which takes in what a delivery
   * says about a job or a run and passes it to every page, while any is open,
   * and while none is, only what it says of a job that ended. While a page is
   * open, it has the jobs under way read again when the relay does not vouch
   * for the last read that succeeded, as when the delivery came on a new
   * connection, since GitHub does not promise to make every delivery, unless
   * a read was tried within `REREAD_MS`.
   */
  #take(news: News | undefined): void {
    if (news === undefined) return;
    void this.#load();
    if (this.#sockets.size === 0) {
      if (news.kind === "job" && news.status === "completed") this.#tracker.take(news);
      this.#save();
      return;
    }
    if (
      this.#watched && !this.#current && Date.now() - this.#triedAt >= REREAD_MS
    ) {
      this.prime().catch((error) =>
        console.error("runners page: reading the jobs under way failed:", describeFailure(error))
      );
    }
    this.#held?.push(news);
    this.#tracker.take(news);
    this.#save();
    this.#broadcast({ type: "news", news });
  }

  /**
   * Helper for the methods that serve pages and take in news, which takes in,
   * the first time it is called, the kinds of job that `recentFile` remembers
   * from before the server started, and then sends every open page a
   * snapshot. Resolves once they are taken in.
   */
  #load(): Promise<void> {
    const file = this.#recentFile;
    this.#loading ??= (async () => {
      if (file === undefined) return;
      try {
        this.#tracker.remember((await file.read(decodeKinds)) ?? []);
      } catch (error) {
        console.error("runners page: reading the kinds of job that ran lately failed:", describeFailure(error));
      }
      if (this.#sockets.size > 0) this.#broadcast(this.#snapshot());
    })();
    return this.#loading;
  }

  /**
   * Helper for the methods that take in news, which writes the kinds of job
   * that ran lately to `recentFile` once they have changed since last
   * written, holding the file's lock, and taking in first what another
   * process wrote there; one write at a time, and the last of what changes
   * during a write after it.
   */
  #save(): void {
    const file = this.#recentFile;
    if (file === undefined || this.#saving) return;
    this.#saving = (async () => {
      try {
        await this.#load();
        while (JSON.stringify(this.#tracker.recent()) !== this.#saved) {
          await file.locked(async () => {
            this.#tracker.remember((await file.read(decodeKinds)) ?? []);
            const text = JSON.stringify(this.#tracker.recent());
            await file.write(text);
            this.#saved = text;
          });
        }
      } catch (error) {
        console.error("runners page: writing the kinds of job that ran lately failed:", describeFailure(error));
      } finally {
        this.#saving = undefined;
      }
    })();
  }

  /**
   * Helper for the methods that read GitHub's API, which notes that the
   * requests `problems` describe failed just now.
   */
  #fail(problems: readonly string[]): void {
    const at = Date.now();
    for (const what of problems) this.#failures.push({ at, what });
  }

  /** Helper for the methods that tell pages what is wrong, which tells them unless they know. */
  #tellTrouble(): void {
    const trouble = this.#trouble();
    if (JSON.stringify(trouble) !== this.#toldTrouble) this.#broadcast({ type: "trouble", trouble });
  }

  /** Helper for the methods that tell pages of the controller, which tells them unless they know. */
  #tellController(): void {
    const controller = this.#controller.state;
    if (JSON.stringify(controller) !== this.#toldController) this.#broadcast({ type: "controller", controller });
  }

  /** Helper for the methods that tell pages what is held, which returns all of it. */
  #snapshot(): RunnersMessage {
    return {
      type: "snapshot",
      version: this.#version,
      tracker: this.#tracker.snapshot(),
      runners: this.#runners,
      larger: this.#larger,
      trouble: this.#trouble(),
      controller: this.#controller.state,
    };
  }

  /**
   * Helper for the methods that tell pages what is wrong, which returns it,
   * forgetting the failures that are no longer recent.
   */
  #trouble(): Trouble {
    const since = Date.now() - FAILURE_WINDOW_MS;
    this.#failures = this.#failures.filter(({ at }) => at > since);
    return {
      silent: this.#webhooks.stream === undefined,
      failures: this.#failures.length,
      latest: this.#failures.at(-1)?.what ?? null,
    };
  }

  /** Helper for the methods that tell pages what changed, which sends `message` to every page. */
  #broadcast(message: RunnersMessage): void {
    if (message.type === "snapshot" || message.type === "trouble") {
      this.#toldTrouble = JSON.stringify(message.trouble);
    }
    if (message.type === "snapshot" || message.type === "controller") {
      this.#toldController = JSON.stringify(message.controller);
    }
    const data = JSON.stringify(message);
    for (const socket of this.#sockets) this.#send(socket, data);
  }

  /**
   * Helper for the methods that tell pages what changed, which sends `data`
   * to `socket` when it is open, and closes it instead when it has not
   * taken in what it was sent before, a sixteenth of a gigabyte, so that a
   * page that stops reading cannot make the server hold ever more for it.
   */
  #send(socket: RunnersSocket, data: string): void {
    if (socket.readyState !== 1) return;
    if (socket.bufferedAmount > MOST_BUFFERED) {
      this.forget(socket);
      socket.close();
      return;
    }
    socket.send(data);
  }
}

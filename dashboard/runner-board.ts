/**
 * Builds what the runners page shows from the jobs queued and running and the
 * runners GitHub lists: pools of runners, each a set of runners that the same
 * jobs can run on, with the jobs queued for the pool, and its runners in
 * boxes, a box for each machine with runners of its own, each runner a slot,
 * or a box for each kind of runner that comes and goes with the jobs it runs.
 *
 * Everything here runs in the browser, handed to it by name by
 * runners-page.ts, so each declaration uses only the others and its own
 * nested helpers.
 */

import type { ActiveJob, News, RecentKind, TrackerSnapshot } from "./runner-jobs.ts";

/** What the server says down the runners page's socket. */
export type RunnersMessage =
  | {
    readonly type: "snapshot";
    readonly version: string;
    readonly tracker: TrackerSnapshot;
    readonly runners: readonly Runner[];
    readonly larger: readonly LargerRunner[];
    readonly trouble: Trouble;
    /** What the dashboard knows of the controller of `CONTROLLED_POOL`, or `null` when it follows none. */
    readonly controller: ControllerState | null;
  }
  | { readonly type: "news"; readonly news: News }
  /** Says the server is still there, on its tick, so that a page can tell a dead socket. */
  | { readonly type: "ping" }
  | {
    readonly type: "runners";
    readonly runners: readonly Runner[];
    readonly larger: readonly LargerRunner[];
  }
  | { readonly type: "trouble"; readonly trouble: Trouble }
  /** Says a delivery arrived from the relay `latency` milliseconds after GitHub made it. */
  | { readonly type: "delivery"; readonly latency: number }
  | { readonly type: "controller"; readonly controller: ControllerState | null };

/**
 * What the controller that sizes a fleet of autoscaled runners reported of
 * one of its passes, as its status stream gives it. A number the report does
 * not give is `null`.
 */
export interface ControllerReport {
  /** When the pass ended, in milliseconds since the epoch by the controller's clock. */
  readonly at: number | null;
  /** Why the pass failed, or `null` when it succeeded. A pass that failed gives no numbers. */
  readonly failure: string | null;
  /** Whether the controller only observes the fleet, and changes nothing. */
  readonly observing: boolean;
  /** Whether the controller is connected to the GitHub webhook relay, or `null` when it follows none or does not say. */
  readonly relay: boolean | null;
  /** The VMs of the runners online and waiting once the pass was done, by name, or `null` when it does not say. */
  readonly idleVms: readonly string[] | null;
  /** The VMs with no runner online yet once the pass was done, by name, or `null` when it does not say. */
  readonly bootingVms: readonly string[] | null;
  /**
   * The rest of the fleet's VMs once the pass was done, by name, or `null`
   * when it does not say: those whose runners run a job, and those done with
   * one, stopped, or in a state the controller does not know. Each counts
   * against the fleet's ceiling until the controller deletes it.
   */
  readonly otherVms: readonly string[] | null;
  /**
   * When each VM the three lists name entered the list it is in, by name, as
   * far as the passes the dashboard read say; empty in a report as
   * `readReport()` returns it, and when the pass does not say when it ended.
   */
  readonly entered: Readonly<Record<string, Entered>>;
  /**
   * How many VMs the controller has asked for that the cloud provider had not
   * yet made once the pass was done: those its instance group did not list as
   * the pass began, and those the pass added. For a controller that does not
   * say how many its group did not list, this also counts VMs in a state the
   * controller does not know.
   */
  readonly requested: number | null;
  /** How many runners take the fleet's jobs that the controller did not register. */
  readonly rogue: number | null;
  /** How many requests are left of its GitHub App installation's hourly allowance. */
  readonly requestsLeft: number | null;
  /** What the pass noted, when it succeeded. */
  readonly notes: readonly string[];
}

/**
 * When a machine began to do what its slot says it does: for a VM, when it
 * entered the list of the controller's reports that it is in.
 */
export interface Entered {
  /**
   * When the first pass the dashboard read that lists it there ended, or, for
   * a VM finishing, when the dashboard saw its job end, in milliseconds since
   * the epoch.
   */
  readonly at: number;
  /**
   * Whether it may have begun long before `at`: for a VM, because the
   * dashboard did not read the pass before that one, or that pass did not
   * give all three lists or when it ended. Otherwise it began after the pass
   * before ended.
   */
  readonly earlier: boolean;
}

/** What the dashboard knows of the controller of a fleet of autoscaled runners. */
export interface ControllerState {
  /** Whether the dashboard is connected to the controller, and the controller has reported lately. */
  readonly connected: boolean;
  /** Its latest report, of the pass that ended last, or `null` before any. */
  readonly latest: ControllerReport | null;
  /**
   * Its latest report of a pass that succeeded, or `null` when there was none
   * as recently as the controller must report for the dashboard to count as
   * connected.
   */
  readonly pass: ControllerReport | null;
}

/** How long a failed request to GitHub's API counts as recent. */
export const FAILURE_WINDOW_MS = 60 * 60_000;

/** What the runners page says is wrong. */
export interface Trouble {
  /**
   * Whether the relay has been silent for two minutes or more, so that jobs
   * may have started or ended unseen.
   */
  readonly silent: boolean;
  /** How many requests to GitHub's API failed in the last `FAILURE_WINDOW_MS`. */
  readonly failures: number;
  /** What the latest of those failures was, or `null` when there were none. */
  readonly latest: string | null;
}

/** What a runners page says up its socket: whether a reader can see it. */
export interface PageMessage {
  readonly type: "visible";
  readonly visible: boolean;
}

/** A self-hosted runner, as GitHub's API lists it. */
export interface Runner {
  /** The organization, or the user, whose runner it is. */
  readonly owner: string;
  readonly name: string;
  readonly labels: readonly string[];
  readonly online: boolean;
  /**
   * Whether it is out of service: whether GitHub lists it with no labels of
   * its own, beyond those `isSystemLabel()` picks out, when it had some.
   * `labels` then holds the labels of its own it last had as well.
   */
  readonly outOfService: boolean;
}

/**
 * One of an organization's larger runners: a kind of runner that GitHub
 * starts for each job, up to `maximum` at once, as GitHub's API lists them.
 */
export interface LargerRunner {
  readonly owner: string;
  readonly name: string;
  readonly maximum: number | null;
  readonly cores: number | null;
  readonly memory: number | null;
}

/** A job on the board. */
export interface Token {
  readonly id: number;
  /** The job's name. */
  readonly job: string;
  readonly repository: string;
  readonly workflow: string;
  readonly branch: string;
  readonly pullRequest: number | null;
  /** The first digits of the commit its run runs. */
  readonly commit: string;
  /** The run's ID, which GitHub gives no other run. */
  readonly runId: string;
  readonly running: boolean;
  /** When it was queued, or started, in milliseconds. */
  readonly since: number | null;
  readonly labels: readonly string[];
  readonly runner: string | null;
  readonly url: string;
  /** The run's page on GitHub. */
  readonly runUrl: string;
}

/** A runner of a machine, or a place a machine keeps in a box of places. */
export interface Slot {
  /** What tells it apart from every other slot. */
  readonly id: string;
  readonly name: string;
  /**
   * The machine it shows: its runner's name, or for a place, the name of the
   * machine it holds, or `#` and the ID of the job it holds when the board
   * cannot name the job's machine; `null` for a place that holds none.
   */
  readonly machine: string | null;
  /** The runner's name without its machine's. */
  readonly label: string;
  readonly online: boolean;
  /** Whether its runner is out of service, as `Runner.outOfService` says. */
  readonly outOfService: boolean;
  job: Token | null;
  /** Whether it is a place in a box of places rather than a runner. */
  readonly place: boolean;
  /**
   * For a place no job holds, what is there: an idle runner, a VM that has
   * no runner online yet, a VM the controller counts as neither, which is
   * finishing if the board showed it running a job and is unknown otherwise,
   * or a VM requested that the cloud provider has yet to make; `null` for
   * nothing, and for any other slot.
   */
  readonly occupant: "runner" | "vm" | "finishing" | "unknown" | "requested" | null;
  /**
   * When the machine a place holds began to do what `occupant` says, for an
   * idle runner or a VM booting, finishing or unknown, when the board knows;
   * `null` otherwise.
   */
  readonly since: Entered | null;
}

/** A machine's runners, or the runners of one kind that come and go. */
export interface Box {
  readonly id: string;
  /** Empty for the only box of a pool, which the pool's title names. */
  readonly title: string;
  /** A slot for each runner of a machine, or places; `null` before places. */
  slots: Slot[] | null;
  /**
   * The jobs running on runners that come and go, before they are given
   * places, or, beside a machine's slots, those that say they run on a
   * runner whose slot another holds.
   */
  jobs: Token[];
  /** The runners that come and go that are online and idle, by name. */
  idle: readonly string[];
  /** The VMs for runners that come and go that have no runner online yet, by name, as their controller says. */
  booting: readonly string[];
  /**
   * The VMs for runners that come and go that run no job the board shows and
   * are neither idle nor booting, by name, as their controller says. Each
   * counts against the pool's ceiling until the controller deletes it.
   */
  other: readonly string[];
  /**
   * How many VMs for runners that come and go the cloud provider has yet to
   * make, as their controller says, or `null` when nothing says.
   */
  requested: number | null;
}

/**
 * How many jobs the boxes of a pool that are for runners with a label that
 * starts with `prefix` can run at once between them.
 */
export interface SharedCapacity {
  readonly prefix: string;
  readonly capacity: number;
}

/** What kind of runners a pool has, in the order the board lists them. */
export type PoolKind = 0 | 1 | 2 | 3;

/** A set of runners that the same jobs can run on. */
export interface Pool {
  readonly id: string;
  /** 0 for machines, 1 for runners that come and go, 2 for a larger runner, 3 for GitHub's. */
  readonly kind: PoolKind;
  readonly title: string;
  readonly detail: string;
  /** How many jobs the pool's runners can run at once, when known. */
  readonly capacity: number | null;
  /** How many of those some of the pool's boxes can run between them. */
  readonly shared: readonly SharedCapacity[];
  /** What the controller that sizes the pool's runners last reported of a pass, while the dashboard is connected to it. */
  readonly fleet: ControllerReport | null;
  boxes: Box[];
  /** The jobs queued for the pool, the oldest first. */
  queue: Token[];
}

/** A run with jobs on the board, what it is, its page, and how many of its jobs show. */
export interface BoardRun {
  readonly id: string;
  /** What `runTitle()` returns for its jobs. */
  readonly title: string;
  /** The run's page on GitHub. */
  readonly url: string;
  readonly jobs: number;
}

/** Everything the runners page shows. */
export interface Board {
  pools: Pool[];
  /** The runs of the jobs on the board, those with the most first. */
  readonly runs: readonly BoardRun[];
  /**
   * When the dashboard saw the job end that each of the other VMs of a box of
   * runners that come and go last ran, by name, for those it saw end.
   */
  readonly freed: Readonly<Record<string, number>>;
}

/**
 * What the page remembers while it shows, so that nothing on it moves that
 * need not: every pool and box it has shown, in the order it first showed
 * them, which place each machine has, which places hold VMs not yet made,
 * and how many places each box has had at most; and which machines it showed
 * running a job.
 */
export interface Steadiness {
  pools: Pool[];
  /**
   * Each machine's place, by the key of its box and the machine's name, or,
   * for a job running on a machine not known, the job's ID.
   */
  places: Map<string, number>;
  /** The places holding VMs not yet made, by the key of their box. */
  requested: Map<string, readonly number[]>;
  /**
   * When the controller's pass in which a machine went missing ended, by the
   * key of its box and its name, for each machine missing that keeps its
   * place.
   */
  missing: Map<string, number>;
  /**
   * When the controller's latest pass a box was shown with ended, by the key
   * of the box, for each box shown with one.
   */
  passes: Map<string, number>;
  counts: Map<string, number>;
  /**
   * The machines shown running a job, by the key of their box and their name:
   * those running one now, and those that ran one while their controller
   * names them among its other VMs or, for a box shown with a report and now
   * without one, while they keep their places.
   */
  ran: Set<string>;
}

/**
 * Returns -1, 0 or 1 as `a` sorts before, with, or after `b`, comparing
 * their elements in turn.
 */
export function compareTuples(
  a: readonly (number | string)[],
  b: readonly (number | string)[],
): number {
  for (let i = 0; i < Math.min(a.length, b.length); i++) {
    if (a[i] < b[i]) return -1;
    if (a[i] > b[i]) return 1;
  }
  return a.length - b.length;
}

/**
 * Returns `text` with each full commit hash in it, forty or sixty-four
 * hexadecimal digits standing alone, cut to seven digits, as git shortens
 * them.
 */
export function abbreviateHashes(text: string): string {
  return text.replace(/\b([0-9a-f]{7})(?:[0-9a-f]{57}|[0-9a-f]{33})\b/g, "$1");
}

/**
 * Returns what a run is, as a line of the legend and a tooltip name it: its
 * repository and workflow, its pull request, or else its branch, and its
 * commit, as `labs PR #12 · CI @ 1a2b3c4` or `labs · CI on main @ 1a2b3c4`.
 */
export function runTitle(token: Token): string {
  const title = token.pullRequest === null
    ? `${token.repository} · ${token.workflow} on ${abbreviateHashes(token.branch)}`
    : `${token.repository} PR #${token.pullRequest} · ${token.workflow}`;
  return token.commit === "" ? title : `${title} @ ${token.commit}`;
}

/** Returns every token on `board`: queued, in slots, and beside them. */
export function boardTokens(board: Board): Token[] {
  const tokens: Token[] = [];
  for (const pool of board.pools) {
    for (const token of pool.queue) tokens.push(token);
    for (const box of pool.boxes) {
      for (const slot of box.slots ?? []) if (slot.job) tokens.push(slot.job);
      for (const token of box.jobs) tokens.push(token);
    }
  }
  return tokens;
}

/** Returns how many jobs run in `box`. */
export function boxRunning(box: Box): number {
  let running = box.jobs.length;
  for (const slot of box.slots ?? []) if (slot.job) running++;
  return running;
}

/** Returns how many of the runners in `box` that are in service are offline. */
export function boxOffline(box: Box): number {
  return (box.slots ?? []).filter((slot) => !slot.online && !slot.outOfService).length;
}

/** Returns how many of the runners in `box` are out of service. */
export function boxOutOfService(box: Box): number {
  return (box.slots ?? []).filter((slot) => slot.outOfService).length;
}

/**
 * Returns whether `label` is one GitHub gives a self-hosted runner to say
 * what system it runs, rather than one that says which jobs it takes.
 */
export function isSystemLabel(label: string): boolean {
  return ["self-hosted", "linux", "macos", "windows", "x64", "arm64", "arm"].includes(label.toLowerCase());
}

/**
 * Returns what a pool of machines is called: its machine's name, or what the
 * names of its machines start with, without the numbers that tell them
 * apart, or, failing that, all their names.
 */
export function poolTitle(machines: readonly string[]): string {
  if (machines.length <= 1) return machines[0] ?? "";
  let prefix = machines[0];
  for (const machine of machines.slice(1)) {
    let same = 0;
    while (same < prefix.length && prefix[same] === machine[same]) same++;
    prefix = prefix.slice(0, same);
  }
  const trimmed = prefix.replace(/[-_ 0-9]+$/, "");
  return trimmed === "" ? machines.join(", ") : trimmed;
}

/** What a job, or a kind of job, asks for, and the runner it runs on, if any. */
type Asking = Pick<ActiveJob, "owner" | "labels" | "runnerGroup"> & { readonly runner?: string | null };

/**
 * Builds the board for `jobs`, queued and running, on `listed`, the
 * self-hosted runners GitHub lists, and on those the jobs say they run on,
 * which it may not have listed, and on `larger`, the larger runners.
 * `maximums` says how many jobs a pool's runners can run at once, by the
 * pool's title, for a pool of runners that are neither machines' nor larger
 * runners whose number `larger` gives; and how many GitHub's own runners with
 * a label that starts a given way can run between them, by that start
 * followed by `*`.
 *
 * A runner whose name is one of its labels, or one of its labels, a dash and
 * a word, as `ci-mac-01-3` is, and that has another label to say what it is
 * for, is on the machine that label names, and has a slot in its box. A
 * runner out of service is where the labels it had put it. Machines that
 * share a label other than their names are one pool, with every machine that
 * shares one with them. Other runners not in GitHub's own group are pooled by
 * their labels, with a box that grows with the jobs on them. Each larger
 * runner is a pool of its own. GitHub's own runners are one pool, with a box
 * for each set of labels jobs ask for. A queued job waits in the pool of the
 * first runner online and in service that has every label it asks for, or,
 * with none such, of the first that has; failing that, in the pool of the
 * larger runner it names, or of runners with the labels it asks for, made for
 * it if it asks for a self-hosted runner; and failing that, for one of
 * GitHub's. Every larger runner, and every pool of runners that come and go
 * that `maximums` names, is on the board whether it runs a job or not. GitHub lists no runners of its own, so
 * each kind of job in `recent` that would wait for them keeps their box for
 * its labels on the board, empty if no job is there, unless its last job was
 * in a runner group other than GitHub's own, as when the larger runner it ran
 * on is no longer listed. `fleets` says, by a pool's title, what the
 * controller that sizes a pool of runners that come and go last reported of a
 * pass, and `freed` when the dashboard saw the last job it saw running on a
 * runner end, by the runner's name.
 */
export function buildBoard(
  jobs: Iterable<ActiveJob>,
  listed: readonly Runner[],
  larger: readonly LargerRunner[],
  maximums: Readonly<Record<string, number>>,
  pullRequest: (runId: number) => number | undefined,
  recent: readonly RecentKind[] = [],
  fleets: Readonly<Record<string, ControllerReport>> = {},
  freed: (runner: string) => number | undefined = () => undefined,
): Board {
  const HOSTED_GROUP = "GitHub Actions";
  const HOSTED = "github-hosted";
  const HOSTED_TITLE = "GitHub-hosted";
  const lower = (text: string) => text.toLowerCase();
  // The labels that say which jobs a runner takes, rather than what system
  // it runs, each once however it is written, in order.
  const distinctive = (labels: readonly string[]): string[] => {
    const seen = new Set<string>();
    return labels.filter((label) => {
      if (isSystemLabel(label) || seen.has(lower(label))) return false;
      seen.add(lower(label));
      return true;
    }).sort((a, b) => compareTuples([lower(a)], [lower(b)]));
  };
  const key = (labels: readonly string[]) => distinctive(labels).map(lower).join(", ");
  const system = (labels: readonly string[]): string => {
    const seen = new Set<string>();
    return labels.filter((label) => {
      if (!isSystemLabel(label) || seen.has(lower(label))) return false;
      seen.add(lower(label));
      return true;
    }).join(" ");
  };
  const joined = (parts: readonly string[]) => parts.filter((part) => part !== "").join(" · ");
  const selfHosted = (labels: readonly string[]) => labels.some((label) => lower(label) === "self-hosted");
  // The labels a running job asked for, or, for one that asked for a runner
  // group instead, as `runs-on: group:` does, that group.
  const asked = (job: Asking): readonly string[] =>
    job.labels.length ? job.labels : job.runnerGroup ? [`runner group ${job.runnerGroup}`] : [];
  // Whether a running job runs on one of GitHub's own runners, as its
  // runner's group or name says, or, for a job that does not yet say where it
  // runs, as its labels do.
  const isHosted = (job: ActiveJob) =>
    job.runnerGroup === HOSTED_GROUP ||
    ((job.runner?.startsWith(`${HOSTED_GROUP} `) ?? false) && !selfHosted(job.labels)) ||
    (job.runnerGroup === null && job.runner === null && !selfHosted(job.labels));
  const token = (job: ActiveJob): Token => ({
    id: job.id,
    job: abbreviateHashes(job.name),
    repository: job.repository,
    workflow: abbreviateHashes(job.workflow),
    branch: job.branch,
    pullRequest: pullRequest(job.runId) ?? null,
    commit: job.sha.slice(0, 7),
    runId: String(job.runId),
    running: job.running,
    since: job.since,
    labels: job.labels,
    runner: job.runner,
    url: job.url,
    runUrl: `https://github.com/${job.owner}/${job.repository}/actions/runs/${job.runId}`,
  });

  const named = <T>(values: Readonly<Record<string, T>>, title: string): T | null =>
    Object.entries(values).find(([name]) => lower(name) === lower(title))?.[1] ?? null;
  const maximumOf = (title: string): number | null => named(maximums, title);

  const active = [...jobs].sort((a, b) => a.id - b.id);
  const runners = [...listed];
  const known = new Set(listed.map((runner) => `${runner.owner}/${runner.name}`));
  // The larger runner a job runs on, or, queued, asks for: the one its runner
  // is named after, or that it names, the longest such.
  const largerRunner = (job: Asking): LargerRunner | undefined => {
    if (selfHosted(job.labels)) return undefined;
    const runner = lower(job.runner ?? "");
    const labels = new Set(job.labels.map(lower));
    let found: LargerRunner | undefined;
    for (const candidate of larger) {
      const name = lower(candidate.name);
      if (
        candidate.owner === job.owner &&
        (labels.has(name) || runner === name || runner.startsWith(`${name}-`)) &&
        (found === undefined || candidate.name.length > found.name.length)
      ) {
        found = candidate;
      }
    }
    return found;
  };
  const pools = new Map<string, Pool>();
  const largerPool = (runner: LargerRunner): string => {
    const id = `larger ${runner.owner}/${lower(runner.name)}`;
    if (!pools.has(id)) {
      const size = [
        runner.cores === null ? "" : `${runner.cores} cores`,
        runner.memory === null ? "" : `${runner.memory} GB`,
      ].filter((part) => part !== "").join(", ");
      pools.set(id, {
        id,
        kind: 2,
        title: runner.name,
        detail: joined(["GitHub-hosted", size]),
        capacity: runner.maximum ?? maximumOf(runner.name),
        shared: [],
        fleet: null,
        boxes: [{ id: lower(runner.name), title: "", slots: null, jobs: [], idle: [], booting: [], other: [], requested: 0 }],
        queue: [],
      });
    }
    return id;
  };
  for (const job of active) {
    if (!job.running || isHosted(job) || largerRunner(job) || job.runner === null) continue;
    const id = `${job.owner}/${job.runner}`;
    if (known.has(id)) continue;
    known.add(id);
    runners.push({ owner: job.owner, name: job.runner, labels: asked(job), online: true, outOfService: false });
  }

  // Where each runner is: its pool, its box, and whether it has a slot.
  const places = new Map<string, { pool: string; box: string; slot: boolean; runner: Runner }>();
  const machines = new Map<string, { name: string; runners: Runner[] }>();
  const comeAndGo = new Map<string, Runner[]>();
  for (const runner of runners) {
    const labels = distinctive(runner.labels);
    const name = lower(runner.name);
    // A machine's label says where a runner is, so another must say what it
    // is for.
    let machine: string | undefined;
    if (labels.length >= 2) {
      for (const label of labels) {
        const l = lower(label);
        const matches = name === l ||
          (name.startsWith(`${l}-`) && !name.slice(l.length + 1).includes("-"));
        if (matches && (machine === undefined || label.length > machine.length)) {
          machine = label;
        }
      }
    }
    if (machine !== undefined) {
      const entry = machines.get(lower(machine)) ?? { name: machine, runners: [] };
      entry.runners.push(runner);
      machines.set(lower(machine), entry);
    } else {
      const k = key(runner.labels);
      comeAndGo.set(k, [...(comeAndGo.get(k) ?? []), runner]);
    }
  }
  // Machines that share a label other than their names take the same jobs, so
  // they are one pool, with every machine that shares a label with any of
  // them.
  const machinePools: {
    roles: Set<string>;
    members: { name: string; runners: Runner[] }[];
  }[] = [];
  for (const [machine, members] of [...machines].sort((a, b) => compareTuples([a[0]], [b[0]]))) {
    const roles = new Set(
      distinctive(members.runners.flatMap((runner) => runner.labels)).map(lower),
    );
    roles.delete(machine);
    const pool = { roles, members: [members] };
    for (let index = machinePools.length - 1; index >= 0; index--) {
      const other = machinePools[index];
      if (![...other.roles].some((role) => roles.has(role))) continue;
      for (const role of other.roles) pool.roles.add(role);
      for (const member of other.members) pool.members.push(member);
      machinePools.splice(index, 1);
    }
    machinePools.push(pool);
  }
  for (const { members: unsorted } of machinePools) {
    const members = [...unsorted].sort((a, b) => compareTuples([a.name], [b.name]));
    const names = new Set(members.map((member) => lower(member.name)));
    const labels = members.flatMap((member) => member.runners.flatMap((runner) => runner.labels));
    const roles = distinctive(labels).filter((label) => !names.has(lower(label))).join(", ");
    const id = `machines ${members.map((member) => member.name).join(", ")}`;
    pools.set(id, {
      id,
      kind: 0,
      title: poolTitle(members.map((member) => member.name)),
      detail: joined([system(labels), roles]),
      capacity: null,
      shared: [],
      fleet: null,
      boxes: members.map(({ name: machine, runners }) => {
        const slots = runners.map((runner): Slot => {
          places.set(`${runner.owner}/${runner.name}`, { pool: id, box: machine, slot: true, runner });
          const label = runner.name.slice(machine.length + 1);
          return {
            id: `${runner.owner}/${runner.name}`,
            name: runner.name,
            machine: runner.name,
            label: label === "" ? runner.name : label,
            online: runner.online,
            outOfService: runner.outOfService,
            job: null,
            place: false,
            occupant: null,
            since: null,
          };
        });
        const order = (slot: Slot) => {
          const number = /^\d+$/.test(slot.label) ? Number(slot.label) : Infinity;
          return [number, slot.label, slot.id];
        };
        slots.sort((a, b) => compareTuples(order(a), order(b)));
        return { id: machine, title: machine, slots, jobs: [], idle: [], booting: [], other: [], requested: 0 };
      }),
      queue: [],
    });
  }
  // The pool of runners with `labels`, made if there is none yet.
  const comeAndGoPool = (labels: readonly string[]): string => {
    const k = key(labels);
    const id = `labelled ${k}`;
    if (!pools.has(id)) {
      const title = distinctive(labels).join(", ") || "unlabelled";
      pools.set(id, {
        id,
        kind: 1,
        title,
        detail: system(labels),
        capacity: maximumOf(title),
        shared: [],
        fleet: named(fleets, title),
        boxes: [{ id: k, title: "", slots: null, jobs: [], idle: [], booting: [], other: [], requested: 0 }],
        queue: [],
      });
    }
    return id;
  };
  for (const group of comeAndGo.values()) {
    const id = comeAndGoPool(group.flatMap((runner) => runner.labels));
    for (const runner of group) {
      places.set(`${runner.owner}/${runner.name}`, {
        pool: id,
        box: pools.get(id)!.boxes[0].id,
        slot: false,
        runner,
      });
    }
  }
  // Every larger runner GitHub lists is on the board, whether it runs a job or
  // not, and so is every pool of runners that come and go that `maximums`
  // names, by the labels its title lists, apart from a pool of machines or a
  // larger runner that it names.
  for (const runner of larger) largerPool(runner);
  for (const name of Object.keys(maximums)) {
    const named = lower(name);
    const titled = [...pools.values()].some((pool) => pool.kind !== 1 && lower(pool.title) === named);
    if (!named.endsWith("*") && named !== lower(HOSTED_TITLE) && !titled) comeAndGoPool(name.split(", "));
  }
  // The box of GitHub's runners with a job's labels, made if there is none.
  const hostedBox = (job: Asking): string => {
    // The same labels asked for in any order and case are one box.
    const seen = new Set<string>();
    const labels = job.labels.filter((label) => !seen.has(lower(label)) && seen.add(lower(label)))
      .sort((a, b) => compareTuples([lower(a)], [lower(b)]));
    const title = labels.length ? labels.join(", ") : "any runner";
    if (!pools.has(HOSTED)) {
      const title = HOSTED_TITLE;
      pools.set(HOSTED, {
        id: HOSTED,
        kind: 3,
        title,
        detail: "a fresh runner for each job",
        capacity: maximumOf(title),
        shared: Object.entries(maximums).filter(([name]) => name.endsWith("*"))
          .map(([name, capacity]) => ({ prefix: lower(name.slice(0, -1)), capacity })),
        fleet: null,
        boxes: [],
        queue: [],
      });
    }
    const pool = pools.get(HOSTED)!;
    if (!pool.boxes.some((box) => box.id === lower(title))) {
      pool.boxes.push({ id: lower(title), title, slots: null, jobs: [], idle: [], booting: [], other: [], requested: 0 });
    }
    return lower(title);
  };
  const add = (job: Token, pool: string, box: string) => {
    pools.get(pool)?.boxes.find((candidate) => candidate.id === box)?.jobs.push(job);
  };

  // The jobs running, each where it runs: in its runner's slot, or, should
  // two jobs say they run on one runner, as deliveries out of order can,
  // beside the slots.
  for (const job of active) {
    if (!job.running) continue;
    const place = job.runner === null ? undefined : places.get(`${job.owner}/${job.runner}`);
    if (isHosted(job)) {
      add(token(job), HOSTED, hostedBox(job));
    } else if (place !== undefined) {
      const slot = place.slot
        ? pools.get(place.pool)?.boxes.find((box) => box.id === place.box)?.slots?.find(
          (slot) => slot.id === `${job.owner}/${job.runner}` && slot.job === null,
        )
        : undefined;
      if (slot) slot.job = token(job);
      else add(token(job), place.pool, place.box);
    } else {
      const runner = largerRunner(job);
      if (runner) {
        const pool = largerPool(runner);
        add(token(job), pool, pools.get(pool)!.boxes[0].id);
      } else {
        add(token(job), comeAndGoPool(asked(job)), key(asked(job)));
      }
    }
  }
  for (const pool of pools.values()) {
    if (pool.kind !== 1) continue;
    const box = pool.boxes[0];
    // A machine running a job is busy, whatever a report or list of the
    // machines read earlier says of it.
    const busy = new Set(box.jobs.map((job) => job.runner));
    const { idleVms = null, bootingVms = null, otherVms = null, requested = null } = pool.fleet ?? {};
    box.idle = idleVms === null
      ? (comeAndGo.get(box.id) ?? []).filter((runner) => runner.online && !runner.outOfService)
        .map((runner) => runner.name)
      : idleVms;
    box.idle = box.idle.filter((name) => !busy.has(name));
    box.booting = (bootingVms ?? []).filter((name) => !busy.has(name) && !box.idle.includes(name));
    box.other = (otherVms ?? []).filter((name) => !busy.has(name) && !box.idle.includes(name) && !box.booting.includes(name));
    box.requested = idleVms === null ? null : requested;
  }

  // The jobs queued, each in the queue of the pool that will take it. Online
  // runners in service come first, as the others take nothing.
  const poolOrder = (pool: Pool) => [pool.kind, pool.title, pool.id];
  const order = [...pools.values()].sort((a, b) => compareTuples(poolOrder(a), poolOrder(b)))
    .map((pool) => pool.id);
  const candidates = [...places].map(([id, place]) => ({
    pool: place.pool,
    order: [place.runner.online && !place.runner.outOfService ? 0 : 1, order.indexOf(place.pool), id],
    labels: new Set(place.runner.labels.map(lower)),
  })).sort((a, b) => compareTuples(a.order, b.order));
  // The listed runner that would take a job asking for what `job` asks for.
  const runnerFor = (job: Asking) => {
    const wanted = asked(job).map(lower);
    return wanted.length
      ? candidates.find((candidate) => wanted.every((label) => candidate.labels.has(label)))
      : undefined;
  };
  // Whether a job asking for what `job` asks for that no runner takes waits
  // in a pool of runners with those labels, made for it.
  const madeFor = (job: Asking) => {
    const labels = asked(job);
    return selfHosted(labels) || job.labels.length < labels.length ||
      (key(labels) !== "" && pools.has(`labelled ${key(labels)}`));
  };
  for (const job of active) {
    if (job.running) continue;
    const runner = runnerFor(job);
    const named = largerRunner(job);
    let pool: string;
    if (runner) {
      pool = runner.pool;
    } else if (named) {
      pool = largerPool(named);
    } else if (madeFor(job)) {
      pool = comeAndGoPool(asked(job));
    } else {
      hostedBox(job);
      pool = HOSTED;
    }
    pools.get(pool)!.queue.push(token(job));
  }
  // A kind of job that ran lately on GitHub's own runners keeps their box for
  // its labels, unless its last job was in another runner group, as when the
  // larger runner it ran on is no longer listed.
  for (const kind of recent) {
    if (
      (kind.runnerGroup === null || kind.runnerGroup === HOSTED_GROUP) &&
      !runnerFor(kind) && !largerRunner(kind) && !madeFor(kind)
    ) {
      hostedBox(kind);
    }
  }

  // Everything in the order the board shows it: pools by kind and name,
  // GitHub's boxes by name, and jobs the oldest first.
  const older = (a: Token, b: Token) =>
    compareTuples([a.since ?? Infinity, a.id], [b.since ?? Infinity, b.id]);
  const sorted = [...pools.values()].sort((a, b) => compareTuples(poolOrder(a), poolOrder(b)));
  for (const pool of sorted) {
    pool.queue.sort(older);
    if (pool.kind === 3) pool.boxes.sort((a, b) => compareTuples([a.title], [b.title]));
    for (const box of pool.boxes) box.jobs.sort(older);
  }
  const freedVms = [...pools.values()].flatMap((pool) => pool.kind === 1 ? pool.boxes[0].other : [])
    .flatMap((name) => {
      const at = freed(name);
      return at === undefined ? [] : [[name, at] as const];
    });
  const board: Board = { pools: sorted, runs: [], freed: Object.fromEntries(freedVms) };
  const counts = new Map<string, { id: string; title: string; url: string; jobs: number }>();
  for (const token of boardTokens(board)) {
    const run = counts.get(token.runId);
    if (run) run.jobs++;
    else counts.set(token.runId, { id: token.runId, title: runTitle(token), url: token.runUrl, jobs: 1 });
  }
  const runs = [...counts.values()]
    .sort((a, b) => compareTuples([-a.jobs, a.id], [-b.jobs, b.id]));
  return { ...board, runs };
}

/**
 * How long, by the times the controller's passes end, a machine missing from
 * the board keeps its place, while the place stays empty: long enough for the
 * news of its job to arrive, and short enough that a machine that has gone
 * does not keep new ones from the front of its box for long.
 */
export const MISSING_PLACE_MS = 60_000;

/** The most places the board's boxes are given, between them, for jobs they may yet run. */
export const MOST_PLACES = 512;

/** Returns a new, empty memory of what the board has shown. */
export function newSteadiness(): Steadiness {
  return {
    pools: [],
    places: new Map(),
    requested: new Map(),
    missing: new Map(),
    passes: new Map(),
    counts: new Map(),
    ran: new Set(),
  };
}

/** Returns a copy of `memory`, which `steadyBoard()` can change without changing `memory`. */
export function copySteadiness(memory: Steadiness): Steadiness {
  return {
    pools: [...memory.pools],
    places: new Map(memory.places),
    requested: new Map(memory.requested),
    missing: new Map(memory.missing),
    passes: new Map(memory.passes),
    counts: new Map(memory.counts),
    ran: new Set(memory.ran),
  };
}

/**
 * Returns `board` as it was last shown, as far as it can be: its pools and
 * boxes in the order they were first shown, those that are new after them; and
 * each box that is not a machine's given numbered places, a place for each
 * machine it shows: one running a job, an idle runner, a VM booting, or another
 * VM the controller holds, which is finishing if it was shown running a job,
 * and unknown otherwise. A machine keeps the place it had. One missing from
 * `board` keeps its place while the place stays empty, for `MISSING_PLACE_MS`
 * of the controller's passes, which do not come while the dashboard is not
 * connected to it. When the controller names its other VMs, a machine missing
 * is gone, and keeps no place. A machine new to the box takes the first place
 * that a VM requested but not yet made held, if the controller names it as idle
 * or booting, or else the first empty place no missing machine keeps, or else
 * the first empty place, or else a new one at the end. The places of VMs
 * requested never move: there are more of them only in empty places, and
 * otherwise fewer only by the last of them emptying; while nothing says how
 * many there are, they are kept, empty. A box has as many places as it has
 * needed. The only box of a larger runner's pool, or of a pool of runners that
 * come and go, has at least as many as its pool's capacity, if so many are left
 * of `MOST_PLACES` by the pools before it. A machine that goes leaves its place
 * empty. A place says since when its machine has done what it does: for an
 * idle runner or a VM booting or unknown, as the controller's report says, and
 * for a VM finishing, as `board.freed` says. Updates `memory`, forgetting the
 * pools and boxes that `board` lacks, and their places.
 */
export function steadyBoard(board: Board, memory: Steadiness): Board {
  const emptyBox = (box: Box): Box => ({
    ...box,
    jobs: [],
    slots: box.slots?.map((slot) => ({ ...slot, job: null })) ?? null,
  });
  const emptyPool = (pool: Pool): Pool => ({ ...pool, queue: [], boxes: pool.boxes.map(emptyBox) });
  const current = (id: string) => board.pools.find((pool) => pool.id === id);
  const shows = (pool: string, box: string) => current(pool)?.boxes.some((candidate) => candidate.id === box) ?? false;
  for (const key of [...memory.counts.keys()]) {
    const [pool, box] = key.split("\n");
    if (!shows(pool, box)) memory.counts.delete(key);
  }
  const remembered = memory.pools.filter((pool) => current(pool.id))
    .map((pool) => ({ ...pool, boxes: pool.boxes.filter((box) => shows(pool.id, box.id)) }));
  for (const pool of board.pools) {
    const index = remembered.findIndex((candidate) => candidate.id === pool.id);
    if (index < 0) {
      remembered.push(emptyPool(pool));
      continue;
    }
    const boxes = [...remembered[index].boxes];
    for (const box of pool.boxes) {
      if (!boxes.some((candidate) => candidate.id === box.id)) boxes.push(emptyBox(box));
    }
    remembered[index] = { ...emptyPool(pool), boxes };
  }
  memory.pools = remembered;
  const pools = remembered.flatMap((past) => {
    const pool = current(past.id);
    return pool ? [{ ...pool, boxes: past.boxes.flatMap((box) => pool.boxes.filter(({ id }) => id === box.id)) }] : [];
  });
  const places = new Map<string, number>();
  const requestedPlaces = new Map<string, readonly number[]>();
  const missing = new Map<string, number>();
  const passes = new Map<string, number>();
  const ran = new Set<string>();
  let reserve = MOST_PLACES;
  const steadied = pools.map((pool) => ({
    ...pool,
    boxes: pool.boxes.map((box): Box => {
      if (box.slots !== null) return box;
      const boxKey = `${pool.id}\n${box.id}`;
      const reserved = pool.kind !== 3 && pool.capacity !== null && pool.capacity <= reserve ? pool.capacity : 0;
      reserve -= reserved;
      const needed = memory.counts.get(boxKey) ?? 0;
      const count = Math.max(reserved, needed);
      // The machines the box shows: each running job's, then the idle
      // runners, then the VMs booting, then the other VMs, each by name, or,
      // for a job running on a machine not known, by the job's ID.
      const machines: { key: string; job: Token | null; occupant: Slot["occupant"]; since: Entered | null }[] = [];
      const keys = new Set<string>();
      const add = (key: string, job: Token | null, occupant: Slot["occupant"], since: Entered | null = null) => {
        if (keys.has(key)) return false;
        keys.add(key);
        machines.push({ key, job, occupant, since });
        return true;
      };
      const entered = (name: string) => pool.fleet?.entered[name] ?? null;
      for (const job of box.jobs) {
        if (job.runner === null || !add(job.runner, job, null)) add(`#${job.id}`, job, null);
      }
      for (const name of box.idle) add(name, null, "runner", entered(name));
      for (const name of box.booting) add(name, null, "vm", entered(name));
      // What the board saw run a job is kept while the controller names the
      // machine among its other VMs, or, while a box that was shown with a
      // report is shown without one, while the machine keeps its place.
      const others = new Set(pool.fleet?.otherVms ?? []);
      const reported = pool.fleet !== null || !memory.passes.has(boxKey);
      for (const key of memory.ran) {
        if (!key.startsWith(`${boxKey}\n`)) continue;
        if (reported ? others.has(key.slice(boxKey.length + 1)) : memory.places.has(key)) ran.add(key);
      }
      for (const job of box.jobs) if (job.runner !== null) ran.add(`${boxKey}\n${job.runner}`);
      // Each job running on a machine the board cannot name runs on one of
      // the other VMs, and holds a place of its own for it. Each VM runs one
      // job, so that is one the board has not shown running a job, if there is
      // one.
      const seen = (name: string) => ran.has(`${boxKey}\n${name}`);
      const unnamed = box.jobs.filter((job) => job.runner === null).length;
      for (const name of [...box.other.filter((name) => !seen(name)), ...box.other.filter(seen)].slice(unnamed)) {
        const freed = board.freed[name];
        if (!seen(name)) add(name, null, "unknown", entered(name));
        else add(name, null, "finishing", freed === undefined ? null : { at: freed, earlier: false });
      }
      if (count === 0 && machines.length === 0 && !box.requested) return box;
      // What each place holds: a machine, a VM requested, or nothing. A machine
      // keeps the place it had. One missing from this board keeps its place
      // while the place stays empty, for `MISSING_PLACE_MS` of the controller's
      // passes; while the dashboard is not connected to the controller, the box
      // is still in its last pass. A controller that does not name its other
      // VMs can count a machine busy before the board has its job, and leave it
      // out of its report. A machine missing from this board while its
      // controller names its other VMs is gone, and keeps no place. A machine
      // new to the box that the controller names takes the first place a VM
      // requested held; any machine new to the box otherwise takes the first
      // empty place no missing machine keeps, or else the first empty place.
      // The places of VMs requested never move: there are more of them only in
      // empty places, and otherwise fewer only by the last of them emptying.
      // While nothing says how many there are, they are kept, empty.
      const taken: ((typeof machines)[number] | "requested" | null)[] = new Array(count).fill(null);
      for (const place of memory.requested.get(boxKey) ?? []) if (place < count) taken[place] = "requested";
      const pass = pool.fleet?.at ?? memory.passes.get(boxKey) ?? null;

      if (pass !== null) passes.set(boxKey, pass);
      const keepsMissing = pass !== null && (pool.fleet?.otherVms ?? null) === null;
      // The empty places kept for missing machines, each with the machine's
      // key and the pass in which it went missing.
      const kept = new Map<number, { key: string; pass: number }>();
      for (const [key, place] of memory.places) {
        const machine = key.startsWith(`${boxKey}\n`) ? key.slice(boxKey.length + 1) : null;
        if (machine === null || keys.has(machine) || place >= count || !keepsMissing) continue;
        const since = memory.missing.get(key) ?? pass;
        if (pass - since < MISSING_PLACE_MS) kept.set(place, { key, pass: since });
      }
      const firstFree = (held: "requested" | null) => {
        if (held !== null) return taken.indexOf(held);
        const place = taken.findIndex((other, index) => other === null && !kept.has(index));
        if (place >= 0) return place;
        const any = taken.indexOf(null);
        if (any >= 0) {
          kept.delete(any);
          return any;
        }
        taken.push(null);
        return taken.length - 1;
      };
      // Only a VM the controller names as idle or booting can be one it had
      // requested; any other machine was there when its pass began.
      const named = new Set((pool.fleet?.idleVms ?? null) === null ? [] : [...box.idle, ...box.booting]);
      const unplaced = machines.filter((machine) => {
        const place = memory.places.get(`${boxKey}\n${machine.key}`);
        if (place === undefined || place >= count || taken[place] !== null) return true;
        taken[place] = machine;
        return false;
      });
      for (const machine of unplaced) {
        const requested = named.has(machine.key) ? firstFree("requested") : -1;
        taken[requested >= 0 ? requested : firstFree(null)] = machine;
      }
      const wanted = box.requested;
      let requested = taken.filter((held) => held === "requested").length;
      for (; wanted !== null && requested > wanted; requested--) taken[taken.lastIndexOf("requested")] = null;
      // A VM requested is given only an empty place, never a new one.
      for (; wanted !== null && requested < wanted && taken.includes(null); requested++) {
        taken[firstFree(null)] = "requested";
      }
      taken.forEach((held, place) => {
        if (held !== null && held !== "requested") places.set(`${boxKey}\n${held.key}`, place);
      });
      for (const [place, held] of kept) {
        places.set(held.key, place);
        missing.set(held.key, held.pass);
      }
      requestedPlaces.set(boxKey, taken.flatMap((held, place) => held === "requested" ? [place] : []));
      memory.counts.set(boxKey, Math.max(needed, taken.findLastIndex((held) => held !== null) + 1));
      return {
        ...box,
        slots: taken.map((held, place) => {
          const machine = held === null || held === "requested" ? null : held;
          return {
            id: `${boxKey}#${place}`,
            name: machine === null || machine.key.startsWith("#") ? `${pool.title} place ${place + 1}` : machine.key,
            machine: machine?.key ?? null,
            label: "",
            online: true,
            outOfService: false,
            job: machine?.job ?? null,
            place: true,
            occupant: held === "requested" ? (wanted === null ? null : "requested") : machine?.occupant ?? null,
            since: machine?.since ?? null,
          };
        }),
        jobs: [],
      };
    }),
  }));
  memory.places = places;
  memory.requested = requestedPlaces;
  memory.missing = missing;
  memory.passes = passes;
  memory.ran = ran;
  return { ...board, pools: steadied };
}

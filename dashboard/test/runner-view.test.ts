import { expect } from "@std/expect";
import { FakeTime } from "@std/testing/time";
import {
  type Board,
  buildBoard,
  type ControllerReport,
  type ControllerState,
  type Runner,
  type RunnersMessage,
  type Trouble,
} from "../runner-board.ts";
import { RUN_PALETTES, RunColors } from "../run-colors.ts";
import { type ActiveJob, type JobNews, JobTracker, type Outcome, type RecentKind, type TrackerSnapshot } from "../runner-jobs.ts";
import { RUNNER_MAXIMUMS } from "../runner-maximums.ts";
import {
  BOARD_WIDTH,
  CONTROLLER_REQUESTS_LOW,
  followRunners,
  openedSocket,
  OUTCOME_COLORS,
  type PageSocket,
  type RunnersElements,
  RunnersView,
  showController,
  SLOT_CHANGE_S,
  SOCKET_CHECK_MS,
} from "../runner-view.ts";
import { type Circle, context2dOf, installBrowser, type Mark, webglOf } from "./fake-browser.ts";
import { controllerReport } from "./runner-controller.ts";
import { afterEach, beforeEach, describe, it } from "@commonfabric/test-support/test";

// The page's elements, with the page's IDs, added to the document, the board
// shown at the size it is laid out, at the window's corner.
function mount(): RunnersElements {
  const element = <K extends keyof HTMLElementTagNameMap>(tag: K, id: string) => {
    const made = document.createElement(tag);
    made.id = id;
    return made;
  };
  const board = element("div", "board");
  const chrome = element("canvas", "chrome");
  const balls = element("canvas", "balls");
  const effects = element("canvas", "effects");
  const tooltip = element("div", "tooltip");
  tooltip.hidden = true;
  board.append(chrome, balls, effects, tooltip);
  const legend = element("div", "legend");
  const badge = element("div", "live-badge");
  badge.textContent = "● LIVE";
  const status = element("div", "status");
  status.hidden = true;
  const relay = element("span", "relay");
  const chart = element("span", "chart");
  const latency = element("span", "latency");
  const failures = element("span", "failures");
  const controller = element("span", "controller");
  controller.hidden = true;
  status.append(controller, relay, chart, latency, failures);
  document.body.append(badge, status, board, legend);
  return { board, chrome, balls, effects, legend, tooltip, badge, status, relay, chart, latency, failures, controller };
}

// Shows `board` `width` by `height` pixels of the page inside a border
// `border` pixels wide, its outer edge at `left`, `top` in the window.
function place(
  board: HTMLElement,
  { left = 0, top = 0, border = 0, width = BOARD_WIDTH, height = 600 } = {},
): void {
  Object.defineProperties(board, {
    clientWidth: { configurable: true, value: width },
    clientHeight: { configurable: true, value: height },
    clientLeft: { configurable: true, value: border },
    clientTop: { configurable: true, value: border },
    getBoundingClientRect: {
      configurable: true,
      value: () => ({ left, top, width: width + 2 * border, height: height + 2 * border }),
    },
  });
}

// Makes `tooltip` take `width` by `height` pixels wherever it is.
function sizeTooltip(tooltip: HTMLElement, width: number, height: number): void {
  Object.defineProperty(tooltip, "getBoundingClientRect", { configurable: true, value: () => ({ width, height }) });
}

// Points at `x`, `y` in the window, over the board.
function pointAt(board: HTMLElement, x: number, y: number): void {
  board.dispatchEvent(new PointerEvent("pointermove", { clientX: x, clientY: y }));
}

// Clicks at `x`, `y` in the window, over the board.
function clickAt(board: HTMLElement, x: number, y: number): void {
  board.dispatchEvent(new MouseEvent("click", { clientX: x, clientY: y }));
}

// What the tooltip says, or `null` while it is hidden.
function named(elements: RunnersElements): string | null {
  return elements.tooltip.hidden ? null : elements.tooltip.textContent;
}

// The balls of jobs on the board, as last drawn.
function shown(elements: RunnersElements): readonly Circle[] {
  return webglOf(elements.balls).shown;
}

// The one ball on the board.
function onlyBall(elements: RunnersElements): Circle {
  const balls = shown(elements);
  if (balls.length !== 1) throw new Error(`${balls.length} balls were drawn, not one`);
  return balls[0];
}

// The circles stroked on `canvas`, each with its color, opacity, and dashes
// and gaps, empty for a solid line.
function outlines(
  canvas: HTMLCanvasElement,
): { x: number; y: number; r: number; color: string; alpha: number; dash: readonly number[] }[] {
  return context2dOf(canvas).marks.flatMap((mark) => {
    const [shape] = mark.kind === "stroke" && mark.shapes.length === 1 ? mark.shapes : [];
    return shape?.kind === "circle" && mark.kind === "stroke"
      ? [{ x: shape.x, y: shape.y, r: shape.r, color: mark.color, alpha: mark.alpha, dash: mark.dash }]
      : [];
  });
}

// How the first slot on `canvas` looks: its ring's color, how much of its
// ring is drawn, 1 for a solid ring, and how wide the dot in its middle is,
// 0 for none.
function firstSlot(canvas: HTMLCanvasElement): { color: string; drawn: number; dot: number } {
  const [ring] = outlines(canvas);
  const dot = context2dOf(canvas).marks.flatMap((mark) =>
    mark.kind === "fill" && mark.shapes.length === 1 && mark.shapes[0].kind === "circle" &&
      mark.shapes[0].x === ring.x && mark.shapes[0].y === ring.y
      ? [mark.shapes[0].r]
      : []
  );
  const [on, off] = ring.dash.length === 0 ? [1, 0] : ring.dash;
  return { color: ring.color, drawn: on / (on + off), dot: dot[0] ?? 0 };
}

// The lines of text on `canvas`, each with its color.
function texts(canvas: HTMLCanvasElement): { text: string; color: string }[] {
  return context2dOf(canvas).marks.flatMap((mark) => mark.kind === "text" ? [{ text: mark.text, color: mark.color }] : []);
}

// The marks on the effects canvas.
function effects(elements: RunnersElements): readonly Mark[] {
  return context2dOf(elements.effects).marks;
}

// The legend's lines, each its title and job count.
function legendLines(legend: HTMLElement): string[][] {
  return [...legend.querySelectorAll(".run")].map((line) => [
    line.querySelector(".title")?.textContent ?? "",
    line.querySelector(".jobs")?.textContent ?? "",
  ]);
}

// A job running, or with `running: false` queued, in repository `labs`.
function job(id: number, runId: number, fields: Partial<ActiveJob> = {}): ActiveJob {
  return {
    id,
    runId,
    attempt: 1,
    owner: "acme",
    repository: "labs",
    workflow: "CI",
    branch: "main",
    sha: "a".repeat(40),
    name: `job ${id}`,
    running: true,
    since: null,
    labels: ["self-hosted", "labs"],
    runner: null,
    runnerGroup: "Default",
    url: `https://github.com/acme/labs/actions/runs/${runId}/job/${id}`,
    ...fields,
  };
}

// A job running on one of GitHub's own runners, which the board gives a
// place in a box of places.
function hostedJob(id: number, runId: number): ActiveJob {
  return job(id, runId, { runner: "GitHub Actions 5", runnerGroup: "GitHub Actions", labels: ["ubuntu-latest"] });
}

// A runner of machine `ci-mac-01`, which takes the jobs labeled `labs`.
function runner(name: string, online = true): Runner {
  return { owner: "acme", name, labels: ["self-hosted", "macOS", "ci-mac-01", "labs"], online, outOfService: false };
}

const RUNNERS = [runner("ci-mac-01-1"), runner("ci-mac-01-2")];

// So many runners that their slots fit on the board only made smaller.
const MANY_RUNNERS = Array.from({ length: 600 }, (_, i) => runner(`ci-mac-01-${i + 1}`));

// The board of `jobs` on `runners`, with the pull requests `pulls` names.
function boardOf(
  jobs: readonly ActiveJob[],
  { pulls = new Map(), runners = RUNNERS, recent = [] }: {
    pulls?: ReadonlyMap<number, number>;
    runners?: readonly Runner[];
    recent?: readonly RecentKind[];
  } = {},
): Board {
  return buildBoard(jobs, runners, [], {}, (runId) => pulls.get(runId), recent);
}

// The board of the pool `cf-spot`, which has places for six jobs, with
// `jobs` running, as its controller's report `fleet` says it stands.
function fleetBoard(
  fleet: ControllerReport,
  jobs: readonly ActiveJob[] = [],
  freed: Readonly<Record<string, number>> = {},
): Board {
  return buildBoard(jobs, [], [], { "cf-spot": 6 }, () => undefined, [], { "cf-spot": fleet }, (runner) => freed[runner]);
}

// The board of the pool `cf-spot` with a VM finishing, a runner idle, a VM
// starting, a VM unknown and a VM requested, in its places in that order,
// shown in `view`: the VM finishing was shown running a job first, which
// ended now. `entered` says when the others entered their lists.
function showFleet(view: RunnersView, entered: ControllerReport["entered"] = {}): void {
  const fleet = controllerReport({
    idleVms: ["vm-a"],
    bootingVms: ["vm-b"],
    otherVms: ["vm-c", "vm-d"],
    entered,
    requested: 1,
  });
  view.show(fleetBoard(fleet, [job(1, 1, { runner: "vm-c", labels: ["self-hosted", "cf-spot"] })]), noOutcome, true);
  view.show(fleetBoard(fleet, [], { "vm-c": Date.now() }), noOutcome, false);
}

// What the dashboard knows of a controller it is connected to, whose latest report is
// `latest`.
function connected(latest: ControllerReport): ControllerState {
  return { connected: true, latest, pass: latest.failure === null ? latest : null };
}

// The kind of the jobs on GitHub's runners that `hostedJob()` makes, as it is
// remembered once the last of them has left.
const HOSTED_KIND: RecentKind = { owner: "acme", labels: ["ubuntu-latest"], runnerGroup: "GitHub Actions", at: 0 };

const noOutcome = (): Outcome | undefined => undefined;

// The color of run `runId` on `board`, as a view showing only it gives it.
function runColor(board: Board, runId: string): string {
  const colors = new RunColors(RUN_PALETTES.dark);
  colors.update(board.runs);
  return colors.color(runId).color;
}

// A view of `elements` that moves what it shows unless `still`, and the
// pages it opens.
function viewOf(elements: RunnersElements, still = false): { view: RunnersView; opened: string[] } {
  const opened: string[] = [];
  return { view: new RunnersView(elements, (url) => opened.push(url), () => still), opened };
}

const DESCRIPTION = "labs · CI on main @ aaaaaaa\nbuild\nRunning on ci-mac-01-1";

// A promise, and what settles it.
function deferred<T>(): { promise: Promise<T>; resolve: (value: T) => void; reject: (reason: unknown) => void } {
  let resolve = (_value: T) => {};
  let reject = (_reason: unknown) => {};
  const promise = new Promise<T>((yes, no) => {
    resolve = yes;
    reject = no;
  });
  return { promise, resolve, reject };
}

// A socket that delivers what the test says, as the server's would.
class FakeSocket implements PageSocket {
  #listeners = new Map<string, ((event: MessageEvent) => void)[]>();
  #listening = deferred<void>();
  #closed = deferred<void>();
  #closes = 0;
  #sent: unknown[] = [];

  addEventListener(type: "message", listener: (event: MessageEvent) => void): void;
  addEventListener(type: "close", listener: () => void): void;
  addEventListener(type: string, listener: (event: MessageEvent) => void): void {
    this.#listeners.set(type, [...(this.#listeners.get(type) ?? []), listener]);
    if (this.#listeners.has("message") && this.#listeners.has("close")) this.#listening.resolve();
  }

  /** Resolves once something listens for both the socket's messages and its closing. */
  get listening(): Promise<void> {
    return this.#listening.promise;
  }

  /** What the page has sent on the socket, each message read as JSON. */
  get sent(): readonly unknown[] {
    return this.#sent;
  }

  /** Resolves once the page has closed the socket. */
  get closed(): Promise<void> {
    return this.#closed.promise;
  }

  /** How many times the page has closed the socket. */
  get closes(): number {
    return this.#closes;
  }

  /** Delivers `message`, as JSON. */
  deliver(message: RunnersMessage): void {
    this.deliverText(JSON.stringify(message));
  }

  /** Delivers `data` as a message. */
  deliverText(data: string): void {
    const event = new MessageEvent("message", { data });
    for (const listener of this.#listeners.get("message") ?? []) listener(event);
  }

  /** Takes `data` from the page. */
  send(data: string): void {
    this.#sent.push(JSON.parse(data));
  }

  /** Closes the socket, as the page does, which then tells what listens. */
  close(): void {
    this.#closes++;
    this.#closed.resolve();
    this.drop();
  }

  /** Closes the socket from the server's end, which tells what listens. */
  drop(): void {
    for (const listener of this.#listeners.get("close") ?? []) listener(new MessageEvent("close"));
  }
}

// What never checks the page's socket, for the tests that do not.
const never = (): void => {};

// The runners page following fake sockets, each one it opened, by URL, once
// it listens to the first, its sockets checked by `every` and timed by `now`.
async function follow(
  elements: RunnersElements,
  every: (check: () => void) => void = never,
  now: () => number = Date.now,
): Promise<{ view: RunnersView; opened: [string, FakeSocket][] }> {
  const opened: [string, FakeSocket][] = [];
  const view = followRunners("ws://runners.test/socket", "v1", elements, (url) => {
    const socket = new FakeSocket();
    opened.push([url, socket]);
    return socket;
  }, every, now);
  await opened[0][1].listening;
  return { view, opened };
}

// A clock the test moves, and the page's check of its socket, once the page
// has given it.
function checkedClock(): {
  every: (check: () => void) => void;
  now: () => number;
  check: () => void;
  advance: (milliseconds: number) => void;
} {
  let time = 1_000_000;
  let registered: (() => void) | undefined;
  return {
    every: (check) => {
      registered = check;
    },
    now: () => time,
    check: () => {
      if (registered === undefined) throw new Error("the page never asked to check its socket");
      registered();
    },
    advance: (milliseconds) => {
      time += milliseconds;
    },
  };
}

// The snapshot a socket opens with, holding `jobs` on `runners`, the jobs'
// ends `outcomes`, and `trouble`.
function snapshot(
  jobs: readonly ActiveJob[],
  { trouble = CALM, runners = RUNNERS, outcomes = [], version = "v1", runs = [], recent = [], controller = null }: {
    trouble?: Trouble;
    controller?: ControllerState | null;
    runners?: readonly Runner[];
    outcomes?: readonly (readonly [number, Outcome])[];
    version?: string;
    runs?: readonly (readonly [number, number, number])[];
    recent?: TrackerSnapshot["recent"];
  } = {},
): RunnersMessage {
  return {
    type: "snapshot",
    version,
    tracker: { jobs, runs, pullRequests: [[4, 12]], outcomes, freed: [], recent },
    runners,
    larger: [],
    trouble,
    controller,
  };
}

// What the server says while nothing is wrong.
const CALM: Trouble = { silent: false, failures: 0, latest: null };

// News that job `id` of attempt `attempt` of run `runId` is queued.
function queuedNews(id: number, runId: number, repository: string, attempt = 1): JobNews {
  return {
    kind: "job",
    id,
    runId,
    attempt,
    owner: "acme",
    repository,
    workflow: "CI",
    branch: "main",
    sha: "c".repeat(40),
    name: `job ${id}`,
    status: "queued",
    conclusion: null,
    labels: ["self-hosted", "labs"],
    runner: null,
    runnerGroup: null,
    createdAt: null,
    startedAt: null,
    url: `https://github.com/acme/${repository}/actions/runs/${runId}/job/${id}`,
  };
}

// What the badge says, and whether it is marked offline.
function badgeOf(elements: RunnersElements): [string, boolean] {
  return [elements.badge.textContent ?? "", elements.badge.classList.contains("offline")];
}

const LIVE: [string, boolean] = ["● LIVE", false];
const OFFLINE: [string, boolean] = ["● OFFLINE", true];

describe("runner-view", () => {
  let browser: ReturnType<typeof installBrowser>;
  beforeEach(() => {
    browser = installBrowser();
  });
  afterEach(() => browser.uninstall());

  describe("RunnersView", () => {
    describe("constructor()", () => {
      it("opens the page of a job whose ball is clicked in a tab of its own when given nothing else to open it with", () => {
        const elements = mount();
        new RunnersView(elements, undefined, () => false).show(
          boardOf([job(1, 7, { runner: "ci-mac-01-1" })]),
          noOutcome,
          true,
        );
        browser.frame();
        const ball = onlyBall(elements);
        clickAt(elements.board, ball.x, ball.y);
        expect(browser.opened).toEqual([["https://github.com/acme/labs/actions/runs/7/job/1", "_blank", "noopener"]]);
      });

      for (
        const [reason, still, set] of [
          ["while the reader asks for less motion", true, () => browser.reducedMotion = true],
          ["while the page is hidden", true, () => browser.setHidden(true)],
          ["while the page is shown to a reader who asks for nothing", false, () => {}],
        ] as const
      ) {
        it(`${still ? "keeps the board still" : "moves the board"} by default ${reason}`, () => {
          const elements = mount();
          set();
          const view = new RunnersView(elements);
          view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
          view.show(boardOf([]), () => "passed", false);
          expect(view.counts).toEqual({ shown: 0, leaving: still ? 0 : 1 });
        });
      }
    });

    describe("instance members", () => {
      describe("show()", () => {
        it("lists each run in the legend alphabetically, numbers in order, with how many of its jobs show", () => {
          const elements = mount();
          const { view } = viewOf(elements);
          view.show(
            boardOf(
              [
                job(1, 1, { repository: "beta", running: false }),
                job(2, 1, { repository: "beta", running: false }),
                job(3, 2, { repository: "alpha", running: false }),
                job(4, 3, { running: false }),
                job(5, 4, { running: false }),
              ],
              { pulls: new Map([[3, 10], [4, 9]]) },
            ),
            noOutcome,
            true,
          );
          expect(legendLines(elements.legend)).toEqual([
            ["alpha · CI on main @ aaaaaaa", "1 job"],
            ["beta · CI on main @ aaaaaaa", "2 jobs"],
            ["labs PR #9 · CI @ aaaaaaa", "1 job"],
            ["labs PR #10 · CI @ aaaaaaa", "1 job"],
          ]);
          expect(view.counts).toEqual({ shown: 5, leaving: 0 });
          expect(elements.legend.querySelector(".empty")).toBeNull();

          view.show(boardOf([]), noOutcome, true);
          expect(legendLines(elements.legend)).toEqual([]);
          expect(elements.legend.querySelector(".empty")?.textContent).toBe("No jobs on the board.");
          expect(view.counts).toEqual({ shown: 0, leaving: 0 });
        });

        it("links each run in the legend to its page on GitHub in a tab of its own, beside a swatch of its color", () => {
          const elements = mount();
          const { view } = viewOf(elements);
          const board = boardOf([
            job(1, 7, { repository: "alpha", running: false }),
            job(2, 8, { repository: "beta", running: false }),
          ]);
          view.show(board, noOutcome, true);
          const lines = [...elements.legend.querySelectorAll(".run")];
          expect(lines.map((line) => {
            const title = line.querySelector("a");
            return [title?.href, title?.target, title?.rel, line.querySelector<HTMLElement>(".swatch")?.style.backgroundColor];
          })).toEqual([
            ["https://github.com/acme/alpha/actions/runs/7", "_blank", "noopener", runColor(board, "7")],
            ["https://github.com/acme/beta/actions/runs/8", "_blank", "noopener", runColor(board, "8")],
          ]);
          expect(runColor(board, "7")).not.toBe(runColor(board, "8"));
        });

        it("labels the board with its summary, and gives each line of the legend the role of a list item", () => {
          const elements = mount();
          const { view } = viewOf(elements);
          view.show(
            boardOf([job(1, 7, { runner: "ci-mac-01-1" }), job(2, 8, { repository: "beta", running: false })]),
            noOutcome,
            true,
          );
          expect(elements.board.getAttribute("aria-label")).toBe("1 running · 1 queued · 1 of 2 machine runners idle");
          expect([...elements.legend.querySelectorAll(".run")].map((line) => line.getAttribute("role")))
            .toEqual(["listitem", "listitem"]);

          view.show(boardOf([]), noOutcome, true);
          expect(elements.board.getAttribute("aria-label")).toBe("0 running · 0 queued · 2 of 2 machine runners idle");
          expect(elements.legend.querySelector(".empty")?.getAttribute("role")).toBe("listitem");
        });

        describe("the board", () => {
          it("draws each pool and each box, and the summary, headings, and details in the page's colors", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
            const marks = context2dOf(elements.chrome).marks;
            const boxes = (alpha: number) =>
              marks.filter((mark) => mark.kind === "fill" && mark.alpha === alpha && mark.color === "#202020").length;
            expect([boxes(0.035), boxes(0.05)]).toEqual([1, 1]);
            expect(texts(elements.chrome)).toEqual(expect.arrayContaining([
              { text: "1 running · 0 queued · 1 of 2 machine runners idle", color: "#202020" },
              { text: "ci-mac-01", color: "#202020" },
              { text: "self-hosted macOS · labs", color: "#606060" },
            ]));
          });

          it("draws a pool's title whole when it fits, and cut short with an ellipsis to as much as fits when not", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const titled = (label: string) => {
              view.show(
                boardOf([job(1, 3, { labels: ["self-hosted", label], running: false })], { runners: [] }),
                noOutcome,
                true,
              );
              return texts(elements.chrome).map(({ text }) => text).find((text) => text.startsWith("W"));
            };

            // The fake context measures an ellipsis as wide as any other
            // character, so the longest title that fits whole is one
            // character longer than the start of a cut title.
            const cut = titled("W".repeat(500)) ?? "";
            expect(cut).toMatch(/^W+…$/);
            const kept = cut.length - 1;
            expect(titled("W".repeat(kept + 1))).toBe("W".repeat(kept + 1));
            expect(titled("W".repeat(kept + 2))).toBe(cut);
          });

          it("outlines each idle runner's slot strongly, and nothing under a job's ball, labeling an idle one faintly with its runner's name, or its first letter where that is too long", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(
              boardOf([job(1, 7, { runner: "ci-mac-01-1" })], {
                runners: [...RUNNERS, runner("ci-mac-01-builder")],
              }),
              noOutcome,
              true,
            );
            browser.frame();
            const ball = onlyBall(elements);
            const slots = outlines(elements.chrome);
            expect(slots.map(({ x, y, color }) => [x - ball.x, y - ball.y, color])).toEqual([
              [24, 0, "#202020"],
              [48, 0, "#202020"],
            ]);
            const labels = texts(elements.chrome).filter(({ text }) => ["1", "2", "b", "builder"].includes(text));
            expect(labels).toEqual([{ text: "2", color: "#909090" }, { text: "b", color: "#909090" }]);
          });

          it("draws nothing for a place in a box of places under the ball of a job settled in it, outlines it strongly while the ball arrives, and faintly and dotted while it is empty, fading in between", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const rings = () => outlines(elements.chrome).map(({ color, alpha, dash }) => [color, alpha, dash.length > 0]);
            view.show(boardOf([hostedJob(1, 7)], { runners: [] }), noOutcome, true);
            expect(rings()).toEqual([]);
            view.show(boardOf([], { runners: [], recent: [HOSTED_KIND] }), noOutcome, false);
            expect(rings()).toEqual([]);
            browser.frame(SLOT_CHANGE_S / 2);
            expect(rings()).toEqual([["#909090", 0.5, true]]);
            browser.frameUntil(() => browser.framesAsked === 0);
            expect(rings()).toEqual([["#909090", 1, true]]);
            view.show(boardOf([hostedJob(1, 7)], { runners: [] }), noOutcome, false);
            browser.frame(SLOT_CHANGE_S);
            browser.frame(SLOT_CHANGE_S);
            expect(onlyBall(elements).r).toBeLessThan(outlines(elements.chrome)[0].r);
            expect(rings()).toEqual([["#202020", 1, false]]);
            browser.frameUntil(() => browser.framesAsked === 0);
            expect(rings()).toEqual([]);
          });

          it("outlines an offline runner's slot in red and crosses it out", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([], { runners: [runner("ci-mac-01-1", false)] }), noOutcome, true);
            const [slot] = outlines(elements.chrome);
            expect(slot.color).toBe(OUTCOME_COLORS.failed);
            const cross = context2dOf(elements.chrome).marks.filter((mark) =>
              mark.kind === "stroke" && mark.shapes.some((shape) => shape.kind === "line")
            );
            expect(cross).toHaveLength(1);
            expect(texts(elements.chrome).map(({ text }) => text)).not.toContain("1");
          });

          it("stripes the box of a machine whose runners are all out of service, and no other", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const out = (name: string) => ({ ...runner(name), outOfService: true });
            const stripes = () =>
              context2dOf(elements.chrome).marks.filter((mark) =>
                mark.kind === "stroke" && mark.clip?.[0]?.kind === "box" &&
                mark.shapes.length > 0 && mark.shapes.every((shape) => shape.kind === "line")
              );
            view.show(boardOf([], { runners: [out("ci-mac-01-1"), out("ci-mac-01-2")] }), noOutcome, true);
            expect(stripes()).toHaveLength(1);
            view.show(boardOf([], { runners: [out("ci-mac-01-1"), runner("ci-mac-01-2")] }), noOutcome, true);
            expect(stripes()).toEqual([]);
          });

          it("outlines the slot of a runner out of service in dashes, crossed out or red only while in service and offline", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const out = (name: string, online: boolean) => ({ ...runner(name, online), outOfService: true });
            view.show(
              boardOf([], {
                runners: [out("ci-mac-01-1", true), out("ci-mac-01-2", false), runner("ci-mac-01-3"), runner("ci-mac-01-4", false)],
              }),
              noOutcome,
              true,
            );
            const slots = outlines(elements.chrome).map(({ color, dash }) => [dash.length > 0, color === OUTCOME_COLORS.failed]);
            expect(slots).toEqual([[true, false], [true, false], [false, false], [false, true]]);
            const crosses = context2dOf(elements.chrome).marks.filter((mark) =>
              mark.kind === "stroke" && mark.shapes.some((shape) => shape.kind === "line")
            );
            expect(crosses).toHaveLength(1);
            expect(texts(elements.chrome).map(({ text }) => text)).toEqual(expect.arrayContaining(["1", "2", "3"]));
            expect(texts(elements.chrome).map(({ text }) => text)).not.toContain("4");
          });

          it("outlines a place holding an idle runner most strongly, one holding a starting VM less so, around a dot, one holding a VM finishing or unknown as strongly, around a cross or a question mark, all solid, and one held for a VM requested and an empty place least, dotted, the first around a dot", () => {
            const elements = mount();
            const { view } = viewOf(elements, true);

            showFleet(view);

            const rings = outlines(elements.chrome).map(({ color, dash }) => [color, dash.length > 0]);
            expect(rings).toEqual([
              ["#606060", false],
              ["#202020", false],
              ["#606060", false],
              ["#606060", false],
              ["#909090", true],
              ["#909090", true],
            ]);
            const circles = (kind: "fill" | "stroke") =>
              context2dOf(elements.chrome).marks.flatMap((mark) =>
                (mark.kind === "fill" || mark.kind === "stroke") && mark.kind === kind && mark.shapes.length === 1 &&
                  mark.shapes[0].kind === "circle"
                  ? [mark.shapes[0]]
                  : []
              );
            const [finishing, , booting, unknown, requested] = circles("stroke");
            const dots = circles("fill").filter((dot) => dot.r < booting.r / 2);
            expect(dots).toEqual([booting, requested].map(({ x, y }) => ({ kind: "circle", x, y, r: expect.any(Number) })));
            // A cross, drawn as lines, in the place of the VM finishing, and
            // a question mark in that of the VM unknown, and no other.
            const marks = context2dOf(elements.chrome).marks.flatMap((mark) =>
              mark.kind === "stroke" && mark.shapes.some((shape) => shape.kind === "line") ? [mark] : []
            );
            expect(marks.map((mark) => [mark.color, mark.shapes.length])).toEqual([["#606060", 2]]);
            for (const line of marks[0].shapes) {
              if (line.kind !== "line") continue;
              for (const [x, y] of [line.from, line.to]) {
                expect(Math.hypot(x - finishing.x, y - finishing.y)).toBeLessThan(finishing.r);
              }
            }
            const questions = context2dOf(elements.chrome).marks.flatMap((mark) =>
              mark.kind === "text" && mark.text === "?" ? [[mark.x, mark.y, mark.color]] : []
            );
            expect(questions).toEqual([[unknown.x, unknown.y, "#606060"]]);
          });

          it("changes a place's look over a quarter of a second, through the looks between, and only while the view is to move", () => {
            const requested = fleetBoard(controllerReport({ idleVms: [], bootingVms: [], otherVms: [], requested: 1 }));
            const booting = fleetBoard(controllerReport({ idleVms: [], bootingVms: ["vm-a"], otherVms: [], requested: 0 }));

            const moving = mount();
            const { view } = viewOf(moving);
            view.show(requested, noOutcome, true);
            const { dot } = firstSlot(moving.chrome);
            expect(dot).toBeGreaterThan(0);
            expect(firstSlot(moving.chrome)).toEqual({ color: "#909090", drawn: 0.5, dot });
            view.show(booting, noOutcome, false);
            expect(firstSlot(moving.chrome)).toEqual({ color: "#909090", drawn: 0.5, dot });
            // Halfway, its color is halfway between, its dots have grown to
            // close half of each gap, and its dot is as it was.
            browser.frame(SLOT_CHANGE_S / 2);
            expect(firstSlot(moving.chrome)).toEqual({ color: "#787878", drawn: 0.75, dot });
            browser.frame(SLOT_CHANGE_S / 2);
            expect(firstSlot(moving.chrome)).toEqual({ color: "#606060", drawn: 1, dot });
            browser.frame();
            expect(browser.framesAsked).toBe(0);

            const still = mount();
            const { view: stillView } = viewOf(still, true);
            stillView.show(requested, noOutcome, true);
            stillView.show(booting, noOutcome, false);
            expect(firstSlot(still.chrome)).toEqual({ color: "#606060", drawn: 1, dot });
          });

          it("changes a place that goes on showing the same machine straight to its new look, never empty", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const fleet = (fields: Partial<ControllerReport>) =>
              fleetBoard(controllerReport({ idleVms: [], bootingVms: [], otherVms: [], requested: 0, ...fields }));
            view.show(fleet({ bootingVms: ["vm-a"] }), noOutcome, true);
            const { dot } = firstSlot(elements.chrome);
            view.show(fleet({ idleVms: ["vm-a"] }), noOutcome, false);
            const seen = [firstSlot(elements.chrome)];
            for (let i = 0; i < 4; i++) {
              browser.frame(SLOT_CHANGE_S / 4);
              seen.push(firstSlot(elements.chrome));
            }
            expect(seen.every(({ drawn }) => drawn === 1)).toBe(true);
            expect(seen[2]).toEqual({ color: "#404040", drawn: 1, dot: dot / 2 });
            expect(seen[4]).toEqual({ color: "#202020", drawn: 1, dot: 0 });
            browser.frame();
            expect(browser.framesAsked).toBe(0);

            // A machine that goes leaves its place empty as quickly.
            view.show(fleet({}), noOutcome, false);
            browser.frame(SLOT_CHANGE_S);
            expect(firstSlot(elements.chrome)).toEqual({ color: "#909090", drawn: 0.5, dot: 0 });
            browser.frame();
            expect(browser.framesAsked).toBe(0);
          });

          it("empties a place on its way to showing another machine than the one it shows, even partway through a change", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const fleet = (fields: Partial<ControllerReport>) =>
              fleetBoard(controllerReport({ idleVms: [], bootingVms: [], otherVms: [], requested: 0, ...fields }));
            const first = () => {
              const [ring] = outlines(elements.chrome);
              pointAt(elements.board, ring.x, ring.y);
              const { color, drawn } = firstSlot(elements.chrome);
              return [named(elements), color, drawn];
            };
            const empty = ["#909090", 0.5];

            view.show(fleet({ idleVms: ["vm-a"] }), noOutcome, true);
            expect(first()).toEqual(["vm-a: idle", "#202020", 1]);
            view.show(fleet({ idleVms: ["vm-a"] }), noOutcome, false);
            browser.frame();
            expect(browser.framesAsked).toBe(0);

            view.show(fleet({ idleVms: ["vm-b"] }), noOutcome, false);
            expect(first()).toEqual(["vm-b: idle", "#202020", 1]);
            browser.frame(SLOT_CHANGE_S);
            expect(first()).toEqual(["vm-b: idle", ...empty]);
            browser.frame(SLOT_CHANGE_S);
            expect(first()).toEqual(["vm-b: idle", "#202020", 1]);
            browser.frame();
            expect(browser.framesAsked).toBe(0);

            // A machine that comes once the place has emptied takes it at once.
            view.show(fleet({}), noOutcome, false);
            browser.frame(SLOT_CHANGE_S);
            view.show(fleet({ idleVms: ["vm-d"] }), noOutcome, false);
            browser.frame(SLOT_CHANGE_S);
            expect(first()).toEqual(["vm-d: idle", "#202020", 1]);
            browser.frame();
            expect(browser.framesAsked).toBe(0);

            // A machine that comes while the place empties of another, or that
            // changes while the place empties for it, still waits for the
            // place to empty.
            view.show(fleet({}), noOutcome, false);
            browser.frame(SLOT_CHANGE_S / 4);
            view.show(fleet({ idleVms: ["vm-c"] }), noOutcome, false);
            browser.frame(SLOT_CHANGE_S / 2);
            view.show(fleet({ bootingVms: ["vm-c"] }), noOutcome, false);
            browser.frame(SLOT_CHANGE_S);
            expect(first()).toEqual(["vm-c: VM starting up", ...empty]);
            browser.frame(SLOT_CHANGE_S);
            expect(first()).toEqual(["vm-c: VM starting up", "#606060", 1]);
          });

          it("grows a new place out of an empty one, unless the board is shown afresh or the view is to stay still", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const idle = boardOf([], { runners: [runner("ci-mac-01-1")] });
            view.show(boardOf([], { runners: [] }), noOutcome, true);
            view.show(idle, noOutcome, false);
            expect(firstSlot(elements.chrome)).toEqual({ color: "#909090", drawn: 0.5, dot: 0 });
            browser.frame(SLOT_CHANGE_S);
            expect(firstSlot(elements.chrome)).toEqual({ color: "#202020", drawn: 1, dot: 0 });

            view.show(idle, noOutcome, true);
            expect(firstSlot(elements.chrome)).toEqual({ color: "#202020", drawn: 1, dot: 0 });

            const still = mount();
            const { view: stillView } = viewOf(still, true);
            stillView.show(boardOf([], { runners: [] }), noOutcome, true);
            stillView.show(idle, noOutcome, false);
            expect(firstSlot(still.chrome)).toEqual({ color: "#202020", drawn: 1, dot: 0 });
          });

          it("labels no slot once the slots are too small to hold a label", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const runners = Array.from({ length: 1000 }, (_, i) => runner(`ci-mac-01-${i + 1}`));
            view.show(boardOf([], { runners: runners.slice(0, 600) }), noOutcome, true);
            expect(texts(elements.chrome).map(({ text }) => text)).toContain("2");
            view.show(boardOf([], { runners }), noOutcome, true);
            expect(outlines(elements.chrome)).toHaveLength(runners.length);
            expect(texts(elements.chrome).map(({ text }) => text)).not.toContain("2");
          });

          it("lets the slots grow again when asked to regrow, and only then", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const size = () => outlines(elements.chrome)[0].r;
            view.show(boardOf([], { runners: MANY_RUNNERS }), noOutcome, true);
            const crowded = size();
            view.show(boardOf([]), noOutcome, false);
            expect(size()).toBe(crowded);
            view.show(boardOf([]), noOutcome, false, true);
            const roomy = size();
            expect(roomy).toBeGreaterThan(crowded + 2);
            view.show(boardOf([]), noOutcome, true);
            expect(size()).toBe(roomy);
          });

          it("shows a pool only while the board has it", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const headings = () =>
              texts(elements.chrome).filter(({ text, color }) => text.startsWith("ci-mac") && color === "#202020")
                .map(({ text }) => text);
            const other = { ...runner("ci-mac-02-1"), labels: ["self-hosted", "macOS", "ci-mac-02", "labs"] };
            view.show(boardOf([], { runners: [runner("ci-mac-01-1"), other] }), noOutcome, true);
            expect(headings()).toEqual(["ci-mac"]);
            view.show(boardOf([], { runners: [runner("ci-mac-01-1")] }), noOutcome, false);
            expect(headings()).toEqual(["ci-mac-01"]);
          });

          it("leaves off the pools with no jobs before a pool with jobs when not every pool fits", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const runners = Array.from({ length: 80 }, (_, n) => {
              const label = `idle-${String(n).padStart(2, "0")}`;
              return { owner: "acme", name: `${label}-x7k2`, labels: ["self-hosted", label], online: true, outOfService: false };
            });
            view.show(boardOf([job(1, 7, { labels: ["self-hosted", "zz"], runner: "zz-1" })], { runners }), noOutcome, true);
            browser.frame();

            expect(shown(elements)).toHaveLength(1);
            view.show(boardOf([], { runners }), noOutcome, false);
            expect(texts(elements.chrome).map(({ text }) => text)).toContain("idle-00");
          });
        });

        describe("the balls", () => {
          it("draws each running job's ball in its run's color in its runner's slot, and draws no more frames after", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const runners = [...RUNNERS, runner("ci-mac-01-3")];
            const board = boardOf([job(1, 7, { runner: "ci-mac-01-1" }), job(2, 8, { runner: "ci-mac-01-2" })], { runners });
            view.show(boardOf([], { runners }), noOutcome, true);
            const [first, second] = outlines(elements.chrome);
            view.show(board, noOutcome, true);
            browser.frame();
            expect(shown(elements)).toEqual([
              // Each ball covers its slot's ring, a pixel wide, whole.
              { x: first.x, y: first.y, r: first.r + 0.5, color: runColor(board, "7"), generation: 0, clip: null },
              { x: second.x, y: second.y, r: second.r + 0.5, color: runColor(board, "8"), generation: 0, clip: null },
            ]);
            expect(browser.framesAsked).toBe(0);
          });

          it("draws no frames for a board shown again unchanged, and draws frames while a ball moves to a new slot", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const before = onlyBall(elements);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, false);
            browser.frame();
            expect(browser.framesAsked).toBe(0);
            expect(onlyBall(elements)).toEqual(before);

            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-2" })]), noOutcome, false);
            browser.frame();
            browser.frame(1 / 30);
            const moving = onlyBall(elements);
            expect(moving.x).toBeGreaterThan(before.x);
            expect(browser.framesAsked).toBe(1);
            browser.frameUntil(() => browser.framesAsked === 0);
            const after = onlyBall(elements);
            expect(after.x).toBeGreaterThan(moving.x);
            expect([after.x - before.x, after.y - before.y, after.r]).toEqual([24, 0, 10]);
          });

          it("keeps the ring of a slot a job's ball moves to until the ball settles there, then drops it at once, and outlines the slot it left", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const places = () => outlines(elements.chrome).map(({ x, y }) => [x, y]);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const left = onlyBall(elements);
            const [arrival] = places();
            expect(arrival).not.toEqual([left.x, left.y]);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-2" })]), noOutcome, false);
            browser.frame(SLOT_CHANGE_S);
            browser.frame(SLOT_CHANGE_S);
            expect(onlyBall(elements).x).toBeLessThan(arrival[0]);
            expect(places()).toEqual([[left.x, left.y], arrival]);
            // The arrival's ring is whole on every frame that shows the ball
            // short of its place or its size, and gone on every frame that
            // shows it in place.
            const target = () => outlines(elements.chrome).filter(({ x, y }) => x === arrival[0] && y === arrival[1]);
            browser.frameUntil(() => {
              const { x, y, r } = onlyBall(elements);
              const rest = x === arrival[0] && y === arrival[1] && r === left.r;
              expect(target().map(({ alpha }) => alpha)).toEqual(rest ? [] : [1]);
              return browser.framesAsked === 0;
            }, 1000, 1 / 60);
            expect(places()).toEqual([[left.x, left.y]]);
          });

          it("puts a running job in its new slot at once while the view is to stay still", () => {
            const elements = mount();
            const { view } = viewOf(elements, true);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const before = onlyBall(elements);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-2" })]), noOutcome, false);
            browser.frame();
            expect(onlyBall(elements).x - before.x).toBe(24);
            expect(browser.framesAsked).toBe(0);
            // Only the slot the ball left has a ring.
            expect(outlines(elements.chrome).map(({ x, y }) => [x, y])).toEqual([[before.x, before.y]]);
          });

          it("grows a ball coming onto the board into sight, and puts it there whole while the view is to stay still", () => {
            for (const still of [false, true]) {
              const elements = mount();
              const { view } = viewOf(elements, still);
              view.show(boardOf([]), noOutcome, true);
              view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, false);
              browser.frame();
              const first = onlyBall(elements).r;
              browser.frameUntil(() => browser.framesAsked === 0);
              expect([first < 10, onlyBall(elements).r]).toEqual([!still, 10]);
            }
          });

          it("grows a ball to the size of its new place when the slots grow", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const runners = [...MANY_RUNNERS.slice(0, 599), runner("ci-mac-01-x")];
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })], { runners }), noOutcome, true);
            browser.frame();
            const crowded = onlyBall(elements).r;
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, false, true);
            browser.frame(0.1);
            const growing = onlyBall(elements).r;
            browser.frameUntil(() => browser.framesAsked === 0);
            expect(crowded).toBeLessThan(growing);
            expect(growing).toBeLessThan(10);
            expect(onlyBall(elements).r).toBe(10);
          });

          it("draws its balls again once the browser restores a WebGL context it lost, and not before", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const ball = onlyBall(elements);
            const gl = webglOf(elements.balls);
            gl.lose();
            expect(browser.framesAsked).toBe(0);
            gl.restore();
            expect(browser.framesAsked).toBe(1);
            browser.frame();
            expect(shown(elements)).toEqual([ball]);
          });
        });

        describe("the jobs that end", () => {
          // Shows a running job on a board, then a board without it, its job
          // having ended with `outcome`, in a view that moves unless `still`.
          function ended(outcome: Outcome | undefined, still = false): { elements: RunnersElements; view: RunnersView; ball: Circle } {
            const elements = mount();
            const { view } = viewOf(elements, still);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const ball = onlyBall(elements);
            view.show(boardOf([]), () => outcome, false);
            return { elements, view, ball };
          }

          // The circles filled on the effects canvas, with their colors and opacity.
          function leaving(elements: RunnersElements): { x: number; y: number; r: number; color: string; alpha: number }[] {
            return effects(elements).flatMap((mark) =>
              mark.kind === "fill"
                ? mark.shapes.flatMap((shape) => shape.kind === "circle" ? [{ x: shape.x, y: shape.y, r: shape.r, color: mark.color, alpha: mark.alpha }] : [])
                : []
            );
          }

          // The marks the leaving balls carry.
          function signs(elements: RunnersElements): string[] {
            return effects(elements).flatMap((mark) => mark.kind === "text" ? [mark.text] : []);
          }

          it("sends a job that passed off the board from where it was, outlined in green with a check", () => {
            const { elements, view, ball } = ended("passed");
            expect(view.counts).toEqual({ shown: 0, leaving: 1 });
            browser.frame();
            expect(shown(elements)).toEqual([]);
            const [circle] = leaving(elements);
            expect([circle.x, circle.y, circle.color]).toEqual([ball.x, ball.y, ball.color]);
            expect(outlines(elements.effects).map(({ color }) => color)).toEqual([OUTCOME_COLORS.passed]);
            expect(signs(elements)).toEqual(["✓"]);
            expect(effects(elements).flatMap((mark) => mark.kind === "outline" ? [[mark.text, mark.color]] : []))
              .toEqual([["✓", ball.color]]);
            expect(effects(elements).flatMap((mark) => mark.kind === "text" ? [mark.color] : []))
              .toEqual([RunColors.ink(ball.color)]);
          });

          it("sends a job that failed off the board outlined in red with a cross, leaving a ring that spreads and fades where it ended", () => {
            const { elements, ball } = ended("failed");
            browser.frame();
            expect(signs(elements)).toEqual(["✕"]);
            expect(outlines(elements.effects).map(({ color }) => color)).toEqual([OUTCOME_COLORS.failed]);
            browser.frameUntil(() => outlines(elements.effects).length === 2);
            const ring = outlines(elements.effects)[1];
            expect([ring.x, ring.y, ring.color]).toEqual([ball.x, ball.y, OUTCOME_COLORS.failed]);
            browser.frame(0.2);
            const spread = outlines(elements.effects)[1];
            expect(spread.r).toBeGreaterThan(ring.r);
            expect(spread.alpha).toBeLessThan(ring.alpha);
          });

          it("lets a job that neither passed nor failed swell and fade where it was, marked with a dash", () => {
            const { elements, ball } = ended("neither");
            browser.frame();
            expect(signs(elements)).toEqual(["–"]);
            expect(outlines(elements.effects).map(({ color }) => color)).toEqual([OUTCOME_COLORS.neither]);
            browser.frameUntil(() => leaving(elements)[0].alpha < 1);
            browser.frame(0.3);
            const [fading] = leaving(elements);
            expect(fading.x).toBe(ball.x);
            expect(fading.r).toBeGreaterThan(ball.r);
            expect(fading.alpha).toBeLessThan(1);
          });

          it("clears the balls that left once they are gone, and draws no more frames after", () => {
            const { elements, view } = ended("passed");
            browser.frameUntil(() => view.counts.leaving === 0);
            const context = context2dOf(elements.effects);
            expect(context.marks).toEqual([]);
            const clears = context.clears;
            browser.frameUntil(() => browser.framesAsked === 0);
            view.show(boardOf([]), noOutcome, false);
            browser.frame();
            expect(context.clears).toBe(clears);
          });

          it("lets a job whose end is not known simply go", () => {
            const { elements, view } = ended(undefined);
            expect(view.counts).toEqual({ shown: 0, leaving: 0 });
            browser.frame();
            expect(context2dOf(elements.effects).clears).toBe(0);
          });

          it("lets a job that ends simply go while the view is to stay still", () => {
            const { view } = ended("passed", true);
            expect(view.counts).toEqual({ shown: 0, leaving: 0 });
          });

          it("stops what was leaving once the view is to stay still", () => {
            const elements = mount();
            let still = false;
            const view = new RunnersView(elements, () => {}, () => still);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
            view.show(boardOf([]), () => "passed", false);
            expect(view.counts.leaving).toBe(1);
            view.show(boardOf([]), () => "passed", false);
            expect(view.counts.leaving).toBe(1);
            still = true;
            view.show(boardOf([]), () => "passed", false);
            expect(view.counts.leaving).toBe(0);
          });

          it("sends nothing off a board shown afresh, whatever the jobs' ends, and stops what was leaving", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(
              boardOf([job(1, 7, { runner: "ci-mac-01-1" }), job(2, 8, { runner: "ci-mac-01-2" })]),
              noOutcome,
              true,
            );
            browser.frame();
            view.show(boardOf([job(2, 8, { runner: "ci-mac-01-2" })]), () => "failed", false);
            expect(view.counts).toEqual({ shown: 1, leaving: 1 });
            browser.frame();
            expect(signs(elements)).toEqual(["✕"]);

            view.show(boardOf([]), () => "failed", true);
            expect(view.counts).toEqual({ shown: 0, leaving: 0 });
            browser.frame();
            expect(signs(elements)).toEqual([]);
          });
        });

        describe("the queues", () => {
          const QUEUED = "labs · CI on main @ aaaaaaa\njob 1\nQueued\nfor a runner labeled self-hosted, labs";

          // How many balls drawn the tooltip names as queued jobs when pointed at.
          function namedQueued(elements: RunnersElements): number {
            return shown(elements).filter(({ x, y }) => {
              pointAt(elements.board, x, y);
              return named(elements)?.includes("\nQueued\n");
            }).length;
          }

          it("drops a queue shown afresh into its heap from just above, clipped to its pool, naming a ball only once it is in sight", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { running: false })]), noOutcome, true);
            browser.frame();
            const pools = context2dOf(elements.chrome).marks.flatMap((mark) =>
              mark.kind === "fill" && mark.alpha === 0.035 ? mark.shapes : []
            );
            expect(pools).toHaveLength(1);
            const [falling] = shown(elements);
            expect([falling.clip ? { kind: "box", ...falling.clip } : null]).toEqual(pools);
            expect(falling.y).toBeLessThan(pools[0].kind === "box" ? pools[0].y : 0);
            expect(namedQueued(elements)).toBe(0);
            browser.frameUntil(() => browser.framesAsked === 0);
            expect(shown(elements)[0].y).toBeGreaterThan(falling.y);
            expect(namedQueued(elements)).toBe(1);
            pointAt(elements.board, shown(elements)[0].x, shown(elements)[0].y);
            expect(named(elements)).toBe(QUEUED);
          });

          it("pours queued jobs into their heap from out of sight, and sets them out at rest on its floor at once while the view is to stay still", () => {
            for (const still of [false, true]) {
              const elements = mount();
              const { view } = viewOf(elements, still);
              view.show(boardOf([]), noOutcome, true);
              view.show(boardOf([1, 2, 3, 4, 5].map((id) => job(id, 7, { running: false }))), noOutcome, false);
              browser.frame();
              expect(shown(elements)).toHaveLength(still ? 5 : 0);
              expect(new Set(shown(elements).map(({ y }) => y)).size).toBe(still ? 1 : 0);
              expect(namedQueued(elements)).toBe(still ? 5 : 0);
              browser.frameUntil(() => browser.framesAsked === 0);
              expect(shown(elements)).toHaveLength(5);
              expect(namedQueued(elements)).toBe(5);
            }
          });

          it("pours jobs queued while others are still on their way in after them, every one coming to rest in the heap", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const first = [1, 2, 3, 4, 5].map((id) => job(id, 7, { running: false }));
            const second = [6, 7, 8, 9, 10].map((id) => job(id, 8, { running: false }));
            view.show(boardOf([]), noOutcome, true);
            view.show(boardOf(first), noOutcome, false);
            browser.frame();
            view.show(boardOf([...first, ...second]), noOutcome, false);
            browser.frame();
            expect(shown(elements)).toEqual([]);
            browser.frameUntil(() => browser.framesAsked === 0);
            expect(namedQueued(elements)).toBe(10);
          });

          it("draws every ball its heaps hold in its run's color, and none for a job no longer queued", () => {
            const elements = mount();
            const { view } = viewOf(elements, true);
            const queued = [job(1, 7, { running: false }), job(2, 7, { running: false }), job(3, 8, { running: false })];
            const board = boardOf(queued);
            const [seven, eight] = [runColor(board, "7"), runColor(board, "8")];
            expect(seven).not.toBe(eight);
            view.show(board, noOutcome, true);
            browser.frame();
            expect(shown(elements).map(({ color }) => color).sort()).toEqual([seven, seven, eight].sort());
            view.show(boardOf(queued.slice(1)), noOutcome, false);
            browser.frame();
            expect(shown(elements).map(({ color }) => color).sort()).toEqual([seven, eight].sort());
            view.show(boardOf(queued.slice(0, 2)), noOutcome, false);
            browser.frame();
            expect(shown(elements).map(({ color }) => color)).toEqual([seven, seven]);
          });

          it("moves a queued job that starts running out of its heap to its runner's slot", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" }), job(2, 7, { running: false })]), noOutcome, true);
            browser.frameUntil(() => browser.framesAsked === 0);
            const [heaped, running] = shown(elements);
            expect([heaped.clip === null, running.clip]).toEqual([false, null]);
            view.show(
              boardOf([job(1, 7, { runner: "ci-mac-01-1" }), job(2, 7, { runner: "ci-mac-01-2" })]),
              noOutcome,
              false,
            );
            browser.frame();
            const [, freed] = shown(elements);
            expect(freed.clip).toBeNull();
            expect(Math.hypot(freed.x - heaped.x, freed.y - heaped.y)).toBeLessThan(10);
            browser.frameUntil(() => browser.framesAsked === 0);
            expect(shown(elements).map(({ x, y, clip }) => [x - running.x, y - running.y, clip])).toEqual([
              [0, 0, null],
              [24, 0, null],
            ]);
          });

          it("sends a queued job that ends off the board from its heap, and lets one still out of sight simply go", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { running: false })]), noOutcome, true);
            browser.frameUntil(() => browser.framesAsked === 0);
            const [heaped] = shown(elements);
            view.show(boardOf([job(2, 7, { running: false })]), () => "failed", false);
            expect(view.counts).toEqual({ shown: 1, leaving: 1 });
            browser.frame();
            const sent = effects(elements).find((mark) => mark.kind === "fill");
            const circle = sent?.kind === "fill" ? sent.shapes[0] : undefined;
            expect(circle?.kind === "circle" ? [circle.x, circle.y] : []).toEqual([
              expect.closeTo(heaped.x, 3),
              expect.closeTo(heaped.y, 3),
            ]);

            view.show(boardOf([]), () => "failed", false);
            expect(view.counts.shown).toBe(0);
            expect(view.counts.leaving).toBe(1);
          });
        });

        it("draws no ball for a job in a pool there is no room for on the board", () => {
          // Each pool takes the jobs of a label of its own.

          const elements = mount();
          const { view } = viewOf(elements);
          for (const [pools, drawn] of [[5, 5], [10, 8]]) {
            const runners = Array.from({ length: pools }, (_, i) => ({
              owner: "acme",
              name: `pool${i}-1`,
              labels: ["self-hosted", "Linux", `pool${i}`],
              online: true,
              outOfService: false,
            }));
            view.show(
              boardOf(runners.map((pool, i) => job(i + 1, 7, { runner: pool.name, labels: ["self-hosted", `pool${i}`] })), {
                runners,
              }),
              noOutcome,
              true,
            );
            browser.frame();
            expect([view.counts.shown, shown(elements).length]).toEqual([drawn, drawn]);
          }
        });

        describe("pointing", () => {
          it("names a running job's ball pointed at, with the pointer cursor, over all of its slot's ring, and its slot's runner only in the slot's corners", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { name: "build", runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const ball = onlyBall(elements);
            pointAt(elements.board, ball.x, ball.y);
            expect([named(elements), elements.board.style.cursor]).toEqual([DESCRIPTION, "pointer"]);
            // Where the slot's ring is when the slot is empty, which the ball
            // covers.
            pointAt(elements.board, ball.x - ball.r + 0.5, ball.y);
            expect([named(elements), elements.board.style.cursor]).toEqual([DESCRIPTION, "pointer"]);
            // The corner of the slot, outside the ball.
            pointAt(elements.board, ball.x - ball.r + 1, ball.y - ball.r + 1);
            expect([named(elements), elements.board.style.cursor]).toEqual(["ci-mac-01-1: running a job", ""]);
          });

          it("names an idle runner's slot, an offline runner's, and a free place, without the pointer cursor", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(
              boardOf([hostedJob(1, 7)], { runners: [runner("ci-mac-01-1"), runner("ci-mac-01-2", false)] }),
              noOutcome,
              true,
            );
            view.show(
              boardOf([], { runners: [runner("ci-mac-01-1"), runner("ci-mac-01-2", false)], recent: [HOSTED_KIND] }),
              noOutcome,
              false,
            );
            browser.frameUntil(() => browser.framesAsked === 0);
            const names = outlines(elements.chrome).map(({ x, y }) => {
              pointAt(elements.board, x, y);
              return [named(elements), elements.board.style.cursor];
            });
            expect(names).toEqual([
              ["ci-mac-01-1: idle", ""],
              ["ci-mac-01-2: offline", ""],
              [expect.stringMatching(/: free$/), ""],
            ]);
          });

          it("names a place holding an idle runner, a starting VM, or a VM finishing or unknown, by its machine, and says what is there and for how long, a VM requested or nothing, of any other", () => {
            const now = Date.UTC(2026, 11, 21, 12);
            using time = new FakeTime(now);
            const elements = mount();
            const { view } = viewOf(elements, true);
            // The VM whose job ends here is finishing from now on.
            showFleet(view, {
              "vm-a": { at: now - 5 * 60_000, earlier: false },
              "vm-b": { at: now - 40_000, earlier: false },
              "vm-d": { at: now - 2 * 3_600_000, earlier: true },
            });
            time.tick(90_000);

            const names = outlines(elements.chrome).slice(0, 6).map(({ x, y }) => {
              pointAt(elements.board, x, y);
              return named(elements);
            });

            expect(names).toEqual([
              "vm-c: VM finishing for 1m",
              "vm-a: idle for 6m",
              "vm-b: VM starting up for 2m",
              "vm-d: job status unknown for at least 2h",
              "cf-spot place 5: VM requested",
              "cf-spot place 6: free",
            ]);
          });

          it("names the slot of a runner out of service or offline, and adds it to what the ball of a job such a runner runs says", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            const runners = [
              ...[runner("ci-mac-01-1"), runner("ci-mac-01-2", false)].map((one) => ({ ...one, outOfService: true })),
              runner("ci-mac-01-3", false),
            ];
            view.show(boardOf([], { runners }), noOutcome, true);
            const slots = outlines(elements.chrome);
            view.show(
              boardOf([job(1, 7, { runner: "ci-mac-01-1" }), job(2, 7, { runner: "ci-mac-01-3" })], { runners }),
              noOutcome,
              true,
            );
            browser.frame();
            const names = slots.map(({ x, y }) => {
              pointAt(elements.board, x, y);
              return named(elements);
            });
            expect(names).toEqual([
              "labs · CI on main @ aaaaaaa\njob 1\nRunning on ci-mac-01-1\nci-mac-01-1: out of service, finishing a job",
              "ci-mac-01-2: out of service, offline",
              "labs · CI on main @ aaaaaaa\njob 2\nRunning on ci-mac-01-3\nci-mac-01-3: offline",
            ]);
          });

          it("hides the tooltip, and clears the cursor, once the pointer moves off a ball to empty board, or off the board", () => {
            const elements = mount();
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { name: "build", runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const ball = onlyBall(elements);
            pointAt(elements.board, ball.x, ball.y);
            pointAt(elements.board, 2, 598);
            expect([named(elements), elements.board.style.cursor]).toEqual([null, ""]);
            pointAt(elements.board, ball.x, ball.y);
            elements.board.dispatchEvent(new PointerEvent("pointerleave"));
            expect([named(elements), elements.board.style.cursor]).toEqual([null, ""]);
          });

          it("places the tooltip below and right of the pointer, or above it and left where it would leave the board", () => {
            const elements = mount();
            place(elements.board);
            const { view } = viewOf(elements);
            view.show(boardOf([job(1, 7, { name: "build", runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const ball = onlyBall(elements);
            sizeTooltip(elements.tooltip, 100, 40);
            pointAt(elements.board, ball.x, ball.y);
            expect([elements.tooltip.style.left, elements.tooltip.style.top]).toEqual([`${ball.x + 12}px`, `${ball.y + 16}px`]);
            sizeTooltip(elements.tooltip, 700, 590);
            pointAt(elements.board, ball.x, ball.y);
            expect([elements.tooltip.style.left, elements.tooltip.style.top]).toEqual([
              `${BOARD_WIDTH - 700 - 4}px`,
              `${ball.y - 590 - 8}px`,
            ]);
          });

          it("finds the board's balls within a border, and on a board shown at twice its size", () => {
            for (const [border, width] of [[9, BOARD_WIDTH], [0, 2 * BOARD_WIDTH]]) {
              const elements = mount();
              const scale = width / BOARD_WIDTH;
              place(elements.board, { left: 20, top: 30, border, width, height: 600 * scale });
              const { view, opened } = viewOf(elements);
              view.show(boardOf([job(1, 7, { name: "build", runner: "ci-mac-01-1" })]), noOutcome, true);
              browser.frame();
              const ball = onlyBall(elements);
              const x = 20 + border + ball.x * scale;
              const y = 30 + border + ball.y * scale;
              sizeTooltip(elements.tooltip, 10, 10);
              pointAt(elements.board, x, y);
              expect(named(elements)).toBe(DESCRIPTION);
              expect(elements.tooltip.style.left).toBe(`${ball.x * scale + 12}px`);
              clickAt(elements.board, x, y);
              // Just outside the ball, which opens nothing.
              clickAt(elements.board, x - (ball.r + 2) * scale, y);
              expect(opened).toEqual(["https://github.com/acme/labs/actions/runs/7/job/1"]);
            }
          });

          it("opens the page of a job whose ball is clicked, and none for a click on empty board or on a ball whose page is not on GitHub", () => {
            const elements = mount();
            const { view, opened } = viewOf(elements);
            for (const url of ["https://example.com/acme/labs/actions/runs/7/job/1", "javascript:alert(1)"]) {
              view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1", url })]), noOutcome, true);
              browser.frame();
              const ball = onlyBall(elements);
              clickAt(elements.board, ball.x, ball.y);
            }
            view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
            browser.frame();
            const ball = onlyBall(elements);
            clickAt(elements.board, 2, 598);
            expect(opened).toEqual([]);
            clickAt(elements.board, ball.x, ball.y);
            expect(opened).toEqual(["https://github.com/acme/labs/actions/runs/7/job/1"]);
          });
        });
      });

      describe("rescale()", () => {
        it("draws the board again at the size the page now shows it, without moving anything", () => {
          const elements = mount();
          place(elements.board);
          const { view } = viewOf(elements);
          view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
          browser.frame();
          const ball = onlyBall(elements);
          const chrome = context2dOf(elements.chrome);
          expect([elements.chrome.width, elements.chrome.height, chrome.scale]).toEqual([780, 600, 1]);

          place(elements.board, { width: 2 * BOARD_WIDTH, height: 1200 });
          view.rescale();
          expect([elements.chrome.width, elements.chrome.height, chrome.scale]).toEqual([1560, 1200, 2]);
          expect(texts(elements.chrome)).toContainEqual({
            text: "1 running · 0 queued · 1 of 2 machine runners idle",
            color: "#202020",
          });
          browser.frame();
          expect([elements.balls.width, elements.balls.height]).toEqual([1560, 1200]);
          expect(shown(elements)).toEqual([ball]);
          expect(browser.framesAsked).toBe(0);
        });
      });

      it("draws nothing before it is shown a board", () => {
        const elements = mount();
        const { view } = viewOf(elements);
        view.rescale();
        browser.frame();
        expect(context2dOf(elements.chrome).clears).toBe(0);
        expect(shown(elements)).toEqual([]);
        view.show(boardOf([]), noOutcome, true);
        expect(context2dOf(elements.chrome).clears).toBe(1);
      });

      it("draws the board again each time the device's pixels change size", () => {
        const elements = mount();
        const { view } = viewOf(elements);
        view.show(boardOf([job(1, 7, { runner: "ci-mac-01-1" })]), noOutcome, true);
        browser.frame();
        expect(elements.chrome.width).toBe(780);
        browser.rescreen(2);
        expect([elements.chrome.width, browser.framesAsked]).toEqual([1560, 1]);
        browser.frame();
        expect(elements.balls.width).toBe(1560);
        browser.rescreen(3);
        expect(elements.chrome.width).toBe(2340);
      });
    });

    describe("static members", () => {
      describe("describe()", () => {
        it("returns a job's run, its name, and where and how long it has run, or waited and for what", () => {
          const now = Date.parse("2026-01-01T12:00:00Z");
          const board = boardOf(
            [
              job(1, 7, { name: "build", runner: "ci-mac-01-1", since: now - 4 * 60_000 }),
              job(2, 7, { name: "test", running: false, since: now - 40_000 }),
              job(3, 7, { name: "lint", running: false, labels: [], runnerGroup: null }),
            ],
            { pulls: new Map([[7, 12]]) },
          );
          const tokens = board.pools.flatMap((pool) => [
            ...pool.queue,
            ...pool.boxes.flatMap((box) => (box.slots ?? []).flatMap((slot) => slot.job ? [slot.job] : [])),
          ]);
          expect(tokens.map((token) => RunnersView.describe(token, now)).sort()).toEqual([
            "labs PR #12 · CI @ aaaaaaa\nbuild\nRunning on ci-mac-01-1 for 4m",
            "labs PR #12 · CI @ aaaaaaa\nlint\nQueued\nfor any runner",
            "labs PR #12 · CI @ aaaaaaa\ntest\nQueued for 40s\nfor a runner labeled self-hosted, labs",
          ]);
          const [running] = tokens.filter((token) => token.running);
          expect(RunnersView.describe({ ...running, runner: null }, now)).toBe(
            "labs PR #12 · CI @ aaaaaaa\nbuild\nRunning on a runner for 4m",
          );
        });
      });

      describe("duration()", () => {
        it("returns a length of time in its largest unit, rounded down", () => {
          expect([
            -5_000,
            0,
            59_999,
            60_000,
            3_599_999,
            3_600_000,
            86_399_999,
            3 * 86_400_000,
          ].map(RunnersView.duration)).toEqual(["0s", "0s", "59s", "1m", "59m", "1h", "23h", "3d"]);
        });
      });
    });
  });

  describe("showController()", () => {
    const AT = Date.UTC(2026, 11, 16, 4, 30);
    // What the controller line says, its class, and what it says pointed at.
    const line = (elements: RunnersElements) => [
      elements.controller.hidden ? null : elements.controller.textContent,
      elements.controller.className,
      elements.controller.title,
    ];

    it("shows nothing when the dashboard follows no controller", () => {
      const elements = mount();
      elements.controller.hidden = false;

      showController(elements, null);

      expect(elements.controller.hidden).toBe(true);
    });

    it("shows its name behind a green dot while all is well, and the time of the last pass when pointed at", () => {
      const elements = mount();

      showController(elements, connected(controllerReport({ at: AT, requestsLeft: CONTROLLER_REQUESTS_LOW, notes: [] })));

      expect(line(elements)).toEqual([
        "cf-spot controller",
        "",
        `${new Date(AT).toLocaleTimeString()}: Success`,
      ]);
    });

    it("shows a red dot, and nothing else, for a controller not connected", () => {
      const elements = mount();
      const failed = controllerReport({ at: AT, failure: "list runners: timed out", rogue: 2 });

      showController(elements, { connected: false, latest: failed, pass: null });
      expect(line(elements)).toEqual([
        "cf-spot controller: not connected",
        "bad",
        `Not connected.\n${new Date(AT).toLocaleTimeString()}: Last report`,
      ]);
      showController(elements, { connected: false, latest: null, pass: null });
      expect(elements.controller.title).toBe("Not connected.");
      showController(elements, { connected: false, latest: controllerReport({ notes: ["one"] }), pass: null });
      expect(line(elements)).toEqual(["cf-spot controller: not connected", "bad", "Not connected."]);
    });

    it("shows a red dot, and everything that is wrong, for a pass that failed or runners the controller did not register", () => {
      const elements = mount();

      showController(elements, connected(controllerReport({ failure: "list runners: timed out", relay: false })));
      expect(line(elements)).toEqual([
        "cf-spot controller: failed, GitHub stream lost",
        "bad",
        "list runners failed, timed out\n" +
        "The stream of GitHub's webhook deliveries is lost.",
      ]);
      showController(elements, connected(controllerReport({ rogue: 1, notes: ["one"] })));
      expect(line(elements)).toEqual([
        "cf-spot controller: 1 rogue runner detected, one",
        "bad",
        "1 runner not registered by the controller can take the fleet's jobs.\n" +
        "one",
      ]);
    });

    it("says when a pass failed, at what step, and why, or just why when it names no step", () => {
      const elements = mount();
      const failedWith = (failure: string) => {
        showController(elements, connected(controllerReport({ at: AT, failure })));
        return elements.controller.title;
      };
      const clock = new Date(AT).toLocaleTimeString();

      expect(failedWith("reclaim runners: reconcile(timer) exceeded 90000 ms")).toBe(
        `${clock}: reclaim runners failed, reconcile(timer) exceeded 90000 ms`,
      );
      expect(failedWith("failed, with no reason given")).toBe(
        `${clock}: failed, with no reason given`,
      );
    });

    it("shows an orange dot for a controller that only observes, or has few GitHub requests left", () => {
      const elements = mount();

      showController(elements, connected(controllerReport({ observing: true, relay: null, requestsLeft: 1 })));

      expect(line(elements)).toEqual([
        "cf-spot controller: observe-only mode, 1 GitHub request left",
        "warn",
        "Controller is in observe-only mode.\n" +
        "1 request is left of the GitHub allowance for this hour.",
      ]);
      showController(elements, connected(controllerReport({ requestsLeft: 2 })));
      expect(line(elements)).toEqual([
        "cf-spot controller: 2 GitHub requests left",
        "warn",
        "2 requests are left of the GitHub allowance for this hour.",
      ]);
    });

    it("shows an orange dot, named by its first note up to its first colon that a space follows, for a pass that succeeded with notes, and each note when pointed at", () => {
      const elements = mount();
      const queue = "queue count incomplete: commonfabric/common-cluster: Error: 404 Not Found";

      showController(elements, connected(controllerReport({ at: AT, notes: [queue, "no deletions: unreachable zones us-west1-a"] })));
      expect(line(elements)).toEqual([
        "cf-spot controller: queue count incomplete",
        "warn",
        `${queue}\nno deletions: unreachable zones us-west1-a`,
      ]);
      showController(elements, connected(controllerReport({ observing: true, notes: ["a note without a colon"] })));
      expect(line(elements)).toEqual([
        "cf-spot controller: observe-only mode, a note without a colon",
        "warn",
        "Controller is in observe-only mode.\na note without a colon",
      ]);
    });
  });

  describe("followRunners()", () => {
    it("shows what each message says of the controller, and the fleet of its latest pass that succeeded only while it is connected", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      const socket = opened[0][1];
      const pass = controllerReport({ idleVms: ["vm-a", "vm-b"], bootingVms: ["vm-c", "vm-d"], requested: 1 });
      const wanted = () => texts(elements.chrome).some(({ text }) => text.endsWith("2 idle · 2 booting · 1 requested"));

      socket.deliver(snapshot([], { controller: connected(pass) }));
      expect([elements.controller.textContent, wanted()]).toEqual(["cf-spot controller", true]);
      socket.deliver({
        type: "controller",
        controller: { connected: true, latest: controllerReport({ ...pass, failure: "timed out" }), pass },
      });
      browser.frameUntil(() => browser.framesAsked === 0);
      expect([elements.controller.textContent, wanted()]).toEqual(["cf-spot controller: failed", true]);
      socket.deliver({ type: "controller", controller: { connected: false, latest: pass, pass } });
      browser.frameUntil(() => browser.framesAsked === 0);
      expect([elements.controller.textContent, wanted()]).toEqual(["cf-spot controller: not connected", false]);
      socket.deliver({ type: "controller", controller: null });
      expect(elements.controller.hidden).toBe(true);
    });

    it("shows no jobs until its socket opens with a snapshot, and then the snapshot's", async () => {
      const elements = mount();
      const { view, opened } = await follow(elements);
      expect(opened.map(([url]) => url)).toEqual(["ws://runners.test/socket"]);
      expect(elements.legend.querySelector(".empty")?.textContent).toBe("No jobs on the board.");

      opened[0][1].deliver(snapshot([
        job(1, 3, { repository: "beta", running: false }),
        job(2, 4, { running: false }),
        job(3, 4, { runner: "ci-mac-01-1" }),
      ]));
      expect(legendLines(elements.legend)).toEqual([
        ["beta · CI on main @ aaaaaaa", "1 job"],
        ["labs PR #12 · CI @ aaaaaaa", "2 jobs"],
      ]);
      expect(view.counts).toEqual({ shown: 3, leaving: 0 });
    });

    it("shows the news its socket delivers with the next frame, together, and asks for no frame for news that changes nothing", async () => {
      const elements = mount();
      const { view, opened } = await follow(elements);
      const socket = opened[0][1];
      socket.deliver(snapshot([job(1, 3, { repository: "beta", running: false })], { runs: [[9, 2, 0]] }));
      browser.frameUntil(() => browser.framesAsked === 0);
      socket.deliver({ type: "news", news: queuedNews(4, 9, "delta") });
      expect(browser.framesAsked).toBe(0);

      socket.deliver({ type: "news", news: queuedNews(2, 5, "alpha") });
      socket.deliver({ type: "news", news: queuedNews(3, 6, "gamma") });
      expect(legendLines(elements.legend)).toEqual([["beta · CI on main @ aaaaaaa", "1 job"]]);
      expect(browser.framesAsked).toBe(1);
      browser.frame();
      expect(legendLines(elements.legend)).toEqual([
        ["alpha · CI on main @ ccccccc", "1 job"],
        ["beta · CI on main @ aaaaaaa", "1 job"],
        ["gamma · CI on main @ ccccccc", "1 job"],
      ]);
      expect(view.counts.shown).toBe(3);
    });

    it("says how many jobs the runners `RUNNER_MAXIMUMS` names can run, and only how many others do", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      const hosted = (id: number, label: string) =>
        job(id, 3, { labels: [label], runner: `GitHub Actions ${id}`, runnerGroup: "GitHub Actions" });
      opened[0][1].deliver(snapshot([
        hosted(1, "ubuntu-latest"),
        hosted(2, "macos-26"),
        job(3, 3, { labels: ["self-hosted", "cf-spot"], runner: "ci-runner-9f3a" }),
        job(4, 3, { labels: ["self-hosted", "never-seen"], runner: "new-1" }),
      ], { runners: [] }));

      const { "cf-spot": spot, "GitHub-hosted": standard, "macos-*": macos } = RUNNER_MAXIMUMS;
      const said = texts(elements.chrome).map(({ text }) => text);
      expect(said).toContain(`0 queued · 1 of ${spot} running`);
      expect(said).toContain(`0 queued · 2 of ${standard} running, including 1 of ${macos} on macos-*`);
      expect(said).toContain("0 queued · 1 running");
      expect(said).toContain("never-seen");
    });

    it("shows a change of runners with the next frame", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      opened[0][1].deliver(snapshot([]));
      opened[0][1].deliver({ type: "runners", runners: [runner("ci-mac-01-1")], larger: [] });
      expect(elements.board.getAttribute("aria-label")).toBe("0 running · 0 queued · 2 of 2 machine runners idle");
      browser.frame();
      expect(elements.board.getAttribute("aria-label")).toBe("0 running · 0 queued · 1 of 1 machine runner idle");
    });

    it("shows on its status line whether the relay is connected and how many GitHub requests failed lately, with the latest when pointed at", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      const relay = () => [elements.relay.textContent, elements.relay.classList.contains("silent")];
      expect(elements.status.hidden).toBe(true);

      opened[0][1].deliver(snapshot([]));
      expect(elements.status.hidden).toBe(false);
      expect(relay()).toEqual(["relay", false]);
      expect(elements.failures.hidden).toBe(true);

      opened[0][1].deliver({ type: "trouble", trouble: { silent: true, failures: 3, latest: "acme/labs: HTTP 502" } });
      expect(relay()).toEqual(["relay silent", true]);
      expect(elements.failures.hidden).toBe(false);
      expect(elements.failures.textContent).toBe("3 failed GitHub requests in the last 60 minutes");
      expect(elements.failures.title).toBe("The latest: acme/labs: HTTP 502");

      opened[0][1].deliver({ type: "trouble", trouble: { silent: false, failures: 1, latest: "HTTP 500" } });
      expect(relay()).toEqual(["relay", false]);
      expect(elements.failures.textContent).toBe("1 failed GitHub request in the last 60 minutes");

      opened[0][1].deliver({ type: "trouble", trouble: CALM });
      expect(elements.failures.hidden).toBe(true);
    });

    it("charts how late each delivery arrived as a bar that crosses the chart and goes, and says how late the latest was", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      const socket = opened[0][1];
      socket.deliver(snapshot([]));
      const bars = () => [...elements.chart.querySelectorAll("i")].map((bar) => bar.style.height);
      const latency = () => [elements.latency.textContent, elements.latency.classList.contains("late")];

      socket.deliver({ type: "delivery", latency: 400 });
      expect(bars()).toEqual(["5%"]);
      expect(latency()).toEqual(["0.4s", false]);
      const [fading] = elements.latency.getAnimations();
      fading.currentTime = 9_000;

      socket.deliver({ type: "delivery", latency: 12_400 });
      expect(bars()).toEqual(["5%", "100%"]);
      expect(latency()).toEqual(["12s", true]);
      // The latest's latency fades from the start again.
      expect([elements.latency.getAnimations().length, fading.currentTime]).toEqual([1, 0]);

      socket.deliver({ type: "delivery", latency: 9_960 });
      expect(latency()).toEqual(["10s", true]);

      socket.deliver({ type: "delivery", latency: 5_000 });
      // A page no reader can see charts nothing, since it draws no frames.
      browser.setHidden(true);
      socket.deliver({ type: "delivery", latency: 7_000 });
      browser.setHidden(false);
      expect(bars()).toEqual(["5%", "100%", "100%", "62.5%"]);
      expect(latency()).toEqual(["5.0s", false]);
      // While the system asks for reduced motion, there are no bars to move,
      // but the latency is still said.
      browser.reducedMotion = true;
      socket.deliver({ type: "delivery", latency: 3_000 });
      browser.reducedMotion = false;
      expect(bars()).toEqual(["5%", "100%", "100%", "62.5%"]);
      expect(latency()).toEqual(["3.0s", false]);

      const [first] = elements.chart.children;
      const [crossing] = first.getAnimations();
      crossing.finish();
      await crossing.finished;
      expect(bars()).toEqual(["100%", "100%", "62.5%"]);
    });

    it("reloads the page for a snapshot from another version of the server, showing nothing of it", async () => {
      const elements = mount();
      const { view, opened } = await follow(elements);
      opened[0][1].deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })], { version: "v2" }));
      expect(browser.reloads).toBe(1);
      expect(view.counts.shown).toBe(0);
      opened[0][1].deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })]));
      expect(browser.reloads).toBe(1);
      expect(view.counts.shown).toBe(1);
    });

    it("shows no jobs and a badge saying OFFLINE once its socket closes, and opens another at once", async () => {
      const elements = mount();
      const { view, opened } = await follow(elements);
      opened[0][1].deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })]));
      expect(view.counts.shown).toBe(1);
      expect(badgeOf(elements)).toEqual(LIVE);
      expect(elements.status.hidden).toBe(false);

      opened[0][1].drop();
      expect(view.counts).toEqual({ shown: 0, leaving: 0 });
      expect(elements.legend.querySelector(".empty")?.textContent).toBe("No jobs on the board.");
      expect(badgeOf(elements)).toEqual(OFFLINE);
      // The status line goes; the badge says what is wrong.
      expect(elements.status.hidden).toBe(true);
      expect(opened.map(([url]) => url)).toEqual(["ws://runners.test/socket", "ws://runners.test/socket"]);

      await opened[1][1].listening;
      expect(badgeOf(elements)).toEqual(OFFLINE);
      opened[1][1].deliver(snapshot([job(2, 4, { running: false })]));
      expect(legendLines(elements.legend)).toEqual([["labs PR #12 · CI @ aaaaaaa", "1 job"]]);
      expect(badgeOf(elements)).toEqual(LIVE);
    });

    it("shows nothing it knew of the runners once its socket closes, no idle runner and no count of machine runners, and the board as before once a new socket opens", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      const spot = (name: string): Runner => ({ owner: "acme", name, labels: ["self-hosted", "Linux", "X64", "cf-spot"], online: true, outOfService: false });
      const strong = () => outlines(elements.chrome).filter((ring) => ring.color === "#202020").length;
      const counts = () => texts(elements.chrome).some(({ text }) => text.includes("machine runner"));
      const headings = () => texts(elements.chrome).map(({ text }) => text).filter((text) => text === "ci-mac-01" || text === "cf-spot");
      opened[0][1].deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })], { runners: [...RUNNERS, spot("ci-runner-a"), spot("ci-runner-b")] }));
      browser.frameUntil(() => browser.framesAsked === 0);
      expect([strong() > 0, counts()]).toEqual([true, true]);
      const before = headings();
      // Where the places of the pool `cf-spot` that hold idle runners are.
      const idleAt = () =>
        outlines(elements.chrome).filter(({ x, y }) => {
          pointAt(elements.board, x, y);
          return /^ci-runner-.: idle$/.test(named(elements) ?? "");
        }).map(({ x, y }) => [x, y]);
      const idleBefore = idleAt();

      opened[0][1].drop();
      browser.frameUntil(() => browser.framesAsked === 0);
      expect([strong(), counts()]).toEqual([0, false]);

      // A new socket's snapshot shows the board as before the old one closed,
      // `ci-runner-b` in its place though `ci-runner-a` has gone.
      await opened[1][1].listening;
      opened[1][1].deliver(snapshot([], { runners: [...RUNNERS, spot("ci-runner-b")] }));
      browser.frameUntil(() => browser.framesAsked === 0);
      expect([headings(), idleAt()]).toEqual([before, idleBefore.slice(1)]);
    });

    it("shows the first snapshot afresh, and animates later ones, sending off the jobs they end", async () => {
      const elements = mount();
      const { view, opened } = await follow(elements);
      const socket = opened[0][1];
      socket.deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })]));
      browser.frame();
      expect(browser.framesAsked).toBe(0);

      socket.deliver(snapshot([job(2, 4, { runner: "ci-mac-01-2" })], { outcomes: [[1, "passed"]] }));
      expect(view.counts).toEqual({ shown: 1, leaving: 1 });
      browser.frame();
      expect(browser.framesAsked).toBe(1);
    });

    it("lets the balls grow again with each snapshot, but not with a change of runners", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      const socket = opened[0][1];
      const size = () => outlines(elements.chrome)[0].r;
      socket.deliver(snapshot([], { runners: MANY_RUNNERS }));
      const crowded = size();
      socket.deliver({ type: "runners", runners: RUNNERS, larger: [] });
      browser.frame();
      expect(size()).toBe(crowded);
      socket.deliver(snapshot([]));
      expect(size()).toBeGreaterThan(crowded + 2);
    });

    it("shows it is not connected when a socket cannot open, and tries again on the next check", async () => {
      for (
        const refuse of [
          (): Promise<PageSocket> => Promise.reject(new Error("refused")),
          (): PageSocket => {
            throw new Error("refused");
          },
        ]
      ) {
        const elements = mount();
        const clock = checkedClock();
        const offline = new Promise<void>((resolve) => {
          const observer = new MutationObserver(() => {
            if (!elements.badge.classList.contains("offline")) return;
            observer.disconnect();
            resolve();
          });
          observer.observe(elements.badge, { attributes: true });
        });
        let opens = 0;
        followRunners("ws://runners.test/socket", "v1", elements, () => {
          opens++;
          return refuse();
        }, clock.every, clock.now);
        await offline;
        expect(opens).toBe(1);
        expect(elements.legend.querySelector(".empty")?.textContent).toBe("No jobs on the board.");
        expect(badgeOf(elements)).toEqual(OFFLINE);
        clock.check();
        expect(opens).toBe(2);
      }
    });

    it("waits for a socket that opens later", async () => {
      const elements = mount();
      const later = deferred<PageSocket>();
      const view = followRunners("ws://runners.test/socket", "v1", elements, () => later.promise, never);
      const socket = new FakeSocket();
      later.resolve(socket);
      await socket.listening;
      socket.deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })]));
      expect(view.counts.shown).toBe(1);
      expect(badgeOf(elements)).toEqual(LIVE);
    });

    it("keeps a box of GitHub's runners for a kind of job that ran on them lately, until a ping comes a day after it left", async () => {
      const elements = mount();
      const clock = checkedClock();
      const { opened } = await follow(elements, clock.every, clock.now);
      const socket = opened[0][1];
      const titles = () => texts(elements.chrome).map(({ text }) => text);
      const kind = { owner: "acme", labels: ["ubuntu-latest"], runnerGroup: "GitHub Actions", age: JobTracker.recently - 1 };
      socket.deliver(snapshot([], { recent: [kind] }));
      expect(titles()).toContain("ubuntu-latest");

      socket.deliver({ type: "ping" });
      browser.frame();
      expect(titles()).toContain("ubuntu-latest");
      clock.advance(1);
      expect(titles()).toContain("ubuntu-latest");
      socket.deliver({ type: "ping" });
      browser.frame();
      expect(titles()).not.toContain("ubuntu-latest");
    });

    it("takes a ping as a message from the server, and opens another socket at once only after a socket that carried a message closes", async () => {
      const first = await follow(mount());
      first.opened[0][1].drop();
      expect(first.opened).toHaveLength(1);

      const others = mount();
      const { view, opened } = await follow(others);
      expect(() => opened[0][1].deliver({ type: "ping" })).not.toThrow();
      expect(others.legend.querySelector(".empty")?.textContent).toBe("No jobs on the board.");
      expect(view.counts.shown).toBe(0);
      opened[0][1].drop();
      expect(opened).toHaveLength(2);
    });

    it("gives up on an open socket silent for more than three checks' time, closing it and opening another at once, and takes nothing more from it", async () => {
      const elements = mount();
      const clock = checkedClock();
      const { view, opened } = await follow(elements, clock.every, clock.now);
      const silent = opened[0][1];
      silent.deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })]));
      clock.advance(3 * SOCKET_CHECK_MS);
      clock.check();
      expect(silent.closes).toBe(0);
      expect(view.counts.shown).toBe(1);

      clock.advance(1);
      clock.check();
      expect(silent.closes).toBe(1);
      expect(view.counts.shown).toBe(0);
      expect(badgeOf(elements)).toEqual(OFFLINE);
      expect(opened).toHaveLength(2);

      silent.deliver(snapshot([job(2, 4, { runner: "ci-mac-01-1" })]));
      silent.drop();
      expect(view.counts.shown).toBe(0);
      expect(badgeOf(elements)).toEqual(OFFLINE);
      expect(opened).toHaveLength(2);
      clock.check();
      expect(opened).toHaveLength(2);

      await opened[1][1].listening;
      opened[1][1].deliver(snapshot([job(2, 4, { runner: "ci-mac-01-1" })]));
      expect(view.counts.shown).toBe(1);
      expect(badgeOf(elements)).toEqual(LIVE);
    });

    it("opens a socket on the next check when it has none, and none while one is open", async () => {
      const elements = mount();
      const clock = checkedClock();
      const { opened } = await follow(elements, clock.every, clock.now);
      opened[0][1].deliver({ type: "ping" });
      clock.advance(SOCKET_CHECK_MS);
      clock.check();
      expect(opened).toHaveLength(1);

      // A socket that closes before carrying anything is not opened again at
      // once, but on the next check.
      opened[0][1].drop();
      expect(opened).toHaveLength(2);
      await opened[1][1].listening;
      opened[1][1].drop();
      expect(opened).toHaveLength(2);
      clock.check();
      expect(opened).toHaveLength(3);
    });

    it("keeps a socket that goes on carrying pings", async () => {
      const elements = mount();
      const clock = checkedClock();
      const { view, opened } = await follow(elements, clock.every, clock.now);
      const socket = opened[0][1];
      socket.deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })]));
      for (let round = 0; round < 6; round++) {
        clock.advance(2 * SOCKET_CHECK_MS);
        socket.deliver({ type: "ping" });
        clock.check();
      }
      expect(socket.closes).toBe(0);
      expect(opened).toHaveLength(1);
      expect(view.counts.shown).toBe(1);

      clock.advance(3 * SOCKET_CHECK_MS + 1);
      clock.check();
      expect(socket.closes).toBe(1);
    });

    it("gives up on a socket that never finishes opening, trying another at once, and closes it should it open after", async () => {
      const elements = mount();
      const clock = checkedClock();
      const openings: { promise: Promise<PageSocket>; resolve: (socket: PageSocket) => void }[] = [];
      const view = followRunners("ws://runners.test/socket", "v1", elements, () => {
        const opening = deferred<PageSocket>();
        openings.push(opening);
        return opening.promise;
      }, clock.every, clock.now);
      clock.advance(3 * SOCKET_CHECK_MS);
      clock.check();
      expect(openings).toHaveLength(1);
      expect(badgeOf(elements)).toEqual(LIVE);

      clock.advance(1);
      clock.check();
      expect(openings).toHaveLength(2);
      expect(badgeOf(elements)).toEqual(OFFLINE);

      const late = new FakeSocket();
      openings[0].resolve(late);
      await late.closed;
      expect(late.closes).toBe(1);
      expect(view.counts.shown).toBe(0);
      clock.check();
      expect(openings).toHaveLength(2);

      const current = new FakeSocket();
      openings[1].resolve(current);
      await current.listening;
      current.deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })]));
      expect(view.counts.shown).toBe(1);
      expect(current.closes).toBe(0);
    });

    it("pays no heed to a socket given up on that then fails to open", async () => {
      const elements = mount();
      const clock = checkedClock();
      const openings: { promise: Promise<PageSocket>; reject: (reason: unknown) => void }[] = [];
      followRunners("ws://runners.test/socket", "v1", elements, () => {
        const opening = deferred<PageSocket>();
        openings.push(opening);
        return opening.promise;
      }, clock.every, clock.now);
      clock.advance(3 * SOCKET_CHECK_MS + 1);
      clock.check();
      expect(openings).toHaveLength(2);
      openings[0].reject(new Error("refused"));
      // The page learned of the failure first, having waited for it first.
      await openings[0].promise.catch(() => {});
      clock.check();
      expect(openings).toHaveLength(2);

      openings[1].reject(new Error("refused"));
      await openings[1].promise.catch(() => {});
      clock.check();
      expect(openings).toHaveLength(3);
    });

    it("tells each socket it opens whether the page is visible, and its open socket each time that changes, but no socket while one is opening", async () => {
      const elements = mount();
      const clock = checkedClock();
      const openings: { resolve: (socket: PageSocket) => void; promise: Promise<PageSocket> }[] = [];
      followRunners("ws://runners.test/socket", "v1", elements, () => {
        const opening = deferred<PageSocket>();
        openings.push(opening);
        return opening.promise;
      }, clock.every, clock.now);

      browser.setHidden(true);
      const first = new FakeSocket();
      openings[0].resolve(first);
      await first.listening;
      expect(first.sent).toEqual([{ type: "visible", visible: false }]);
      browser.setHidden(false);
      expect(first.sent).toEqual([{ type: "visible", visible: false }, { type: "visible", visible: true }]);

      first.drop();
      browser.setHidden(true);
      expect(first.sent).toHaveLength(2);

      clock.check();
      expect(openings).toHaveLength(2);
      browser.setHidden(false);
      const second = new FakeSocket();
      openings[1].resolve(second);
      await second.listening;
      expect(second.sent).toEqual([{ type: "visible", visible: true }]);
      expect(first.sent).toHaveLength(2);
    });

    it("draws the board again at its new size when it is resized", async () => {
      const elements = mount();
      place(elements.board);
      const { opened } = await follow(elements);
      opened[0][1].deliver(snapshot([job(1, 3, { runner: "ci-mac-01-1" })]));
      expect(elements.chrome.width).toBe(BOARD_WIDTH);
      place(elements.board, { width: 2 * BOARD_WIDTH, height: 1200 });
      browser.resize(elements.board);
      expect([elements.chrome.width, elements.chrome.height]).toEqual([2 * BOARD_WIDTH, 1200]);
    });

    it("draws the board again with the next frame when the dashboard's theme changes, and not otherwise", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      opened[0][1].deliver(snapshot([]));
      browser.frameUntil(() => browser.framesAsked === 0);
      const chrome = context2dOf(elements.chrome);
      const clears = chrome.clears;
      browser.frame();
      expect(chrome.clears).toBe(clears);
      dispatchEvent(new Event("dashboardthemechange"));
      expect(chrome.clears).toBe(clears);
      browser.frame();
      expect(chrome.clears).toBe(clears + 1);
    });

    it("throws for a message it does not understand", async () => {
      const elements = mount();
      const { opened } = await follow(elements);
      expect(() => opened[0][1].deliverText(JSON.stringify({ type: "gossip" }))).toThrow(
        "the dashboard sent a message the runners page does not understand",
      );
      expect(() => opened[0][1].deliver(snapshot([]))).not.toThrow();
    });

    it("checks its socket every `SOCKET_CHECK_MS` by default", async () => {
      const intervals: [() => void, number][] = [];
      const saved = Object.getOwnPropertyDescriptor(globalThis, "setInterval");
      Object.defineProperty(globalThis, "setInterval", {
        configurable: true,
        value: (check: () => void, milliseconds: number) => intervals.push([check, milliseconds]),
      });
      try {
        const opened: FakeSocket[] = [];
        followRunners("ws://runners.test/socket", "v1", mount(), () => {
          opened.push(new FakeSocket());
          return opened.at(-1)!;
        });
        expect(intervals.map(([, milliseconds]) => milliseconds)).toEqual([SOCKET_CHECK_MS]);
        await opened[0].listening;
        opened[0].drop();
        expect(opened).toHaveLength(1);
        intervals[0][0]();
        expect(opened).toHaveLength(2);
      } finally {
        if (saved) Object.defineProperty(globalThis, "setInterval", saved);
      }
    });
  });

  describe("openedSocket()", () => {
    // The sockets opened while a case runs, which open or close when it says.

    let sockets: FakeWebSocket[];
    let saved: PropertyDescriptor | undefined;

    class FakeWebSocket extends EventTarget {
      readonly url: string;
      readonly sent: string[] = [];
      readonly sending = deferred<void>();

      constructor(url: string) {
        super();
        this.url = url;
        sockets.push(this);
      }

      send(data: string): void {
        this.sent.push(data);
        this.sending.resolve();
      }

      close(): void {}
    }

    beforeEach(() => {
      sockets = [];
      saved = Object.getOwnPropertyDescriptor(globalThis, "WebSocket");
      Object.defineProperty(globalThis, "WebSocket", { configurable: true, value: FakeWebSocket });
    });

    afterEach(() => {
      if (saved) Object.defineProperty(globalThis, "WebSocket", saved);
    });

    it("resolves with a WebSocket to the URL it is given once it opens", async () => {
      const opening = openedSocket("ws://runners.test/socket");
      expect(sockets.map(({ url }) => url)).toEqual(["ws://runners.test/socket"]);
      sockets[0].dispatchEvent(new Event("open"));
      expect(await opening).toBe(sockets[0]);
    });

    it("rejects for a socket that closes before it opens", async () => {
      const opening = openedSocket("ws://runners.test/socket");
      sockets[0].dispatchEvent(new Event("close"));
      await expect(opening).rejects.toThrow("the socket at ws://runners.test/socket closed before it opened");
    });

    it("gives `followRunners()` the sockets it opens by default", async () => {
      const elements = mount();
      const view = followRunners("ws://runners.test/socket", "v1", elements, undefined, never);
      sockets[0].dispatchEvent(new Event("open"));
      await sockets[0].sending.promise;
      expect(sockets[0].sent.map((data) => JSON.parse(data))).toEqual([{ type: "visible", visible: true }]);
      sockets[0].dispatchEvent(new MessageEvent("message", { data: JSON.stringify(snapshot([job(1, 3, { runner: "ci-mac-01-1" })])) }));
      expect(view.counts.shown).toBe(1);
    });
  });
});

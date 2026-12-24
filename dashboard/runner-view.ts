/**
 * Draws the runners page's board in the browser, and keeps it current: the
 * pools, boxes, slots and words on one canvas, drawn again only when the
 * board changes, and the jobs' balls on two more, one for the balls of jobs
 * on the board and one over it for those leaving it, moved and drawn every
 * frame while any moves. `followRunners()` connects the page to the server's
 * socket and feeds what it receives to a `RunnersView`.
 *
 * Everything here runs in the browser, handed to it by name by
 * runners-page.ts, so each declaration uses only the others, those of the
 * other runner modules, `rgb()` of palette.ts, and its own nested helpers.
 */

import {
  copySteadiness,
  type Board,
  boardTokens,
  buildBoard,
  type ControllerState,
  FAILURE_WINDOW_MS,
  type LargerRunner,
  newSteadiness,
  type Runner,
  type PageMessage,
  type RunnersMessage,
  runTitle,
  type Slot,
  steadyBoard,
  type Token,
  type Trouble,
} from "./runner-board.ts";
import { BallRenderer } from "./runner-gl.ts";
import { rgb } from "./palette.ts";
import { RUN_PALETTES, type RunColor, RunColors } from "./run-colors.ts";
import { JobTracker, type Outcome } from "./runner-jobs.ts";
import {
  BOARD_INSET,
  type BoardLayout,
  CIRCLE_SIZES,
  counted,
  layoutBoard,
  type Rect,
  type TextStyle,
} from "./runner-layout.ts";
import { CONTROLLED_POOL, RUNNER_MAXIMUMS } from "./runner-maximums.ts";
import {
  FLIGHT_STEP,
  heapDiameter,
  HeapWorld,
  LEAVE,
  type Leaving,
  leaveStep,
  type Motion,
  startLeaving,
  steerStep,
} from "./runner-physics.ts";

/** The elements of the page a `RunnersView` draws in. */
export interface RunnersElements {
  /** The board, which holds `chrome` and takes the pointer. */
  readonly board: HTMLElement;
  readonly chrome: HTMLCanvasElement;
  /** The canvas, the size of the board, that the balls are drawn on. */
  readonly balls: HTMLCanvasElement;
  /** The canvas over `balls` that the balls leaving the board are drawn on. */
  readonly effects: HTMLCanvasElement;
  readonly legend: HTMLElement;
  readonly tooltip: HTMLElement;
  /** The badge that says, as on the dashboard's other live pages, whether the page is connected to the server. */
  readonly badge: HTMLElement;
  /**
   * The line that says how the relay, GitHub's API and the controller of
   * `CONTROLLED_POOL` are doing, which holds `controller`, `relay`, `chart`,
   * `latency` and `failures`.
   */
  readonly status: HTMLElement;
  /** Whether the relay is connected. */
  readonly relay: HTMLElement;
  /** The chart of how late each recent delivery arrived, as a bar for each. */
  readonly chart: HTMLElement;
  /** How late the latest delivery arrived. */
  readonly latency: HTMLElement;
  /** How many requests to GitHub's API failed lately. */
  readonly failures: HTMLElement;
  /** How the controller of `CONTROLLED_POOL` is. */
  readonly controller: HTMLElement;
}

/**
 * How wide the board is laid out, in pixels; the page shows it at whatever
 * size fits, with everything on it scaled to match.
 */
export const BOARD_WIDTH = 780;

/** The colors of how a job ended, and of an offline runner. */
export const OUTCOME_COLORS = {
  passed: "#2fc79e",
  failed: "#e2504a",
  neither: "#7c828c",
};

/** How long a delivery's bar takes to cross the latency chart, in milliseconds. */
export const LATENCY_SHOWN_MS = 10_000;

/** How late a delivery must arrive, in milliseconds, to be shown as late. */
export const LATENCY_LATE_MS = 5_000;

/** How late a delivery arrived, in milliseconds, whose bar is as tall as the chart. */
export const LATENCY_TOP_MS = 8_000;

/**
 * How few requests may be left of the GitHub allowance of the controller of
 * `CONTROLLED_POOL` before the status line says so: a tenth of the 15,000 an
 * hour that GitHub gives its App's installation. The controller keeps a
 * twentieth for the requests that never wait, and once it is down to that,
 * its counts of the queue wait for the allowance to refill.
 */
export const CONTROLLER_REQUESTS_LOW = 1_500;

/** How long a slot takes to change from one look to the next, in seconds. */
export const SLOT_CHANGE_S = 0.25;

/** The parts of a slot's look; see `Look`. */
export const LOOK_PARTS = [
  "dotted",
  "dot",
  "cross",
  "question",
  "slash",
  "label",
  "text",
  "text-muted",
  "text-faint",
  "failed",
] as const;

/**
 * How a slot is drawn, as a weight for each part from 0, not drawn, to 1:
 * its ring dotted rather than solid; a dot in its middle; a cross, a level
 * dash, or a slash across it; its runner's label; and the color of its ring
 * and marks, as weights of the page's colors. The color weights add up to
 * how opaque the ring and marks are: 1 for fully opaque, and 0 for nothing
 * drawn at all. A slot that changes how it looks passes through the looks
 * between, each weight moving from the one to the other.
 */
type Look = Readonly<Record<(typeof LOOK_PARTS)[number], number>>;

/** The weights of a look with nothing drawn, from which each look starts. */
export const BLANK: Look = {
  dotted: 0,
  dot: 0,
  cross: 0,
  question: 0,
  slash: 0,
  label: 0,
  text: 0,
  "text-muted": 0,
  "text-faint": 0,
  failed: 0,
};

/** A look, and the machine a slot that looks so shows, if any. */
interface Shown {
  readonly look: Look;
  readonly machine: string | null;
}

/** How a place that holds nothing looks: a faint dotted ring. */
export const FREE: Shown = { look: { ...BLANK, dotted: 1, "text-faint": 1 }, machine: null };

/**
 * A slot's change of look, along `path` from `at`, in seconds, each leg
 * taking `SLOT_CHANGE_S`. No leg goes from one machine to another: between
 * two, the path goes through `FREE`.
 */
interface SlotChange {
  path: readonly Shown[];
  at: number;
}

/** A job's ball while its job is on the board. */
interface Ball {
  token: Token;
  /** Where it is, on the board, and how it moves, when not in a heap. */
  motion: Motion;
  /** The pool whose heap holds it, if any. */
  heap: string | null;
  /** Where it is going, and whether it is still getting there. */
  target: { x: number; y: number };
  steering: boolean;
  supported: boolean;
  /** Its size across, and the size it is becoming, from when, in seconds. */
  size: number;
  sizeFrom: number;
  sizeTo: number;
  sizeAt: number;
  /** When it came onto the board, to grow into sight, or `null`. */
  arrivedAt: number | null;
}

/** A ball on its way off the board. */
interface Gone {
  motion: Motion;
  leaving: Leaving;
  run: string;
  title: string;
  /** Where its job ended, for the ring a failure leaves. */
  ringX: number;
  ringY: number;
}

/** A queue's heap: where it is on the board, and its balls. */
interface Heap {
  rect: Rect;
  world: HeapWorld;
}

/**
 * The board on the page: it lays out each board it is shown, moves every
 * ball that has somewhere to go from where it is, and names what the pointer
 * points at.
 */
export class RunnersView {
  #elements: RunnersElements;
  #layout: BoardLayout | undefined;
  #steadiness = newSteadiness();
  #largest = CIRCLE_SIZES[0];
  /**
   * The colors runs hold in each theme's palette, each claimed as though
   * that theme had always been shown, and those of the theme shown.
   */
  #themes = { dark: new RunColors(RUN_PALETTES.dark), light: new RunColors(RUN_PALETTES.light) };
  #colors = this.#themes.dark;
  #balls = new Map<number, Ball>();
  #gone: Gone[] = [];
  #heaps = new Map<string, Heap>();
  #clock = 0;
  #frame = 0;
  #pointer: { x: number; y: number } | null = null;
  #still: () => boolean;
  #renderer: BallRenderer;
  #effectsDrawn = false;
  #carry = 0;
  /** Each slot's change of look, by the slot's ID. */
  #looks = new Map<string, SlotChange>();
  /** When the slots were last drawn, in seconds. */
  #chromeAt = -Infinity;

  /**
   * Constructs an instance that draws in `elements`, opens a job's page with
   * `openPage` when its ball is clicked, and changes the board without moving
   * anything while `still` says to: by default, while the page is hidden,
   * when it draws no frames, or its reader asks for less motion.
   */
  constructor(
    elements: RunnersElements,
    openPage: (url: string) => void = (url) => open(url, "_blank", "noopener"),
    still: () => boolean = () => document.hidden || matchMedia("(prefers-reduced-motion: reduce)").matches,
  ) {
    this.#elements = elements;
    this.#still = still;
    this.#renderer = new BallRenderer(elements.balls);
    elements.board.addEventListener("pointermove", (event) => {
      this.#pointer = this.#local(event);
      this.#name();
    });
    elements.board.addEventListener("pointerleave", () => {
      this.#pointer = null;
      this.#name();
    });
    elements.board.addEventListener("click", (event) => {
      const token = this.#tokenAt(this.#local(event));
      if (token?.url.startsWith("https://github.com/")) openPage(token.url);
    });
    elements.balls.addEventListener("webglcontextrestored", () => this.#request());
    // A change of how many device pixels make a pixel, as when the page is
    // zoomed or moved to another screen, draws everything again.
    const watchScale = () => {
      matchMedia(`(resolution: ${devicePixelRatio}dppx)`).addEventListener("change", () => {
        this.#drawChrome();
        this.#request();
        watchScale();
      }, { once: true });
    };
    watchScale();
  }

  /**
   * Draws the board again at the size the page now shows it, as when the
   * window changes size, without moving anything on it.
   */
  rescale(): void {
    this.#drawChrome();
    this.#name();
    this.#request();
  }

  /** How many balls of jobs on the board there are, and of jobs leaving it. */
  get counts(): { readonly shown: number; readonly leaving: number } {
    return { shown: this.#balls.size, leaving: this.#gone.length };
  }

  /**
   * Shows `board`, each job whose end `outcome` says leaving showing how it
   * ended, and every other that has gone simply going. Shown `afresh`, as
   * when the page opens, the board starts again: nothing
   * leaves, pools are set out in order, and queues drop into their heaps from
   * just above. Shown to `regrow`, the board lets its circles grow again; a
   * queue's heap still sizes its balls as `HeapWorld.plan()` says. While the system
   * asks for less motion, the board changes without moving anything. A board
   * not to `remember`, as one shown while the page knows nothing, is shown
   * without changing where the boards after it put their pools, boxes and
   * machines.
   */
  show(
    board: Board,
    outcome: (id: number) => Outcome | undefined,
    afresh: boolean,
    regrow = false,
    remember = true,
  ): void {
    const still = this.#still();
    const animate = !afresh && !still;
    if (!animate) this.#gone = [];
    if (afresh) {
      this.#steadiness = newSteadiness();
      this.#largest = CIRCLE_SIZES[0];
      this.#heaps.clear();
      this.#balls.clear();
    } else if (regrow) {
      this.#largest = CIRCLE_SIZES[0];
    }
    const now = this.#now();
    const { width, height } = this.#size();
    const steadied = steadyBoard(board, remember ? this.#steadiness : copySteadiness(this.#steadiness));
    const present = new Set(boardTokens(board).map((token) => token.id));
    const ending = [...this.#balls.values()].filter((ball) =>
      !present.has(ball.token.id) && outcome(ball.token.id) !== undefined
    ).map((ball) => ({ id: ball.token.runId, title: runTitle(ball.token) }));
    const leaving = this.#gone.map((gone) => ({ id: gone.run, title: gone.title }));
    for (const colors of [this.#themes.dark, this.#themes.light]) colors.update([...steadied.runs, ...ending, ...leaving]);
    this.#colors = this.#themes[document.documentElement.dataset.theme === "light" ? "light" : "dark"];
    const measure = this.#measure();
    const layout = layoutBoard(steadied, width, height, this.#largest, measure);
    this.#largest = layout.size;
    this.#layout = layout;
    this.#elements.board.setAttribute("aria-label", layout.texts[0]?.text ?? "");

    // The queues: each ball poured into its heap, or taken out of it.
    const queuedIn = new Map<number, string>();
    for (const area of layout.heaps) for (const id of area.jobs) queuedIn.set(id, area.pool);
    const freed = new Map<number, Motion>();
    const unseen = new Set<number>();
    const emptied = new Set<string>();
    for (const [pool, heap] of this.#heaps) {
      const area = layout.heaps.find((candidate) => candidate.pool === pool);
      for (let i = heap.world.count - 1; i >= 0; i--) {
        const id = heap.world.idAt(i);
        if (queuedIn.get(id) === pool) continue;
        const state = heap.world.remove(id)!;
        emptied.add(pool);
        if (state.x < 0) unseen.add(id);
        // One still on its way in, out of sight, comes out of the heap's top
        // left corner, where it would have come into sight.
        freed.set(id, {
          x: heap.rect.x + Math.max(0, state.x),
          y: heap.rect.y + (state.x < 0 ? 0 : Math.max(0, state.y)),
          vx: state.vx,
          vy: state.vy,
          t: 0,
        });
      }
      if (area === undefined || area.jobs.length === 0) this.#heaps.delete(pool);
    }
    for (const area of layout.heaps) {
      if (area.jobs.length === 0) continue;
      const planned = heapDiameter(area.jobs.length, area.rect.width, area.rect.height, layout.size);
      let heap = this.#heaps.get(area.pool);
      if (heap === undefined) {
        heap = { rect: area.rect, world: new HeapWorld(area.rect.width, area.rect.height, planned, now) };
        this.#heaps.set(area.pool, heap);
      }
      heap.rect = area.rect;
      heap.world.resize(area.rect.width, area.rect.height);
      const world = heap.world;
      const fresh = area.jobs.filter((id) => !world.has(id));
      // Those just queued are set out in rows, a pile as wide as the heap, the
      // oldest at the bottom, nearest the heap. Shown afresh, the pile is just
      // above the heap, and drops into it. Otherwise it is centered far off to
      // the left, two heaps' widths, and high up, two heaps' widths and three
      // heights above the heap's floor, or higher if it must be to be clear of
      // the slope that leads into the heap, or of any balls still on their way
      // in beneath it; so that it falls, out of sight, onto the slope, and the
      // balls roll down it into the heap one after another.
      const w = area.rect.width;
      const h = area.rect.height;
      const across = Math.max(1, Math.floor(w / (planned * 1.1)));
      const pileWidth = across * planned * 1.1;
      const pileHeight = Math.ceil(fresh.length / across) * planned * 1.2;
      const right = animate ? -2 * w + pileWidth / 2 : pileWidth;
      let beneath = 0;
      for (let i = 0; i < heap.world.count; i++) {
        const x = heap.world.xAt(i);
        if (x < right + planned && x > right - pileWidth - planned) {
          beneath = Math.min(beneath, heap.world.yAt(i));
        }
      }
      const bottom = animate
        ? Math.min(-2 * w - 2 * h + pileHeight / 2, right - pileWidth - planned, beneath - 2 * planned)
        : -planned / 2;
      fresh.forEach((id, k) => {
        const row = Math.floor(k / across);
        world.add(
          id,
          right - planned / 2 - (k % across) * planned * 1.1 - (row % 2 === 0 ? 0 : planned * 0.55),
          bottom - planned / 2 - row * planned * 1.2,
        );
      });
      world.plan(planned, animate, now);
      // While the system asks for less motion, each heap is shown at rest.
      if (still) heap.world.settle();
    }

    // Every job on the board, where it is now, going where it goes.
    const next = new Map<number, Ball>();
    for (const token of boardTokens(steadied)) {
      const ball = this.#balls.get(token.id);
      const pool = queuedIn.get(token.id);
      if (pool !== undefined) {
        const size = this.#heaps.get(pool)!.world.diameter;
        next.set(token.id, {
          token,
          motion: ball?.motion ?? { x: 0, y: 0, vx: 0, vy: 0, t: 0 },
          heap: pool,
          target: { x: 0, y: 0 },
          steering: false,
          supported: false,
          size,
          sizeFrom: size,
          sizeTo: size,
          sizeAt: -Infinity,
          arrivedAt: null,
        });
        continue;
      }
      const rect = layout.tokens.get(token.id);
      if (rect === undefined) continue;
      const target = { x: rect.x + rect.width / 2, y: rect.y + rect.height / 2 };
      const from = freed.get(token.id) ?? ball?.motion;
      if (from === undefined || !animate) {
        next.set(token.id, {
          token,
          motion: { x: target.x, y: target.y, vx: 0, vy: 0, t: 0 },
          heap: null,
          target,
          steering: false,
          supported: true,
          size: rect.width,
          sizeFrom: rect.width,
          sizeTo: rect.width,
          sizeAt: -Infinity,
          arrivedAt: animate ? now : null,
        });
        continue;
      }
      // A ball changes size only when its place does.
      const resized = ball === undefined || ball.heap !== null || ball.sizeTo !== rect.width;
      const size = ball ? this.#sizeOf(ball, now) : rect.width;
      const steering = (ball?.steering ?? false) || from.x !== target.x || from.y !== target.y;
      const restarting = steering && (ball === undefined || ball.target.x !== target.x ||
        ball.target.y !== target.y || freed.has(token.id));
      next.set(token.id, {
        token,
        motion: restarting ? { ...from, t: 0 } : from,
        heap: null,
        target,
        steering,
        supported: restarting ? Math.hypot(from.vx, from.vy) < 5 : ball?.supported ?? true,
        size,
        sizeFrom: resized ? size : ball.sizeFrom,
        sizeTo: rect.width,
        sizeAt: resized ? now : ball.sizeAt,
        arrivedAt: ball?.arrivedAt ?? null,
      });
    }
    // A job whose end was delivered leaves showing how it ended; one gone for
    // another reason simply goes, as does one still out of sight above its
    // heap.
    const { width: boardWidth, height: boardHeight } = this.#size();
    for (const [id, ball] of this.#balls) {
      if (next.has(id)) continue;
      const ended = outcome(id);
      const from = freed.get(id) ?? (ball.heap === null ? ball.motion : undefined);
      if (!animate || ended === undefined || from === undefined || unseen.has(id)) continue;
      const motion = { ...from, t: 0 };
      const size = this.#sizeOf(ball, now);
      this.#gone.push({
        motion,
        leaving: startLeaving(
          motion,
          size,
          ended,
          boardWidth,
          boardHeight,
          BOARD_INSET,
          Math.max(BOARD_INSET, boardWidth - BOARD_INSET),
        ),
        run: ball.token.runId,
        title: runTitle(ball.token),
        ringX: motion.x,
        ringY: motion.y,
      });
    }
    this.#balls = next;
    this.#restyle(animate, now);
    this.#drawChrome();
    this.#describeRuns(steadied);
    this.#name();
    this.#request();
  }

  /**
   * Helper for `show()` and `#tick()`, which changes each slot from how it
   * looks `now`, or, new to the board, from empty, to how it is to look,
   * over time if to `animate`. A slot whose job's ball has settled in it
   * shows nothing from then on, at once, since the ball covers it. One that
   * shows another machine than it does now empties first, unless its new
   * look is empty.
   */
  #restyle(animate: boolean, now: number): void {
    const looks = new Map<string, SlotChange>();
    for (const { slot } of this.#layout?.slots ?? []) {
      const ball = slot.job === null ? undefined : this.#balls.get(slot.job.id);
      const covered = ball !== undefined && this.#settled(ball, now);
      const to = { look: covered ? BLANK : RunnersView.#look(slot), machine: slot.machine };
      const was = this.#looks.get(slot.id) ?? { path: [FREE], at: now };
      const last = was.path[was.path.length - 1];
      if (animate && last.machine === to.machine && RunnersView.#same(last.look, to.look)) {
        looks.set(slot.id, was);
      } else if (!animate || covered) {
        looks.set(slot.id, { path: [to], at: now });
      } else {
        const from = RunnersView.#shownAt(was, now);
        const replaced = from.machine !== null && from.machine !== to.machine && !RunnersView.#same(to.look, FREE.look);
        looks.set(slot.id, { path: replaced ? [from, FREE, to] : [from, to], at: now });
      }
    }
    this.#looks = looks;
  }

  /**
   * Helper for the methods that move and draw the balls, which returns
   * whether `ball` has come to rest in its place at its full size `now`.
   */
  #settled(ball: Ball, now: number): boolean {
    return ball.heap === null && !ball.steering && now - ball.sizeAt >= 0.7 &&
      (ball.arrivedAt === null || now - ball.arrivedAt >= 0.7);
  }

  /**
   * Helper for the methods that move and draw the balls, which returns the
   * time, in seconds, as the frames are drawn.
   */
  #now(): number {
    return performance.now() / 1000;
  }

  /**
   * Helper for the methods that lay out and draw the board, which returns
   * how big it is laid out: `BOARD_WIDTH` across, and as tall as the board
   * is for that width, whatever size the page shows it at.
   */
  #size(): { width: number; height: number } {
    const board = this.#elements.board;
    if (board.clientWidth === 0) return { width: BOARD_WIDTH, height: BOARD_WIDTH * 10 / 13 };
    return { width: BOARD_WIDTH, height: board.clientHeight * BOARD_WIDTH / board.clientWidth };
  }

  /**
   * Helper for the methods that draw the board and find what is under the
   * pointer, which returns how many pixels of the page a pixel of the board
   * as laid out takes.
   */
  #scale(): number {
    const width = this.#elements.board.clientWidth;
    return width === 0 ? 1 : width / BOARD_WIDTH;
  }

  /** Helper for `show()`, which returns what measures text on the board. */
  #measure(): (text: string, style: TextStyle) => number {
    const context = this.#elements.chrome.getContext("2d")!;
    return (text, style) => {
      context.font = RunnersView.#font(style);
      return context.measureText(text).width;
    };
  }

  /** Helper for the drawing methods, which returns the size `ball` is now. */
  #sizeOf(ball: Ball, now: number): number {
    if (ball.heap !== null) return this.#heaps.get(ball.heap)?.world.diameter ?? ball.size;
    const part = Math.min(1, (now - ball.sizeAt) / 0.7);
    const eased = part < 0.5 ? 2 * part * part : 1 - 2 * (1 - part) * (1 - part);
    return ball.sizeFrom + (ball.sizeTo - ball.sizeFrom) * eased;
  }

  /** Helper for the methods that change what is drawn, which asks for a frame. */
  #request(): void {
    if (this.#frame !== 0) return;
    this.#frame = requestAnimationFrame(() => this.#tick());
  }

  /**
   * Helper for `#request()`, which moves everything that moves by the time
   * since the last frame, at most a fifteenth of a second, draws the balls,
   * and asks for another frame while anything moves.
   */
  #tick(): void {
    this.#frame = 0;
    const now = this.#now();
    const elapsed = this.#clock === 0 ? 0 : Math.min(1 / 15, now - this.#clock);
    this.#clock = now;
    let moving = false;
    for (const heap of this.#heaps.values()) {
      if (heap.world.advance(elapsed)) moving = true;
    }
    const steps = Math.floor((elapsed + this.#carry) / FLIGHT_STEP);
    this.#carry = elapsed + this.#carry - steps * FLIGHT_STEP;
    for (const ball of this.#balls.values()) {
      if (ball.steering) {
        for (let i = 0; i < steps && ball.steering; i++) {
          ball.steering = !steerStep(ball.motion, ball.target, ball.supported);
        }
      }
      if (ball.heap === null && !this.#settled(ball, now)) moving = true;
    }
    // A slot whose ball has just settled in it empties.
    this.#restyle(true, now);
    this.#gone = this.#gone.filter((gone) => {
      for (let i = 0; i < steps; i++) {
        if (leaveStep(gone.motion, gone.leaving)) return false;
      }
      return true;
    });
    if (this.#gone.length > 0) moving = true;
    // The slots are drawn again while any had yet to finish changing its look
    // when they were last drawn.
    const ends = [...this.#looks.values()].map((change) => change.at + SLOT_CHANGE_S * (change.path.length - 1));
    if (ends.some((end) => end > this.#chromeAt)) this.#drawChrome();
    if (ends.some((end) => end > now)) moving = true;
    this.#drawBalls(now);
    if (moving) this.#request();
    else this.#clock = 0;
  }

  /**
   * Helper for `#tick()`, which draws every ball: those in heaps clipped to
   * their pools' rounded boxes, out of sight until half past their heaps'
   * left sides, and the rest over everything; and, above them, those leaving,
   * outlined in the color of how their jobs ended, with a mark to match.
   */
  #drawBalls(now: number): void {
    const scale = devicePixelRatio * this.#scale();
    const renderer = this.#renderer;
    const poolRects = new Map(this.#layout?.pools.map((pool) => [pool.id, pool.rect]) ?? []);
    for (const [pool, heap] of this.#heaps) {
      const rect = poolRects.get(pool);
      const clip = rect === undefined
        ? null
        : { x: rect.x, y: rect.y, width: rect.width, height: rect.height, radius: 10 };
      const r = heap.world.diameter / 2;
      const x0 = heap.rect.x;
      const y0 = heap.rect.y;
      for (let i = 0; i < heap.world.count; i++) {
        const x = heap.world.xAt(i);
        if (x < 0) continue;
        const ball = this.#balls.get(heap.world.idAt(i))!;
        const { color, generation } = this.#colors.color(ball.token.runId);
        renderer.add(x0 + x, y0 + heap.world.yAt(i), r, color, generation, clip);
      }
    }
    for (const ball of this.#balls.values()) {
      if (ball.heap !== null) continue;
      let r = this.#sizeOf(ball, now) / 2;
      if (ball.arrivedAt !== null) {
        const part = Math.min(1, (now - ball.arrivedAt) / 0.7);
        r *= 0.1 + 0.9 * (1 - (1 - part) * (1 - part));
      }
      const { color, generation } = this.#colors.color(ball.token.runId);
      renderer.add(ball.motion.x, ball.motion.y, r, color, generation, null);
    }
    const { width, height } = this.#size();
    renderer.draw(width, height, scale);
    if (this.#gone.length === 0 && !this.#effectsDrawn) return;
    const canvas = this.#elements.effects;
    if (canvas.width !== Math.round(width * scale) || canvas.height !== Math.round(height * scale)) {
      canvas.width = Math.round(width * scale);
      canvas.height = Math.round(height * scale);
    }
    const context = canvas.getContext("2d")!;
    context.setTransform(scale, 0, 0, scale, 0, 0);
    context.clearRect(0, 0, width, height);
    this.#effectsDrawn = this.#gone.length > 0;
    for (const gone of this.#gone) {
      const { leaving, motion } = gone;
      const t = motion.t;
      const swelled = LEAVE * 0.15;
      let grow = t < swelled
        ? 1 + 0.3 * t / swelled
        : t < leaving.pause
        ? 1.3 - 0.3 * (t - swelled) / (leaving.pause - swelled)
        : 1;
      let alpha = 1;
      if (leaving.outcome === "neither" && t >= leaving.pause) {
        const part = Math.min(1, (t - leaving.pause) / 1.5);
        grow = 1 + 1.4 * part;
        alpha = 1 - part;
      }
      const size = leaving.diameter * grow;
      const color = OUTCOME_COLORS[leaving.outcome];
      const run = this.#colors.color(gone.run);
      context.globalAlpha = alpha;
      context.fillStyle = run.color;
      context.fill(BallRenderer.path(motion.x, motion.y, size / 2, run.generation));
      context.beginPath();
      context.arc(motion.x, motion.y, size / 2, 0, 2 * Math.PI);
      context.lineWidth = Math.max(1.5, size * 0.16);
      context.strokeStyle = color;
      context.stroke();
      context.fillStyle = RunColors.ink(run.color);
      context.font = `900 ${size * 0.62}px -apple-system,Segoe UI,Roboto,sans-serif`;
      context.textAlign = "center";
      context.textBaseline = "middle";
      const mark = leaving.outcome === "passed" ? "✓" : leaving.outcome === "failed" ? "✕" : "–";
      // Outlined in the ball's color, the mark shows over a pattern's holes.
      context.strokeStyle = run.color;
      context.lineWidth = size * 0.16;
      context.lineJoin = "round";
      context.strokeText(mark, motion.x, motion.y);
      context.fillText(mark, motion.x, motion.y);
      context.globalAlpha = 1;
      if (leaving.outcome === "failed" && t >= leaving.pause && t < LEAVE + leaving.pause) {
        // The ring a failure leaves where its job ended spreads and fades.
        const part = 1 - (1 - (t - leaving.pause) / LEAVE) ** 2;
        context.globalAlpha = 1 - part;
        context.beginPath();
        context.arc(gone.ringX, gone.ringY, leaving.diameter / 2 * (1 + 2.5 * part), 0, 2 * Math.PI);
        context.lineWidth = 1.5;
        context.strokeStyle = color;
        context.stroke();
        context.globalAlpha = 1;
      }
    }
  }

  /**
   * Helper for `show()`, which draws afresh everything but the balls: the
   * pools, boxes and slots, and the words, in the page's colors.
   */
  #drawChrome(): void {
    const layout = this.#layout;
    if (layout === undefined) return;
    const canvas = this.#elements.chrome;
    const { width, height } = this.#size();
    const scale = devicePixelRatio * this.#scale();
    if (canvas.width !== Math.round(width * scale) || canvas.height !== Math.round(height * scale)) {
      canvas.width = Math.round(width * scale);
      canvas.height = Math.round(height * scale);
    }
    const context = canvas.getContext("2d")!;
    context.setTransform(1, 0, 0, 1, 0, 0);
    context.clearRect(0, 0, canvas.width, canvas.height);
    context.setTransform(scale, 0, 0, scale, 0, 0);
    const style = getComputedStyle(document.documentElement);
    const color = (name: string) => style.getPropertyValue(`--${name}`).trim();
    const text = color("text");
    const tint = (alpha: number) => {
      context.globalAlpha = alpha;
      context.fillStyle = text;
    };
    for (const pool of layout.pools) {
      tint(0.035);
      context.beginPath();
      context.roundRect(pool.rect.x, pool.rect.y, pool.rect.width, pool.rect.height, 10);
      context.fill();
    }
    for (const box of layout.boxes) {
      tint(0.05);
      context.beginPath();
      context.roundRect(box.x, box.y, box.width, box.height, 7);
      context.fill();
      context.globalAlpha = 1;
      context.strokeStyle = color("divider");
      context.lineWidth = 0.5;
      context.stroke();
    }
    // A machine whose runners are all out of service is striped across at 45
    // degrees by every stripe that reaches into its box, including a stripe
    // that starts past the box's right side and covers its bottom corner.
    // At that slant, a stripe's square ends reach the box's edges at the
    // stripe's full width. The box clips the stripes to its outline.
    const stripe = 15;
    for (const box of layout.outOfService) {
      context.save();
      context.lineCap = "square";
      context.lineWidth = stripe;
      context.beginPath();
      context.roundRect(box.x, box.y, box.width, box.height, 7);
      context.clip();
      context.beginPath();
      for (let x = box.x - box.height; x < box.x + box.width + stripe; x += 42) {
        context.moveTo(x, box.y + box.height);
        context.lineTo(x + box.height, box.y);
      }
      context.globalAlpha = 0.06;
      context.strokeStyle = text;
      context.stroke();
      context.restore();
    }
    context.globalAlpha = 1;
    // Each slot is drawn as it looks now, in its mix of the page's colors.
    const now = this.#now();
    this.#chromeAt = now;
    const tones = (["text", "text-muted", "text-faint", "failed"] as const).map((name) => ({
      name,
      channels: rgb(name === "failed" ? OUTCOME_COLORS.failed : color(name)),
    }));
    for (const { slot, rect } of layout.slots) {
      const change = this.#looks.get(slot.id);
      const look = change === undefined ? RunnersView.#look(slot) : RunnersView.#shownAt(change, now).look;
      // The ring and marks are as opaque as the look's colors weigh in all.
      const weight = tones.reduce((sum, { name }) => sum + look[name], 0);
      if (weight === 0) continue;
      const tone = `#${
        [0, 1, 2].map((channel) => {
          const value = tones.reduce((sum, { name, channels }) => sum + channels[channel] * look[name], 0);
          return Math.round(value / weight).toString(16).padStart(2, "0");
        }).join("")
      }`;
      const x = rect.x + rect.width / 2;
      const y = rect.y + rect.height / 2;
      const r = rect.width / 2 - 0.5;
      context.globalAlpha = weight;
      context.strokeStyle = tone;
      context.fillStyle = tone;
      context.lineWidth = 1;
      context.beginPath();
      context.arc(x, y, r, 0, 2 * Math.PI);
      // A dotted ring's dots and gaps are about two pixels long each, and as
      // it becomes solid, its dots grow to close the gaps.
      if (look.dotted > 0) {
        const period = 2 * Math.PI * r / Math.max(4, 2 * Math.round(Math.PI * r / 4));
        context.setLineDash([period * (1 - look.dotted / 2), period * look.dotted / 2]);
      }
      context.stroke();
      context.setLineDash([]);
      if (look.dot > 0) {
        context.beginPath();
        context.arc(x, y, Math.max(1, rect.width / 8) * look.dot, 0, 2 * Math.PI);
        context.fill();
      }
      const inset = rect.width / 3;
      const left = rect.x + inset;
      const right = rect.x + rect.width - inset;
      const top = rect.y + inset;
      const bottom = rect.y + rect.height - inset;
      const lines = (part: number, segments: readonly (readonly number[])[]) => {
        if (part <= 0) return;
        context.globalAlpha = weight * part;
        context.beginPath();
        for (const [x0, y0, x1, y1] of segments) {
          context.moveTo(x0, y0);
          context.lineTo(x1, y1);
        }
        context.stroke();
      };
      lines(look.slash, [[rect.x + 4, rect.y + 4, rect.x + rect.width - 4, rect.y + rect.height - 4]]);
      lines(look.cross, [[left, top, right, bottom], [right, top, left, bottom]]);
      if (look.question > 0) {
        context.globalAlpha = weight * look.question;
        context.font = `700 ${rect.width * 0.6}px -apple-system,Segoe UI,Roboto,sans-serif`;
        context.textAlign = "center";
        context.textBaseline = "middle";
        context.fillText("?", x, y);
      }
      if (look.label > 0 && slot.label !== "" && layout.size >= 12) {
        context.globalAlpha = look.label;
        context.font = RunnersView.#font("slot");
        const fits = context.measureText(slot.label).width <= layout.size;
        context.fillStyle = color("text-faint");
        context.textAlign = "center";
        context.textBaseline = "middle";
        context.fillText(fits ? slot.label : slot.label.slice(0, 1), x, y);
      }
    }
    context.globalAlpha = 1;
    context.textAlign = "left";
    context.textBaseline = "top";
    for (const item of layout.texts) {
      context.font = RunnersView.#font(item.style);
      context.fillStyle = item.style === "heading"
        ? text
        : item.style === "warning"
        ? OUTCOME_COLORS.failed
        : color("text-muted");
      let line = item.text;
      if (context.measureText(line).width > item.rect.width) {
        // The longest start of the text that fits with an ellipsis after it.
        let fits = 0;
        let over = line.length;
        while (over - fits > 1) {
          const middle = (fits + over) >> 1;
          if (context.measureText(`${line.slice(0, middle)}…`).width <= item.rect.width) fits = middle;
          else over = middle;
        }
        line = fits > 0 ? `${line.slice(0, fits)}…` : "";
      }
      context.fillText(line, item.rect.x, item.rect.y + 1);
    }
  }

  /**
   * Helper for `show()`, which lists each run on the board in its color, in
   * alphabetical order, with how many of its jobs show.
   */
  #describeRuns(board: Board): void {
    const entries = [...board.runs].sort((a, b) =>
      a.title.localeCompare(b.title, undefined, { numeric: true }) || (a.id < b.id ? -1 : 1)
    );
    const legend = this.#elements.legend;
    legend.replaceChildren();
    if (entries.length === 0) {
      const empty = document.createElement("div");
      empty.className = "empty";
      empty.setAttribute("role", "listitem");
      empty.textContent = "No jobs on the board.";
      legend.append(empty);
    }
    for (const entry of entries) {
      const line = document.createElement("div");
      line.className = "run";
      line.setAttribute("role", "listitem");
      const dot = document.createElement("span");
      dot.className = "swatch";
      RunnersView.paintSwatch(dot, this.#colors.color(entry.id));
      // Each line links to its run on GitHub, so that a keyboard reaches every
      // run on the board.
      const title = document.createElement("a");
      title.href = entry.url;
      title.target = "_blank";
      title.rel = "noopener";
      title.className = "title";
      title.textContent = entry.title;
      title.title = entry.title;
      const jobs = document.createElement("span");
      jobs.className = "jobs";
      jobs.textContent = counted(entry.jobs, "job");
      line.append(dot, title, jobs);
      legend.append(line);
    }
  }

  /** Helper for the pointer listeners, which returns where `event` is on the board. */
  #local(event: MouseEvent): { x: number; y: number } {
    const { left, top } = this.#origin();
    const scale = this.#scale();
    return { x: (event.clientX - left) / scale, y: (event.clientY - top) / scale };
  }

  /**
   * Helper for the methods that place things in the window, which returns
   * where the board's inside, within its border, is in the window.
   */
  #origin(): { left: number; top: number } {
    const board = this.#elements.board;
    const rect = board.getBoundingClientRect();
    return { left: rect.left + board.clientLeft, top: rect.top + board.clientTop };
  }

  /** Helper for the pointer listeners, which returns the job whose ball is at `point`. */
  #tokenAt(point: { x: number; y: number }): Token | undefined {
    const now = this.#now();
    for (const heap of this.#heaps.values()) {
      const r = heap.world.diameter / 2 + 1;
      for (let i = 0; i < heap.world.count; i++) {
        const x = heap.world.xAt(i);
        // A ball above its pool's box, which clips it, is out of sight.
        if (x < 0 || heap.world.yAt(i) < 0) continue;
        if (Math.hypot(heap.rect.x + x - point.x, heap.rect.y + heap.world.yAt(i) - point.y) <= r) {
          return this.#balls.get(heap.world.idAt(i))?.token;
        }
      }
    }
    for (const ball of this.#balls.values()) {
      if (ball.heap !== null) continue;
      const r = this.#sizeOf(ball, now) / 2 + 1;
      if (Math.hypot(ball.motion.x - point.x, ball.motion.y - point.y) <= r) return ball.token;
    }
    return undefined;
  }

  /**
   * Helper for the methods that change what is under the pointer, which
   * names it, in a bubble beside the pointer: a job, a runner's slot, or a
   * free place.
   */
  #name(): void {
    const tooltip = this.#elements.tooltip;
    const point = this.#pointer;
    const token = point === null ? undefined : this.#tokenAt(point);
    const words = point === null ? undefined : this.#words(point, token);
    if (point === null || words === undefined) {
      tooltip.hidden = true;
      this.#elements.board.style.cursor = "";
      return;
    }
    tooltip.textContent = words;
    if (token) {
      const swatch = document.createElement("span");
      swatch.className = "swatch";
      RunnersView.paintSwatch(swatch, this.#colors.color(token.runId));
      tooltip.prepend(swatch);
    }
    tooltip.hidden = false;
    // The tooltip is placed in the page's pixels, beside the pointer.
    const board = this.#elements.board;
    const scale = this.#scale();
    const x = point.x * scale;
    const y = point.y * scale;
    const box = tooltip.getBoundingClientRect();
    tooltip.style.left = `${Math.min(x + 12, board.clientWidth - box.width - 4)}px`;
    tooltip.style.top = `${y + 16 + box.height > board.clientHeight ? y - box.height - 8 : y + 16}px`;
    this.#elements.board.style.cursor = token ? "pointer" : "";
  }

  /** Helper for `#name()`, which returns what is at `point`, where `token`'s ball is if any, in words. */
  #words(point: { x: number; y: number }, token: Token | undefined): string | undefined {
    if (token) {
      // A job's ball covers its slot, so it says too what is wrong with the
      // slot's runner, if anything.
      const slot = this.#layout?.slots.find((entry) => entry.slot.job?.id === token.id)?.slot;
      const wrong = slot !== undefined && (slot.outOfService || !slot.online);
      return RunnersView.describe(token, Date.now()) + (wrong ? `\n${slot.name}: ${RunnersView.#doing(slot)}` : "");
    }
    const slot = this.#layout?.slots.find(({ rect }) =>
      point.x >= rect.x && point.x <= rect.x + rect.width && point.y >= rect.y &&
      point.y <= rect.y + rect.height
    )?.slot;
    if (slot === undefined) return undefined;
    return `${slot.name}: ${RunnersView.#doing(slot)}${RunnersView.#howLong(slot, Date.now())}`;
  }

  /**
   * Helper for `#words()`, which returns how long a slot's machine has done
   * what it does, as words to follow what it does, or nothing when the board
   * does not know.
   */
  static #howLong({ since }: Slot, now: number): string {
    if (since === null) return "";
    return ` for ${since.earlier ? "at least " : ""}${RunnersView.duration(now - since.at)}`;
  }

  /**
   * Returns what a job's ball says when pointed at: its run, which job it
   * is, and how long it has been running, and where, or how long it has
   * waited, and for what labels.
   */
  static describe(token: Token, now: number): string {
    const how = token.running ? `Running on ${token.runner ?? "a runner"}` : "Queued";
    const since = token.since === null ? "" : ` for ${RunnersView.duration(now - token.since)}`;
    const lines = [runTitle(token), token.job, how + since];
    if (!token.running) {
      lines.push(token.labels.length ? `for a runner labeled ${token.labels.join(", ")}` : "for any runner");
    }
    return lines.join("\n");
  }

  /**
   * Paints `swatch`, a round element, as a ball of `color` is drawn, as
   * `BallRenderer.path()` describes, with the page showing through the
   * pattern's holes.
   */
  static paintSwatch(swatch: HTMLElement, { color, generation }: RunColor): void {
    swatch.style.background = [
      color,
      `radial-gradient(circle closest-side, transparent 50%, ${color} 50%)`,
      `linear-gradient(to right, ${color} 50%, transparent 50%)`,
      `conic-gradient(from 270deg, ${color} 0 25%, transparent 0 50%, ${color} 0 75%, transparent 0)`,
    ][Math.min(generation, 3)];
    // The ring is a tenth of the ball's width, or a pixel, and a swatch is
    // no more than ten pixels wide.
    swatch.style.boxShadow = generation >= 2 ? `inset 0 0 0 1px ${color}` : "";
  }

  /** Returns a length of time in its largest unit: 40s, 4m, 2h, 3d. */
  static duration(milliseconds: number): string {
    const seconds = Math.max(0, Math.floor(milliseconds / 1000));
    return seconds < 60
      ? `${seconds}s`
      : seconds < 3600
      ? `${Math.floor(seconds / 60)}m`
      : seconds < 86400
      ? `${Math.floor(seconds / 3600)}h`
      : `${Math.floor(seconds / 86400)}d`;
  }

  /**
   * Helper for `#restyle()` and `#drawChrome()`, which returns how `slot`
   * looks while no ball covers it. A ring is solid while a machine is there,
   * and dotted otherwise, as for a free place, a VM requested, or a runner
   * out of service. A dot in the middle is a VM that is not yet a runner: one
   * requested, or one booting. A runner is outlined most strongly, idle or
   * running a job whose ball is on its way; a VM booting, finishing, or
   * unknown less so, the last two around a cross or a question mark; and an
   * empty place, a VM requested, or a runner out of service least. An idle
   * runner of a machine and one out of service show their labels, and an
   * offline runner in service is red and crossed out.
   */
  static #look(slot: Slot): Look {
    if (!slot.online && !slot.outOfService) return { ...BLANK, failed: 1, slash: 1 };
    if (slot.outOfService) return { ...FREE.look, label: slot.job === null ? 1 : 0 };
    if (slot.job !== null) return { ...BLANK, text: 1 };
    switch (slot.occupant) {
      case "runner":
        return { ...BLANK, text: 1 };
      case "vm":
        return { ...BLANK, "text-muted": 1, dot: 1 };
      case "finishing":
        return { ...BLANK, "text-muted": 1, cross: 1 };
      case "unknown":
        return { ...BLANK, "text-muted": 1, question: 1 };
      case "requested":
        return { ...FREE.look, dot: 1 };
      case null:
        return slot.place ? FREE.look : { ...BLANK, text: 1, label: 1 };
    }
  }

  /**
   * Helper for `show()` and `#drawChrome()`, which returns how a slot changing
   * as `change` says looks `now`, eased in and out along each leg, and the
   * machine it shows while it does: that of either end of the leg it is on.
   */
  static #shownAt({ path, at }: SlotChange, now: number): Shown {
    const legs = path.length - 1;
    const part = Math.min(legs, Math.max(0, (now - at) / SLOT_CHANGE_S));
    const leg = Math.min(legs - 1, Math.floor(part));
    if (leg < 0) return path[0];
    const [a, b] = [path[leg], path[leg + 1]];
    const t = part - leg;
    const eased = t * t * (3 - 2 * t);
    const look = { ...a.look };
    for (const name of LOOK_PARTS) look[name] = a.look[name] + (b.look[name] - a.look[name]) * eased;
    return { look, machine: t === 1 ? b.machine : a.machine ?? b.machine };
  }

  /** Helper for `show()`, which returns whether `a` and `b` look the same. */
  static #same(a: Look, b: Look): boolean {
    return LOOK_PARTS.every((name) => a[name] === b[name]);
  }

  /** Helper for `#words()`, which returns what a slot's runner is doing. */
  static #doing(slot: Slot): string {
    if (slot.outOfService) {
      return ["out of service", slot.online ? "" : "offline", slot.job === null ? "" : "finishing a job"]
        .filter((part) => part !== "").join(", ");
    }
    if (!slot.online) return "offline";
    if (slot.job !== null) return "running a job";
    if (slot.occupant === "vm") return "VM starting up";
    if (slot.occupant === "finishing") return "VM finishing";
    if (slot.occupant === "unknown") return "job status unknown";
    if (slot.occupant === "requested") return "VM requested";
    return slot.place && slot.occupant === null ? "free" : "idle";
  }

  /** Helper for the drawing methods, which returns the font of `style`. */
  static #font(style: TextStyle): string {
    const family = "-apple-system,Segoe UI,Roboto,sans-serif";
    switch (style) {
      case "heading":
        return `600 12px ${family}`;
      case "count":
        return `500 10px ui-monospace,Menlo,monospace`;
      case "slot":
        return `500 7px ${family}`;
      default:
        return `10px ${family}`;
    }
  }
}

/**
 * Shows `trouble` on the status line of `elements`: whether the relay is
 * connected, and, when any requests to GitHub's API failed recently, how many,
 * with what the latest was when pointed at.
 */
export function showTrouble(elements: RunnersElements, trouble: Trouble): void {
  elements.status.hidden = false;
  elements.relay.classList.toggle("silent", trouble.silent);
  elements.relay.textContent = trouble.silent ? "relay silent" : "relay";
  elements.relay.title = trouble.silent
    ? "The GitHub webhook relay has fallen silent, so jobs may have started or ended unseen."
    : "Connected to the GitHub webhook relay. Each bar is a recent delivery, as tall as it was late after GitHub " +
      "made it, and the time beside them is how late the latest was. GitHub or the relay may be delivering " +
      "slowly, or the dashboard's clock may be wrong.";
  elements.failures.hidden = trouble.failures === 0;
  elements.failures.textContent = `${counted(trouble.failures, "failed GitHub request")} in the last ${
    FAILURE_WINDOW_MS / 60_000
  } minutes`;
  elements.failures.title = trouble.latest === null ? "" : `The latest: ${trouble.latest}`;
}

/**
 * Shows on the status line of `elements` how the controller of
 * `CONTROLLED_POOL` is, as `state` says: nothing when the dashboard follows
 * none, its name behind a green dot while all is well, and otherwise what is
 * wrong, behind a red dot, marked `bad`, when the dashboard is not connected to
 * the controller, its latest pass failed, or runners it did not register take
 * the fleet's jobs, and behind an orange one, marked `warn`, when it is not
 * connected to the relay, only observes, has fewer than
 * `CONTROLLER_REQUESTS_LOW` GitHub requests left, or made notes in its latest
 * pass, which the line names by the first note up to its first colon that a
 * space follows. Pointed at, it says more, with each note word for word.
 */
export function showController(elements: RunnersElements, state: ControllerState | null): void {
  const shown = elements.controller;
  shown.hidden = state === null;
  if (state === null) return;
  const { latest } = state;
  const time = latest?.at ?? null;
  const clock = time === null ? null : new Date(time).toLocaleTimeString();
  const stamp = clock === null ? "" : `${clock}: `;
  // A failure names the step the pass had reached, a colon and a space, and
  // why it failed.
  const failure = latest?.failure ?? null;
  const step = failure?.match(/^(.*?): (.*)$/s) ?? null;
  const failed = stamp + (step === null ? `${failure}` : `${step[1]} failed, ${step[2]}`);
  const rogue = latest?.rogue ?? 0;
  const left = latest?.requestsLeft ?? Infinity;
  const notes = latest?.notes ?? [];
  // Each thing that can be wrong, whether it is, whether it is serious, a
  // few words for the line, and a sentence for when the line is pointed at.
  const wrong = (state.connected
    ? [
      {
        is: failure !== null,
        serious: true,
        words: "failed",
        sentence: failed,
      },
      {
        is: rogue > 0,
        serious: true,
        words: `${counted(rogue, "rogue runner")} detected`,
        sentence: `${counted(rogue, "runner")} not registered by the controller can take the fleet's jobs.`,
      },
      {
        is: latest?.relay === false,
        serious: false,
        words: "GitHub stream lost",
        sentence: "The stream of GitHub's webhook deliveries is lost.",
      },
      {
        is: latest?.observing === true,
        serious: false,
        words: "observe-only mode",
        sentence: "Controller is in observe-only mode.",
      },
      {
        is: left < CONTROLLER_REQUESTS_LOW,
        serious: false,
        words: `${counted(left, "GitHub request")} left`,
        sentence: `${counted(left, "request")} ${left === 1 ? "is" : "are"} left of the GitHub allowance for this hour.`,
      },
      {
        // Each note says what is amiss, a colon and a space, and the detail.
        is: notes.length > 0,
        serious: false,
        words: notes[0]?.split(": ", 1)[0] ?? "",
        sentence: notes.join("\n"),
      },
    ]
    : [{
      is: true,
      serious: true,
      words: "not connected",
      sentence: `Not connected.${clock === null ? "" : `\n${stamp}Last report`}`,
    }]).filter((item) => item.is);
  const bad = wrong.some((item) => item.serious);
  shown.classList.toggle("bad", bad);
  shown.classList.toggle("warn", wrong.length > 0 && !bad);
  shown.textContent = wrong.length === 0
    ? `${CONTROLLED_POOL} controller`
    : `${CONTROLLED_POOL} controller: ${wrong.map((item) => item.words).join(", ")}`;
  shown.title = wrong.length === 0 ? `${stamp}Success` : wrong.map((item) => item.sentence).join("\n");
}

/**
 * Shows on the status line of `elements` that a delivery arrived `latency`
 * milliseconds after GitHub made it: a bar at the right of the chart, as tall
 * as the delivery was late up to `LATENCY_TOP_MS`, that moves across the
 * chart and off it over `LATENCY_SHOWN_MS`, and how late it was, beside the
 * chart, in the warning color when it was later than `LATENCY_LATE_MS`, that
 * fades away as its bar crosses the chart. The browser moves and fades them
 * without the page drawing anything between deliveries. While the system
 * asks for reduced motion, there are no bars.
 */
export function showLatency(elements: RunnersElements, latency: number): void {
  if (!matchMedia("(prefers-reduced-motion: reduce)").matches) {
    // Each bar is at the right of a track as wide as the chart, and the track
    // moves its own width to the left.
    const track = document.createElement("span");
    const bar = document.createElement("i");
    bar.style.height = `${Math.min(latency, LATENCY_TOP_MS) / LATENCY_TOP_MS * 100}%`;
    track.append(bar);
    elements.chart.append(track);
    track.animate([{ transform: "translateX(0)" }, { transform: "translateX(-100%)" }], LATENCY_SHOWN_MS)
      .finished.then(() => track.remove(), () => track.remove());
  }
  // Whole seconds from ten, as a tenth then says nothing.
  const tenths = (latency / 1000).toFixed(1);
  elements.latency.textContent = tenths.length > 3 ? `${Math.round(latency / 1000)}s` : `${tenths}s`;
  elements.latency.classList.toggle("late", latency > LATENCY_LATE_MS);
  const [fading] = elements.latency.getAnimations();
  if (fading === undefined) {
    elements.latency.animate([{ opacity: 1 }, { opacity: 1, offset: 0.2 }, { opacity: 0 }], {
      duration: LATENCY_SHOWN_MS,
      fill: "forwards",
    });
  } else {
    fading.currentTime = 0;
    fading.play();
  }
}

/** The end of the server's socket that the runners page reads. */
export interface PageSocket {
  addEventListener(type: "message", listener: (event: MessageEvent) => void): void;
  addEventListener(type: "close", listener: () => void): void;
  send(data: string): void;
  close(): void;
}

/**
 * Opens a WebSocket to `url`, and resolves with it once it is open, so that
 * it can be sent to at once, or rejects if it closes first.
 */
export function openedSocket(url: string): Promise<WebSocket> {
  return new Promise((resolve, reject) => {
    const socket = new WebSocket(url);
    socket.addEventListener("open", () => resolve(socket), { once: true });
    socket.addEventListener("close", () => reject(new Error(`the socket at ${url} closed before it opened`)), {
      once: true,
    });
  });
}

/**
 * How often the runners page looks at its socket, and how long a socket may
 * carry nothing, the server's tick being fifteen seconds, before the page
 * takes it for dead.
 */
export const SOCKET_CHECK_MS = 15_000;

/**
 * Connects the runners page to the server's socket at `url`, each socket opened
 * by `openSocket`, which resolves once the socket is open, and shows the board
 * in `elements` as each message it receives changes it, starting afresh with
 * the first snapshot. A page served by another version of the server than
 * `version` reloads. While no socket is open, the badge says OFFLINE, the
 * status line is hidden, and the board shows no jobs and no runners, as nothing
 * says which jobs are queued or running or which runners are idle, and nothing
 * of what the controller of `CONTROLLED_POOL` reported; the next socket's
 * snapshot shows the board's pools, boxes and machines where they were before.
 * A socket that closes after carrying something is opened again at once. Every
 * `SOCKET_CHECK_MS`, as the main dashboard page checks its stream, the page
 * opens a socket if it has none, and gives up on one that has carried nothing
 * for three times that, as one left open after the computer slept or the
 * network moved does, or that has not finished opening in that time. `every`
 * runs those checks, and `now` tells the time in milliseconds. Throws for a
 * message it does not understand.
 */
export function followRunners(
  url: string,
  version: string,
  elements: RunnersElements,
  openSocket: (url: string) => PageSocket | Promise<PageSocket> = openedSocket,
  every: (check: () => void) => void = (check) => setInterval(check, SOCKET_CHECK_MS),
  now: () => number = Date.now,
): RunnersView {
  const view = new RunnersView(elements);
  const tracker = new JobTracker(now);
  let runners: readonly Runner[] = [];
  let larger: readonly LargerRunner[] = [];
  let controller: ControllerState | null = null;
  let shown = false;
  // How many kinds of job that ran lately the board last showed.
  let kinds = 0;
  let snapshotShown = false;
  // Whether the page holds a snapshot from the socket open now.
  let current = false;
  let pending = 0;
  // The socket open or opening, and when it last carried anything or started
  // opening; each attempt to open one is numbered, so that one given up on
  // that opens later is closed.
  let socket: PageSocket | "opening" | null = null;
  let receivedAt = 0;
  let attempts = 0;
  // What a delivery changes is shown with the next frame, so that many
  // deliveries arriving together are laid out once.
  const showSoon = () => {
    if (pending !== 0) return;
    pending = requestAnimationFrame(() => {
      pending = 0;
      show(false);
    });
  };
  const show = (afresh: boolean, regrow = false) => {
    cancelAnimationFrame(pending);
    pending = 0;
    const recent = tracker.recent();
    kinds = recent.length;
    const board = buildBoard(
      tracker.jobs.values(),
      runners,
      larger,
      RUNNER_MAXIMUMS,
      (runId) => tracker.pullRequest(runId),
      recent,
      // What the controller reported counts only while the dashboard is
      // connected to it: the latest pass that succeeded, so that one that
      // failed moves nothing.
      controller?.connected && controller.pass !== null ? { [CONTROLLED_POOL]: controller.pass } : {},
      (runner) => tracker.freed(runner),
    );
    view.show(board, (id) => tracker.outcome(id), afresh, regrow, current);
    shown = true;
  };
  // The badge says LIVE while the page is connected to the server, as the page
  // that arrived over a working connection does at first, and OFFLINE
  // otherwise.
  const live = (connected: boolean) => {
    elements.badge.textContent = connected ? "● LIVE" : "● OFFLINE";
    elements.badge.classList.toggle("offline", !connected);
  };
  // Without a socket the page knows nothing of the jobs, the runners or the
  // controller, so it shows none of them.
  const lost = (received: boolean) => {
    socket = null;
    current = false;
    tracker.forget();
    runners = [];
    larger = [];
    controller = null;
    elements.status.hidden = true;
    live(false);
    show(false);
    if (received) void connect();
  };
  const receive = (message: RunnersMessage) => {
    if (message.type === "snapshot") {
      if (message.version !== version) {
        location.reload();
        return;
      }
      tracker.restore(message.tracker);
      runners = message.runners;
      larger = message.larger;
      controller = message.controller;
      current = true;
      showTrouble(elements, message.trouble);
      showController(elements, controller);
      show(!snapshotShown, true);
      snapshotShown = true;
    } else if (message.type === "news") {
      if (tracker.take(message.news)) showSoon();
    } else if (message.type === "runners") {
      runners = message.runners;
      larger = message.larger;
      showSoon();
    } else if (message.type === "trouble") {
      showTrouble(elements, message.trouble);
    } else if (message.type === "controller") {
      controller = message.controller;
      showController(elements, controller);
      showSoon();
    } else if (message.type === "delivery") {
      // A hidden page draws no frames, so its bars would not cross the chart.
      if (!document.hidden) showLatency(elements, message.latency);
    } else if (message.type === "ping") {
      // A kind of job kept on the board leaves it once a day has passed,
      // which no news says.
      if (tracker.recent().length !== kinds) showSoon();
    } else {
      throw new Error("the dashboard sent a message the runners page does not understand");
    }
  };
  // The server reads GitHub only for a page someone can see.
  const tellVisible = (to: PageSocket) => {
    const message: PageMessage = { type: "visible", visible: !document.hidden };
    to.send(JSON.stringify(message));
  };
  document.addEventListener("visibilitychange", () => {
    if (socket !== null && socket !== "opening") tellVisible(socket);
  });
  const connect = async () => {
    const attempt = ++attempts;
    socket = "opening";
    receivedAt = now();
    let opened: PageSocket;
    try {
      opened = await openSocket(url);
    } catch {
      if (attempt === attempts) lost(false);
      return;
    }
    if (attempt !== attempts) {
      opened.close();
      return;
    }
    socket = opened;
    receivedAt = now();
    tellVisible(opened);
    let received = false;
    opened.addEventListener("message", (event) => {
      if (socket !== opened) return;
      received = true;
      receivedAt = now();
      live(true);
      receive(JSON.parse(String(event.data)));
    });
    opened.addEventListener("close", () => {
      if (socket === opened) lost(received);
    });
  };
  every(() => {
    if (socket === null) {
      void connect();
    } else if (now() - receivedAt > 3 * SOCKET_CHECK_MS) {
      const dead = socket;
      attempts++;
      lost(false);
      if (dead !== "opening") dead.close();
      void connect();
    }
  });
  new ResizeObserver(() => view.rescale()).observe(elements.board);
  addEventListener("dashboardthemechange", () => {
    if (shown) showSoon();
  });
  show(true);
  void connect();
  return view;
}

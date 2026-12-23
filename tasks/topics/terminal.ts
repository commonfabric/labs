/**
 * Runs a full-screen view on the terminal: takes the screen and the keys,
 * draws a frame whenever something changes or is still moving, writing only
 * the rows that differ from the last frame, and gives the terminal back
 * however the view ends.
 */

import { messageOf } from "./board.ts";
import { CSI, RESET, term } from "./tui/ansi.ts";

/** A full-screen view {@link show} runs. */
export interface View {
  /** What the view adds to taking the terminal and to giving it back. */
  readonly modes?: { take: string; give: string };

  /**
   * The frame for a terminal `columns` by `rows` at `now`: one string per
   * row, each of which moves to the start of its row and paints all of it.
   */
  frame(columns: number, rows: number, now: number): string[];

  /**
   * How long after `now` a frame drawn then differs from one drawn at
   * `now`, or `undefined` when none does until something happens.
   */
  nextFrame(now: number): number | undefined;

  /** Starts what the view follows, once it has the screen. */
  start(): void;

  /** Takes `bytes` typed, and says whether the person asked to end. */
  input(bytes: Uint8Array): boolean;

  /**
   * Finishes what the view keeps, once it has ended and while the screen
   * is still its own, giving up what it waits for once `abandon` settles:
   * when the person asks to end again, or the input ends.
   */
  close(abandon: Promise<void>): Promise<void>;
}

/** The signals that end a view, which would otherwise end the process. */
const ENDING_SIGNALS: readonly Deno.Signal[] = [
  "SIGINT",
  "SIGQUIT",
  "SIGTERM",
];

/** Fails unless standard input and output are a terminal to run `command` in. */
export function requireTerminal(command: string): void {
  if (!Deno.stdin.isTerminal() || !Deno.stdout.isTerminal()) {
    throw new Error(`Run ${command} in a terminal.`);
  }
}

/**
 * Shows the view `make` makes, given what draws a frame, on the whole
 * terminal, for `command`; returns once the person asks to end, the input
 * ends, or the process is asked to end, and the view has closed.
 */
export async function show(
  command: string,
  make: (redraw: () => void) => View,
): Promise<void> {
  requireTerminal(command);
  const encoder = new TextEncoder();
  function output(text: string) {
    const bytes = encoder.encode(text);
    for (let i = 0; i < bytes.length;) {
      i += Deno.stdout.writeSync(bytes.subarray(i));
    }
  }
  let previous: string[] = [];
  // Frames are drawn only once the terminal is taken, and until it is given
  // back.
  let taken = false;
  let given = false;
  // Once the terminal hangs up, nothing written to it arrives.
  let hungUp = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const ended = Promise.withResolvers<void>();
  const abandoned = Promise.withResolvers<void>();
  let failure: { error: unknown } | undefined;
  // What fails ends the view, which then waits for nothing.
  const fail = (error: unknown) => {
    failure ??= { error };
    abandoned.resolve();
    ended.resolve();
  };
  const draw = () => {
    clearTimeout(timer);
    if (!taken || given || hungUp || failure !== undefined) return;
    // A frame is drawn on a timer, a resize, or the view's asking as well
    // as on input, so a frame that cannot be drawn ends the view here,
    // where the terminal is still given back.
    try {
      const { columns, rows } = Deno.consoleSize();
      const now = Date.now();
      const frame = view.frame(columns, rows, now);
      output(frame.filter((line, i) => line !== previous[i]).join(""));
      previous = frame;
      const next = view.nextFrame(now);
      if (next !== undefined) timer = setTimeout(draw, next);
    } catch (error) {
      fail(error);
    }
  };
  const view = make(draw);
  const resize = () => {
    previous = [];
    draw();
  };
  let closing = false;
  const end = () => {
    if (closing) abandoned.resolve();
    ended.resolve();
  };
  const hangUp = () => {
    hungUp = true;
    end();
  };
  let thrown: { error: unknown } | undefined;
  const input = Deno.stdin.readable.getReader();
  Deno.stdin.setRaw(true);
  try {
    Deno.addSignalListener("SIGWINCH", resize);
    for (const signal of ENDING_SIGNALS) Deno.addSignalListener(signal, end);
    Deno.addSignalListener("SIGHUP", hangUp);
    // The alternate screen, no cursor, and no wrapping at the last column.
    output(
      term.enterAltScreen + term.hideCursor + `${CSI}?7l` +
        (view.modes?.take ?? ""),
    );
    taken = true;
    view.start();
    draw();
    // What is typed is read until the input ends, while the view finishes
    // too, so that asking to end again abandons what it waits for.
    (async () => {
      for (;;) {
        const { done, value } = await input.read();
        if (done) return;
        if (view.input(value)) end();
        else draw();
      }
    })().then(() => {
      // With no input left, no one can ask the view to stop waiting, so it
      // does not wait.
      abandoned.resolve();
      ended.resolve();
    }, fail);
    await ended.promise;
    closing = true;
    // The view finishes however the input ended.
    try {
      await view.close(abandoned.promise);
    } catch (error) {
      // Neither failure hides the other.
      throw failure === undefined ? error : together([failure.error, error]);
    }
    if (failure !== undefined) throw failure.error;
  } catch (error) {
    thrown = { error };
  }
  // The terminal is given back however the view ended.
  given = true;
  clearTimeout(timer);
  Deno.removeSignalListener("SIGWINCH", resize);
  for (const signal of ENDING_SIGNALS) Deno.removeSignalListener(signal, end);
  Deno.removeSignalListener("SIGHUP", hangUp);
  await input.cancel().catch(() => {});
  input.releaseLock();
  // Each step of giving the terminal back is tried whatever became of
  // the others, since a terminal that hung up may have gone or may still
  // be there.
  const problems: unknown[] = [];
  for (
    const step of [
      () => Deno.stdin.setRaw(false),
      () =>
        output(
          (view.modes?.give ?? "") + `${CSI}?7h` + RESET + term.showCursor +
            term.leaveAltScreen,
        ),
    ]
  ) {
    try {
      step();
    } catch (error) {
      problems.push(error);
    }
  }
  // What went wrong giving it back is said only when nothing else went
  // wrong first, and the terminal did not hang up.
  if (thrown !== undefined) throw thrown.error;
  if (!hungUp && problems.length > 0) throw together(problems);
}

/** `errors`, the one alone, or else all together, each saying what it says. */
function together(errors: unknown[]): unknown {
  return errors.length === 1
    ? errors[0]
    : new AggregateError(errors, errors.map(messageOf).join("\n"));
}

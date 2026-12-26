/** Tells a person about changes that wait, and asks before they are lost. */

import type { RowSession, WaitingActions } from "@commonfabric/lib-shell/row";

import { action, element } from "./controls.ts";

/** How long a change or a page waits before the page says so. */
export const SAY_SO_MS = 10_000;

/** How long the page uses one answer about a space. */
const KNOWN_MS = 2_000;

/** How long the notice waits for the name of a space. */
const NAME_MS = 1_000;

/** The space that changes wait for, as a person knows it. */
export interface Obstacle {
  /** Its identifier. Two spaces can have the same name. */
  space: string;

  name: string;

  /**
   * Whether the server cannot open the space now. Otherwise it is busy, or the
   * change reads an instance of another space that cannot be opened. The
   * server does not say which.
   */
  closed: boolean;
}

/** What the page can ask about a space, named by its identifier. */
interface Spaces {
  /** Whether the server cannot open it now. */
  closed(did: string): Promise<boolean>;

  /** Its name in the person's list of spaces, if it has one there. */
  name(did: string): Promise<string | undefined>;

  /** What to call it without that list, which a busy Home answers late. */
  shortName(did: string): string;
}

/**
 * Finds what a change to `space` waits for. A change can read the Home of the
 * person who made it, so a closed Home comes first.
 */
export async function findObstacle(
  space: string,
  home: string,
  spaces: Spaces,
): Promise<Obstacle> {
  const closed = await spaces.closed(home);
  if (closed || space === home) {
    return { space: home, name: "Your Home", closed };
  }
  const [isClosed, name] = await Promise.all([
    spaces.closed(space),
    soon(spaces.name(space)),
  ]);
  return {
    space,
    closed: isClosed,
    name: "“" + (name || spaces.shortName(space)) + "”",
  };
}

/** Returns what `answer` gives within `NAME_MS`, or nothing. */
async function soon<T>(answer: Promise<T>): Promise<T | undefined> {
  const late = Promise.withResolvers<undefined>();
  const timer = setTimeout(late.resolve, NAME_MS);
  try {
    return await Promise.race([answer, late.promise]);
  } finally {
    clearTimeout(timer);
  }
}

/** The changes that wait for one space. */
interface Group {
  obstacle: Obstacle;
  count: number;

  /** The change that has waited longest, and when it began to. */
  oldest: string;
  since: number;
}

/** The sentence about one group, and the button that discards its oldest. */
interface Line {
  root: HTMLElement;
  text: HTMLElement;
  button: HTMLButtonElement;
  oldest: string;
}

/** What a person reads about `count` changes that wait for a space. */
export function waitingText({ name, closed }: Obstacle, count: number) {
  return name +
    (closed
      ? " cannot be opened now. "
      : " is busy or waits for another space. ") +
    (count === 1
      ? "1 change is not saved yet."
      : count + " changes are not saved yet.");
}

/**
 * Shows a notice in `place()` while changes have waited for `quietMs`.
 * `obstacle` says what the changes to a space wait for. It returns nothing
 * while the page has no connection, and there is no notice then. The returned
 * function ends this.
 */
export function showWaiting(
  session: Pick<RowSession, "waiting" | "watch" | "discard">,
  obstacle: (space: string) => Promise<Obstacle | undefined>,
  place: () => Element,
  report: (error: unknown) => void,
  quietMs = SAY_SO_MS,
) {
  const notice = element("div");
  notice.setAttribute("role", "status");
  const lines = new Map<string, Line>();
  const known = new Map<
    string,
    { until: number; answer: Promise<Obstacle | undefined> }
  >();
  let discarded: { text: HTMLElement; until: number } | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let drawing = false;
  let changed = false;
  let stopped = false;

  /** A person who types causes many changes, but not a question for each. */
  function ask(space: string) {
    const last = known.get(space);
    if (last && Date.now() < last.until) return last.answer;
    const answer = obstacle(space);
    known.set(space, { until: Date.now() + KNOWN_MS, answer });
    return answer;
  }

  /** The changes that have waited long enough. */
  function due(): WaitingActions[] {
    const now = Date.now();
    return session.waiting.filter(({ since }) => now - since >= quietMs);
  }

  async function groups() {
    const answers = new Map<string, Obstacle | undefined>();
    await Promise.all(
      due().map(async ({ space }) => {
        answers.set(space, await ask(space));
      }),
    );
    const result = new Map<string, Group>();
    // The server can have saved some of them during the questions.
    for (const { space, first, count, since } of due()) {
      const obstacle = answers.get(space);
      if (!obstacle) continue;
      const key = obstacle.space;
      const group = result.get(key);
      if (!group) {
        const oldest = first.clientEventId;
        result.set(key, { obstacle, count, oldest, since });
        continue;
      }
      group.count += count;
      if (since < group.since) {
        group.oldest = first.clientEventId;
        group.since = since;
      }
    }
    return result;
  }

  function newLine(): Line {
    const root = element("p");
    const text = element("span");
    root.append(text);
    const button = action(root, "", () => {
      const count = session.discard(line.oldest);
      discarded?.text.remove();
      discarded = undefined;
      if (count > 1) {
        const text = element(
          "p",
          count + " changes are discarded, because the later ones build on " +
            "the first.",
        );
        notice.append(text);
        discarded = { text, until: Date.now() + quietMs };
      }
      refresh();
      return Promise.resolve();
    });
    const line: Line = { root, text, button, oldest: "" };
    return line;
  }

  async function draw() {
    const waiting = await groups();
    if (stopped) return;
    for (const [key, { root }] of lines) {
      if (waiting.has(key)) continue;
      root.remove();
      lines.delete(key);
    }
    for (const [key, { obstacle, count, oldest }] of waiting) {
      let line = lines.get(key);
      if (!line) {
        lines.set(key, line = newLine());
        notice.append(line.root);
      }
      line.oldest = oldest;
      line.text.textContent = waitingText(obstacle, count);
      line.button.textContent = count === 1
        ? "Discard this change"
        : "Discard the oldest change";
    }
    const now = Date.now();
    if (discarded && now >= discarded.until) {
      discarded.text.remove();
      discarded = undefined;
    }
    if (!lines.size && !discarded) notice.remove();
    else if (!notice.isConnected) place().append(notice);

    let next = discarded?.until ?? Infinity;
    for (const { since } of session.waiting) {
      // Changes that are shown already are looked at again in a while.
      const due = since + quietMs;
      next = Math.min(next, due > now ? due : now + quietMs);
    }
    clearTimeout(timer);
    if (next < Infinity) timer = setTimeout(refresh, Math.max(0, next - now));
  }

  function refresh() {
    changed = true;
    if (drawing || stopped) return;
    drawing = true;
    (async () => {
      try {
        while (changed && !stopped) {
          changed = false;
          await draw();
        }
      } catch (error) {
        report(error);
      } finally {
        drawing = false;
      }
    })();
  }

  const release = session.watch(refresh);
  refresh();
  return () => {
    stopped = true;
    release();
    clearTimeout(timer);
    notice.remove();
  };
}

/**
 * Lets the browser ask a person who leaves the page while it holds a change
 * that the server does not have. The change would be lost with the page.
 * `received` says whether the server has everything that the session has sent.
 * It listens only while changes wait. The returned function ends this.
 */
export function askBeforeLeaving(
  session: Pick<RowSession, "waiting" | "watch" | "hasUnsent" | "paused">,
  received: () => boolean,
  page: Pick<EventTarget, "addEventListener" | "removeEventListener"> =
    globalThis,
) {
  function ask(event: Event) {
    // An update of the page stores the changes before it loads the page again,
    // and the session is paused then. The server runs what it has received.
    if (session.paused) return;
    if (session.hasUnsent || !received()) event.preventDefault();
  }

  function update() {
    if (session.waiting.length) page.addEventListener("beforeunload", ask);
    else page.removeEventListener("beforeunload", ask);
  }

  const release = session.watch(update);
  update();
  return () => {
    release();
    page.removeEventListener("beforeunload", ask);
  };
}

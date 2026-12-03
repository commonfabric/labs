/**
 * One browser's pass through a seeded topic board, in the steps a benchmark
 * measures separately.
 *
 * Each step waits on the thing it is waiting for — a routed view, a settled
 * runtime, rendered text — so a step's duration is the latency a person would
 * have seen, with no polling interval added to it.
 */

import { debugStr } from "@commonfabric/data-model";
import {
  Browser,
  env,
  type Page,
  type ProbeApi,
  waitForCondition,
} from "@commonfabric/integration";
import { login } from "@commonfabric/integration/shell-utils";
import type { Identity } from "@commonfabric/identity";
import {
  settleView,
  waitForRuntimeIdle,
  waitForSettledText,
} from "./cfc-browser-helpers.ts";
import {
  clickCardOpenLink,
  clickCellLink,
  waitForPieceView,
} from "./topics-navigation-helpers.ts";
import {
  readTopicMentionState,
  type TopicBoardFixture,
  topicTitle,
} from "./topic-board-fixture.ts";

/**
 * How many cards a user is shown before they ask for more, and how many each
 * press of "Show more…" adds: the board's `CARD_PAGE`.
 */
export const CARD_PAGE = 50;

/**
 * In-page predicate: once the view has settled, the board shows `count`
 * cards, each carrying the title of one of `topics` and, for a topic with a
 * number, a badge showing that number, offers another page exactly when
 * `more`, and offers a return to the first page exactly when `fewer`. Returns
 * the title each card carries, in the order the cards are shown.
 *
 * `topics` are in the order of their activity, most recent first, as the
 * board's cards are, so the topic on the card at each place was last active
 * when the topic at that place in `topics` was. A page shows the cards stored for its user until the
 * board's query for them has followed every topic filed since, so it can
 * settle on an earlier page, whose cards do not match. Topics active at one
 * time may be shown in any order.
 *
 * A card's title and its badge arrive in different waves, the badge after the
 * title, so a card is counted only once both are there.
 *
 * Settling on each check is what drives the page to render the effect of its
 * own work, such as a press of "Show more…"; a wait that only watched the DOM
 * would not.
 */
const settledCards = async (
  probe: ProbeApi,
  count: number,
  more: boolean,
  fewer: boolean,
  topics: readonly { title: string; name?: string; lastActivityAt?: number }[],
): Promise<false | string[]> => {
  const settle = (globalThis as typeof globalThis & {
    commonfabric?: { viewSettled?: () => Promise<void> };
  }).commonfabric?.viewSettled;
  if (!settle) return false;
  await settle();
  const cards = probe.collect("cf-card");
  const offersMore = probe.collect("#show-more-cards").length > 0;
  const offersFewer = probe.collect("#show-fewer-cards").length > 0;
  if (cards.length !== count || offersMore !== more || offersFewer !== fewer) {
    return false;
  }
  // Each badge's text, by the card it sits in. The walk out of a badge
  // crosses each shadow boundary by its host, because `closest` stops at the
  // first one.
  const badges = new Map<Element, string>();
  for (const badge of probe.collect("cf-badge")) {
    let current: Node | null = badge;
    while (current) {
      if (current instanceof Element && current.matches("cf-card")) {
        badges.set(current, badge.textContent?.trim() ?? "");
        break;
      }
      const root = current.getRootNode();
      current = current.parentNode ??
        (root instanceof ShadowRoot ? root.host : null);
    }
  }
  const shown: string[] = [];
  for (const card of cards) {
    const text = probe.deepText(card);
    const topic = topics.find(({ title }) => text.includes(title));
    if (topic === undefined) return false;
    if (topic.name !== undefined && badges.get(card) !== topic.name) {
      return false;
    }
    if (topic.lastActivityAt !== topics[shown.length].lastActivityAt) {
      return false;
    }
    shown.push(topic.title);
  }
  return shown;
};

/**
 * Waits for the board on `page` to show `count` cards, each carrying a title
 * `fixture` seeded and the number the board filed that topic under, to show
 * the most recently active topics first wherever `fixture` says when they were
 * active, to offer another page exactly when `more`, and to offer a return to
 * the first page exactly when `fewer`. Returns the title on each card, in the
 * order the cards are shown.
 */
export async function waitForBoardCards(
  page: Page,
  fixture: Pick<TopicBoardFixture, "topics">,
  count: number,
  { more, fewer }: { more: boolean; fewer: boolean },
): Promise<string[]> {
  const shown = await waitForCondition(page, settledCards, {
    args: [
      count,
      more,
      fewer,
      fixture.topics
        .map(({ title, name, lastActivityAt }) => ({
          title,
          name,
          lastActivityAt,
        }))
        .toSorted((a, b) => (b.lastActivityAt ?? 0) - (a.lastActivityAt ?? 0)),
    ],
  });
  if (shown === undefined) {
    throw new Error("The wait for the board's cards returned no titles.");
  }
  return shown;
}

export interface BoardSessionTarget {
  fixture: TopicBoardFixture;

  /** The identity the board was seeded under, and is read back with. */
  identity: Identity;
}

export class BoardSession {
  #browser: Browser;
  #page: Page;
  #target: BoardSessionTarget;
  #pageErrors: string[] = [];

  private constructor(
    browser: Browser,
    page: Page,
    target: BoardSessionTarget,
  ) {
    this.#browser = browser;
    this.#page = page;
    this.#target = target;
    // A navigation that threw in the page may well be fast, and would be
    // meaningless. Collect the exceptions and fail the run at teardown.
    page.addEventListener("pageerror", (event) => {
      this.#pageErrors.push(event.detail.message);
    });
  }

  /** A browser with a blank page, ready for {@link load}. */
  static async open(target: BoardSessionTarget): Promise<BoardSession> {
    // Always headless: a benchmark is measured, not watched, and a visible
    // window would put compositing for a real display in the numbers.
    const browser = await Browser.launch({ headless: true });
    return new BoardSession(browser, await browser.newPage(), target);
  }

  get page(): Page {
    return this.#page;
  }

  /** Cold page load: the shell boots and routes to the board. */
  async load(): Promise<void> {
    const { spaceDid, boardId } = this.#target.fixture;
    await this.#page.goto(`${env.FRONTEND_URL}${spaceDid}/${boardId}`);
    await waitForPieceView(this.#page, spaceDid, boardId);
  }

  /** Sign in, and wait for the runtime the board's data arrives through. */
  async signIn(): Promise<void> {
    await login(this.#page, this.#target.identity);
    await waitForRuntimeIdle(this.#page);
  }

  /**
   * Waits for the board's first page of cards, which on a board of one page or
   * fewer is a card for every seeded topic, and settles the board's view.
   */
  async showBoard(): Promise<void> {
    const { fixture } = this.#target;
    const topicCount = fixture.topics.length;
    await waitForBoardCards(
      this.#page,
      fixture,
      Math.min(topicCount, CARD_PAGE),
      { more: topicCount > CARD_PAGE, fewer: false },
    );
    await settleView(this.#page);
  }

  /**
   * Opens the newest seeded topic by its card title and waits for the topic's
   * title, the text `expected` names as the last thing the page has to form,
   * and a settled view. Waiting for that text keeps a segment
   * boundary sharp. A topic's body and its connections arrive separately, so a
   * wait that stopped at the title would leave the connections to finish inside
   * the next segment and charge that segment for them.
   *
   * Returns the opened piece's id.
   *
   * @throws when the page never shows all of `expected`, naming what the topic
   *   stores of its mentions and whether its References card rendered, with the
   *   wait's own error as the cause.
   */
  async openTopic(
    expected: (openedPieceId: string) => readonly string[],
  ): Promise<string> {
    const pieceId = await clickCardOpenLink(
      this.#page,
      topicTitle(this.#target.fixture.topics.length - 1),
    );
    await waitForPieceView(this.#page, this.#target.fixture.spaceDid, pieceId);
    try {
      for (const text of expected(pieceId)) {
        await waitForSettledText(this.#page, "body", text);
      }
    } catch (cause) {
      throw new Error(await this.#describeUnformedTopic(pieceId), { cause });
    }
    await settleView(this.#page);
    return pieceId;
  }

  /** Follow the crossref labelled `title` to the sibling it names. */
  async followCrossref(title: string): Promise<void> {
    const pieceId = await clickCellLink(this.#page, title);
    await waitForPieceView(this.#page, this.#target.fixture.spaceDid, pieceId);
    await waitForSettledText(this.#page, "body", title);
    await settleView(this.#page);
  }

  async close(): Promise<void> {
    await this.#browser.close();
    if (this.#pageErrors.length > 0) {
      throw new Error(
        `Uncaught browser exception(s) during navigation:\n${
          this.#pageErrors.map((message) => `  ${message}`).join("\n")
        }`,
      );
    }
  }

  /**
   * What a topic page that never formed shows and stores. A sibling's title
   * reaches the page through the topic's References card, which renders the
   * `mentioned` list the `mention` handler writes. Under server execution the
   * handler's stream entry says whether it ever ran, and `mentioned` says what
   * it left.
   */
  async #describeUnformedTopic(pieceId: string): Promise<string> {
    const { spaceDid } = this.#target.fixture;
    const [referencesCard, state] = await Promise.all([
      this.#page.evaluate(() => {
        // The card's heading may sit in any shadow root on the page.
        const visit = (root: Document | ShadowRoot): boolean =>
          [...root.querySelectorAll("*")].some((element) =>
            (element.localName === "cf-heading" &&
              element.textContent?.trim() === "References") ||
            (element.shadowRoot !== null && visit(element.shadowRoot))
          );
        return visit(document);
      }).catch((error) => debugStr`unreadable: $quote,long${error}`),
      readTopicMentionState({
        apiUrl: new URL(env.API_URL),
        identity: this.#target.identity,
        spaceDid,
        pieceId,
      }).catch((error) => debugStr`unreadable: $quote,long${error}`),
    ]);
    return `Topic \`${pieceId}\` never finished forming. ` +
      `References card rendered: ${referencesCard}. ` +
      debugStr`Its stored mention state: $quote,indent,xlong${state}`;
  }
}

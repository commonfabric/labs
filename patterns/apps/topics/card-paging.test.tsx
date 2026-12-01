/**
 * The board's cards, a page at a time: a board holding more topics than one
 * page shows one page of them and a "Show more…" button, a press adds a page,
 * and once every topic has a card the button is gone. Once more than one page
 * is shown a "Show fewer" button returns the board to the first page, and is
 * gone again there.
 *
 * The topics are filed through `addTopic`, which adds each to the board's
 * collection, and the cards are the rows of the board's card query. One topic
 * more than a page holds is the fewest that give the board a second page.
 *
 * Whose page a press grows, every session of the pressing user's and no other
 * user's, is a matter of scope that one runtime cannot show; the browser test
 * `patterns/integration/topic-board-paging.test.ts` checks it.
 */
import { action, assert, pattern, TESTS, UI } from "commonfabric";
import {
  countElements,
  findNode,
  isButton,
  viewShows,
} from "../../tools/test-support/vnode-helpers.ts";
import Topics, { CARD_PAGE } from "./main.tsx";

/**
 * One topic more than a page holds, so the second page is one card. The first
 * assertion holds `CARD_PAGE` to the page this assumes.
 */
const TOPIC_COUNT = 51;

/** The title of the topic filed `index`th. */
const titleOf = (index: number): string =>
  `Paged ${String(index).padStart(4, "0")}`;

const SHOW_MORE = "Show more…";
const SHOW_FEWER = "Show fewer";

/** Whether `view` shows `count` cards. */
const showsCards = (view: unknown, count: number): boolean =>
  countElements(view, "cf-card") === count;

/** Whether `view` shows a card for every topic filed. */
const showsEveryTopic = (view: unknown): boolean =>
  showsCards(view, TOPIC_COUNT) &&
  viewShows(
    view,
    Array.from({ length: TOPIC_COUNT }, (_, index) => titleOf(index)),
    [],
  );

/**
 * Whether the board's listing holds every topic filed. Each assertion reads it
 * before it walks the rendered board: an assertion runs again whenever what it
 * read changes, and a walk of the board on every change while the topics are
 * filed would be most of what this file costs.
 */
const listsEveryTopic = (topics: readonly unknown[] | undefined): boolean =>
  (topics ?? []).length === TOPIC_COUNT;

/** Whether `view` offers another page. */
const offersMore = (view: unknown): boolean =>
  findNode(view, isButton(SHOW_MORE)) !== undefined;

/** Whether `view` offers a return to the first page. */
const offersFewer = (view: unknown): boolean =>
  findNode(view, isButton(SHOW_FEWER)) !== undefined;

export default pattern(() => {
  const board = Topics({});

  const action_file_the_topics = action(() => {
    for (let index = 0; index < TOPIC_COUNT; index++) {
      board.addTopic.send({ title: titleOf(index), agentName: "Sol" });
    }
  });

  return {
    [UI]: board[UI],
    [TESTS]: [
      { action: action_file_the_topics },
      { render: board[UI] },
      // A page is fewer cards than the board holds topics, so the board shows
      // the first page and offers the next.
      {
        assertion: assert(() =>
          CARD_PAGE === TOPIC_COUNT - 1 && listsEveryTopic(board.topics) &&
          showsCards(board[UI], CARD_PAGE) && offersMore(board[UI]) &&
          !offersFewer(board[UI])
        ),
      },
      // The second page is the one topic left, and with every topic shown
      // there is nothing more to offer.
      { press: board[UI], control: SHOW_MORE },
      {
        assertion: assert(() =>
          listsEveryTopic(board.topics) && showsEveryTopic(board[UI]) &&
          !offersMore(board[UI]) && offersFewer(board[UI])
        ),
      },
      // Showing fewer returns to the first page, which offers the next page
      // again and nothing fewer.
      { press: board[UI], control: SHOW_FEWER },
      {
        assertion: assert(() =>
          listsEveryTopic(board.topics) && showsCards(board[UI], CARD_PAGE) &&
          offersMore(board[UI]) && !offersFewer(board[UI])
        ),
      },
    ],
  };
});

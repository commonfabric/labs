/**
 * The Topics board's "Show more…" and "Show fewer" buttons in a real shell: a
 * user sees one page of cards, a press of "Show more…" shows them the next
 * ones, and "Show fewer" returns them to the first page. The count they set is
 * theirs, so another open session of the same user follows it, and so does a
 * page loaded after the press, while another user still sees one page.
 *
 * The cards are held to the topics' activity times and compared by which seeded
 * titles they carry, rather than held to a fixed order. The seed files one
 * topic at a time and a handler's clock is coarse, so several topics share an
 * activity time and the order among them is the board's to decide.
 */

import { expect } from "@std/expect";

import type { Identity } from "@commonfabric/identity";
import {
  createTestSpace,
  env,
  type Page,
  seedRowTopicChildren,
} from "@commonfabric/integration";
import { login, ShellIntegration } from "@commonfabric/integration/shell-utils";
import { beforeAll, describe, it } from "@commonfabric/test-support/test";

import { clickCfButton } from "./cfc-browser-helpers.ts";
import { initializePiecesController } from "./pieces-controller.ts";
import {
  seedIdentity,
  seedTopicBoard,
  type TopicBoardFixture,
  topicIndexActivity,
  topicTitle,
} from "./topic-board-fixture.ts";
import { CARD_PAGE, waitForBoardCards } from "./topic-board-session.ts";
import { waitForPieceView } from "./topics-navigation-helpers.ts";

const { API_URL, FRONTEND_URL } = env;

/** One page and a few topics more, so a press shows a short second page. */
const TOPIC_COUNT = CARD_PAGE + 5;

/** Opens the board on `page` as `identity`, which starts a session of its
 * own. */
async function openBoard(
  page: Page,
  fixture: TopicBoardFixture,
  identity: Identity,
): Promise<void> {
  await page.goto(`${FRONTEND_URL}${fixture.spaceDid}/${fixture.boardId}`);
  await login(page, identity);
  await waitForPieceView(page, fixture.spaceDid, fixture.boardId);
}

describe("Topics board paging", () => {
  // A browser for each user, so that the two never share a page's identity.
  const shell = new ShellIntegration();
  const otherShell = new ShellIntegration();
  shell.bindLifecycle();
  otherShell.bindLifecycle();

  let identity: Identity;
  let otherIdentity: Identity;
  let fixture: TopicBoardFixture;

  beforeAll(async () => {
    identity = await seedIdentity(crypto.randomUUID());
    otherIdentity = await seedIdentity(crypto.randomUUID());
    if (env.ROW_ENGINE) {
      fixture = await seedRowTopicChildren(
        shell.page(),
        identity,
        await createTestSpace(identity, {
          grants: { [otherIdentity.did()]: "WRITE" },
        }),
        Array.from({ length: TOPIC_COUNT }, (_, index) => topicTitle(index)),
        "Topic board benchmark",
      );
      return;
    }
    fixture = await seedTopicBoard({
      apiUrl: new URL(API_URL),
      identity,
      grants: { [otherIdentity.did()]: "WRITE" },
      topicCount: TOPIC_COUNT,
      crossrefsPerTopic: 0,
      citingTopics: 0,
      bodyWords: 8,
    });
    // A user's cards and the board's index are separate queries, so a page of
    // cards can still be out of date once the index lists every topic. The
    // waits below tell that a page is from the activity times the index gives.
    const reader = await initializePiecesController({
      apiUrl: new URL(API_URL),
      space: fixture.spaceDid,
      identity,
    });
    try {
      const activity = await topicIndexActivity(
        await reader.get(fixture.boardId, false),
        fixture.topics.map(({ title }) => title),
      );
      fixture.topics = fixture.topics.map((topic, at) => ({
        ...topic,
        lastActivityAt: activity[at],
      }));
    } finally {
      await reader.dispose();
    }
  });

  it("shows the next cards in every session of the user who presses Show more, and to no other user, until that user presses Show fewer", async () => {
    const titles = fixture.topics.map(({ title }) => title);
    const view = { spaceDid: fixture.spaceDid, pieceId: fixture.boardId };
    const onePage = { more: true, fewer: false };
    const everyPage = { more: false, fewer: true };

    const pressing = shell.page();
    await shell.goto({ frontendUrl: FRONTEND_URL, view, identity });
    const watching = await shell.newPage();
    await openBoard(watching, fixture, identity);
    // The other user's page is open before the press, so a count the space
    // shared would reach it as it reaches the pressing user's other page.
    const other = otherShell.page();
    await otherShell.goto({
      frontendUrl: FRONTEND_URL,
      view,
      identity: otherIdentity,
    });

    const firstPage = await waitForBoardCards(
      pressing,
      fixture,
      CARD_PAGE,
      onePage,
    );
    expect(new Set(firstPage).size).toBe(CARD_PAGE);
    expect(await waitForBoardCards(watching, fixture, CARD_PAGE, onePage))
      .toEqual(firstPage);
    expect(await waitForBoardCards(other, fixture, CARD_PAGE, onePage))
      .toEqual(firstPage);

    // The press shows the topics the first page left out, after the cards
    // already shown. With every topic shown there is nothing more, and the
    // first page can be returned to.
    await clickCfButton(pressing, "#show-more-cards");
    const everyCard = await waitForBoardCards(
      pressing,
      fixture,
      TOPIC_COUNT,
      everyPage,
    );
    expect(everyCard.slice(0, CARD_PAGE)).toEqual(firstPage);
    expect(new Set(everyCard.slice(CARD_PAGE))).toEqual(
      new Set(titles.filter((title) => !firstPage.includes(title))),
    );

    // The user's other open session shows every card too. Once it does, the
    // other user's page, open since before the press, still shows one page.
    expect(await waitForBoardCards(watching, fixture, TOPIC_COUNT, everyPage))
      .toEqual(everyCard);
    expect(await waitForBoardCards(other, fixture, CARD_PAGE, onePage))
      .toEqual(firstPage);
    // A page loaded once the press has landed is a new session of the user's,
    // and shows every card.
    await openBoard(watching, fixture, identity);
    expect(await waitForBoardCards(watching, fixture, TOPIC_COUNT, everyPage))
      .toEqual(everyCard);

    // Showing fewer returns the user to the first page: in the session that
    // pressed it, in their other open session, and in one loaded after it.
    await clickCfButton(pressing, "#show-fewer-cards");
    expect(await waitForBoardCards(pressing, fixture, CARD_PAGE, onePage))
      .toEqual(firstPage);
    expect(await waitForBoardCards(watching, fixture, CARD_PAGE, onePage))
      .toEqual(firstPage);
    await openBoard(watching, fixture, identity);
    expect(await waitForBoardCards(watching, fixture, CARD_PAGE, onePage))
      .toEqual(firstPage);
    expect(await waitForBoardCards(other, fixture, CARD_PAGE, onePage))
      .toEqual(firstPage);
  });
});

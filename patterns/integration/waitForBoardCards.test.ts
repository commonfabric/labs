/** Exercises which settled page of cards a wait for the board's cards accepts. */

import { expect } from "@std/expect";

import { Browser, type Page } from "@commonfabric/integration";
import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";
import { type SeededTopic, topicTitle } from "./topic-board-fixture.ts";
import { waitForBoardCards } from "./topic-board-session.ts";

/**
 * Three topics in filing order, of which the two newest were last active at
 * the same time.
 */
const listedTopics: SeededTopic[] = [100, 200, 200].map((
  lastActivityAt,
  index,
) => ({
  fid: `fid1:${index}`,
  title: topicTitle(index),
  name: String(index + 1),
  lastActivityAt,
}));

/**
 * Opens a page in `browser` that shows a card for each topic of `pages[0]`, and
 * a "Show more…" button. Each time its view settles it goes on to show the
 * cards of the next of `pages`, until it shows the last.
 */
async function openCardPages(
  browser: Browser,
  pages: readonly (readonly SeededTopic[])[],
): Promise<Page> {
  const page = await browser.newPage();
  await page.evaluate((pages: { title: string; name: string }[][]) => {
    let at = 0;
    const show = () => {
      const cards = pages[at].map(({ title, name }) => {
        const card = document.createElement("cf-card");
        const badge = document.createElement("cf-badge");
        badge.textContent = name;
        card.append(badge, title);
        return card;
      });
      const more = document.createElement("button");
      more.id = "show-more-cards";
      document.body.replaceChildren(...cards, more);
    };
    show();
    Object.assign(globalThis, {
      commonfabric: {
        viewSettled: () => {
          // The caller reads this page's cards before the task shows the next
          // one's.
          if (at < pages.length - 1) {
            setTimeout(() => {
              at++;
              show();
            }, 0);
          }
          return Promise.resolve();
        },
      },
    });
  }, {
    args: [
      pages.map((shown) => shown.map(({ title, name }) => ({ title, name }))),
    ],
  });
  return page;
}

describe("waitForBoardCards()", () => {
  const onePage = { more: true, fewer: false };
  const [oldest, middle, newest] = listedTopics;

  let browser: Browser;

  beforeAll(async () => {
    browser = await Browser.launch({ headless: true });
  });

  afterAll(async () => {
    await browser.close();
  });

  it("returns a later page in place of one that leaves out a topic more recently active than one it shows", async () => {
    const page = await openCardPages(browser, [
      [middle, oldest],
      [newest, middle],
    ]);
    expect(await waitForBoardCards(page, { topics: listedTopics }, 2, onePage))
      .toEqual([newest.title, middle.title]);
  });

  it("returns a later page in place of one that shows a topic ahead of a more recently active one", async () => {
    const page = await openCardPages(browser, [
      [oldest, newest, middle],
      [newest, middle, oldest],
    ]);
    expect(await waitForBoardCards(page, { topics: listedTopics }, 3, onePage))
      .toEqual([newest.title, middle.title, oldest.title]);
  });

  it("returns a page that leaves out a topic active when one it shows was", async () => {
    const page = await openCardPages(browser, [[middle], [newest]]);
    expect(await waitForBoardCards(page, { topics: listedTopics }, 1, onePage))
      .toEqual([middle.title]);
  });

  it("returns the first settled page of cards when the topics' activity is unknown", async () => {
    const topics = listedTopics.map(({ fid, title, name }) => ({
      fid,
      title,
      name,
    }));
    const page = await openCardPages(browser, [
      [middle, oldest],
      [newest, middle],
    ]);
    expect(await waitForBoardCards(page, { topics }, 2, onePage))
      .toEqual([middle.title, oldest.title]);
  });
});

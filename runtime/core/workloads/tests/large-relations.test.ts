/**
 * Exercises signed release servers and Chrome on relations larger than the
 * value array bound. Uses the same release artifacts as `bench-row-demos`.
 */

import { expect } from "@std/expect";
import { join, resolve } from "@std/path";

import {
  afterAll,
  beforeAll,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { connectDirectory } from "../../../client/demo/session.ts";
import { bindFixture, chrome } from "../../../client/integration/browser.ts";
import {
  messages,
  roomEntry,
  roomRows,
} from "../../../client/scripts/bench-chat.ts";
import {
  browserSample,
  calibrate,
} from "../../../client/scripts/bench-chrome.ts";
import { core, type Demo } from "../../../client/scripts/bench-fixtures.ts";
import {
  compile,
  install,
  tools,
} from "../../../client/bench/bench-install.ts";
import {
  seed,
  type SnapshotTopic,
} from "../../../client/bench/bench-topics-snapshot.ts";
import { wire } from "../../../client/scripts/bench-wire.ts";
import { buildRelease } from "../../../client/scripts/bench-workloads.ts";
import { commitGesture } from "../../../client/scripts/browser-transfers.ts";

const port = 8388;
const historySize = 10000;

/** Seeds one body and one message per occurrence, all in the active room. */
function conversation() {
  const history = messages(historySize);
  for (const row of history) {
    if (row.relation.startsWith("history")) row.relation = "messages";
    if (row.relation.startsWith("oldBodies")) row.relation = "bodies";
  }
  expect(history.filter((row) => row.relation === "messages")).toHaveLength(
    historySize,
  );
  expect(history.filter((row) => row.relation === "bodies")).toHaveLength(
    historySize,
  );
  return [...roomRows(false), ...history];
}

describe("large-relations", () => {
  let temp: string, release: string;
  let build: Awaited<ReturnType<typeof tools>>;
  beforeAll(async () => {
    temp = await Deno.makeTempDir();
    ({ release } = await buildRelease(false, false, true, false));
    build = await tools(temp, release);
  });
  afterAll(async () => {
    await Deno.remove(temp, { recursive: true });
  });

  /** Installs a private space and locates its compiled root on the server. */
  async function fixture(
    name: "chat" | "topics",
    size: number,
    entry: string,
  ): Promise<Demo> {
    const app = await compile(
      join(temp, name + "-plan-" + size),
      release,
      entry,
      name === "chat" ? resolve(entry, "../..") : undefined,
    );
    const space = await install(
      join(temp, name + "-" + size),
      join(release, "commonfabric-row-server"),
      port,
      build,
      app,
      name === "chat" ? conversation() : [],
      // Three people open the same topic in the browser sample.
      name === "topics" ? 3 : 2,
      name === "chat"
        ? await compile(
          join(temp, "home-plan-" + size),
          release,
          resolve(core, "../../patterns/system/home/main.tsx"),
        )
        : undefined,
      name === "chat"
        ? await compile(
          join(temp, "profile-plan-" + size),
          release,
          resolve(core, "../../patterns/system/profile/main.tsx"),
        )
        : undefined,
    );
    const term = "Final";
    const topics: SnapshotTopic[] = name === "topics"
      ? Array.from({ length: size }, (_, i) => ({
        id: "top/" + (i + 1),
        numericId: i + 1,
        author: { name: "Taylor" },
        confidentiality: "public",
        title: i === size - 1
          ? term
          : ["Source", "Destination"][i] ?? "Topic " + (i + 1),
        body: "Agenda " + (i + 1),
        comments: [],
        links: [],
        mentions: [],
      }))
      : [];
    let topicIds: string[] = [];
    let root!: Demo["root"];
    const prepared = await space.seed(async (url) => {
      const origin = url + "/spaces/" + space.space;
      if (name === "topics") {
        const reply = (body: string) => ({ author: { name: "Taylor" }, body });
        // Ties on the server clock resolve in filing order. A single
        // comment batch keeps the busiest two discussions in the first
        // activity window even when hundreds of filings share its timestamp.
        topics[0].comments.push(
          reply("First"),
          reply("Second"),
          reply("Third"),
        );
        topics[1].comments.push(reply("Fourth"), reply("Fifth"));
        topics[size - 1].comments.push(reply("Last reply"));
        topicIds = await seed(origin, app.dir, topics, space.signers);
        expect(topicIds).toHaveLength(size);
      }
      const { socket, metadata } = await connectDirectory(
        origin,
        0,
        space.signers,
      );
      socket.close();
      root = metadata.instances[0];
      expect(root.planHash).toBe(app.hash);
    });
    return {
      ...space,
      prepared,
      root,
      name,
      key: name,
      scenario: { kind: "scale", size: name === "chat" ? historySize : size },
      topics,
      topicIds,
      topicCount: topics.length,
      topicRelation: name === "topics" ? app.relation("topics") : 0,
      topicViews: app.lock.views.active,
      term,
      matches: [size],
      options: [],
      optionRelation: 0,
      voteView: 0,
    };
  }

  for (const count of [30, 50]) {
    it(`opens the last ${count} of 10,000 FabriChat messages and commits sends`, async () => {
      const room = await fixture("chat", count, await roomEntry(temp, count));
      await room.serve("server", true, async (url) => {
        const samples = await wire(room, url, 1);
        expect(samples["chat.commit"]).toBeDefined();
      });

      const expected = Array.from(
        { length: count },
        (_, i) => "Message " + (historySize - count + i + 1),
      );
      const visit = (url: string, send: boolean) =>
        chrome(async (page) => {
          await bindFixture(page, url, room.credentials(0));
          const opened = page.waitForEvent("websocket");
          await page.goto(url + "/?viewer=0");
          const socket = await opened;
          const timeline = page.locator("article cf-markdown p");
          const check = async () => {
            await timeline.filter({ hasText: expected.at(-1)! }).waitFor();
            expect(await timeline.allTextContents()).toEqual(expected);
          };
          await check();
          if (send) {
            await page.locator("footer cf-textarea textarea").fill(
              "Chrome send",
            );
            await commitGesture(
              socket,
              () =>
                page.getByRole("button", { name: "Send", exact: true }).click(),
            );
            expected.shift();
            expected.push("Chrome send");
            await check();
          }
        });
      await room.seed((url) => visit(url, true));
      await room.serve("browser", true, (url) => visit(url, false));
    });
  }

  for (const size of [4222, 10000]) {
    describe(`Topics with ${size} topics`, () => {
      let demo: Demo;
      beforeAll(async () => {
        demo = await fixture(
          "topics",
          size,
          resolve(core, "../../patterns/apps/topics/ui.tsx"),
        );
      });

      it("commits the first Chrome selection and mentions it from the final discussion", async () => {
        await demo.serve("browser", false, (url) =>
          chrome(async (page) => {
            await bindFixture(page, url, demo.credentials(0));
            const opened = page.waitForEvent("websocket");
            await page.goto(url + "/?viewer=0");
            const socket = await opened;
            const sidebar = page.locator("aside");
            const source = sidebar.getByRole("button", {
              name: "#1 Source · 3 comments",
              exact: true,
            });
            await commitGesture(socket, () => source.click());
            const article = page.locator("article");
            await article.getByRole("heading", {
              name: "#1 Source",
              exact: true,
            })
              .waitFor();
            await article.getByText("Agenda 1", { exact: true }).waitFor();
            const replies = article.locator("ol li p");
            await replies.nth(2).waitFor();
            expect(await replies.allTextContents()).toEqual([
              "First",
              "Second",
              "Third",
            ]);

            // The picker contains the filing prefix. Start the mention at
            // the far end of the relation and select its target by identity.
            await page.getByRole("button", { name: "Words", exact: true })
              .click();
            await page.locator('cf-input[aria-label="Search"] input').fill(
              demo.term,
            );
            const last = sidebar.getByRole("button", {
              name: "#" + size + " Final · 1 comments",
              exact: true,
            });
            // Final can also appear in Activity. Wait until search has
            // replaced that list before targeting its matching button.
            await source.waitFor({ state: "detached" });
            await commitGesture(socket, () => last.click());
            await article.getByText("Last reply", { exact: true }).waitFor();
            await article.getByText("Mention a topic", { exact: true }).click();
            await commitGesture(socket, () =>
              article.getByRole("button", {
                name: "Mention #1 Source",
                exact: true,
              }).click());
            await article.getByRole("button", {
              name: "Unmention #1",
              exact: true,
            })
              .waitFor();
          }));
      });

      it("commits a wire mention from the busiest discussion and projects the backlink for a peer", async () => {
        await demo.serve("server", true, async (url) => {
          const samples = await wire(demo, url, 1);
          expect(samples["topics.switchCold"]).toBeDefined();
          expect(samples["topics.switchNext"]).toBeDefined();
          expect(samples["topics.switchWarm"]).toBeDefined();
          expect(samples["topics.reference"]).toBeDefined();
        });
      });

      it("commits a Chrome mention from the busiest discussion and renders both directions for a peer", async () => {
        await chrome(async (page) => {
          const browser = page.context().browser()!;
          const network = await calibrate(browser, port, 0);
          await demo.serve("browser", true, async (url) => {
            const samples = await browserSample(
              browser,
              demo,
              url,
              network,
              1,
            );
            expect(samples["topics.switchCold"]).toBeDefined();
            expect(samples["topics.switchNext"]).toBeDefined();
            expect(samples["topics.switchWarm"]).toBeDefined();
            expect(samples["topics.reference.ack"]).toBeDefined();
            expect(samples["topics.reference.peer"]).toBeDefined();
            expect(samples["topics.backlink"]).toBeDefined();
          });
        });
      });
    });
  }
});

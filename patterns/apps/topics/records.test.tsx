/** Checks which stored row each board handler changes. */

import { test, wait } from "@commonfabric/pattern-language/test";

import { Records } from "./records.fixture.tsx";

/** Direct sends meet the same target restriction as the picker. */
export const selfMention =
  test("records a mention once, in one direction, and never to itself", (t) => {
    const ada = t.owner("Ada");
    const board = Records({});
    return [
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Lunch", body: "Where?", continuation: [] },
          { author: "Ada", title: "Dinner", body: "When?", continuation: [] },
        ],
      }),
      ada.sees(board.revision, 1),
      ada.sends(board.mention, ({ read }) => ({
        rows: [{
          source: read(board.topics)[0],
          target: read(board.topics)[0],
        }],
      })).refused("handler"),
      ada.sends(
        board.cite,
        ({ read }) => ({ number: 1, target: read(board.topics)[0] }),
      ).refused("handler"),
      ada.sees(board.revision, 1),
      ada.sees(board.mentions, []),
      ada.sends(board.mention, ({ read }) => ({
        rows: [{
          source: read(board.topics)[0],
          target: read(board.topics)[1],
        }],
      })),
      ada.sees(board.revision, 2),
      ada.sees(board.edges, [{ source: 1, target: 2, title: "Dinner" }]),
      ada.sends(
        board.cite,
        ({ read }) => ({ number: 1, target: read(board.topics)[1] }),
      ),
      ada.sees(board.edges, [{ source: 1, target: 2, title: "Dinner" }]),
      ada.sends(
        board.cite,
        ({ read }) => ({ number: 2, target: read(board.topics)[0] }),
      ),
      ada.sees(board.edges, [
        { source: 1, target: 2, title: "Dinner" },
        { source: 2, target: 1, title: "Lunch" },
      ]),
      ada.sends(
        board.unmention,
        ({ read }) => ({ edge: read(board.mentions)[0] }),
      ),
      ada.sees(board.edges, [{ source: 2, target: 1, title: "Lunch" }]),
    ];
  });

/** The count and the stamps follow the row, wherever it sits in the thread. */
export const middle =
  test("retracts the chosen comment between two others", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const board = Records({});
    return [
      ada.sends(board.file, {
        rows: [{ author: "Ada", title: "Alpha", body: "", continuation: [] }],
      }),
      ada.sends(board.comment, ({ read }) => ({
        rows: [{
          author: "Ada",
          text: "First",
          continuation: [],
          removed: false,
          topic: read(board.topics)[0],
        }],
      })),
      ben.sends(board.comment, ({ read }) => ({
        rows: [{
          author: "Ben",
          text: "Second",
          continuation: [],
          removed: false,
          topic: read(board.topics)[0],
        }],
      })),
      ada.sends(board.comment, ({ read }) => ({
        rows: [{
          author: "Ada",
          text: "Third",
          continuation: [],
          removed: false,
          topic: read(board.topics)[0],
        }],
      })),
      ada.sees(board.topics, [{ commentCount: 3 }]),
      ada.sends(
        board.retractComment,
        ({ read }) => ({ item: read(board.comments)[1], author: "Ada" }),
      ).refused("handler"),
      ben.sends(
        board.retractComment,
        ({ read }) => ({ item: read(board.comments)[1], author: "Ben" }),
      ),
      ada.sees(board.topics, [{ commentCount: 2 }]),
      ada.sees(board.comments, [
        { text: "First", retracted: undefined },
        { text: "Second", retracted: { by: { name: "Ben" } } },
        { text: "Third", retracted: undefined },
      ]),
      ben.sends(
        board.retractComment,
        ({ read }) => ({ item: read(board.comments)[1], author: "Ben" }),
      ).refused("handler"),
      ada.sees(board.topics, [{ commentCount: 2 }]),
    ];
  });

/** The second link keeps its place while the first carries the stamp. */
export const link =
  test("retracts the chosen link and refuses anyone but its author", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const board = Records({});
    return [
      ada.sends(board.file, {
        rows: [{ author: "Ada", title: "Alpha", body: "", continuation: [] }],
      }),
      ada.sends(board.link, ({ read }) => ({
        rows: [{
          author: "Ada",
          caption: "",
          kind: "web",
          removed: false,
          topic: read(board.topics)[0],
          url: "https://example.org/one",
        }],
      })),
      ben.sends(board.link, ({ read }) => ({
        rows: [{
          author: "Ben",
          caption: "",
          kind: "web",
          removed: false,
          topic: read(board.topics)[0],
          url: "http://example.org/two",
        }],
      })),
      ada.sends(
        board.retractLink,
        ({ read }) => ({ item: read(board.links)[1], author: "Ada" }),
      ).refused("handler"),
      ben.sends(
        board.retractLink,
        ({ read }) => ({ item: read(board.links)[1], author: "Ben" }),
      ),
      ada.sees(board.links, [
        { url: "https://example.org/one", retracted: undefined },
        {
          url: "http://example.org/two",
          retracted: { by: { name: "Ben" } },
        },
      ]),
    ];
  });

/** An edit changes the row that every edge and reply refers to. */
export const revision =
  test("stamps a title or body edit and keeps the topic's edges", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const board = Records({});
    return [
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Alpha", body: "", continuation: [] },
          { author: "Ada", title: "Beta", body: "Plain", continuation: [] },
        ],
      }),
      ada.sees(board.topics, [
        { titleEdit: undefined, bodyEdit: undefined },
        { titleEdit: undefined, bodyEdit: undefined },
      ]),
      ada.sends(
        board.cite,
        ({ read }) => ({ number: 1, target: read(board.topics)[1] }),
      ),
      ben.sends(board.update, ({ read }) => ({
        topic: read(board.topics)[1],
        author: "Ben",
        text: "  ",
        body: false,
      })).refused("handler"),
      ben.sends(board.update, ({ read }) => ({
        topic: read(board.topics)[1],
        author: "Ben",
        text: " New beta ",
        body: false,
      })),
      ada.sees(board.topics, [
        { number: 1, title: "Alpha", titleEdit: undefined },
        {
          number: 2,
          title: "New beta",
          body: "Plain",
          titleEdit: { by: { name: "Ben" } },
          bodyEdit: undefined,
        },
      ]),
      ada.sees(board.edges, [{ source: 1, target: 2, title: "New beta" }]),
      ada.sends(board.update, ({ read }) => ({
        topic: read(board.topics)[1],
        author: "Ada",
        text: "Blue sky",
        body: true,
      })),
      ben.sees(board.topics, [
        { title: "Alpha", body: "" },
        {
          title: "New beta",
          body: "Blue sky",
          titleEdit: { by: { name: "Ben" } },
          bodyEdit: { by: { name: "Ada" } },
        },
      ]),
    ];
  });

/** A reply needs text, and a link needs a web address. */
export const refusals =
  test("refuses a blank comment and a link outside HTTP", (t) => {
    const ada = t.owner("Ada");
    const board = Records({});
    return [
      ada.sends(board.file, {
        rows: [{ author: "Ada", title: "Alpha", body: "", continuation: [] }],
      }),
      ada.sends(board.comment, ({ read }) => ({
        rows: [{
          author: "Ada",
          text: "   ",
          continuation: [],
          removed: false,
          topic: read(board.topics)[0],
        }],
      })).refused("handler"),
      ada.sends(board.link, ({ read }) => ({
        rows: [{
          author: "Ada",
          caption: "",
          kind: "web",
          removed: false,
          topic: read(board.topics)[0],
          url: "file:///local",
        }],
      })).refused("handler"),
      ada.sees(board.comments, []),
      ada.sees(board.links, []),
      ada.sees(board.topics, [{ commentCount: 0 }]),
      ada.sees(board.revision, 1),
    ];
  });

/** A reply counts as activity on its own topic. */
export const activity =
  test("moves a topic's activity forward when it gets a comment", (t) => {
    const ada = t.owner("Ada");
    const board = Records({});
    return [
      ada.sends(board.file, {
        rows: [{ author: "Ada", title: "Alpha", body: "", continuation: [] }],
      }),
      wait({ seconds: 2 }),
      ada.sends(board.file, {
        rows: [{ author: "Ada", title: "Beta", body: "", continuation: [] }],
      }),
      ada.sees(
        board.topics,
        (rows) => rows[1].lastActivityAt - rows[0].lastActivityAt === 2,
      ),
      wait({ seconds: 3 }),
      ada.sends(board.comment, ({ read }) => ({
        rows: [{
          author: "Ada",
          text: "Newest",
          continuation: [],
          removed: false,
          topic: read(board.topics)[0],
        }],
      })),
      ada.sees(
        board.topics,
        (rows) => rows[0].lastActivityAt - rows[1].lastActivityAt === 3,
      ),
    ];
  });

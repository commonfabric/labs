import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  type Accepted,
  callVerb,
  fillIn,
  listSchema,
  regressions,
  sumWork,
} from "./bench-pages.ts";
import {
  type Change,
  type Observed,
  summarizeLoad,
  summarizePress,
} from "./bench-pages-probe.ts";

const change = (at: number, more: Partial<Change> = {}): Change => ({
  at,
  painted: at + 5,
  shell: true,
  characters: 100,
  waiting: false,
  ...more,
});

describe("bench-pages", () => {
  describe("summarizeLoad()", () => {
    it("returns when the shell, the content and the last change were drawn", () => {
      expect(summarizeLoad({
        changes: [
          change(10, { shell: false, characters: 0 }),
          change(20, { characters: 8 }),
          change(30, { characters: 95 }),
          change(40),
          change(50, { waiting: true }),
        ],
        messages: [
          { at: 12, sent: true, bytes: 1 },
          { at: 28, sent: false, bytes: 20 },
          { at: 35, sent: false, bytes: 300 },
        ],
      })).toEqual({
        shellMs: 25,
        contentMs: 35,
        lastMs: 45,
        messages: 3,
        bytes: 321,
      });
    });

    it("throws when the page stays empty", () => {
      const changes = [change(10, { characters: 0 })];
      expect(() => summarizeLoad({ changes, messages: [] }))
        .toThrow("The page showed no content");
    });
  });

  describe("summarizePress()", () => {
    const messages = [
      { at: 101, sent: true, bytes: 10 },
      { at: 140, sent: false, bytes: 200 },
    ];
    const pressed = (changes: Change[]): Observed => ({
      click: 100,
      changes,
      messages,
    });

    it("tells that the page did not wait for the server", () => {
      expect(summarizePress(pressed([change(110), change(145)]))).toEqual({
        firstMs: 15,
        lastMs: 50,
        answerMs: 40,
        local: true,
        bytes: 210,
      });
    });

    it("does not take the mark of a waiting control for the effect", () => {
      const waiting = change(110, { waiting: true });
      expect(summarizePress(pressed([waiting, change(145)])))
        .toMatchObject({ firstMs: 50, local: false });
    });

    it("returns nothing when the page did not change", () => {
      expect(summarizePress(pressed([change(90)]))).toBeUndefined();
    });
  });

  describe("listSchema", () => {
    const entry = "counter.tsx";
    const add = { verb: "add", rows: "$sources" };
    const parse = (page: object) =>
      listSchema.parse({
        root: ".",
        pages: [{ name: "list", entry, presses: [], ...page }],
      }).pages[0];

    it("accepts a page that is given its sources", () => {
      const page = parse({ calls: [add], sources: { entry, spaces: 3 } });
      expect(page.sources)
        .toEqual({ entry, spaces: 3, bindings: {}, calls: [] });
    });

    it("refuses a call for the sources of a page that has none", () => {
      expect(() => parse({ calls: [add] })).toThrow("the page has none");
    });

    it("refuses a call by visitors in a source", () => {
      const calls = [{ verb: "add", by: "visitors" }];
      expect(() => parse({ sources: { entry, spaces: 3, calls } }))
        .toThrow("neither visitors nor sources");
    });

    it("refuses a call for the sources in a source", () => {
      expect(() => parse({ sources: { entry, spaces: 3, calls: [add] } }))
        .toThrow("neither visitors nor sources");
    });

    it("refuses sources in no space", () => {
      expect(() => parse({ sources: { entry, spaces: 0 } })).toThrow("spaces");
    });
  });

  describe("fillIn()", () => {
    it("puts the number into every string", () => {
      expect(fillIn({ title: "Page $n of $n", pages: ["$n", 1] }, 3))
        .toEqual({ title: "Page 3 of 3", pages: ["3", 1] });
    });

    it("puts the address in place of `$row`", () => {
      expect(fillIn({ option: "$row", note: "a $row" }, 1, "cf://host/$n"))
        .toEqual({ option: "cf://host/$n", note: "a $row" });
    });
  });

  describe("callVerb()", () => {
    /** Returns a caller that records its calls, and answers a read. */
    const caller = (name: string, calls: string[]) => (...args: string[]) => {
      calls.push([name, ...args].join(" "));
      const edits = [
        { op: "place" },
        { op: "update", fields: { options: ["cf://a", "cf://b"] } },
      ];
      return Promise.resolve(JSON.stringify({ edits }));
    };
    const call = {
      arguments: { text: "Row $n" },
      times: 1,
      by: "person",
    } as const;

    it("numbers the calls through all callers", async () => {
      const calls: string[] = [];
      await callVerb(
        { ...call, by: "visitors", verb: "add", times: 2 },
        "cf://page",
        [caller("ann", calls), caller("bob", calls)],
      );
      expect(calls).toEqual([
        'ann call cf://page/add {"text":"Row 1"}',
        'ann call cf://page/add {"text":"Row 2"}',
        'bob call cf://page/add {"text":"Row 3"}',
        'bob call cf://page/add {"text":"Row 4"}',
      ]);
    });

    it("calls the verb once for each row of the list", async () => {
      const calls: string[] = [];
      await callVerb(
        {
          verb: "vote",
          arguments: { on: "$row" },
          times: 1,
          rows: "options",
          by: "person",
        },
        "cf://page",
        [caller("ann", calls)],
      );
      expect(calls).toEqual([
        "ann read cf://page/options --named",
        'ann call cf://page/vote {"on":"cf://a"}',
        'ann call cf://page/vote {"on":"cf://b"}',
      ]);
    });

    it("calls the verb once for each source, without a read", async () => {
      const calls: string[] = [];
      await callVerb(
        {
          ...call,
          verb: "add",
          arguments: { label: "Source $n", source: "$row" },
          rows: "$sources",
        },
        "cf://page",
        [caller("ann", calls)],
        ["cf://c", "cf://d"],
      );
      expect(calls).toEqual([
        'ann call cf://page/add {"label":"Source 1","source":"cf://c"}',
        'ann call cf://page/add {"label":"Source 2","source":"cf://d"}',
      ]);
    });
  });

  describe("sumWork()", () => {
    it("adds the work of the reader and of the writer", () => {
      const line = JSON.stringify({
        request: "event",
        micros: 1500,
        rows_read: 3,
        read_steps: 58,
        pages_read: 4,
        writer: {
          rows_read: 1,
          read_steps: 14,
          pages_read: 2,
          syncs: 1,
          transactions: 2,
        },
      });
      expect(sumWork([line, line])).toEqual({
        serverMs: 3,
        rows: 8,
        readSteps: 144,
        storePages: 12,
        syncs: 2,
        transactions: 4,
      });
    });
  });

  describe("regressions()", () => {
    const cost = {
      bytes: 1000,
      rows: 10,
      syncs: 1,
      transactions: 1,
      readSteps: 100,
    };
    const page = (
      load: Partial<typeof cost>,
      press: Partial<typeof cost & { local: boolean; firstRows: number }> = {},
    ): Accepted => ({
      counter: {
        load: { ...cost, ...load },
        presses: { Add: { local: true, ...cost, ...press } },
      },
    });

    it("allows a tenth more bytes and rows", () => {
      expect(regressions(page({}), page({ bytes: 1100, rows: 11 })))
        .toEqual([]);
    });

    it("limits SQLite read steps only where the page records them", () => {
      const old = page({ readSteps: undefined }, { readSteps: undefined });
      const more = page({ readSteps: 110 }, { readSteps: 111 });
      expect(regressions(old, more)).toEqual([]);
      expect(regressions(page({}), more)).toEqual([
        'counter, "Add": readSteps grew from 100 to 111',
      ]);
      expect(regressions(page({}), old)).toEqual([
        "counter: missing readSteps",
        'counter, "Add": missing readSteps',
      ]);
    });

    it("reports a costly first press even when the median stays low", () => {
      const accepted = page({}, { firstRows: 10 });
      expect(regressions(accepted, page({}, { firstRows: 11 }))).toEqual([]);
      expect(regressions(accepted, page({}))).toEqual([
        'counter, "Add": missing row count for the first press',
      ]);
      expect(regressions(accepted, page({}, { firstRows: 2000 }))).toEqual([
        'counter, "Add": first press grew from 10 to 2000 rows',
      ]);
    });

    it("reports growth, and a press that now waits for the server", () => {
      expect(
        regressions(
          page({}),
          page({ bytes: 1101 }, { syncs: 2, local: false }),
        ),
      ).toEqual([
        "counter: bytes grew from 1000 to 1101",
        'counter, "Add": syncs grew from 1 to 2',
        'counter, "Add": the page now waits for the server',
      ]);
    });

    it("reports the counts of a page without accepted work", () => {
      const measured = page({});
      expect(regressions({}, measured)).toEqual([
        "counter: no accepted work, measured " +
        JSON.stringify(measured.counter),
      ]);
    });
  });
});

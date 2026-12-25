import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { type Accepted, regressions, sumWork } from "./bench-pages.ts";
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

  describe("sumWork()", () => {
    it("adds the work of the reader and of the writer", () => {
      const line = JSON.stringify({
        request: "event",
        micros: 1500,
        rows_read: 3,
        pages_read: 4,
        writer: { rows_read: 1, pages_read: 2, syncs: 1, transactions: 2 },
      });
      expect(sumWork([line, line])).toEqual({
        serverMs: 3,
        rows: 8,
        storePages: 12,
        syncs: 2,
        transactions: 4,
      });
    });
  });

  describe("regressions()", () => {
    const cost = { bytes: 1000, rows: 10, syncs: 1, transactions: 1 };
    const page = (
      load: Partial<typeof cost>,
      press: Partial<typeof cost & { local: boolean }> = {},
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

    it("reports a page without accepted work", () => {
      expect(regressions({}, page({}))).toEqual(["counter: no accepted work"]);
    });
  });
});

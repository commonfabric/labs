import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  checkBoard,
  type Finding,
  findingSchema,
  isWorse,
  post,
  sample,
  textOf,
  titleOf,
  type TopicBoard,
} from "./benchmark-topic.ts";
import { DEFAULT_TOPICS_BOARD } from "./topics/board.ts";

const accepted = "a".repeat(40);
const tested = "b".repeat(40);

/** A finding in which each named action went from 100 ms to `after`. */
function found(after: number, actions = ["Search"]): Finding {
  return {
    benchmark: "Topics page",
    accepted,
    tested,
    run: "https://github.com/commonfabric/labs/actions/runs/7",
    slowdowns: actions.map((action) => ({
      action,
      measures: [
        { name: "time", unit: "ms", before: 100, after, limitPercent: 10 },
      ],
    })),
  };
}

/** An in-memory board that keeps what is posted to it. */
class FakeBoard implements TopicBoard {
  readonly topics: {
    title: string;
    body: string;
    comments: {
      address: string;
      author: string;
      body: string;
      sentAt: number;
    }[];
  }[] = [];

  find() {
    return Promise.resolve(
      this.topics.map(({ title }, i) => ({ title, address: String(i) })),
    );
  }

  read(address: string) {
    return Promise.resolve({
      ...this.topics[Number(address)],
      number: address,
    });
  }

  file(title: string, body: string) {
    this.topics.push({ title, body, comments: [] });
    return Promise.resolve({ number: String(this.topics.length - 1) });
  }

  comment(address: string, body: string) {
    this.say(address, "labs-benchmarks", body);
    return Promise.resolve();
  }

  say(address: string, author: string, body: string) {
    this.topics[Number(address)].comments.push({
      address: "",
      author,
      body,
      sentAt: 0,
    });
  }
}

const quiet = () => {};

describe("benchmark-topic", () => {
  describe("findingSchema", () => {
    it("accepts the sample", () => {
      expect(findingSchema.parse(sample)).toEqual(sample);
    });

    it("rejects text of more than one line and a run elsewhere", () => {
      const lines = found(120, ["Search\n\n# Heading"]);
      expect(findingSchema.safeParse(lines).success).toBe(false);
      const elsewhere = { ...found(120), run: "https://example.org/runs/7" };
      expect(findingSchema.safeParse(elsewhere).success).toBe(false);
    });

    it("trims the text that makes up a title", () => {
      expect(findingSchema.parse(found(120, [" Search "])).slowdowns[0].action)
        .toBe("Search");
    });

    it("rejects an action with no measure over its limit", () => {
      expect(findingSchema.safeParse(found(120)).success).toBe(true);
      expect(findingSchema.safeParse(found(110)).success).toBe(false);
    });
  });

  describe("titleOf()", () => {
    it("names the action and the accepted version", () => {
      const finding = found(120);
      expect(titleOf(finding, finding.slowdowns[0])).toBe(
        "Topics page is slower than accepted version aaaaaaaaaaaa: Search",
      );
    });
  });

  describe("textOf()", () => {
    const commit = (sha: string, title: string) => ({
      sha: sha.repeat(40),
      author: "Ada",
      title,
    });

    function withCause(cause: Finding["slowdowns"][number]["cause"]) {
      const finding = found(120);
      return textOf(finding, { ...finding.slowdowns[0], cause });
    }

    it("gives the timings, the versions and the run", () => {
      const finding = found(120);
      const text = textOf(finding, finding.slowdowns[0]);
      expect(text).toContain("| time | 100 ms | 120 ms | +20.0% | 10% |");
      expect(text).toContain("/commit/" + accepted);
      expect(text).toContain("/commit/" + tested);
      expect(text).toContain("actions/runs/7");
    });

    it("names a single commit as the cause, with its author", () => {
      const text = withCause({
        after: accepted,
        commits: [commit("c", "Sort rows")],
      });
      expect(text).toContain("This commit caused it:");
      expect(text).toContain("Sort rows, by Ada");
    });

    it("says why the cause was not found and gives the whole range", () => {
      const text = withCause({
        after: accepted,
        commits: [commit("c", "One"), commit("d", "Two")],
        unresolved: "the programs have expired",
      });
      expect(text).toContain("not found: the programs have expired");
      expect(text).toContain(`/compare/${accepted}...${"d".repeat(40)}`);
    });

    it("counts the oldest commits of a long range", () => {
      const text = withCause({
        after: accepted,
        commits: Array.from({ length: 53 }, (_, i) => commit("c", "No " + i)),
      });
      expect(text).toContain("- 3 older commits");
      expect(text).not.toContain("No 2,");
      expect(text).toContain("No 3,");
    });

    it("makes Markdown and names in a commit's title literal", () => {
      const text = withCause({
        after: accepted,
        commits: [commit("c", "[x](http://e) @ada")],
      });
      expect(text).toContain("\\[x\\]\\(http://e\\) \\@ada");
    });
  });

  describe("isWorse()", () => {
    const [{ measures }] = found(130).slowdowns;
    const row = (after: number) =>
      `| time | 100 ms | ${after} ms | +1% | 10% |`;

    it("compares with the highest value reported", () => {
      expect(isWorse(measures, [row(120)])).toBe(false);
      expect(isWorse(measures, [row(117)])).toBe(true);
      expect(isWorse(measures, [row(117), row(125)])).toBe(false);
    });

    it("returns true for a measure that no text reports", () => {
      expect(isWorse(measures, ["edited"])).toBe(true);
    });

    it("ignores a measure within its limit", () => {
      const [{ measures }] = found(105).slowdowns;
      expect(isWorse(measures, ["edited"])).toBe(false);
    });
  });

  describe("post()", () => {
    it("files one Topic for each action", async () => {
      const board = new FakeBoard();
      await post(board, found(120, ["Search", "Open"]), quiet);
      expect(board.topics.map((t) => t.title.split(": ")[1])).toEqual([
        "Search",
        "Open",
      ]);
    });

    it("leaves the Topic alone while the action stays as slow", async () => {
      const board = new FakeBoard();
      for (const ms of [120, 131, 110]) await post(board, found(ms), quiet);
      expect(board.topics).toHaveLength(1);
      expect(board.topics[0].comments).toEqual([]);
    });

    it("comments once each time the action slows past its limit again", async () => {
      const board = new FakeBoard();
      for (const ms of [120, 140, 145, 160]) {
        await post(board, found(ms), quiet);
      }
      expect(board.topics).toHaveLength(1);
      expect(board.topics[0].comments).toHaveLength(2);
    });

    it("files a Topic when only part of a title matches", async () => {
      const board = new FakeBoard();
      await post(board, found(120, ["Search again"]), quiet);
      await post(board, found(120), quiet);
      expect(board.topics).toHaveLength(2);
    });

    it("ignores values in comments by other authors", async () => {
      const board = new FakeBoard();
      await post(board, found(120), quiet);
      board.say("0", "Ada", "| time | 100 ms | 900 ms | +800% | 10% |");
      await post(board, found(140), quiet);
      expect(board.topics[0].comments).toHaveLength(2);
    });

    it("posts the other actions when one fails, and then throws", async () => {
      class Failing extends FakeBoard {
        override file(title: string, body: string) {
          return title.endsWith("Search")
            ? Promise.reject(new Error("refused"))
            : super.file(title, body);
        }
      }
      const board = new Failing();
      await expect(post(board, found(120, ["Search", "Open"]), quiet))
        .rejects.toThrow('Could not post "Search": refused');
      expect(board.topics).toHaveLength(1);
    });
  });

  describe("checkBoard()", () => {
    it("refuses the sample on the team board alone", () => {
      const team = { address: DEFAULT_TOPICS_BOARD };
      expect(() => checkBoard("sample", team)).toThrow("test board");
      expect(() => checkBoard("finding.json", team)).not.toThrow();
      expect(() => checkBoard("sample", { address: "cf://h/s/cfrow1:0" })).not
        .toThrow();
    });
  });
});

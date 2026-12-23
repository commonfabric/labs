import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import {
  checkBoard,
  type Finding,
  findingSchema,
  isWorse,
  kindOf,
  post,
  sample,
  textOf,
  titleOf,
  type TopicBoard,
} from "./benchmark-topic.ts";
import { DEFAULT_TOPICS_BOARD } from "./topics/board.ts";
import { CfFailure } from "./topics/session.ts";
import { WriteFailure } from "./topics/write.ts";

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
    });
  }

  file(title: string, body: string) {
    this.topics.push({ title, body, comments: [] });
    return Promise.resolve();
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

    it("makes a commit's title and author one short line", () => {
      const finding = found(120);
      const clean = (title: string) =>
        findingSchema.parse({
          ...finding,
          slowdowns: [{
            ...finding.slowdowns[0],
            cause: {
              after: accepted,
              commits: [{ sha: tested, author: "Ada\tL", title }],
            },
          }],
        }).slowdowns[0].cause!.commits[0];
      expect(clean("Sort\trows\u202e").title).toBe("Sort rows");
      expect(clean("Sort").author).toBe("Ada L");
      expect(clean("\u202e").title).toBe("(none)");
      expect([...clean("😀".repeat(201)).title]).toHaveLength(200);
    });

    it("rejects two measures or two slowdowns with one name", () => {
      const twice = found(120);
      twice.slowdowns[0].measures.push(twice.slowdowns[0].measures[0]);
      expect(findingSchema.safeParse(twice).success).toBe(false);
      const actions = found(120, ["Search", "Search"]);
      expect(findingSchema.safeParse(actions).success).toBe(false);
    });

    it("rejects a limit too small for the growth that a Topic gives", () => {
      const finding = found(120);
      finding.slowdowns[0].measures[0].limitPercent = 0.5;
      expect(findingSchema.safeParse(finding).success).toBe(false);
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
      expect(text).toContain(
        "| time | 100 ms | 120 ms | +20.0% (over the limit) | 10% |",
      );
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
      expect(text).toContain("\\[x\\]\\(http:\\/\\/e\\) \\@ada");
    });
  });

  describe("isWorse()", () => {
    /** A finding with a time limit of 15% and a byte limit of 2%. */
    function night(
      [from, to]: number[],
      [fromBytes, toBytes]: number[] = [1000, 1000],
    ) {
      const finding = found(130);
      finding.slowdowns[0].measures = [
        { name: "time", unit: "ms", before: from, after: to, limitPercent: 15 },
        {
          name: "socket bytes",
          unit: "B",
          before: fromBytes,
          after: toBytes,
          limitPercent: 2,
        },
      ];
      return finding;
    }

    /** Whether `next` needs a comment after the `earlier` nights' texts. */
    function worse(next: Finding, ...earlier: Finding[]) {
      return isWorse(
        next.slowdowns[0].measures,
        earlier.map((finding) => textOf(finding, finding.slowdowns[0])),
      );
    }

    it("compares growth, whatever the speed of the night's machine", () => {
      expect(worse(night([200, 260]), night([100, 130]))).toBe(false);
      expect(worse(night([100, 200]), night([200, 260]))).toBe(true);
    });

    it("compares with the highest growth reported", () => {
      const nights = [night([100, 150]), night([100, 120])];
      expect(worse(night([100, 170]), ...nights)).toBe(false);
      expect(worse(night([100, 173]), ...nights)).toBe(true);
    });

    it("returns true when a measure first exceeds its limit", () => {
      const first = night([100, 130], [1000, 1019]);
      expect(worse(night([100, 130], [1000, 1030]), first)).toBe(true);
      expect(worse(night([100, 130], [1000, 1020]), first)).toBe(false);
    });

    it("returns false for the same finding at any scale or growth", () => {
      for (const scale of [0.001, 0.37, 1, 12345.678, 1e9]) {
        for (const growth of [1.1500001, 1.1504, 1.1505, 2.3456, 1e5]) {
          const same = night([scale, scale * growth]);
          expect(findingSchema.safeParse(same).success).toBe(true);
          expect(worse(same, same)).toBe(false);
        }
      }
    });

    it("returns true when no text reports the measure", () => {
      expect(isWorse(night([100, 130]).slowdowns[0].measures, ["edited"]))
        .toBe(true);
    });
  });

  describe("post()", () => {
    it("files one Topic for each action", async () => {
      const board = new FakeBoard();
      await post(board, found(120, ["Search", "Open"]), quiet, quiet);
      expect(board.topics.map((t) => t.title.split(": ")[1])).toEqual([
        "Search",
        "Open",
      ]);
    });

    it("leaves the Topic alone while the action stays as slow", async () => {
      const board = new FakeBoard();
      for (const ms of [120, 131, 110]) {
        await post(board, found(ms), quiet, quiet);
      }
      expect(board.topics).toHaveLength(1);
      expect(board.topics[0].comments).toEqual([]);
    });

    it("comments once each time the action slows past its limit again", async () => {
      const board = new FakeBoard();
      for (const ms of [120, 140, 145, 160]) {
        await post(board, found(ms), quiet, quiet);
      }
      expect(board.topics).toHaveLength(1);
      expect(board.topics[0].comments).toHaveLength(2);
    });

    it("files a Topic when only part of a title matches", async () => {
      const board = new FakeBoard();
      await post(board, found(120, ["Search again"]), quiet, quiet);
      await post(board, found(120), quiet, quiet);
      expect(board.topics).toHaveLength(2);
    });

    it("ignores values in comments by other authors", async () => {
      const board = new FakeBoard();
      await post(board, found(120), quiet, quiet);
      board.say(
        "0",
        "Ada",
        "| time | 100 ms | 900 ms | +800.0% (over the limit) | 10% |",
      );
      await post(board, found(140), quiet, quiet);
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
      const said: string[] = [];
      await expect(
        post(
          board,
          found(120, ["Search", "Open"]),
          (message) => said.push(message),
          quiet,
        ),
      ).rejects.toThrow("Could not post 1 of 2 slowdowns");
      expect(board.topics).toHaveLength(1);
      expect(said).toEqual([
        'Could not post "Search" (Error).',
        'Filed a Topic for "Open".',
      ]);
    });
  });

  describe("kindOf()", () => {
    const refused = new CfFailure({ status: "refused", message: "secret" });

    it("names the status that cf reported, and no text", () => {
      expect(kindOf(refused)).toBe("cf reported refused");
      expect(kindOf(new TypeError("secret"))).toBe("TypeError");
      expect(kindOf(new CfFailure({ status: "a secret" }))).toBe("Error");
    });

    it("says whether a failed write is on the board", () => {
      for (
        const outcome of ["not committed", "unknown", "committed"] as const
      ) {
        expect(kindOf(new WriteFailure("secret", "f00d", outcome, refused)))
          .toBe("cf reported refused; invocation f00d: " + outcome);
      }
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

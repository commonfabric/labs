import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import {
  comment,
  type Finding,
  findingSchema,
  markOf,
  type PullRequests,
  reminderMarkOf,
  summaryOf,
} from "./benchmark-comment.ts";

const sha = (digit: string) => digit.repeat(40);

const commitOf = (digit: string) => ({
  sha: sha(digit),
  author: "Ada",
  title: `Change ${digit}`,
});

const slowdown = (
  action: string,
  commits?: string[],
  unresolved?: string,
): Finding["slowdowns"][number] => ({
  action,
  measures: [
    { name: "time", unit: "ms", before: 80, after: 100, limitPercent: 5 },
    { name: "bytes", unit: "B", before: 27234, after: 27300, limitPercent: 2 },
  ],
  ...(commits && {
    cause: {
      after: sha("a"),
      commits: commits.map(commitOf),
      ...(unresolved && { unresolved }),
    },
  }),
});

const findingWith = (...slowdowns: Finding["slowdowns"]): Finding => ({
  benchmark: "Bakery",
  accepted: sha("a"),
  tested: sha("f"),
  run: "https://github.com/commonfabric/labs/actions/runs/7",
  slowdowns,
});

/** Pull requests in memory, where commit `b…` merged as #1 and `c…` as #2. */
class FakePulls implements PullRequests {
  readonly held: { id: number; pull: number; body: string; author: string }[] =
    [];

  mergedAs(commit: string) {
    const pull = { [sha("b")]: 1, [sha("c")]: 2 }[commit];
    return Promise.resolve(pull);
  }

  comments(pull: number) {
    return Promise.resolve(this.held.filter((c) => c.pull === pull));
  }

  post(pull: number, body: string, author = "github-actions[bot]") {
    this.held.push({ id: this.held.length, pull, body, author });
    return Promise.resolve();
  }

  edit(id: number, body: string) {
    this.held[id].body = body;
    return Promise.resolve();
  }
}

async function commented(
  pulls: FakePulls,
  finding: Finding,
  night = "2026-01-30",
) {
  const reports: string[] = [];
  await comment(pulls, finding, night, (message) => reports.push(message));
  return reports;
}

describe("benchmark-comment", () => {
  describe("comment()", () => {
    it("says what got slower, by how much, over which limit, and in which run", async () => {
      const pulls = new FakePulls();
      await commented(pulls, findingWith(slowdown("Glaze", ["b"])));
      const [{ pull, body }] = pulls.held;
      expect(pull).toBe(1);
      expect(body).toContain(
        "| Glaze | time | 80 ms | 100 ms | **+25.0%** | 5% |",
      );
      expect(body).toContain(
        "| Glaze | bytes | 27234 B | 27300 B | +0.2% | 2% |",
      );
      expect(body).toContain("/actions/runs/7");
      expect(body).toContain("What you can do:");
    });

    it("puts all actions that a pull request slowed in one comment", async () => {
      const pulls = new FakePulls();
      await commented(
        pulls,
        findingWith(
          slowdown("Glaze", ["b"]),
          slowdown("Fry", ["c"]),
          slowdown("Knead", ["b"]),
        ),
      );
      expect(pulls.held.map(({ pull }) => pull)).toEqual([1, 2]);
      expect(pulls.held[0].body).toContain("| Glaze |");
      expect(pulls.held[0].body).toContain("| Knead |");
      expect(pulls.held[0].body).not.toContain("| Fry |");
    });

    it("edits its comment on a later night", async () => {
      const pulls = new FakePulls();
      await commented(pulls, findingWith(slowdown("Glaze", ["b"])));
      const later = findingWith(slowdown("Glaze", ["b"]));
      later.run = later.run.replace("/7", "/8");
      await commented(pulls, later);
      expect(pulls.held.length).toBe(1);
      expect(pulls.held[0].body).toContain("/actions/runs/8");
    });

    it("keeps one comment for each benchmark", async () => {
      const pulls = new FakePulls();
      const finding = findingWith(slowdown("Glaze", ["b"]));
      await commented(pulls, finding);
      await commented(pulls, { ...finding, benchmark: "Bakery shop" });
      expect(pulls.held.length).toBe(2);
    });

    describe("when a slowdown lasts", () => {
      const finding = findingWith(slowdown("Glaze", ["b"]));

      async function after(...nights: string[]) {
        const pulls = new FakePulls();
        for (const night of nights) await commented(pulls, finding, night);
        return pulls;
      }

      it("posts one reminder on the third night in a row", async () => {
        expect((await after("2026-01-30", "2026-01-31")).held.length).toBe(1);
        const { held } = await after("2026-01-30", "2026-01-31", "2026-02-01");
        expect(held.length).toBe(2);
        expect(held[1].pull).toBe(1);
        expect(held[1].body).toContain("after 3 nights in a row");
        expect(held[1].body).toContain("/pull/1#issuecomment-0");
      });

      it("edits the reminder on later nights", async () => {
        const { held } = await after(
          ...["2026-01-30", "2026-01-31", "2026-02-01", "2026-02-02"],
        );
        expect(held.length).toBe(2);
        expect(held[1].body).toContain("after 4 nights in a row");
      });

      it("counts from one again after a night without the slowdown", async () => {
        const pulls = await after(
          ...["2026-01-28", "2026-01-29", "2026-01-31", "2026-02-01"],
        );
        expect(pulls.held.length).toBe(1);
        await commented(pulls, finding, "2026-02-02");
        expect(pulls.held.length).toBe(2);
      });

      it("counts several runs of one date as one night", async () => {
        const { held } = await after(
          ...["2026-01-30", "2026-01-30", "2026-01-31", "2026-01-31"],
        );
        expect(held.length).toBe(1);
      });

      it("adds no night for an old run that is started again", async () => {
        const pulls = await after("2026-01-30", "2026-01-31", "2026-01-30");
        expect(pulls.held.length).toBe(1);
        await commented(pulls, finding, "2026-02-01");
        expect(pulls.held.length).toBe(2);
      });

      it("posts no second reminder when the slowdown returns", async () => {
        const { held } = await after(
          ...["2026-01-01", "2026-01-02", "2026-01-03"],
          ...["2026-02-01", "2026-02-02", "2026-02-03"],
        );
        expect(
          held.filter(({ body }) => body.startsWith(reminderMarkOf(finding)))
            .length,
        ).toBe(1);
        expect(held.length).toBe(2);
      });
    });

    it("leaves a person's comment that quotes the mark alone", async () => {
      const pulls = new FakePulls();
      const finding = findingWith(slowdown("Glaze", ["b"]));
      const quote = markOf(finding) + " is odd";
      await pulls.post(1, quote, "ada");
      await commented(pulls, finding);
      expect(pulls.held.length).toBe(2);
      expect(pulls.held[0].body).toBe(quote);
    });

    it("comments nowhere when the cause is not one commit with a pull request", async () => {
      const pulls = new FakePulls();
      const reports = await commented(
        pulls,
        findingWith(
          slowdown("Glaze", ["b", "c"], "The time ran out."),
          slowdown("Fry"),
          slowdown("Knead", ["d"]),
          slowdown("Proof", ["b"], "It was fast later."),
        ),
      );
      expect(pulls.held).toEqual([]);
      expect(reports).toEqual([
        'No single commit is known to have slowed "Glaze", "Fry", "Proof".',
        `No pull request merged as ${sha("d")}, which slowed "Knead".`,
      ]);
    });
  });

  describe("summaryOf()", () => {
    it("lists every commit that can be the cause, and why several are left", () => {
      const text = summaryOf(
        findingWith(slowdown("Glaze", ["b", "c"], "The time ran out.")),
      );
      expect(text).toContain("one of the 2 commits");
      expect(text).toContain("The time ran out.");
      expect(text).toContain("Change b, by Ada");
      expect(text).toContain("Change c, by Ada");
    });

    it("says when the only possible commit was not confirmed", () => {
      const text = summaryOf(
        findingWith(slowdown("Glaze", ["b"], "It was fast later.")),
      );
      expect(text).toContain("can be this commit. It was fast later.");
      expect(text).not.toContain("The first version over the limit");
    });

    it("lists the commits once for the actions that share them", () => {
      const text = summaryOf(
        findingWith(slowdown("Glaze", ["b"]), slowdown("Fry", ["b"])),
      );
      expect(text.split("Change b").length).toBe(2);
    });

    it("says when the search did not finish", () => {
      expect(summaryOf(findingWith(slowdown("Glaze"))))
        .toContain("did not finish the search");
    });

    it("does not let a commit's title name a person", () => {
      const finding = findingWith(slowdown("Glaze", ["b"]));
      finding.slowdowns[0].cause!.commits[0].title = "Thank @ada";
      expect(summaryOf(finding)).toContain("Thank \\@ada");
    });
  });

  describe("findingSchema", () => {
    it("refuses a benchmark name that would end the hidden mark", () => {
      const finding = findingWith(slowdown("Glaze", ["b"]));
      finding.benchmark = "Bakery -->";
      expect(findingSchema.safeParse(finding).success).toBe(false);
    });
  });
});

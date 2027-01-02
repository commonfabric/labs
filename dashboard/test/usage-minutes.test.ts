import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { DAY_MS, readAiUsage } from "../ai-usage.ts";
import { type AllUsage, readUsage } from "../router-usage.ts";
import { usageView } from "../tiles/usage.ts";
import { usageEvents } from "../usage-events.ts";
import type { UsageRead } from "../usage-findings.ts";
import { usagePage } from "../usage-overview.ts";
import { usageDetailsPage } from "../usage-page.ts";
import { nearestLimit, problems } from "../usage-problems.ts";
import { reasonSums } from "../usage-reasons.ts";
import { percentile, waitsIn, waitText } from "../usage-times.ts";
import { finalLines, soFarLine, startLine } from "./ai-usage-lines.ts";
import {
  HOUR_MS,
  line,
  refusalLine,
  report,
  settingsLine,
  timesLines,
} from "./router-usage-reports.ts";

const TODAY = Date.parse("2026-12-22T00:00:00Z");
const ENDS = TODAY + DAY_MS;
const HOUR = TODAY + 9 * HOUR_MS;
const NOW = HOUR + HOUR_MS + 26 * 60_000;
const TEN = 600_000;
const A = "memory-router-x-aaaa";
const B = "memory-router-x-bbbb";

type Rows = string[][];

const readOf = (rows: Rows, ai?: Rows): UsageRead => {
  const usage = readUsage(rows);
  const routers: AllUsage = {
    ...usage,
    silent: [],
    history: usage,
    project: "p",
  };
  return { routers, ai: ai && readAiUsage(ai) };
};
const routersIn = (rows: Rows) =>
  readUsage(rows).deployments.flatMap(({ routers }) => routers);
const pageOf = (rows: Rows, ai?: Rows) => usagePage(readOf(rows, ai), NOW);
const headline = (body: string) =>
  body.match(/<h1>.*?<\/span>(.*?)<\/h1>/)?.[1];
const section = (body: string, id: string) =>
  body.split(`<section id="${id}">`)[1]?.split("</section>")[0] ?? "";
const figureOf = (body: string, name: string) =>
  body.match(new RegExp(`<small>${name}</small><b>(.*?)</b><span>(.*?)</span>`))
    ?.slice(1);

/** One router's hour with so many clients, and those that we refused. */
const hourOf = (host: string, hour: number, clients: number, ours = 0): Rows => [
  report(host, hour, "everything", "bytes-to-client", { max: 100 }),
  report(host, hour, "principal", "bytes-to-client", {
    scopes: clients,
    max: 10,
  }),
  ...(ours > 0
    ? [report(host, hour, "principal", "refused-by-us", { scopes: ours })]
    : []),
];

describe("the lines on ten minutes", () => {
  it("are read, and a line that lacks a field or has too many ranges is damaged", () => {
    const good = [
      refusalLine(A, HOUR, "space-moved", "ours", { longest_ms: 2100 }),
      ...timesLines(A, HOUR, "read", "all", [60, 1, 2, 3, 4, 5, 6]),
    ];
    const usage = readUsage(good);
    expect(usage.damaged).toEqual([]);
    const [{ minutes }] = usage.deployments[0].routers;
    expect(minutes.refusals[0]).toMatchObject({
      from: HOUR,
      reason: "space-moved",
      longestMs: 2100,
    });
    expect(minutes.ranges[0].counts.slice(59)).toEqual([0, 1, 2, 3, 4, 5, 6]);

    const bad = [
      refusalLine(A, HOUR, "space-moved", "ours", { requests: null }),
      refusalLine(A, HOUR, "space-moved", "ours", { group: 3 }),
      refusalLine(A, HOUR, "x' ; reboot '", "ours"),
      ...timesLines(A, HOUR, "read", "all", [61, 1, 2, 3, 4, 5, 6]).slice(1),
      line(A, HOUR, {
        event: "memory-router-usage-time-ranges",
        from: HOUR / 1000,
        request: "read",
        who: "all",
        first_bucket: 1,
        buckets: "many",
      }),
    ];
    expect(readUsage(bad).damaged).toHaveLength(5);
  });

  it("count once when they are stored twice", () => {
    const one = refusalLine(A, HOUR, "space-moved", "ours", { requests: 4 });
    expect(reasonSums(routersIn([one, one]))[0].requests).toBe(4);
  });

  it("says that there are no reports yet, and not that there is nothing", () => {
    const { body } = pageOf(hourOf(A, HOUR, 9));
    for (const id of ["reasons", "times"]) {
      expect(section(body, id)).toContain("No reports yet.");
      expect(section(body, id)).not.toContain("<table");
    }
    expect(figureOf(body, "response time")).toEqual(["—", "no reports yet"]);
    expect(body).toContain("Whether others became slower: no reports yet.");
    expect(body).toContain("Not seen from here: connections that a router closes");
    expect(usagePage({}, NOW).body).not.toContain("No reports yet.");
  });
});

describe("refusals by reason", () => {
  const reasonsOf = (...rows: Rows) =>
    section(pageOf([...hourOf(A, HOUR, 9), ...rows]).body, "reasons");

  it("adds up requests and their ends, and not clients", () => {
    const html = reasonsOf(
      refusalLine(A, HOUR, "space-moved", "ours", {
        clients: 3,
        requests: 5,
        came_through: 4,
        longest_ms: 2100,
      }),
      refusalLine(A, HOUR + TEN, "space-moved", "ours", {
        clients: 2,
        requests: 1,
        came_through: 1,
        end_unknown: 1,
        longest_ms: 400,
      }),
    );
    expect(html).toContain("<td>the space moved</td>");
    expect(html).toContain("5 came through later, 1 the client left first");
    expect(html).toContain('<td class="number">6</td>');
    expect(html).toContain(">2.1 s</td>");
    expect(html).toContain(">3 clients</td>");
    expect(html).not.toContain(">5 clients</td>");
    expect(html).toContain("A bar counts requests, not people.");
  });

  it("draws only the ends, also when they are more than the requests", () => {
    const html = reasonsOf(
      refusalLine(A, HOUR, "stream-lost", "ours", {
        requests: 1,
        came_through: 3,
      }),
      refusalLine(A, HOUR, "link-lost", "ours", { requests: 2 }),
    );
    expect(html.match(/style="flex:[^"]*"/g)).toEqual(['style="flex:3"']);
    expect(html).toContain("no end yet");
    expect(html).not.toMatch(/>-\d/);
  });

  it("keeps what refused nothing out of the table", () => {
    const html = reasonsOf(
      refusalLine(A, HOUR, "not-placed", "unknown", {
        outcome: "not-found",
        requests: 7,
      }),
      refusalLine(A, HOUR, "worker-closed", "unknown", {
        outcome: "client-left",
      }),
    );
    expect(html).toContain("No request was refused in 72 hours.");
    expect(html).toContain("the space was not found, for 7 requests");
    const { body, status } = pageOf([
      ...hourOf(A, HOUR, 9),
      refusalLine(A, HOUR, "not-placed", "unknown", {
        outcome: "not-found",
        clients: 9,
      }),
    ]);
    expect(headline(body)).toBe("No client had requests refused");
    expect(status).toBe("good");
  });

  it("tells a limit that would have refused from one that did", () => {
    const limit = (outcome: string) =>
      reasonsOf(refusalLine(A, HOUR, "key-connection-rate", "limit", {
        outcome,
      }));
    expect(limit("would-refuse")).toContain("only reported, not refused");
    expect(limit("refused")).toContain("a limit did its work");
    expect(limit("refused")).not.toContain("only reported");
  });

  it("says of each fault of ours whether a move can be its cause", () => {
    const said = (reason: string) =>
      reasonsOf(refusalLine(A, HOUR, reason, "ours"))
        .match(/<td>.*?<\/td><td>(.*?)<\/td>/)?.[1];
    expect(["space-moved", "host-fault", "stream-lost"].map(said)).toEqual([
      "a space moved",
      "our own fault",
      "our own fault, if it goes on",
    ]);
  });

  it("shows a reason that it does not know by its word, and addresses", () => {
    const html = reasonsOf(
      refusalLine(A, HOUR, "new-reason", "other", {
        scope: "address",
        clients: 2,
      }),
    );
    expect(html).toContain("<td>new-reason</td>");
    expect(html).toContain("<td>not known</td>");
    expect(html).toContain(">2 addresses</td>");
  });

  it("says when only some routers give reasons", () => {
    const html = reasonsOf(
      ...hourOf(B, HOUR, 3),
      refusalLine(A, HOUR, "space-moved", "ours"),
    );
    expect(html).toContain("1 of 2 routers say the reasons.");
    expect(reasonsOf(refusalLine(A, HOUR, "space-moved", "ours")))
      .not.toContain("say the reasons");
  });

  it("gives the word and the program for the journal on the details page", () => {
    const details = (...rows: Rows) =>
      section(usageDetailsPage(readOf(rows), NOW).body, "reasons");
    const html = details(
      refusalLine(A, HOUR, "space-moved", "ours", { requests: 2, times: 6 }),
      refusalLine(A, HOUR, "stopped", "limit"),
      refusalLine(A, HOUR, "host-refused", "unknown"),
      refusalLine(A, HOUR, "worker-limit", "ours", { scope: "address" }),
      refusalLine(A, HOUR, "worker-closed", "unknown", {
        outcome: "client-left",
      }),
    );
    const rows = [...html.matchAll(/<code>(.*?)<\/code>.*?<code>(.*?)<\/code>/g)]
      .map(([, word, unit]) => [word, unit.replaceAll("memory-router-", "")]);
    expect(rows).toEqual([
      ["space-moved", "directory<br>link"],
      ["worker-limit", "listener"],
      ["host-refused", "link"],
      ["worker-closed", "directory<br>link"],
      ["stopped", "link"],
    ]);
    expect(html).toContain('<td class="number">2</td><td class="number">6</td>');
    expect(details(...hourOf(A, HOUR, 2))).toBe("");
  });
});

describe("the status from reasons", () => {
  const fault = (reason: string, clients: number, from = HOUR + 50 * 60_000) =>
    refusalLine(A, from, reason, "ours", { clients, requests: clients });

  it("is red at once for a fault that no move causes, if it met many", () => {
    const calm = hourOf(A, HOUR, 20);
    const { body, status } = pageOf([...calm, fault("host-fault", 3)]);
    expect(status).toBe("bad");
    expect(headline(body)).toBe(
      "At least 3 clients had requests refused: the host sent something that it may not send, from 09:50 UTC",
    );
    expect(body).toContain("In it, at least 3 clients (15%) had requests refused");
    expect(body).toContain("| grep -E 'host-fault'");
    expect(pageOf([...calm, fault("host-fault", 2)]).status).toBe("warn");
    expect(pageOf([...hourOf(A, HOUR, 40), fault("host-fault", 3)]).status)
      .toBe("warn");
    expect(pageOf([...calm, fault("space-moved", 3)]).body)
      .not.toContain("<article class=\"red\"");
  });

  it("does not wait for an hourly report, and ends after two hours", () => {
    const line = (from: number) =>
      refusalLine(A, from, "worker-start-failed-process", "ours", {
        scope: "address",
        clients: 4,
        requests: 9,
        came_through: 2,
      });
    const { body, status } = pageOf([line(HOUR + HOUR_MS)]);
    expect(status).toBe("bad");
    expect(headline(body)).toContain("At least 4 addresses could not connect");
    expect(body).toContain("No hour is reported yet.");
    expect(body).toContain("(9 requests, 2 came through later)");
    expect(pageOf([line(HOUR - 2 * HOUR_MS)]).body).not.toContain("<article");
    expect(usageView(readOf([line(HOUR + HOUR_MS)]), NOW)).toMatchObject({
      status: "bad",
      value: "our own fault",
    });
  });

  it("stays while its hour is the last one, and yields to what is worse", () => {
    const hour = HOUR - HOUR_MS;
    const early = refusalLine(A, hour, "host-fault", "ours");
    const rows = [...hourOf(A, hour, 9), early];
    const [found] = problems(readOf(rows), hour + 2.9 * HOUR_MS);
    expect(found.title).toContain("the host sent something that it may not send");
    expect(problems(readOf(rows), hour + 9 * HOUR_MS)
      .filter(({ urgent }) => urgent)).toEqual([]);

    const red = refusalLine(A, HOUR, "host-busy", "unknown", { clients: 9 });
    const { body, status } = pageOf([
      ...hourOf(A, HOUR, 9),
      red,
      fault("host-fault", 1),
    ]);
    expect(status).toBe("bad");
    expect(headline(body)).toContain("and 9 for a reason not known here");
  });

  it("has one card for a reason, of the ten minutes with the most clients", () => {
    const found = problems(
      readOf([
        ...hourOf(A, HOUR, 9),
        fault("host-fault", 4),
        fault("host-fault", 3),
        fault("host-fault", 5),
      ]),
      NOW,
    );
    expect(found.map(({ clients }) => clients)).toEqual([5]);
  });

  it("tells a fault once, with what it did in the whole hour", () => {
    const rows = [
      ...hourOf(A, HOUR, 20, 4),
      refusalLine(A, HOUR, "host-fault", "ours", { clients: 2, requests: 30 }),
      fault("host-fault", 4),
    ];
    const found = problems(readOf(rows), NOW);
    expect(found.map(({ title }) => title)).toEqual([
      "At least 4 clients had requests refused: the host sent something that it may not send",
    ]);
    expect(found[0].who).toContain(
      "In the hour from 09:00 to 10:00 UTC. The hour before was not reported. " +
        "In that hour, from 09:00 to 10:00 UTC.",
    );
    expect(found[0].cause).toContain("(34 requests)");
    expect(headline(pageOf(rows).body)).not.toContain("more thing");

    const next = [...hourOf(A, HOUR, 20), fault("host-fault", 4, HOUR + HOUR_MS)];
    expect(problems(readOf(next), NOW)[0].who).toContain(
      "In the hour from 10:00 UTC, which is counted until 10:10 UTC, and not in the hour before.",
    );
  });

  it("keeps another fault of the hour apart from the urgent one", () => {
    const cards = (counted: number, ...others: Rows) => {
      const rows = [
        ...hourOf(A, HOUR, 20, counted),
        fault("host-fault", 4),
        ...others,
      ];
      return problems(readOf(rows), NOW).filter(({ urgent }) => !urgent);
    };
    const moved = refusalLine(A, HOUR, "space-moved", "ours", {
      clients: 1,
      requests: 9,
    });
    const [card, ...more] = cards(4, moved);
    expect(more).toEqual([]);
    expect(card.title).toContain("At least 1 client");
    expect(card.title).toContain("requests refused as a space moved");
    expect(card.cause).toContain("In that hour: the space moved (9 requests).");
    expect(card.cause).not.toContain("the host sent something that it may not send");
    expect(card.commands![1]).not.toContain("host-fault");
    // Of 7 clients, 4 at most met only the urgent fault.
    expect(cards(7, moved)[0].title).toContain("At least 3 clients");
    expect(cards(7)).toEqual([]);
  });

  it("is red for another fault of ours only in the second hour", () => {
    const of = (reason: string, hours: number) => {
      const rows = Array.from({ length: hours }, (_, back) => {
        const hour = HOUR - back * HOUR_MS;
        return [
          ...hourOf(A, hour, 9, 4),
          refusalLine(A, hour, reason, "ours", { clients: 2, requests: 8 }),
        ];
      }).flat();
      const page = pageOf(rows);
      const [card] = problems(readOf(rows), NOW);
      return { ...page, card };
    };
    const first = of("directory-unavailable", 1);
    expect(first.status).toBe("warn");
    expect(headline(first.body)).toBe(
      "At least 4 clients had requests refused through a fault of ours",
    );
    expect(first.card.todo).toContain("Look at the reasons");
    expect(first.card.cause).toContain(
      "In that hour: the directory of spaces could not be read (8 requests).",
    );
    expect(first.card.commands![1]).toContain(
      "-u memory-router-directory -u memory-router-link --since",
    );
    expect(of("directory-unavailable", 2).status).toBe("bad");
    expect(of("directory-unavailable", 2).card.cause)
      .not.toContain("A planned move");

    const moved = of("space-moved", 1);
    expect(moved.status).toBe("warn");
    expect(headline(moved.body)).toContain("because a space probably moved");
    expect(moved.card.todo).toContain("Nothing yet.");
    expect(moved.card.title).toContain("requests refused as a space moved");
    expect(first.card.title).toContain("requests refused by a fault of ours");
    expect(of("space-moved", 2).card.todo).toContain("Nothing yet.");
  });

  it("names three reasons, and says how many others there were", () => {
    const rows = [
      ...hourOf(A, HOUR, 9, 1),
      ...["link-lost", "dial-failed", "stream-lost", "host-closing", "link-lost"]
        .map((reason, index) =>
          refusalLine(A, HOUR + index * TEN, reason, "ours", {
            requests: 9 - index,
          })
        ),
    ];
    const [{ cause }] = problems(readOf(rows), NOW);
    expect(cause).toContain("the connection to the host broke (14 requests)");
    expect(cause).toContain("and 1 other reason.");
  });

  it("does not count the same refusals under the older kinds too", () => {
    const older = report(A, HOUR, "principal", "streams-refused-by-host", {
      scopes: 2,
    });
    const rows = [...hourOf(A, HOUR, 9, 2), older];
    const reason = refusalLine(A, HOUR, "stream-refused", "ours", {
      clients: 2,
    });
    const titles = (all: Rows) =>
      problems(readOf(all), NOW).map(({ title }) => title);
    expect(titles([...rows, reason])).toEqual([
      "At least 2 clients had requests refused as a space moved",
    ]);
    expect(titles([...hourOf(A, HOUR, 9), older])).toEqual([
      "At least 2 clients had a stream refused by the host of a space",
    ]);
  });

  it("is never red for what a space's own program refuses", () => {
    const of = (reason: string, clients: number) =>
      pageOf([
        ...hourOf(A, HOUR, 9),
        refusalLine(A, HOUR, reason, "unknown", {
          clients,
          requests: clients,
          refused_for_good: clients,
        }),
      ]).status;
    expect(of("host-refused", 9)).toBe("warn");
    expect(of("host-refused", 2)).toBe("good");
    expect(of("host-busy", 9)).toBe("bad");
    expect(of("host-busy", 2)).toBe("warn");
  });

  it("calls use heavy only when one router had three clients", () => {
    const busy = (...clients: number[]) =>
      pageOf(clients.flatMap((count, index) => [
        report([A, B][index], HOUR, "everything", "bytes-to-client", { max: 100 }),
        report([A, B][index], HOUR, "principal", "bytes-to-client", {
          scopes: count,
          max: 200,
        }),
      ])).body.match(/<span class="dot (\w+)"><\/span>(?:<[^>]*>)*The busiest client/)?.[1];
    expect(busy(2, 2)).toBe("green");
    expect(busy(3)).toBe("amber");
  });

  it("marks a space's own refusals as notable in the history", () => {
    const marks = (reason: string) => {
      const row = refusalLine(A, HOUR, reason, "unknown");
      const all = usageEvents(readUsage([...hourOf(A, HOUR, 9), row]), undefined);
      return all.filter(({ kind }) => kind === "limit").map(({ level }) => level);
    };
    expect(marks("host-refused")).toEqual(["notable"]);
    expect(marks("host-busy")).toEqual(["look"]);
  });

  it("is calm about a limit, and counts a block among them", () => {
    const { body, status } = pageOf([
      ...hourOf(A, HOUR, 9),
      refusalLine(A, HOUR, "stopped", "limit", { clients: 1, requests: 40 }),
    ]);
    expect(status).toBe("good");
    expect(headline(body)).toBe(
      "At least 1 client had requests refused by a limit",
    );
  });

  it("tells of connections that a router turns away through a fault of ours", () => {
    const of = (hours: number) =>
      pageOf(
        Array.from({ length: hours }, (_, back) => [
          ...hourOf(A, HOUR - back * HOUR_MS, 9),
          refusalLine(
            A,
            HOUR - back * HOUR_MS,
            "unauthenticated-limit",
            "ours",
            { scope: "address", clients: 6 },
          ),
        ]).flat(),
      );
    expect(of(1).status).toBe("warn");
    expect(of(2).status).toBe("bad");
    expect(headline(of(2).body)).toContain(
      "At least 6 addresses were turned away before sign-in by a fault of ours",
    );
    expect(of(1).body).toContain("are among the refusals by reason");
  });
});

describe("percentile()", () => {
  const counts = (at: Record<number, number>) =>
    Array.from({ length: 66 }, (_, index) => at[index] ?? 0);

  it("is the end of the range in which so many answers are", () => {
    // Range 1 ends at 1.25 ms, range 4 at 2 ms, and range 64 at 65,536 ms.
    expect(percentile(counts({ 0: 9 }), 50, 99)).toBe(1);
    expect(percentile(counts({ 1: 50, 4: 50 }), 50, 99)).toBe(1.25);
    expect(percentile(counts({ 1: 50, 4: 50 }), 51, 99)).toBe(2);
    expect(percentile(counts({ 64: 1 }), 50, 1e6)).toBe(65_536);
  });

  it("is never more than the longest time", () => {
    expect(percentile(counts({ 4: 1 }), 95, 1.8)).toBe(1.8);
    expect(percentile(counts({ 65: 1 }), 95, 90_000)).toBe(90_000);
  });

  it("is written in the unit that fits", () => {
    expect([0.5, 320, 1536, 24_576].map(waitText))
      .toEqual(["under 1 ms", "320 ms", "1.5 s", "25 s"]);
  });
});

describe("response times", () => {
  const timesOf = (...rows: Rows) =>
    section(pageOf([...hourOf(A, HOUR, 9), ...rows]).body, "times");

  it("come from the counts of all routers and ten minutes together", () => {
    const routers = routersIn([
      ...timesLines(A, HOUR, "save", "all", [1, 90], { waited: 1, clients: 4 }),
      ...timesLines(B, HOUR, "save", "all", [37, 6], { waited: 2, clients: 5 }),
      ...timesLines(A, HOUR + TEN, "save", "all", [1, 4], { unanswered: 2 }),
      ...timesLines(A, HOUR, "read", "all", [60, 50]),
      ...timesLines(A, HOUR - HOUR_MS, "save", "all", [60, 50]),
    ]);
    expect(waitsIn(routers, "save", "all", HOUR)).toMatchObject({
      answered: 100,
      p50: 1.25,
      p95: 640,
      unanswered: 2,
      waited: { clients: 2, of: 5, overMs: 2000 },
    });
    expect(waitsIn(routers, "save", "others", HOUR)).toBeUndefined();
  });

  it("shows everybody, and the others without the busiest", () => {
    const html = timesOf(
      ...timesLines(A, HOUR, "save", "all", [37, 200], { waited: 2 }),
      ...timesLines(A, HOUR, "save", "others", [29, 50]),
      ...timesLines(A, HOUR, "read", "all", [1, 30], { unanswered: 1 }),
    );
    const rows = html.split("<tr>").slice(2);
    expect(rows).toHaveLength(4);
    expect(rows[0]).toContain("saves, everybody");
    expect(rows[0]).toContain(">640 ms</td>");
    expect(rows[0]).toContain(">2 of 3</td>");
    expect(rows[1]).toContain(">160 ms</td>");
    expect(rows[2]).toContain("0 of 3, and 1 request without an answer");
    expect(rows[3]).toContain("nobody else asked");
    expect(html).toContain("made up to 40% of a router's requests");
    expect(html).toContain("clients that waited over 2.0 s".replace(".0", ""));
  });

  it("says when only some routers measure them", () => {
    const save = timesLines(A, HOUR, "save", "all", [37, 30]);
    expect(timesOf(...hourOf(B, HOUR, 3), ...save))
      .toContain("1 of 2 routers measure them.");
    expect(timesOf(...save)).not.toContain("measure them");
  });

  it("gives no percentile of a few answers", () => {
    const html = (count: number) =>
      timesOf(...timesLines(A, HOUR, "save", "all", [37, count]));
    const dashes = (count: number) =>
      html(count).split("<tr>")[2].match(/>—</g)?.length ?? 0;
    expect([19, 20, 100].map(dashes)).toEqual([3, 1, 0]);
  });

  it("gives one number at the top, of saves or else of reads", () => {
    const shown = (...rows: Rows) =>
      figureOf(pageOf([...hourOf(A, HOUR, 9), ...rows]).body, "response time");
    const save = (count: number) =>
      timesLines(A, HOUR, "save", "all", [37, count]);
    const read = timesLines(A, HOUR, "read", "all", [29, 40]);
    expect(shown(...save(20), ...read)).toEqual([
      "640 ms",
      "or less for 95 of 100 saves, 08:10 to 09:10 UTC",
    ]);
    expect(shown(...read)![1]).toContain("95 of 100 reads");
    expect(shown(...save(3))).toEqual([
      "60 s",
      "the longest of 3 saves, 08:10 to 09:10 UTC",
    ]);
    expect(shown(...save(0))).toEqual([
      "—",
      "nothing was answered, 08:10 to 09:10 UTC",
    ]);
    expect(timesOf(...save(0))).toContain(">—<");
  });

  it("says whether the others became slower while one client is heavy", () => {
    const of = (range: number, before: number, share: number) =>
      pageOf([
        report(A, HOUR, "everything", "bytes-to-client", { max: 100 }),
        report(A, HOUR, "principal", "bytes-to-client", {
          scopes: 9,
          max: share,
        }),
        ...timesLines(A, HOUR - 2 * HOUR_MS, "save", "others", [29, before]),
        ...timesLines(A, HOUR, "save", "others", [range, 100]),
      ]).body.split("<h2>heavy use that nothing stops</h2>")[1].split("</ul>")[0];
    const slower = "That does not show that the busiest client is the cause";
    const dotOf = (html: string) =>
      html.match(/<span class="dot (\w+)"><\/span><span>95 of 100/)?.[1];
    expect(of(37, 100, 60)).toContain("took 640 ms or less");
    expect(of(37, 100, 60)).toContain(`Before, it was 160 ms. ${slower}`);
    expect(of(37, 100, 10)).not.toContain(slower);
    expect(of(30, 100, 60)).not.toContain(slower);
    expect([of(37, 100, 60), of(37, 100, 10), of(30, 100, 60)].map(dotOf))
      .toEqual(["amber", "amber", "green"]);
    expect(of(37, 99, 60)).toContain("too few answers to say whether that is usual");
    expect(dotOf(of(37, 99, 60))).toBe("gray");
    const few = pageOf([
      ...hourOf(A, HOUR, 9),
      ...timesLines(A, HOUR, "save", "others", [1, 3]),
    ]).body;
    expect(few).toContain("too few others asked");
  });
});

describe("what the page says of an earlier hour", () => {
  const past = (hour: number) => report(A, hour, "principal", "requests", {
    past_ceiling: 1,
  });
  const earlier = (...rows: Rows) =>
    pageOf([past(HOUR - HOUR_MS), ...hourOf(A, HOUR, 9), ...rows]);

  it("is in the first line and at the start of the card", () => {
    const { body } = earlier();
    expect(headline(body)).toBe(
      "No client had requests refused. 1 thing from an earlier hour needs a look",
    );
    expect(body).toContain(
      "In an earlier hour, 08:00 to 09:00 UTC: 1 client passed the limit on requests",
    );
    const refused = settingsLine(A, "refused", HOUR + HOUR_MS);
    expect(headline(earlier(refused).body)).toBe(
      "No client had requests refused, but 2 things need attention, 1 of them from an earlier hour",
    );
    const space = report(A, HOUR - HOUR_MS, "space", "requests", {
      past_ceiling: 1,
    });
    expect(headline(earlier(space).body)).toContain(
      "2 things from an earlier hour need a look",
    );
  });

  it("is not there for the last hour reported", () => {
    const { body } = pageOf([...hourOf(A, HOUR, 9), past(HOUR)]);
    expect(headline(body)).toBe(
      "No client had requests refused, but 1 thing needs attention",
    );
    expect(body).not.toContain("earlier hour");
  });

  it("counts the other things beside a fault that needs somebody at once", () => {
    const fault = refusalLine(A, HOUR + HOUR_MS, "host-fault", "ours");
    expect(headline(earlier(fault).body)).toContain(
      "from 10:00 UTC. 1 more thing needs attention",
    );
    const old = refusalLine(A, HOUR - 20 * 60_000, "host-fault", "ours");
    expect(headline(pageOf([...hourOf(A, HOUR, 9), old]).body)).toBe(
      "No client had requests refused. 1 thing from an earlier hour needs a look",
    );
  });
});

describe("the other corrections", () => {
  it("does not say that a client received more than all data", () => {
    const body = (share: number) =>
      pageOf([
        report(A, HOUR, "everything", "bytes-to-client", { max: 1000 }),
        report(A, HOUR, "principal", "bytes-to-client", { max: share }),
      ]).body;
    expect(body(1000)).toContain("The busiest client received all data in");
    expect(body(999)).toContain("received 99% or more of all data in");
    expect(body(1)).toContain("received under 1% of all data in");
  });

  it("names an AI limit before it can say where the use is going", () => {
    const started = NOW - HOUR_MS;
    const ai = (service: string, tokens: number) => [
      startLine(started, 1),
      soFarLine(NOW - 60_000, 1, ENDS, service, tokens, 1000),
    ];
    expect(nearestLimit(readOf([], ai("loom", 300)), NOW)).toEqual({
      what: "AI use of loom",
      share: 0.3,
      when: "too early to say whether it is passed today",
    });
    expect(nearestLimit(readOf([], ai("loom", 1000)), NOW)).toBeUndefined();
    expect(nearestLimit(readOf([], ai("alert-test", 3)), NOW)).toBeUndefined();
  });

  it("says that a day can lack its beginning, and how much where it is known", () => {
    const rowOf = (day: string, rows: Rows) => {
      const now = Date.parse(`${day}T12:00:00Z`) + DAY_MS;
      const { body } = usageDetailsPage({ ai: readAiUsage(rows) }, now);
      return body.split(`<td>${day}</td>`)[1].split("</tr>")[0];
    };
    const first = Date.parse("2026-12-31T00:00:00Z");
    const stored = [
      ...finalLines(first + 1, 0, first, { loom: 5 }),
      ...finalLines(first + DAY_MS + 1, 0, first + DAY_MS, { loom: 6 }),
    ];
    expect(rowOf("2026-12-30", stored)).toContain(
      "about 4% too low: the first 79 minutes are not stored",
    );
    expect(rowOf("2026-12-31", stored)).not.toContain("too low");
    const other = finalLines(ENDS + 1, 0, ENDS, { loom: 5 });
    expect(rowOf("2026-12-22", other)).toContain("can be too low");
    const whole = [startLine(TODAY - 1, 1), ...finalLines(ENDS + 1, 1, ENDS, { loom: 5 })];
    expect(rowOf("2026-12-22", whole)).not.toContain("too low");
  });
});

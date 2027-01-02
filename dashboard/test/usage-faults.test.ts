import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { DAY_MS, readAiUsage } from "../ai-usage.ts";
import { type AllUsage, readUsage } from "../router-usage.ts";
import { usageView } from "../tiles/usage.ts";
import { usageEvents } from "../usage-events.ts";
import type { UsageRead } from "../usage-findings.ts";
import { usagePage } from "../usage-overview.ts";
import { usageDetailsPage } from "../usage-page.ts";
import { problems } from "../usage-problems.ts";
import { reasonText } from "../usage-reasons.ts";
import { percentile } from "../usage-times.ts";
import { finalLines, soFarLine } from "./ai-usage-lines.ts";
import {
  HOUR_MS,
  refusalLine,
  report,
  settingsLine,
  timesLines,
} from "./router-usage-reports.ts";

const TODAY = Date.parse("2026-12-22T00:00:00Z");
const HOUR = TODAY + 9 * HOUR_MS;
const NEXT = HOUR + HOUR_MS;
const NOW = NEXT + 26 * 60_000;
const TEN = 600_000;
const A = "memory-router-x-aaaa";
const B = "memory-router-x-bbbb";

type Rows = string[][];

const readOf = (rows: Rows, ai?: Rows): UsageRead => {
  const usage = readUsage(rows);
  const routers: AllUsage = { ...usage, silent: [], history: usage, project: "p" };
  return { routers, ai: ai && readAiUsage(ai) };
};
const pageOf = (rows: Rows, now = NOW) => usagePage(readOf(rows), now);
const statusOf = (rows: Rows) => pageOf(rows).status;
const headline = ({ body }: { body: string }) =>
  body.match(/<h1>.*?<\/span>(.*?)<\/h1>/)?.[1];
const titles = (rows: Rows, now = NOW) =>
  problems(readOf(rows), now).map(({ title }) => title);
const section = (body: string, id: string) =>
  body.split(`<section id="${id}">`)[1]?.split("</section>")[0] ?? "";
const figureOf = (rows: Rows, name: string, now = NOW) =>
  pageOf(rows, now).body
    .match(new RegExp(`<small>${name}</small><b>(.*?)</b><span>(.*?)</span>`))
    ?.slice(1);
const limitEvents = (rows: Rows) =>
  usageEvents(readUsage(rows), undefined).filter(({ kind }) => kind === "limit");

/** One router's hour with so many clients, and what else its report counts. */
const hourOf = (
  host: string,
  hour: number,
  clients: number,
  counts: Record<string, number> = {},
): Rows => [
  report(host, hour, "everything", "bytes-to-client", { max: 100 }),
  report(host, hour, "principal", "bytes-to-client", {
    scopes: clients,
    max: 10,
  }),
  ...Object.entries(counts).map(([resource, scopes]) =>
    report(host, hour, "principal", resource, { scopes })
  ),
];

const ours = (reason: string, clients: number, from: number, host = A) =>
  refusalLine(host, from, reason, "ours", { clients, requests: clients });

const addresses = (reason: string, group: string, clients: number, from = HOUR) =>
  refusalLine(A, from, reason, group, { scope: "address", clients });

/** A line on `reason` in each ten minutes of an hour, each of so many clients. */
const eachTen = (reason: string, clients: number, hour: number): Rows =>
  Array.from({ length: 6 }, (_, index) =>
    ours(reason, clients, hour + index * TEN));

describe("an hour that no router has reported", () => {
  const outage = refusalLine(A, NEXT, "directory-unavailable", "ours", {
    clients: 20,
    requests: 900,
  });

  it("counts by its lines on ten minutes, before the report and without one", () => {
    const rows = [...hourOf(A, HOUR, 20), outage];
    const page = pageOf(rows);
    expect(page.status).toBe("warn");
    expect(headline(page)).toBe(
      "At least 20 clients had requests refused through a fault of ours",
    );
    expect(page.body).toContain("Since then, routers told of more refusals");
    expect(figureOf(rows, "had requests refused")?.[0]).toBe("at least 20");
    expect(usageView(readOf(rows), NOW)).toMatchObject({
      status: "warn",
      value: "requests refused",
    });
    expect(statusOf(hourOf(A, HOUR, 20))).toBe("good");
  });

  it("is red when many met it in the hour before too", () => {
    const before = (clients: number) => [
      ...hourOf(A, HOUR, 20, { "refused-by-us": clients }),
      ours("directory-unavailable", clients, HOUR + 5 * TEN),
      outage,
    ];
    expect(statusOf(before(9))).toBe("bad");
    // Of 20 clients, one is not many.
    expect(statusOf(before(1))).toBe("warn");
  });

  it("counts for a router that was killed while another one reports", () => {
    const rows = [
      ...hourOf(A, HOUR - HOUR_MS, 20),
      ours("directory-unavailable", 20, HOUR + TEN),
      ...hourOf(B, HOUR - HOUR_MS, 5),
      ...hourOf(B, HOUR, 5),
    ];
    expect(statusOf(rows)).toBe("warn");
    expect(headline(pageOf(rows))).toContain("At least 20 clients");
    expect(limitEvents(rows).map(({ text, where }) => [text, where])).toEqual([[
      "20 clients had requests refused by a fault of ours, from 09:00 to 09:20 UTC.",
      A,
    ]]);
  });

  it("claims no clients served, no bytes and no part of the clients", () => {
    const rows = [outage];
    const page = pageOf(rows);
    expect(headline(page)).toBe(
      "At least 20 clients had requests refused through a fault of ours",
    );
    expect(page.body).toContain("No hour is reported yet.");
    expect(page.body).not.toContain("%)");
    expect(figureOf(rows, "clients served")).toEqual(["—", "no hour reported"]);
    expect(page.body).not.toContain("effect on clients, hour by hour");
    expect(page.body).toContain("has sent no hourly report");
    const calm = pageOf(timesLines(A, NEXT, "save", "all", [1, 5]));
    expect(headline(calm)).toBe("No router has reported in 72 hours");
    expect(calm.status).toBe("unknown");
  });

  it("counts for two hours after its last line, not after its first", () => {
    const rows = [outage, ours("directory-unavailable", 4, NEXT + 5 * TEN)];
    const last = NEXT + 61 * 60_000;
    expect(titles(rows, last + 2 * HOUR_MS - 60_000)).toHaveLength(1);
    expect(titles(rows, last + 2 * HOUR_MS + 60_000)).toEqual([]);
  });

  it("does not hide a router that has reported only the hour before", () => {
    const rows = [
      ...hourOf(B, HOUR - HOUR_MS, 9, { "refused-by-us": 5 }),
      ours("directory-unavailable", 5, HOUR - TEN, B),
      ...hourOf(A, HOUR, 9),
    ];
    expect(titles(rows)).toHaveLength(1);
    expect(titles(rows)[0]).toContain("At least 5 clients");
  });

  it("counts no longer two hours after its last line", () => {
    expect(titles([outage], NEXT + 2 * HOUR_MS)).toHaveLength(1);
    expect(titles([outage], NEXT + 3 * HOUR_MS)).toEqual([]);
  });
});

describe("the color of an urgent fault", () => {
  it("is never milder than that of another with the same numbers", () => {
    const of = (reason: string) => {
      const rows = [HOUR - HOUR_MS, HOUR].flatMap((hour) => [
        ...hourOf(A, hour, 9, { "refused-by-us": 6 }),
        ...eachTen(reason, 1, hour),
      ]);
      return [statusOf(rows), titles(rows)[0]];
    };
    expect(of("stream-lost")).toEqual([
      "bad",
      "At least 6 clients had requests refused by a fault of ours",
    ]);
    expect(of("host-fault")).toEqual([
      "bad",
      "At least 6 clients had requests refused: the host sent something that it may not send",
    ]);
  });

  it("is red when it and another fault are many only together", () => {
    const rows = [HOUR - HOUR_MS, HOUR].flatMap((hour) => [
      ...hourOf(A, hour, 9, { "refused-by-us": 9 }),
      ...eachTen("host-fault", 2, hour),
      ...eachTen("stream-lost", 2, hour),
    ]);
    const found = problems(readOf(rows), NOW);
    expect(found.map(({ status, clients }) => [status, clients]))
      .toEqual([["bad", 2], ["warn", 2]]);
    expect(headline(pageOf(rows))).toContain("At least 2 clients");
    expect(pageOf(rows).body).toContain("In it, at least 9 clients");
  });

  it("is that of the router where it is worst, not where the most met it", () => {
    const few = [...hourOf(B, HOUR, 5), ours("host-fault", 3, HOUR, B)];
    const many = [...hourOf(A, HOUR, 100), ours("host-fault", 4, HOUR)];
    expect(statusOf(few)).toBe("bad");
    expect(statusOf(many)).toBe("warn");
    for (const rows of [[...many, ...few], [...few, ...many]]) {
      const [card, ...more] = problems(readOf(rows), NOW);
      expect(more).toEqual([]);
      expect(card).toMatchObject({ status: "bad", clients: 3 });
      expect(card.commands![0]).toContain(B);
    }
  });

  it("shows the one that goes on now, before an earlier one of more clients", () => {
    const rows = [
      ...hourOf(A, HOUR - HOUR_MS, 9),
      ours("host-fault", 5, HOUR - TEN),
      ...hourOf(A, HOUR, 9),
      ours("host-fault", 4, NEXT),
    ];
    const page = pageOf(rows);
    expect(page.status).toBe("bad");
    expect(headline(page)).toBe(
      "At least 4 clients had requests refused: the host sent something that it may not send, from 10:00 UTC",
    );
    expect(titles(rows)).toHaveLength(1);
  });

  it("puts what goes on now first among faults of one color", () => {
    const rows = [
      ...hourOf(A, HOUR, 9),
      refusalLine(A, HOUR, "host-busy", "unknown", { clients: 9 }),
      ours("host-fault", 4, NEXT),
    ];
    expect(problems(readOf(rows), NOW).map(({ clients }) => clients))
      .toEqual([4, 9]);
    expect(headline(pageOf(rows))).toContain("from 10:00 UTC. At least 9 clients");
  });

  it("takes each of the reasons that no move causes", () => {
    const of = (reason: string) =>
      statusOf([...hourOf(A, HOUR, 9), ours(reason, 3, HOUR)]);
    for (
      const reason of [
        "space-stuck",
        "route-limit",
        "host-route-limit",
        "host-fault",
        "worker-limit",
      ]
    ) expect([reason, of(reason)]).toEqual([reason, "bad"]);
    expect(["link-lost", "stream-lost", "host-closing"].map(of))
      .toEqual(["warn", "warn", "warn"]);
  });

  it("needs a client that was refused", () => {
    const of = (outcome: string) =>
      statusOf([
        ...hourOf(A, HOUR, 9),
        refusalLine(A, HOUR, "host-fault", "ours", { clients: 9, outcome }),
      ]);
    expect(of("refused")).toBe("bad");
    expect(of("client-left")).toBe("good");
  });

  it("says since when it has lasted by itself", () => {
    const after = (reason: string) => [
      ...hourOf(A, HOUR - HOUR_MS, 9),
      ...hourOf(A, HOUR, 9),
      ours(reason, 3, HOUR),
      ours("host-fault", 3, NEXT),
    ];
    const moved = after("space-moved");
    expect(headline(pageOf(moved))).toMatch(/, from 10:00 UTC/);
    expect(problems(readOf(moved), NOW)[0].who)
      .toContain("and not in the hour before.");
    const lasting = after("host-fault");
    expect(headline(pageOf(lasting))).toMatch(/, in each hour since 09:00 UTC$/);
    expect(problems(readOf(lasting), NOW)[0].who)
      .toContain("In every hour since 2026-12-22 09:00 UTC");
  });

  it("names the other urgent reasons of the hour by their number", () => {
    const [title] = titles([
      ...hourOf(A, HOUR, 9),
      ours("host-fault", 4, HOUR),
      ours("space-stuck", 2, HOUR),
    ]);
    expect(title).toBe(
      "At least 4 clients had requests refused: the host sent something that it may not send and 1 other reason",
    );
  });
});

describe("the part of a router's clients", () => {
  const full = addresses("worker-limit", "ours", 3);

  it("is checked for addresses, against the addresses of the hour", () => {
    const of = (count: number, clients = 9) =>
      statusOf([
        ...hourOf(A, HOUR, clients),
        report(A, HOUR, "address", "requests", { scopes: count }),
        full,
      ]);
    expect(of(30)).toBe("bad");
    expect(of(500)).toBe("warn");
    // The number of clients is of no use here.
    expect(of(30, 900)).toBe("bad");
  });

  it("comes from the times of a new router that has not reported", () => {
    const of = (clients: number) =>
      statusOf([
        ours("host-fault", 3, NEXT),
        ...timesLines(A, NEXT, "save", "all", [1, 5], { clients }),
      ]);
    expect(of(100)).toBe("warn");
    expect(of(30)).toBe("bad");
  });

  it("comes from the hour before when no line of this hour says it", () => {
    const of = (clients: number) =>
      statusOf([...hourOf(A, HOUR, clients), ours("host-fault", 3, NEXT)]);
    expect([of(100), of(30)]).toEqual(["warn", "bad"]);
  });
});

describe("the hourly counts without reasons", () => {
  const unknown = "At least 9 clients had requests refused, or had to try again";

  it("still count in the hour in which a router begins to say reasons", () => {
    const stranger = addresses("authentication", "unknown", 1, HOUR + 5 * TEN);
    const rows = [...hourOf(A, HOUR, 9, { refusals: 9 }), stranger];
    expect(statusOf(rows)).toBe("bad");
    expect(titles(rows)).toEqual([unknown]);
  });

  it("give their number to the kind that has the reasons, as one card", () => {
    const lines = Array.from({ length: 6 }, (_, index) =>
      refusalLine(A, HOUR + index * TEN, "toolshed-denied", "unknown", {
        clients: 2,
      }));
    const rows = [...hourOf(A, HOUR, 9, { refusals: 9 }), ...lines];
    expect(statusOf(rows)).toBe("bad");
    expect(titles(rows)).toEqual([
      "At least 9 clients had requests refused for a reason that does not say whose fault it is",
    ]);
  });

  it("stay apart when several kinds can have them, and none has so many", () => {
    const rows = [
      ...hourOf(A, HOUR, 9, { refusals: 9, "refused-by-us": 2 }),
      refusalLine(A, HOUR, "toolshed-denied", "unknown", { clients: 2 }),
      ours("dial-failed", 2, HOUR),
    ];
    expect(titles(rows)[0]).toBe(unknown);
  });

  it("are no kind of their own when the lines of several kinds explain them", () => {
    const two = refusalLine(A, HOUR, "toolshed-denied", "unknown", { clients: 2 });
    const limit = refusalLine(A, HOUR, "space-limit", "limit");
    const of = (refusals: number, ...lines: Rows) =>
      [...hourOf(A, HOUR, 9, { refusals }), ...lines];
    expect(titles(of(3, two, limit))).toEqual([
      "At least 2 clients had requests refused for a reason that does not say whose fault it is",
    ]);
    expect(statusOf(of(3, two, limit))).toBe("warn");
    expect(titles(of(4, two, limit))[0]).toContain("At least 4 clients");
    expect(titles(of(4, two, limit))[0]).toContain("had to try again");

    const moved = ours("ownership-changed", 4, HOUR);
    expect(statusOf(of(5, moved, limit))).toBe("warn");
    // Of the 7 clients, one at most met only the limit.
    const often = [0, 1, 2, 3].map((index) =>
      refusalLine(A, HOUR + index * TEN, "toolshed-denied", "unknown", {
        clients: 2,
      })
    );
    expect(titles(of(7, ...often, limit))).toEqual([
      "At least 6 clients had requests refused for a reason that does not say whose fault it is",
    ]);
    expect(titles(of(7, limit, ...often))).toEqual(titles(of(7, ...often, limit)));
  });

  it("leave a kind alone that has an hourly number of its own", () => {
    const rows = [
      ...hourOf(A, HOUR, 9, { refusals: 9, "refused-by-us": 2 }),
      ours("dial-failed", 2, HOUR),
    ];
    expect(titles(rows)).toEqual([
      unknown,
      "At least 2 clients had requests refused by a fault of ours",
    ]);
  });

  it("are not explained by lines that count the same clients again", () => {
    const rows = [
      ...hourOf(A, HOUR, 9, { refusals: 9, "refused-by-us": 2 }),
      ...eachTen("dial-failed", 2, HOUR),
      refusalLine(A, HOUR, "toolshed-denied", "unknown", { clients: 2 }),
    ];
    expect(titles(rows)[0]).toBe(unknown);
    expect(statusOf(rows)).toBe("bad");
  });

  it("do not vanish for a line on something else", () => {
    const rows = [
      ...hourOf(A, HOUR, 9, { "streams-refused-by-host": 9 }),
      refusalLine(A, HOUR, "stopped", "limit"),
    ];
    expect(titles(rows)).toEqual([
      "At least 9 clients had a stream refused by the host of a space",
    ]);
    const hosts = (of: Rows) =>
      pageOf(of).body.split("Space hosts</td>")[1].split("</tr>")[0];
    expect(hosts(rows)).toContain("a host refused a stream of at least 9 clients");
    expect(hosts(hourOf(A, HOUR, 9))).toContain("no host refused a stream");
  });
});

describe("one odd line", () => {
  const views = (rows: Rows) => {
    const read = readOf(rows);
    usageView(read, NOW);
    usageDetailsPage(read, NOW);
    return { page: usagePage(read, NOW), damaged: read.routers!.damaged };
  };

  it("of a time to come is damaged, and hides nothing", () => {
    const real = [
      ...hourOf(A, HOUR, 9),
      ...timesLines(A, HOUR, "save", "all", [37, 30]),
    ];
    const ms = { from: HOUR };
    for (
      const odd of [
        refusalLine(A, HOUR, "host-fault", "ours", ms),
        refusalLine(A, HOUR, "space-moved", "ours", ms),
        timesLines(A, HOUR, "save", "all", [1], { from: 1e300 })[0],
        timesLines(A, HOUR, "save", "all", [1], {
          from: (HOUR + DAY_MS) / 1000,
          max_ms: 5,
        })[0],
      ]
    ) {
      const { page, damaged } = views([...real, odd]);
      expect(damaged).toHaveLength(1);
      expect(page.body).toContain("<small>response time</small><b>640 ms</b>");
    }
    // A clock that is a little ahead is no fault.
    const ahead = refusalLine(A, HOUR, "space-moved", "ours", {
      from: (HOUR + 12 * 60_000) / 1000,
    });
    expect(views([...real, ahead]).damaged).toEqual([]);
  });

  it("with a word or a number that means something else does no harm", () => {
    expect(reasonText("constructor")).toBe("constructor");
    const word = ours("constructor", 1, HOUR);
    expect(views([...hourOf(A, HOUR, 9), word]).damaged).toEqual([]);
    const number = ours("space-moved", 1e300, HOUR);
    expect(views([...hourOf(A, HOUR, 9), number]).damaged).toHaveLength(1);
    const blocks = settingsLine(A, "applied", HOUR, {
      blocks_held: 1,
      blocks_until: [Number.MAX_SAFE_INTEGER],
    });
    expect(views([...hourOf(A, HOUR, 9), blocks]).damaged).toHaveLength(1);
    const day = soFarLine(NOW, 0, NOW + 9 * DAY_MS, "loom", 1, 2);
    expect(readAiUsage([day]).damaged).toHaveLength(1);
    expect(readAiUsage(finalLines(NOW, 0, NOW, { loom: 5 })).damaged).toEqual([]);
  });

  it("of a scope or an outcome that is not known is damaged, and not calm", () => {
    for (const odd of [{ scope: "space" }, { outcome: "dropped" }]) {
      const line = refusalLine(A, HOUR, "host-fault", "ours", {
        clients: 9,
        ...odd,
      });
      const { page, damaged } = views([...hourOf(A, HOUR, 9), line]);
      expect(damaged).toHaveLength(1);
      expect(page.status).toBe("warn");
    }
  });

  it("of a group that is not known counts as not known", () => {
    const of = (clients: number) =>
      pageOf([
        ...hourOf(A, HOUR, 9),
        refusalLine(A, HOUR, "new-reason", "new-group", { clients }),
      ]);
    expect(of(9).status).toBe("bad");
    expect(of(2).status).toBe("warn");
    expect(headline(of(9))).toContain("for a reason not known here");
  });
});

describe("clients that had no answer", () => {
  const silent = (
    waited: number,
    clients: number,
    from = HOUR,
    answers = 0,
    who = "all",
  ) =>
    timesLines(A, from, "save", who, [1, ...(answers ? [answers] : [])], {
      clients,
      waited,
      unanswered: 300,
    });

  it("are a fault of ours when many waited and most requests had none", () => {
    const rows = [...hourOf(A, HOUR, 9), ...silent(9, 9)];
    const page = pageOf(rows);
    expect(page.status).toBe("bad");
    expect(headline(page)).toBe(
      "At least 9 clients waited for an answer, and most requests had none, from 09:00 UTC",
    );
    expect(page.body).toContain("In it, no client had requests refused.");
    expect(page.body).toContain("grep -E 'stream-lost|link-lost|stream-stalled'");
    expect(statusOf([...hourOf(A, HOUR, 9), ...silent(3, 9)])).toBe("bad");
    expect(statusOf([...hourOf(A, HOUR, 9), ...silent(2, 9)])).toBe("good");
    expect(statusOf([...hourOf(A, HOUR, 90), ...silent(3, 90)])).toBe("warn");
    const answered = (answers: number) =>
      statusOf([...hourOf(A, HOUR, 9), ...silent(9, 9, HOUR, answers)]);
    expect([1, 299, 300].map(answered)).toEqual(["bad", "bad", "good"]);
  });

  it("are counted among all clients alone", () => {
    const others = silent(9, 9, HOUR, 0, "others");
    expect(statusOf([...hourOf(A, HOUR, 9), ...others])).toBe("good");
  });

  it("are said to be our own fault, without waiting whether it goes on", () => {
    const { body } = usageDetailsPage(readOf(silent(9, 9)), NOW);
    const said = (id: string) =>
      body.split(`<article id="${id}">`)[1].match(/It says<\/dt><dd>(.*?)</)?.[1];
    expect(said("no-answer")).toBe("our own fault");
    expect(said("refused-by-us")).toBe("our own fault, if it goes on");
  });

  it("are on one card with the refusals of the same fault", () => {
    const calm = hourOf(A, HOUR, 9);
    const away = (from: number, host = A) =>
      ours("directory-unavailable", 7, from, host);
    const rows = [...calm, ...silent(9, 9), away(HOUR)];
    const page = pageOf(rows);
    const [one, ...more] = problems(readOf(rows), NOW);
    expect(more).toEqual([]);
    expect(one.title).toBe(
      "At least 7 clients had requests refused by a fault of ours, and at least 9 waited for an answer, and most requests had none",
    );
    expect(one).toMatchObject({ status: "bad", clients: 9, from: HOUR });
    expect(page.status).toBe("bad");
    expect(headline(page)).toBe(`${one.title}, from 09:00 UTC`);
    expect(page.body).toContain("grep -E 'directory-unavailable'");

    // Another time, router or cause is another card.
    for (
      const other of [
        away(HOUR + TEN),
        away(HOUR, B),
        refusalLine(A, HOUR, "stopped", "limit", { clients: 7 }),
        ours("space-moved", 7, HOUR),
      ]
    ) {
      const apart = [...calm, ...hourOf(B, HOUR, 9), ...silent(9, 9), other];
      expect(titles(apart)).toHaveLength(2);
    }
  });

  it("are in the history too", () => {
    expect(limitEvents(silent(9, 9)).map(({ text }) => text)).toEqual([
      "9 clients waited for an answer, and most requests had none, from 09:00 to 09:10 UTC.",
    ]);
  });
});

describe("the headline", () => {
  it("names a red fault of addresses beside clients that met a limit", () => {
    const rows = [HOUR - HOUR_MS, HOUR].flatMap((hour) => [
      ...hourOf(A, hour, 9),
      addresses("unauthenticated-limit", "ours", 9, hour),
      refusalLine(A, hour, "stopped", "limit"),
    ]);
    const page = pageOf(rows);
    expect(page.status).toBe("bad");
    expect(headline(page)).toBe(
      "At least 9 addresses were turned away before sign-in by a fault of ours",
    );
    expect(page.body).toContain(
      "In it, at least 1 client had requests refused by a limit.",
    );
  });

  it("counts every other card beside a fault that it names", () => {
    const fault = refusalLine(A, HOUR, "host-fault", "ours", { clients: 4 });
    const moved = refusalLine(A, HOUR, "space-moved", "ours");
    const busy = refusalLine(A, HOUR, "host-busy", "unknown");
    const calm = hourOf(A, HOUR, 9);
    expect(headline(pageOf([...calm, fault, moved, busy])))
      .toContain("2 more things need attention");
    expect(headline(pageOf([...calm, fault]))).not.toContain("more thing");
    expect(headline(pageOf([...calm, moved, busy]))).not.toContain("more thing");
  });

  it("names every red fault, also when the routers cannot be read", () => {
    const ai = [soFarLine(NOW, 0, TODAY + DAY_MS, "loom", 9, 9, { refusing: true })];
    const rows = [
      ...hourOf(A, HOUR, 9),
      refusalLine(A, HOUR, "host-busy", "unknown", { clients: 9 }),
    ];
    const read = readOf(rows, ai);
    const both = headline(usagePage(read, NOW));
    expect(both).toContain("AI: loom passed the daily limit");
    expect(both).toContain("At least 9 clients had requests refused");
    const routersFailure = { since: NOW, reason: "denied" };
    const blind = headline(usagePage({ ...read, routersFailure }, NOW));
    expect(blind).toContain("AI: loom passed the daily limit");
    expect(blind).toContain("The routers' reports cannot be read");
  });
});

describe("limits for one address", () => {
  it("count as the other limits do", () => {
    for (
      const reason of [
        "source-limit",
        "source-unauthenticated-limit",
        "source-connection-rate",
      ]
    ) {
      const of = (count: number) =>
        pageOf([...hourOf(A, HOUR, 9), addresses(reason, "limit", count)]);
      expect(of(9).status).toBe("warn");
      expect(headline(of(9))).toBe(
        "At least 9 addresses were turned away before sign-in by a limit for one address",
      );
      expect(of(2).status).toBe("good");
    }
  });

  it("have the sign-ins of strangers in a kind of their own", () => {
    const kinds = (rows: Rows) =>
      [...pageOf(rows).body.matchAll(/usage-details#([a-z-]+)">[^<]*<\/a><\/td>/g)]
        .map(([, id]) => id);
    expect(kinds([
      ...hourOf(A, HOUR, 9),
      addresses("authentication-rate", "limit", 1),
      addresses("authentication", "unknown", 1),
      refusalLine(A, HOUR, "key-connection-rate", "limit"),
    ])).toEqual([
      "connections-past-limit",
      "sign-ins-rate-limited",
      "sign-ins-failed",
    ]);
  });
});

describe("a space that moves", () => {
  const moves = (reason: string, ...at: number[]): Rows => [
    ...hourOf(A, HOUR - HOUR_MS, 9, { "refused-by-us": 4 }),
    ...hourOf(A, HOUR, 9, { "refused-by-us": 4, "streams-refused-by-host": 4 }),
    ...at.map((from) => ours(reason, 4, from)),
  ];

  it("across a full hour is no fault, unless it goes on for longer than a move", () => {
    const across = [HOUR - TEN, HOUR];
    const planned = pageOf(moves("space-moved", ...across));
    expect(planned.status).toBe("warn");
    expect(headline(planned)).toContain("because a space probably moved");
    const on = pageOf(moves("space-moved", ...across, HOUR + TEN));
    expect(on.status).toBe("bad");
    expect(headline(on)).toContain("through a fault of ours");
  });

  it("does not make another fault of the next hour an old one", () => {
    const next = (...before: string[]) => [
      ...hourOf(A, HOUR - HOUR_MS, 9, { "refused-by-us": 4 }),
      ...before.map((reason) => ours(reason, 4, HOUR - TEN)),
      ...hourOf(A, HOUR, 9, { "refused-by-us": 4 }),
      ours("stream-lost", 4, HOUR),
    ];
    expect(statusOf(next("space-moved"))).toBe("warn");
    expect(statusOf(next("space-moved", "stream-lost"))).toBe("bad");
    expect(statusOf(next())).toBe("bad");
  });

  it("is known by reasons that only a move has", () => {
    const across = [HOUR - TEN, HOUR];
    expect(statusOf(moves("subscription-stale", ...across))).toBe("warn");
    expect(statusOf(moves("link-lost", ...across))).toBe("bad");
    const mixed = [...moves("space-moved", HOUR), ours("link-lost", 1, HOUR)];
    expect(headline(pageOf(mixed))).toContain("through a fault of ours");
  });

  it("does not go on by the late end of a request", () => {
    const late = refusalLine(A, HOUR + TEN, "space-moved", "ours", {
      requests: 0,
      end_unknown: 1,
    });
    expect(statusOf([...moves("space-moved", HOUR - TEN, HOUR), late]))
      .toBe("warn");
  });
});

describe("the words of a reason", () => {
  it("say what the router means by it", () => {
    expect(
      ["unknown-subject", "subscription-not-live", "host-fault", "link-refused"]
        .map(reasonText),
    ).toEqual([
      "the request named a read, a space or a number that its session does not have",
      "the read had no first answer yet",
      "the host sent something that it may not send",
      "the client's session, or the link to the host, had ended",
    ]);
  });
});

describe("old and lost response times", () => {
  const save = timesLines(A, HOUR, "save", "all", [37, 50]);

  it("have their day when that is not today", () => {
    expect(figureOf(save, "response time")?.[1]).toMatch(/saves, 08:10 to 09:10 UTC$/);
    const later = NOW + 2 * DAY_MS;
    expect(figureOf(save, "response time", later)?.[1])
      .toMatch(/saves, 2026-12-22, 08:10 to 09:10 UTC$/);
    expect(section(pageOf(save, later).body, "times"))
      .toContain("From 2026-12-22, 08:10 to 09:10 UTC.");
  });

  it("are not nothing when only the line with the ranges is lost", () => {
    const [summary] = save;
    expect(figureOf([summary], "response time")).toEqual([
      "60 s",
      "the longest of 50 saves, 08:10 to 09:10 UTC",
    ]);
    const row = section(pageOf([summary]).body, "times").split("<tr>")[2];
    expect(row).toContain('<td class="number">50</td>');
    expect(row.match(/>—</g)).toHaveLength(3);
  });

  it("take the busiest client's part from the last hour alone", () => {
    const old = timesLines(A, HOUR - 5 * HOUR_MS, "save", "all", [1, 5], {
      top_requests_percent: 97,
      top_bytes_percent: 96,
    });
    expect(section(pageOf([...save, ...old]).body, "times"))
      .toContain("up to 40% of a router's requests and carried up to 30%");
  });

  it("round the number of answers up, so that no percentile is too low", () => {
    const counts = Array<number>(66).fill(0);
    counts[1] = 9;
    counts[4] = 1;
    // 95 of 100 of ten answers are nine and a half: all ten.
    expect(percentile(counts, 95, 99)).toBe(2);
    expect(percentile(counts, 90, 99)).toBe(1.25);
  });
});

describe("the history", () => {
  it("has a refusal of an hour of which no hourly line is kept", () => {
    const old = HOUR - 30 * DAY_MS;
    const rows = [
      addresses("worker-limit", "ours", 4, old),
      ours("dial-failed", 2, old + HOUR_MS),
      ...hourOf(A, HOUR, 9),
    ];
    expect(limitEvents(rows).map(({ text }) => text)).toEqual([
      "2 clients had requests refused by a fault of ours, from 10:00 to 10:10 UTC.",
      "4 addresses were turned away before sign-in by a fault of ours, from 09:00 to 09:10 UTC.",
    ]);
  });
});

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { DAY_MS, readAiUsage } from "../ai-usage.ts";
import { type AllUsage, readUsage } from "../router-usage.ts";
import { usagePage } from "../usage-overview.ts";
import type { UsageRead } from "../usage-page.ts";
import { nearestLimit, problems, projections } from "../usage-problems.ts";
import { refusalStatus, trend } from "../usage-refusals.ts";
import { finalLines, soFarLine, startLine } from "./ai-usage-lines.ts";
import { HOUR_MS, report, settingsLine } from "./router-usage-reports.ts";

const TODAY = Date.parse("2026-12-22T00:00:00Z");
const ENDS = TODAY + DAY_MS;
const HOUR = TODAY + 9 * HOUR_MS;
const NOW = HOUR + HOUR_MS + 26 * 60_000;
const A = "memory-router-x-aaaa";
const B = "memory-router-x-bbbb";

type Rows = string[][];

const routersOf = (rows: Rows): AllUsage => {
  const usage = readUsage(rows);
  return { ...usage, silent: [], history: usage, project: "p" };
};
const readOf = (routers: Rows, ai?: Rows): UsageRead => ({
  routers: routersOf(routers),
  ai: ai && readAiUsage(ai),
});
const pageOf = (read: UsageRead, now = NOW) => usagePage(read, now);
const headline = (body: string) =>
  body.match(/<h1>.*?<\/span>(.*?)<\/h1>/)?.[1];

/** One router's hour: its clients, and those that met each kind of trouble. */
const hourOf = (
  host: string,
  hour: number,
  clients: number,
  trouble: Record<string, number> = {},
  busiest = 10,
): Rows => [
  report(host, hour, "everything", "bytes-to-client", { max: 100 }),
  report(host, hour, "principal", "bytes-to-client", {
    scopes: clients,
    max: busiest,
  }),
  ...Object.entries(trouble).map(([resource, scopes]) =>
    report(host, hour, "principal", resource, { scopes })
  ),
];

describe("usagePage()", () => {
  it("says that no requests were refused, and has no card", () => {
    const { body, status } = pageOf(readOf(hourOf(A, HOUR, 30)));
    expect(headline(body)).toBe("No requests were refused");
    expect(status).toBe("good");
    expect(body).not.toContain("<article");
    expect(body).not.toContain("at least 30");
  });

  it("takes the number and the part from the router with the most", () => {
    const { body, status } = pageOf(readOf([
      ...hourOf(A, HOUR, 20, { "streams-refused-by-host": 4 }),
      ...hourOf(B, HOUR, 30, { "streams-refused-by-host": 6 }),
    ]));
    expect(headline(body)).toBe(
      "At least 6 clients (20% of one router's) had requests refused through a fault of ours",
    );
    expect(body).toContain("at least 30");
    expect(status).toBe("bad");
  });

  it("calls trouble bad by the part of the clients of that router", () => {
    const of = (clients: number) =>
      pageOf(readOf([
        ...hourOf(A, HOUR, clients, { "streams-refused-by-host": 3 }),
        ...hourOf(B, HOUR, 60),
      ]));
    expect(headline(of(30).body)).toContain("(10% of one router's)");
    expect(of(30).status).toBe("bad");
    expect(of(31).status).toBe("warn");
    const alone = pageOf(readOf(hourOf(A, HOUR, 30, { refusals: 3 })));
    expect(headline(alone.body)).toContain("At least 3 clients (10%) had");
  });

  it("only warns of few clients, and gives no part of them", () => {
    const { body, status } = pageOf(readOf(hourOf(A, HOUR, 3, { refusals: 1 })));
    expect(headline(body)).toBe(
      "At least 1 client had requests refused for a reason not known here",
    );
    expect(status).toBe("warn");
  });

  it("is gray without a report for two hours, which is no fault", () => {
    const read = readOf(hourOf(A, HOUR, 3, { refusals: 3 }));
    const { body, status } = pageOf(read, HOUR + 6 * HOUR_MS);
    expect(headline(body)).toBe(
      "No report for 5h. In the last one, at least 3 clients had requests refused for a reason not known here",
    );
    expect(status).toBe("unknown");
    expect(body).toContain("this is no fault by itself");
    expect(body).toContain("in an hour that ended 5h ago");
    expect(body).not.toContain("<article");
  });

  it("names the day of an hour before today", () => {
    const { body } = pageOf(readOf(hourOf(A, HOUR, 3)), NOW + DAY_MS);
    expect(body).toContain("The last hour reported is 2026-12-22, 09:00");
  });

  it("cannot say how clients are served without a report", () => {
    expect(headline(pageOf({}).body)).toBe("No router has reported in 72 hours");
    const failure = { since: NOW - HOUR_MS, reason: "<no>" };
    const { body, status } = pageOf({ routersFailure: failure });
    expect(headline(body)).toBe("The routers' reports cannot be read");
    expect(body).toContain("since 2026-12-22 09:26 UTC: &lt;no&gt;");
    expect(status).toBe("unknown");
  });

  it("is gray when it knows only a part, but red when that part is bad", () => {
    const aiFailure = { since: NOW, reason: "denied" };
    const calm = { ...readOf(hourOf(A, HOUR, 3)), aiFailure };
    expect(pageOf(calm).status).toBe("unknown");
    expect(pageOf(calm).body).toContain("Cannot be read: denied.");
    const bad = readOf(hourOf(A, HOUR, 3, { "streams-refused-by-host": 3 }));
    expect(pageOf({ ...bad, aiFailure }).status).toBe("bad");
  });

  it("compares load with refusals only with enough hours of either kind", () => {
    const hours = (refusing: number) =>
      Array.from({ length: 10 }, (_, back) =>
        hourOf(
          A,
          HOUR - back * HOUR_MS,
          4,
          back < refusing ? { refusals: 1 } : {},
          back < 3 || back === 9 ? 60 : 10,
        )).flat();
    expect(pageOf(readOf(hours(5))).body).toContain(
      "at least 50% of all data in 3 of these 5 hours, and in 1 of the 5 others. Hours that agree do not show",
    );
    for (const few of [4, 6]) {
      expect(pageOf(readOf(hours(few))).body).toContain(
        `had requests refused in ${few} of the 10 hours that the routers reported.</p>`,
      );
    }
  });

  it("shows the blocks in force, and when the first one ends", () => {
    const blocks = (host: string, held?: number, ends: number[] = []) =>
      settingsLine(host, "applied", HOUR, {
        in_force: true,
        blocks_held: held,
        blocks_until: held === undefined ? undefined : ends,
      });
    const said = (...rows: Rows) => pageOf(readOf(rows)).body;
    const end = (NOW + HOUR_MS) / 1000;
    expect(said(blocks(A, 2, [end, end + 60]))).toContain(
      "2 clients are blocked. The first block ends 2026-12-22 11:26 UTC.",
    );
    expect(said(blocks(A, 0))).toContain("None in force.");
    expect(said(blocks(A))).toContain("The routers do not report them yet.");
    expect(said(blocks(A, 0), blocks(B, 1, [end]))).toContain(
      "do not hold the same blocks",
    );
  });

  it("says that it knows of no router when the last one has stopped", () => {
    const [, ...rest] = report(A, HOUR, "everything", "requests");
    const { body } = pageOf(readOf([[String(HOUR + 30 * 60_000), ...rest]]));
    expect(body).toContain("No router is known to run.");
    expect(body).toContain("No router says.");
    const running = pageOf(readOf([
      settingsLine(A, "applied", HOUR, { blocks_held: 0, blocks_until: [] }),
      ...hourOf(A, HOUR, 3),
    ])).body;
    expect(running).toContain("1 router known to run.");
    expect(running).not.toContain("No router");
  });

  it("says how the AI counter and the reports stand", () => {
    const damaged: Rows = [[String(HOUR), "{}", "{"]];
    const lost = finalLines(NOW - 60_000, 2, ENDS, { loom: 1 }, {
      dropped_lines: 3,
    });
    const read = readOf([...hourOf(A, HOUR, 2), ...damaged], [
      startLine(TODAY - HOUR_MS, 1),
      startLine(TODAY + HOUR_MS, 2),
      ...lost,
    ]);
    const { body } = pageOf(read);
    expect(body).toContain("It started again at 2026-12-22 01:00 UTC");
    expect(body).toContain("It lost 3 lines");
    expect(body).toContain("1 line arrived damaged in 72 hours");
    expect(pageOf(readOf([], [])).body).toContain("It has not reported today");
  });

  it("says what clients met at the hosts of spaces", () => {
    const { body } = pageOf(readOf(hourOf(A, HOUR, 40, {
      "streams-refused-by-host": 1,
      "broken-streams": 2,
    })));
    expect(body).toContain(
      "a host refused a stream of at least 1 client, and a stream broke for at least 2 clients.",
    );
  });

  it("lists the last five events that matter", () => {
    const rows = Array.from({ length: 7 }, (_, index) =>
      hourOf(A, HOUR - 2 * index * HOUR_MS, 3, { refusals: index + 1 })).flat();
    const lately = pageOf(readOf(rows)).body.split("<h2>lately</h2>")[1];
    expect(lately.match(/<tr>/g)).toHaveLength(5);
    expect(lately).toContain(
      "1 client had requests refused, or had to try again, from 09:00 to 10:00 UTC.",
    );
    expect(lately).toContain("5 clients had");
    expect(lately).not.toContain("6 clients had");
  });
});

describe("refusals on the page", () => {
  const refusing = settingsLine(A, "applied", HOUR, {
    connections: { enforce: true },
  });

  it("is not alarmed by a limit that turns a few away", () => {
    expect(refusalStatus("limit", { least: 0, of: 40 })).toBe("good");
    expect(refusalStatus("limit", { least: 2, of: 40 })).toBe("good");
    expect(refusalStatus("limit", { least: 40, of: 40 })).toBe("warn");
  });

  it("warns of a limit that turns many away, and is never red for it", () => {
    const { body, status } = pageOf(readOf([
      refusing,
      ...hourOf(A, HOUR, 40, { "connections-past-limit": 40 }),
    ]));
    expect(status).toBe("warn");
    expect(body).toContain("is probably wrong. The clients are not.");
  });

  it("is never red for a reason that is not known", () => {
    for (const resource of ["refusals", "route-limit-refusals"]) {
      const { body, status } = pageOf(
        readOf(hourOf(A, HOUR, 9, { [resource]: 9 })),
      );
      expect(status).toBe("warn");
      expect(headline(body)).toContain("for a reason not known here");
    }
  });

  it("names each group in the first sentence, our own fault first", () => {
    const { body } = pageOf(readOf([
      refusing,
      ...hourOf(A, HOUR, 9, {
        "connections-past-limit": 1,
        refusals: 2,
        "streams-refused-by-host": 6,
      }),
    ]));
    expect(headline(body)).toBe(
      "At least 6 clients had requests refused through a fault of ours, 2 for a reason not known here, and 1 by a limit",
    );
  });

  it("tells a limit that refuses from one that only reports", () => {
    const of = (enforce: boolean) =>
      pageOf(readOf([
        settingsLine(A, "applied", HOUR, { connections: { enforce } }),
        ...hourOf(A, HOUR, 9, { "connections-past-limit": 1 }),
      ])).body;
    expect(headline(of(false))).toBe(
      "No requests were refused, but 1 thing needs attention",
    );
    expect(of(false)).toContain("would have been refused");
    expect(of(false)).toContain("This limit only reports.");
    expect(headline(of(true))).toBe(
      "At least 1 client had requests refused by a limit",
    );
    expect(of(true)).not.toContain("would have been refused");
    expect(of(true)).toContain("This limit refuses.");
  });

  it("lists the kinds that occurred, and names the others", () => {
    const { body } = pageOf(readOf([
      ...hourOf(A, HOUR, 9, { refusals: 1 }),
      report(A, HOUR, "address", "sign-ins-failed", { scopes: 2, max: 7 }),
    ]));
    const table = body.split("<h2>refusals by kind</h2>")[1].split("</table>");
    expect([...table[0].matchAll(/href="([^"]*)"/g)].map(([, to]) => to))
      .toEqual(["/usage-details#refusals", "/usage-details#sign-ins-failed"]);
    expect(table[0]).toContain("at least 2 addresses");
    expect(table[1]).toContain("Not in 72 hours: the host of a space refused;");
    const none = pageOf(readOf(hourOf(A, HOUR, 9))).body;
    expect(none).not.toContain('class="kinds"');
  });

  it("says whether one client loads the system, and who is near a limit", () => {
    const heavy = (share: number, ...more: Rows) =>
      pageOf(readOf([...hourOf(A, HOUR, 5, {}, share), ...more])).body
        .split("<h2>heavy use that nothing stops</h2>")[1].split("</ul>")[0];
    expect(heavy(49)).toContain("received 49% or more");
    expect(heavy(49)).toContain("No client was near a limit");
    expect(heavy(49)).not.toContain("amber");
    expect(heavy(50)).toContain("amber");
    const near = report(A, HOUR, "principal", "requests", { max: 9, ceiling: 10 });
    expect(heavy(5, near)).toContain("used 90% of the limit on requests at");
  });
});

describe("trend()", () => {
  const of = (...counts: number[]) =>
    trend(counts.map((least, hour) => ({
      hour,
      count: { least, of: 9 },
      most: 1,
    })));
  const six = (count: number) => Array(6).fill(count);

  it("compares the last six hours with the six before", () => {
    expect(of(...six(1), ...six(2))).toBe("rising");
    expect(of(...six(2), ...six(1))).toBe("falling");
    expect(of(...six(2), ...six(2))).toBe("steady");
    expect(of(5, ...six(0), ...six(0))).toBe("none lately");
    expect(of(...six(1))).toBe("too few hours to say");
  });
});

describe("problems()", () => {
  const titles = (read: UsageRead) =>
    problems(read, NOW).map(({ title }) => title);

  it("puts our own faults first, and then what affects the most clients", () => {
    expect(titles(readOf(hourOf(A, HOUR, 10, {
      refusals: 1,
      "route-limit-refusals": 5,
      "broken-streams": 4,
      "streams-refused-by-host": 3,
    })))).toEqual([
      "At least 3 clients had a stream refused by the host of a space",
      "At least 5 clients could not open a further stream to a host",
      "At least 4 clients had a stream to a host that broke",
      "At least 1 client had requests refused, or had to try again",
    ]);
  });

  it("asks for nothing yet while a space has just moved", () => {
    const [one] = problems(
      readOf(hourOf(A, HOUR, 9, { "streams-refused-by-host": 1 })),
      NOW,
    );
    expect(one.todo).toBe("Nothing yet. It is a fault only if it goes on.");
    expect(one.who).toContain("not in the hour before");
  });

  it("is red for an AI limit that refuses, and not for one that reports", () => {
    const of = (refusing: boolean) =>
      problems(
        readOf([], [soFarLine(NOW, 0, ENDS, "loom", 9, 9, { refusing })]),
        NOW,
      ).map(({ status }) => status);
    expect(of(true)).toEqual(["bad"]);
    expect(of(false)).toEqual(["warn"]);
  });

  it("has no card for streams that broke for few clients", () => {
    for (const [clients, broken] of [[4, 2], [20, 4]]) {
      const rows = hourOf(A, HOUR, clients, { "broken-streams": broken });
      expect(titles(readOf(rows))).toEqual([]);
    }
  });

  it("has one card for what holds in several hours of one router", () => {
    const past = (hour: number) =>
      report(A, hour, "principal", "requests", { past_ceiling: 1 });
    const found = problems(readOf([past(HOUR - HOUR_MS), past(HOUR)]), NOW);
    expect(found).toHaveLength(1);
    expect(found[0].who).toContain("09:00 to 10:00 UTC");
  });

  it("says since when, and names the router that has the most to tell", () => {
    const [one, first] = problems(
      readOf([
        ...hourOf(A, HOUR - 3 * HOUR_MS, 5, { refusals: 1 }),
        ...hourOf(A, HOUR - HOUR_MS, 5, { refusals: 1 }),
        ...hourOf(A, HOUR, 5, { refusals: 1 }),
        ...hourOf(B, HOUR, 5, { refusals: 2 }, 90),
      ]),
      NOW,
    );
    expect(first).toBeUndefined();
    expect(one.todo).toMatch(/^It has gone on for 2 hours\. Read the reasons/);
    expect(one.who).toContain("In every hour since 2026-12-22 08:00 UTC");
    expect(one.cause).not.toContain("one client received");
    const [login, read] = one.commands!;
    expect(login).toContain(`gcloud compute ssh ${B} --project p `);
    expect(read).toBe(
      "sudo journalctl -u memory-router-directory -u memory-router-link " +
        `--since @${HOUR / 1000} --until @${HOUR / 1000 + 3600} ` +
        "| grep -E 'memory-router-placement|session-renew-refused'",
    );
  });

  it("tells of a client that loads the system, and not of a lone one", () => {
    const cause = (clients: number) =>
      problems(readOf(hourOf(A, HOUR, clients, { refusals: 1 }, 62)), NOW)[0]
        .cause;
    expect(cause(2)).toContain(
      "one client received 62% of all data. The hours agree. That does not show",
    );
    expect(cause(1)).not.toContain("one client received");
  });

  it("says for each topic what to do", () => {
    const rows = [
      report(A, HOUR, "principal", "requests", { past_ceiling: 1 }),
      report(A, HOUR, "principal", "connections-past-limit"),
      report(A, HOUR, "space", "requests", { uncounted: 1 }),
      settingsLine(A, "refused", HOUR),
    ];
    const ai = [soFarLine(NOW, 0, ENDS, "loom", 100, 100, { refusing: true })];
    const found = problems(readOf(rows, ai), NOW);
    const [limit, keys, service, reports, settings] = [
      "1 client passed",
      "1 key passed",
      "AI: loom",
      "Some use",
      "The settings file",
    ].map((start) => found.find(({ title }) => title.startsWith(start))!);
    expect(limit.commands?.[1]).toContain("memory-router-usage-ceiling");
    expect(keys.commands?.[1]).toContain("key-connection-rate");
    expect(service.who).toContain("Everybody who uses this service");
    expect(reports.who).toContain("this page can miss something");
    expect(settings.todo).toContain("Correct the file on main");
    expect(settings.commands).toBeUndefined();
  });
});

describe("projections()", () => {
  const soFar = (tokens: number, more = {}) => [
    soFarLine(NOW - 60_000, 0, ENDS, "loom", tokens, 1000, more),
  ];

  it("gives the time at which the average rate reaches the limit", () => {
    const at = TODAY + 5 * HOUR_MS;
    const usage = readAiUsage([soFarLine(at, 0, ENDS, "loom", 500, 1000)]);
    expect(projections(usage, at + 60_000)).toMatchObject([
      { from: TODAY, until: at, at: TODAY + 10 * HOUR_MS },
    ]);
    // An hour without a line is an hour without a call.
    expect(projections(usage, at + HOUR_MS)[0].at).toBe(TODAY + 12 * HOUR_MS);
  });

  it("says nothing before two hours of the counter's run, or of no use", () => {
    const of = (rows: Rows) => projections(readAiUsage(rows), NOW);
    expect(of([startLine(NOW - HOUR_MS, 1), soFarLine(NOW, 1, ENDS, "loom", 5, 9)]))
      .toEqual([]);
    expect(of(soFar(0))).toEqual([]);
    expect(of(soFar(1000))).toEqual([]);
    expect(of([soFarLine(NOW, 0, ENDS, "alert-test", 5, 9)])).toEqual([]);
    expect(of([])).toEqual([]);
  });

  it("makes one card of a service that is near its limit and on track", () => {
    const [one, ...others] = problems(readOf([], soFar(900)), NOW);
    expect(others).toEqual([]);
    expect(one.title).toBe(
      "On track to pass a limit: AI use of loom, at about 11:34 UTC",
    );
    expect(one.who).toContain("Nobody is cut off");
    const [refusing] = problems(readOf([], soFar(900, { refusing: true })), NOW);
    expect(refusing.title).toContain("On track to fail: AI calls of loom");
  });

  it("has no card for use that stays below the limit all day", () => {
    expect(problems(readOf([], soFar(300)), NOW)).toEqual([]);
  });
});

describe("nearestLimit()", () => {
  const hourly = report(A, HOUR, "principal", "requests", {
    max: 7,
    ceiling: 10,
  });
  const soFar = (tokens: number) => [
    soFarLine(NOW - 60_000, 0, ENDS, "loom", tokens, 1000),
  ];

  it("is the one that will be passed, before one that is used more", () => {
    expect(nearestLimit(readOf([hourly], soFar(500)), NOW)).toMatchObject({
      what: "AI use of loom",
      share: 0.5,
    });
  });

  it("is the one used the most when none will be passed", () => {
    expect(nearestLimit(readOf([hourly], soFar(100)), NOW)).toMatchObject({
      what: "the busiest client, requests",
      share: 0.7,
    });
    expect(nearestLimit(readOf([], soFar(100)), NOW)?.when).toBe(
      "not passed today at this rate",
    );
    expect(nearestLimit({}, NOW)).toBeUndefined();
  });
});

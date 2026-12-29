import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { aiDays, aiToday, DAY_MS, readAiUsage } from "../ai-usage.ts";
import { type AllUsage, readUsage } from "../router-usage.ts";
import { usageEvents } from "../usage-events.ts";
import { usagePage } from "../usage-page.ts";
import {
  finalLines,
  reachedLine,
  soFarLine,
  startLine,
} from "./ai-usage-lines.ts";
import {
  ceilingLine,
  HOUR_MS,
  line,
  report,
  settingsLine,
} from "./router-usage-reports.ts";

const TODAY = Date.parse("2026-12-22T00:00:00Z");
const ENDS = TODAY + DAY_MS;
const HOUR = TODAY + 5 * HOUR_MS;
const NOW = HOUR + HOUR_MS + 26 * 60_000;
const A = "memory-router-x-aaaa";

const routersOf = (...rows: string[][]): AllUsage => {
  const usage = readUsage(rows);
  return { ...usage, silent: [], history: usage };
};
const eventsOf = (...rows: string[][]) =>
  usageEvents(readUsage(rows), undefined);
const aiEventsOf = (...rows: string[][]) =>
  usageEvents(undefined, readAiUsage(rows));
const page = (routers: string[][], ai?: string[][], address = "") =>
  usagePage(
    { routers: routersOf(...routers), ai: ai && readAiUsage(ai) },
    NOW,
    new URLSearchParams(address),
  );
const rowsWith = (body: string, text: string) =>
  body.split("<tr").filter((row) => row.includes(text));

describe("readAiUsage()", () => {
  it("adds up the parts of a day, and compares the last with the ceiling", () => {
    const usage = readAiUsage([
      startLine(TODAY - HOUR_MS, 1),
      ...finalLines(TODAY + 9000, 1, TODAY, { loom: 70 }),
      ...finalLines(TODAY + HOUR_MS, 1, ENDS, { loom: 40 }),
      startLine(TODAY + 2 * HOUR_MS, 2),
      soFarLine(HOUR, 2, ENDS, "loom", 5, 100),
      soFarLine(HOUR, 2, ENDS, "(everything)", 5, 1000),
    ]);
    expect(aiDays(usage).map((day) => [day.ends, day.tokens.get("loom")]))
      .toEqual([[TODAY, 70], [ENDS, 45]]);
    expect(aiToday(usage, NOW)).toMatchObject({
      before: 40,
      restarted: TODAY + 2 * HOUR_MS,
      written: HOUR,
      totals: [{ tokens: 5 }, { tokens: 5 }],
    });
  });

  it("takes the last totals of a run that logged no final ones", () => {
    const usage = readAiUsage([
      soFarLine(HOUR, 0, ENDS, "loom", 5, 100),
      soFarLine(HOUR + 600_000, 0, ENDS, "loom", 9, 100),
    ]);
    expect(aiDays(usage)[0].tokens.get("loom")).toBe(9);
  });

  it("shows no total of a run that has logged none since it started", () => {
    const usage = readAiUsage([
      soFarLine(HOUR, 0, ENDS, "loom", 90, 100),
      startLine(HOUR + 1, 1),
    ]);
    expect(aiToday(usage, NOW).totals).toEqual([]);
  });

  it("reads numbers that arrive as text, and leaves out a damaged line", () => {
    const usage = readAiUsage([
      soFarLine(HOUR, 0, ENDS, "loom", 5, 100, { tokens: "12", refused: "3" }),
      [String(HOUR), "0", "{"],
      soFarLine(HOUR, 0, ENDS, "ci", 5, 100, { tokens: -1 }),
      soFarLine(HOUR, 0, ENDS, "ci", 5, 100, { service: null }),
    ]);
    expect(usage.damaged).toHaveLength(3);
    expect(aiToday(usage, NOW).totals).toMatchObject([
      { service: "loom", tokens: 12, refused: 3 },
    ]);
  });
});

describe("usageEvents()", () => {
  it("lists the newest first, and orders levels by what happened", () => {
    const events = usageEvents(
      readUsage([
        settingsLine(A, "applied", HOUR - 9 * HOUR_MS),
        report(A, HOUR, "principal", "requests", { past_ceiling: 2 }),
      ]),
      readAiUsage([
        ...finalLines(TODAY + 9000, 0, TODAY, { loom: 70 }),
        soFarLine(HOUR, 0, ENDS, "loom", 85, 100),
      ]),
    );
    expect(events.map(({ kind, level }) => [kind, level])).toEqual([
      ["limit", "look"],
      ["ai", "notable"],
      ["ai", "routine"],
      ["router", "notable"],
    ]);
    expect(events[0]).toEqual({
      at: HOUR + HOUR_MS + 60_000,
      kind: "limit",
      level: "look",
      text:
        "2 clients passed the limit on requests, from 05:00 to 06:00 UTC.",
      where: A,
      link: "/router-usage",
    });
  });

  it("takes the same finding in consecutive hours as one event", () => {
    const near = (back: number) =>
      report(A, HOUR - back * HOUR_MS, "principal", "requests", {
        max: 90 - back,
        ceiling: 100,
      });
    expect(eventsOf(near(4), near(2), near(1), near(0)).map(({ text }) => text))
      .toEqual([
        "The busiest client was near the limit on requests for 3 hours, from 03:00 to 06:00 UTC (90% in the last hour).",
        "The busiest client used 86% of the limit on requests, from 01:00 to 02:00 UTC.",
      ]);
    const past = (back: number) =>
      report(A, HOUR - back * HOUR_MS, "principal", "bytes-to-client", {
        past_ceiling: 2,
      });
    expect(eventsOf(past(1), past(0)).map(({ text }) => text)).toEqual([
      "Some clients passed the limit on data sent to clients in each of 2 hours, from 04:00 to 06:00 UTC (2 clients in the last hour).",
    ]);
  });

  it("says once that all clients together passed a ceiling", () => {
    const past = report(A, HOUR, "everything", "requests", {
      max: 6,
      ceiling: 5,
      past_ceiling: 1,
    });
    expect(eventsOf(ceilingLine(A, HOUR, HOUR + 60_000), past)).toMatchObject([
      { at: HOUR + 60_000, level: "look" },
    ]);
    expect(eventsOf(past)).toMatchObject([{ level: "look" }]);
  });

  it("takes a start and the arrival of the settings as one event", () => {
    const start = settingsLine(A, "missing", HOUR);
    const arrived = settingsLine(A, "applied", HOUR + 300);
    const texts = (...rows: string[][]) =>
      eventsOf(...rows).map(({ kind, level }) => `${kind} ${level}`);
    expect(texts(start, arrived)).toEqual(["router notable"]);
    expect(texts(start, settingsLine(A, "applied", HOUR + 2 * HOUR_MS)))
      .toEqual(["settings notable", "router notable", "settings look"]);
  });

  it("tells new settings from faulty ones, and is silent on the same", () => {
    const from = HOUR - 5 * HOUR_MS;
    const events = eventsOf(
      settingsLine(A, "applied", from),
      settingsLine(A, "applied", from + 2 * HOUR_MS),
      settingsLine(A, "refused", from + 3 * HOUR_MS),
      settingsLine(A, "applied", from + 4 * HOUR_MS),
    );
    expect(events.map(({ kind, level }) => `${kind} ${level}`)).toEqual([
      "settings notable",
      "settings look",
      "router notable",
    ]);
  });

  it("says what changed in new settings, as far as the lines hold it", () => {
    const connections = { per_second: 1, burst: 60, open: 100, enforce: false };
    const read = (at: number, file: string, more: Record<string, unknown>) =>
      settingsLine(A, "applied", at, { sha256: file, connections, ...more });
    const text = (before: Record<string, unknown>, now: Record<string, unknown>) =>
      eventsOf(
        read(HOUR - 3 * HOUR_MS, "a", before),
        read(HOUR, "b", now),
      )[0].text;
    expect(text({}, { connections: { ...connections, open: 50 } })).toBe(
      "The router took new settings. The limit on open connections of a key went from 100 to 50.",
    );
    expect(text({}, { connections: { ...connections, enforce: true } })).toBe(
      "The router took new settings. Limits on connections now refuse.",
    );
    expect(text(
      { blocks_held: 2, blocks_until: [HOUR / 1000 - 60, HOUR / 1000 + 60] },
      { blocks_held: 3, blocks_until: [] },
    )).toContain("The blocks in force went from 1 to 3.");
    expect(text({}, {})).toBe("The router took new settings.");
    // The lines before are no longer kept.
    expect(eventsOf(read(HOUR, "b", {})).map((event) => event.text))
      .toEqual(["The router took new settings."]);
  });

  it("says what an AI ceiling does to further calls", () => {
    const text = (refusing: boolean) =>
      aiEventsOf(reachedLine(HOUR, 0, "loom", 600, 500, refusing))[0].text;
    expect(text(false)).toBe(
      "Loom reached the daily limit of 500 tokens. The limit only reports, so calls go on.",
    );
    expect(text(true)).toContain("Further calls are refused until 00:00 UTC.");
  });

  it("shows a counter that stopped without its final totals", () => {
    const soFar = soFarLine(HOUR, 0, ENDS, "loom", 5, 100);
    const levels = (...rows: string[][]) =>
      aiEventsOf(...rows).map(({ level }) => level).sort();
    expect(levels(soFar, startLine(HOUR + 60_000, 1)))
      .toEqual(["look", "notable"]);
    expect(
      levels(
        soFar,
        ...finalLines(HOUR + 1, 0, ENDS, { loom: 5 }),
        startLine(HOUR + 60_000, 1),
      ),
    ).toEqual(["notable", "routine"]);
  });

  it("shows lost and damaged lines", () => {
    const lost = finalLines(HOUR, 0, ENDS, { loom: 5 }, { dropped_lines: 3 });
    expect(aiEventsOf(...lost).filter(({ level }) => level === "look"))
      .toMatchObject([{ text: "The counter lost 3 of its log lines." }]);
    expect(aiEventsOf([String(HOUR), "0", "{"])).toMatchObject([
      { kind: "ai", level: "look" },
    ]);
    expect(eventsOf(line(A, HOUR, { event: "memory-router-usage-hour" })))
      .toMatchObject([{ kind: "router", level: "look" }]);
  });
});

describe("usagePage()", () => {
  const quiet = report(A, HOUR, "everything", "requests", {
    max: 5,
    ceiling: 100,
  });

  it("is good and says so when nothing is near a limit", () => {
    const { body, status } = page([quiet], []);
    expect(status).toBe("good");
    expect(body).toContain("Nothing is near a limit or past one.");
    expect(rowsWith(body, "all clients together, requests")[0])
      .toContain("5 of 100");
  });

  it("shows the router that used the most of each limit", () => {
    const used = (host: string, max: number) =>
      report(host, HOUR, "everything", "requests", { max, ceiling: 100 });
    const B = "memory-router-x-bbbb";
    for (const [a, b] of [[5, 30], [30, 5]]) {
      const rows = rowsWith(
        page([used(A, a), used(B, b)]).body,
        "all clients together, requests",
      );
      expect(rows).toHaveLength(1);
      expect(rows[0]).toContain("30 of 100");
    }
  });

  it("lists no routers when none has reported", () => {
    const { body } = page([]);
    expect(body).toContain("No router reported use");
    expect(body).not.toContain("blocks in force");
  });

  it("names a passed AI limit once, also after a restart", () => {
    const { body } = page([quiet], [
      reachedLine(HOUR, 0, "loom", 600, 500),
      startLine(HOUR + 60_000, 1),
      reachedLine(HOUR + 120_000, 1, "loom", 700, 500),
    ]);
    expect(body.match(/AI: loom passed the daily limit/g)).toHaveLength(1);
    expect(body.match(/Loom reached the daily limit/g)).toHaveLength(2);
  });

  it("is gray while a source cannot be read, and does not call that good", () => {
    const { body, status } = usagePage({
      routers: routersOf(quiet),
      ai: readAiUsage([]),
      aiFailure: { since: NOW, reason: "HTTP 403" },
    }, NOW);
    expect(status).toBe("unknown");
    expect(body).toContain("since 2026-12-22 06:26 UTC: HTTP 403");
    expect(body).not.toContain("Nothing is near a limit");
    expect(usagePage({}, NOW).body).not.toContain("Nothing is near a limit");
  });

  it("says when a limit starts again", () => {
    const { body, status } = page(
      [ceilingLine(A, HOUR + HOUR_MS, NOW - 60_000)],
      [reachedLine(NOW - 60_000, 0, "loom", 600, 500)],
    );
    expect(status).toBe("bad");
    expect(body).toContain("The count starts again at 07:00 UTC.");
    expect(body).toContain("The count starts again at 00:00 UTC.");
  });

  it("shows how many blocks hold and when each ends", () => {
    const row = (...lines: string[][]) =>
      rowsWith(page(lines).body, "<td>memory-router-x</td>").at(-1);
    const until = ["2026-12-22T08:00:00Z", "2026-12-24T18:00:00Z"]
      .map((end) => Date.parse(end) / 1000);
    const ended = Date.parse("2026-12-22T06:25:00Z") / 1000;
    const ends = "2026-12-22 08:00 UTC, 2026-12-24 18:00 UTC";
    const line = (at: number, held?: number, blocks_until?: number[]) =>
      settingsLine(A, "applied", at, { blocks_held: held, blocks_until });
    expect(row(line(HOUR, 3, [ended, ...until])))
      .toContain(`<td>2, until ${ends}</td>`);
    expect(row(line(HOUR, 9, [ended, ...until])))
      .toContain(`<td>8, of which the first end ${ends}</td>`);
    expect(row(line(HOUR, 9, [ended]))).toContain("<td>at most 8</td>");
    expect(row(line(HOUR, 1, [ended]))).toContain("<td>none</td>");
    expect(row(line(HOUR))).toContain("do not say how many");
    // The last line counts, however long ago it was written.
    expect(row(
      settingsLine(A, "applied", HOUR - 80 * DAY_MS, {
        sha256: "a",
        blocks_held: 0,
        blocks_until: [],
      }),
      settingsLine(A, "applied", HOUR - 70 * DAY_MS, {
        sha256: "b",
        blocks_held: 2,
        blocks_until: until,
      }),
    )).toContain("<td>2, until");
  });

  it("leaves out a line whose blocks are faulty", () => {
    for (
      const blocks of [
        { blocks_held: 1, blocks_until: ["2026-12-24T18:00:00Z"] },
        { blocks_held: 1 },
        { blocks_until: [] },
        { blocks_held: -1, blocks_until: [] },
      ]
    ) {
      expect(readUsage([settingsLine(A, "applied", HOUR, blocks)]))
        .toMatchObject({ deployments: [], damaged: [HOUR] });
    }
  });

  it("shows each service against its ceiling, and a restart", () => {
    const { body } = page([quiet], [
      ...finalLines(TODAY + HOUR_MS, 0, ENDS, { loom: 40 }),
      startLine(TODAY + 2 * HOUR_MS, 1),
      soFarLine(HOUR, 1, ENDS, "loom", 25, 100),
      soFarLine(HOUR, 1, ENDS, "ci", 1, 1000, { refusing: true, refused: 4 }),
      soFarLine(HOUR, 1, ENDS, "(everything)", 26, 1000),
    ]);
    expect(rowsWith(body, "25 of 100")[0]).toContain("25%");
    expect(rowsWith(body, "1 of 1,000")[0]).toContain("refuses calls, 4 so far");
    expect(rowsWith(body, "1 of 1,000")[0]).toContain("under 1%");
    expect(body).toContain("The counter started again at 02:00 UTC");
    expect(body).toContain("Before that, 40 tokens were used today.");
    expect(rowsWith(body, "2026-12-22 (today)")[0]).toContain("66");
  });

  it("shows the days that ended before the counter gives today's number", () => {
    const { body } = page([quiet], finalLines(TODAY + 9000, 0, TODAY, {
      loom: 1446144,
    }));
    expect(body).toContain("Today's number is not reported yet.");
    expect(rowsWith(body, "2026-12-21")[0]).toContain("1,446,144");
    expect(rowsWith(body, "(today)")[0]).toContain("not reported yet");
    expect(rowsWith(body, "2026-12-20")[0]).toContain("no total");
  });

  it("hides routine events at first, and filters by level and kind", () => {
    const ai = [
      ...finalLines(TODAY + 9000, 0, TODAY, { loom: 70 }),
      reachedLine(HOUR, 0, "loom", 600, 500),
    ];
    const routers = [settingsLine(A, "applied", HOUR)];
    const shown = (address: string) => {
      const { body } = page(routers, ai, address);
      return [
        body.includes("The counter gave its totals"),
        body.includes("Loom reached the daily limit"),
        body.includes("The router started"),
      ];
    };
    expect(shown("")).toEqual([false, true, true]);
    expect(shown("level=look")).toEqual([false, true, false]);
    expect(shown("level=look,notable,routine")).toEqual([true, true, true]);
    expect(shown("level=look,notable,routine&kind=router"))
      .toEqual([false, false, true]);
    expect(shown("level=")).toEqual([false, false, false]);
  });

  it("gives each level a word and a shape", () => {
    const { body } = page([
      settingsLine(A, "applied", HOUR),
      report(A, HOUR, "principal", "requests", { past_ceiling: 1 }),
    ]);
    expect(rowsWith(body, "1 client passed").at(-1))
      .toContain('<span class="dot red"></span>needs a look');
    expect(rowsWith(body, "The router started")[0])
      .toContain('<span class="dot amber"></span>notable');
  });

  it("goes on to older events without losing or repeating one", () => {
    const starts = Array.from(
      { length: 250 },
      (_, index) =>
        settingsLine(
          `memory-router-x-r${index}`,
          "applied",
          HOUR - Math.floor(index / 2) * 60_000,
        ),
    );
    const seen: string[] = [];
    let address: string | undefined = "";
    while (address !== undefined) {
      const { body } = page(starts, undefined, address);
      const names = body.match(/memory-router-x-r\d+(?=<\/td><\/tr>)/g) ?? [];
      for (const name of names) seen.push(name);
      address = body.match(/href="\/usage\?([^"#]*)#history">older/)?.[1]
        .replaceAll("&amp;", "&");
    }
    expect(seen).toHaveLength(250);
    expect(new Set(seen).size).toBe(250);
  });

  it("does not let a name or an address add markup", () => {
    const bad = "<img src=x>";
    const { body } = page(
      [quiet],
      [soFarLine(HOUR, 0, ENDS, bad, 90, 100), reachedLine(HOUR, 0, bad, 9, 5)],
      `level=${bad}"&kind=${bad}"&before=${bad}`,
    );
    expect(body).not.toContain("<img");
  });
});

import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { aiDays, aiToday, DAY_MS, readAiUsage } from "../ai-usage.ts";
import { type AllUsage, limitsNow, readUsage } from "../router-usage.ts";
import { usageEvents } from "../usage-events.ts";
import { usageDetailsPage } from "../usage-page.ts";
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
  usageDetailsPage(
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

/** The texts of `events`, newest first. */
const texts = (events: { text: string }[]) => events.map(({ text }) => text);

const NEW_COUNT = "Its counts of the hour begin at zero.";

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
    const passed = (span: string) =>
      `All clients together passed the limit on requests, ${span} UTC.`;
    const said = ceilingLine(A, HOUR, HOUR + 60_000);
    for (const lines of [[said], [said, said], [past], [said, past]]) {
      const events = eventsOf(...lines);
      expect(texts(events)).toEqual([passed("from 05:00 to 06:00")]);
      expect(events[0].level).toBe("look");
    }
  });

  it("takes a limit passed for many hours as one event, whichever lines say it", () => {
    const from = HOUR - 30 * HOUR_MS;
    const hours = Array.from({ length: 31 }, (_, index) => from + index * HOUR_MS);
    const passed = hours.map((hour) => ceilingLine(A, hour, hour + 60_000));
    const reports = hours.map((hour) =>
      report(A, hour, "everything", "requests", { past_ceiling: 1 })
    );
    const whole = [
      "All clients together passed the limit on requests in each of 31 hours, from 2026-12-20 23:00 to 2026-12-22 06:00 UTC.",
    ];
    expect(texts(eventsOf(...passed))).toEqual(whole);
    expect(texts(eventsOf(...reports))).toEqual(whole);
    // One hour with a line of its own does not hide the others.
    expect(texts(eventsOf(...reports, passed[3]))).toEqual(whole);
  });

  it("says when the parts of an hour are together past a limit", () => {
    const part = (max: number, covered_secs: number) =>
      report(A, HOUR, "everything", "requests", {
        max,
        ceiling: 100,
        covered_secs,
      });
    expect(eventsOf(part(60, 1700), part(60, 1800))).toMatchObject([{
      level: "look",
      text:
        "All clients together used 120% of the limit on requests, which did not act because the router counted the hour in parts, from 05:00 to 06:00 UTC.",
    }]);
    expect(eventsOf(part(50, 1700), part(40, 1800))).toMatchObject([{
      level: "notable",
      text:
        "All clients together used 90% of the limit on requests, from 05:00 to 06:00 UTC.",
    }]);
    expect(eventsOf(part(100, 3600))).toMatchObject([{ level: "notable" }]);
  });

  it("needs a look at use that was not counted", () => {
    expect(eventsOf(report(A, HOUR, "space", "requests", { uncounted: 1 })))
      .toMatchObject([{ kind: "router", level: "look" }]);
  });

  it("takes a start and the arrival of the settings as one event", () => {
    const start = settingsLine(A, "missing", HOUR);
    const arrived = settingsLine(A, "applied", HOUR + 300);
    const kinds = (...rows: string[][]) =>
      eventsOf(...rows).map(({ kind, level }) => `${kind} ${level}`);
    expect(kinds(start, arrived)).toEqual(["router notable"]);
    expect(kinds(start, settingsLine(A, "applied", HOUR + 2 * HOUR_MS)))
      .toEqual(["settings notable", "router notable", "settings look"]);
    expect(kinds(start, report(A, HOUR + HOUR_MS, "space", "requests")))
      .toEqual(["router notable", "settings look"]);
  });

  it("shows new settings that come soon after a start", () => {
    const connections = { per_second: 1, burst: 60, enforce: false };
    const read = (minutes: number, sha256: string, enforce: boolean) =>
      settingsLine(A, "applied", HOUR + minutes * 60_000, {
        sha256,
        connections: { ...connections, enforce },
      });
    const fresh =
      "The router took new settings. Limits on connections now refuse.";
    expect(texts(eventsOf(read(0, "a", false), read(20, "b", true))))
      .toEqual([fresh, `The router started. ${NEW_COUNT}`]);
    // The file changed while the router was down.
    expect(texts(eventsOf(
      read(0, "a", false),
      settingsLine(A, "missing", HOUR + 20 * 60_000),
      read(21, "b", true),
    ))).toEqual([
      fresh,
      `The router started 2 times on this day, the last time at 05:20 UTC. ${NEW_COUNT}`,
    ]);
  });

  it("gives the restarts of one day as one event with their number", () => {
    const rows = Array.from({ length: 60 }, (_, index) => [
      settingsLine(A, "missing", HOUR + index * 60_000),
      settingsLine(A, "applied", HOUR + index * 60_000 + 900),
    ]).flat();
    expect(eventsOf(...rows, ...rows)).toMatchObject([{
      level: "look",
      text:
        `The router started 60 times on this day, the last time at 05:59 UTC. ${NEW_COUNT}`,
    }]);
    const levels = (starts: number) =>
      eventsOf(...rows.slice(0, 2 * starts)).map(({ level }) => level);
    expect([levels(1), levels(2), levels(3)])
      .toEqual([["notable"], ["notable"], ["look"]]);
  });

  it("says what a start changed although the file is the same", () => {
    const read = (minutes: number, verdict: string, blocks_held: number) =>
      settingsLine(A, verdict, HOUR + minutes * 60_000, {
        sha256: verdict === "missing" ? null : "b",
        connections: blocks_held
          ? { per_second: 1, burst: 60, enforce: false }
          : null,
        blocks_held,
        blocks_until: Array(blocks_held).fill(HOUR / 1000 + 86_400),
      });
    const running = report(A, HOUR - 5 * HOUR_MS, "space", "requests");
    const change =
      "The router started again with the same file. No limit on connections holds; the blocks in force went from 1 to 0.";
    for (
      const start of [[read(9, "refused", 0)], [
        read(8, "missing", 0),
        read(9, "refused", 0),
      ]]
    ) {
      const events = eventsOf(running, read(0, "refused", 1), ...start);
      expect(events.filter(({ kind }) => kind === "settings")).toMatchObject([
        { level: "look", text: change },
        { level: "look" },
      ]);
      expect(events.filter(({ kind }) => kind === "router")).toHaveLength(1);
    }
  });

  it("tells a file that was away for a while from a start", () => {
    const running = report(A, HOUR - 5 * HOUR_MS, "space", "requests");
    const applied = (minutes: number) =>
      settingsLine(A, "applied", HOUR + minutes * 60_000, { sha256: "a" });
    const away = (in_force: boolean) =>
      eventsOf(
        running,
        applied(0),
        settingsLine(A, "missing", HOUR + 60_000, { in_force }),
        applied(2),
      ).map(({ kind }) => kind);
    expect(away(true)).toEqual(["settings"]);
    expect(away(false)).toEqual(["router", "settings"]);
    expect(eventsOf(settingsLine(A, "missing", HOUR, { in_force: true })))
      .toEqual([]);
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
    // Only a report from before shows that the router was already running.
    const running = report(A, HOUR - 5 * HOUR_MS, "space", "requests");
    expect(texts(eventsOf(running, read(HOUR, "b", {}))))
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

  it("gives the damaged lines of one day as one event with their number", () => {
    const damaged = (back: number) => [String(HOUR - back * HOUR_MS), "", ""];
    expect(eventsOf(damaged(6), damaged(2), damaged(1), damaged(0)))
      .toMatchObject([
        {
          at: HOUR,
          text:
            "3 lines of reports arrived damaged on this day and were left out.",
        },
        {
          at: HOUR - 6 * HOUR_MS,
          text: "A line of a report arrived damaged and was left out.",
        },
      ]);
  });

  it("counts the lines that the counter lost once, and new ones again", () => {
    const day = (index: number, run: number, dropped_lines: number) =>
      finalLines(TODAY + index * DAY_MS, run, TODAY + index * DAY_MS, {
        loom: 5,
      }, { dropped_lines });
    const lost = aiEventsOf(
      ...day(0, 0, 3),
      ...day(1, 0, 3),
      ...day(2, 0, 5),
      startLine(TODAY + 2 * DAY_MS + 1, 1),
      ...day(3, 1, 1),
    ).filter(({ level }) => level === "look");
    expect(texts(lost)).toEqual([
      "The counter lost 1 of its log lines.",
      "The counter lost 2 of its log lines.",
      "The counter lost 3 of its log lines.",
    ]);
  });

  it("shows a service near its limit once in each run and day", () => {
    const near = (minutes: number, run: number) =>
      soFarLine(HOUR + minutes * 60_000, run, ENDS, "loom", 80 + minutes, 100);
    const start = startLine(HOUR + 10 * 60_000, 1);
    expect(
      aiEventsOf(near(0, 0), near(5, 0), start, start, near(11, 1))
        .filter(({ text }) => text.includes("limit")).map(({ text }) => text),
    ).toEqual([
      "Loom used 91% of the daily limit of 100 tokens.",
      "Loom used 80% of the daily limit of 100 tokens.",
    ]);
    expect(
      aiEventsOf(start, start).filter(({ text }) => text.includes("started")),
    ).toHaveLength(1);
  });
});

describe("usageDetailsPage()", () => {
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
    expect(body).toContain("No router reported in the last two hours");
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

  describe("on an AI limit", () => {
    const now = (...rows: string[][]) => {
      const { body, status } = page([quiet], rows);
      return { status, found: body.slice(0, body.indexOf("</ul>")) };
    };
    const later = (minutes: number) => HOUR + minutes * 60_000;

    it("says what the present run does, not what an earlier one did", () => {
      const again = (refusing: boolean) =>
        now(
          reachedLine(HOUR, 0, "loom", 600, 500, !refusing),
          startLine(later(1), 1),
          reachedLine(later(2), 1, "loom", 700, 500, refusing),
        );
      expect(again(true).found).toContain(
        "at 05:02 UTC, and further calls are refused",
      );
      expect(again(false).found).toContain(
        "at 05:02 UTC, and calls go on, because the limit only reports",
      );
    });

    it("does not say what happens to calls when an earlier run passed it", () => {
      const reached = reachedLine(HOUR, 0, "loom", 600, 500, true);
      const start = startLine(later(1), 1);
      const { status, found } = now(reached, start);
      expect(status).toBe("warn");
      expect(found).toContain(
        "passed the daily limit of 500 tokens at 05:00 UTC. The counter has started again since",
      );
      expect(found).not.toContain("refused");
      const soFar = (ceiling: number) =>
        now(reached, start, soFarLine(later(2), 1, ENDS, "loom", 10, ceiling));
      expect(soFar(500).status).toBe("warn");
      // An operator raised the limit.
      expect(soFar(5000)).toMatchObject({ status: "good" });
    });

    it("names it as passed also when the line that says so is lost", () => {
      const { status, found } = now(
        soFarLine(HOUR, 0, ENDS, "loom", 1200, 1000),
      );
      expect(status).toBe("warn");
      expect(found).toContain("AI: loom passed the daily limit of 1,000 tokens,");
      expect(found).not.toContain("near");
      expect(found).not.toContain("120%");
    });

    it("counts a passed limit at once in the table", () => {
      const { body } = page([quiet], [
        soFarLine(HOUR, 0, ENDS, "loom", 600, 1000),
        reachedLine(later(5), 0, "loom", 1001, 1000),
      ]);
      expect(rowsWith(body, "1,001 of 1,000")[0]).toContain("100%");
      expect(body).not.toContain("600 of 1,000");
    });

    it("forgets it when the day ends", () => {
      const yesterday = reachedLine(TODAY - 60_000, 0, "loom", 600, 500);
      const start = startLine(TODAY + 60_000, 1);
      const soFar = soFarLine(HOUR, 1, ENDS, "loom", 1, 500);
      for (const rows of [[yesterday], [yesterday, start], [yesterday, start, soFar]]) {
        expect(now(...rows).status).toBe("good");
      }
    });

    it("leaves out the service that tries the alert, but for the history", () => {
      const rows = [reachedLine(HOUR, 0, "alert-test", 2, 1)];
      expect(now(...rows)).toMatchObject({ status: "good" });
      const { body } = page([quiet], rows);
      expect(rowsWith(body, "2 of 1")).toHaveLength(1);
      expect(body).toContain("Alert-test reached the daily limit");
    });
  });

  it("colors a bar by how near its limit is", () => {
    const bar = (max: number) =>
      rowsWith(
        page([report(A, HOUR, "everything", "requests", { max, ceiling: 100 })])
          .body,
        `${max} of 100`,
      )[0].match(/<b class="(\w+)"/)?.[1];
    expect([bar(79), bar(80), bar(100)]).toEqual(["green", "amber", "amber"]);
    const ai = (refusing: boolean) =>
      rowsWith(
        page([], [soFarLine(HOUR, 0, ENDS, "loom", 100, 100, { refusing })]).body,
        "100 of 100",
      )[0].match(/<b class="(\w+)"/)?.[1];
    expect([ai(false), ai(true)]).toEqual(["amber", "red"]);
  });

  it("tells routers without a limit from routers without a report", () => {
    const { body } = page([report(A, HOUR, "everything", "requests")]);
    expect(body).toContain("The reports of the last two hours name no hourly limit");
    const old = readUsage([
      report(A, HOUR - 2 * HOUR_MS, "everything", "requests", { ceiling: 9 }),
    ]);
    expect(limitsNow(old, NOW)).toEqual([]);
  });

  it("says that an hour's count has started again only once it ended", () => {
    const text = (hour: number, written: number) =>
      page([ceilingLine(A, hour, written)]).body;
    expect(text(HOUR, HOUR + 60_000)).toContain("has started again since");
    expect(text(HOUR + HOUR_MS, NOW)).not.toContain("has started again since");
  });

  it("is gray while a source cannot be read, and does not call that good", () => {
    const { body, status } = usageDetailsPage({
      routers: routersOf(quiet),
      ai: readAiUsage([]),
      aiFailure: { since: NOW, reason: "HTTP 403" },
    }, NOW);
    expect(status).toBe("unknown");
    expect(body).toContain("since 2026-12-22 06:26 UTC: HTTP 403");
    expect(body).not.toContain("Nothing is near a limit");
    expect(usageDetailsPage({}, NOW).body).not.toContain("Nothing is near a limit");
  });

  it("says what each kind of refusal means, and how many met it", () => {
    const { body } = page([
      report(A, HOUR, "principal", "refusals", { scopes: 2, max: 30 }),
    ]);
    const kinds = body.split("<article ").slice(1);
    expect(kinds).toHaveLength(6);
    const [met, ...others] = [
      ...kinds.filter((kind) => kind.startsWith('id="refusals"')),
      ...kinds.filter((kind) => !kind.startsWith('id="refusals"')),
    ];
    expect(met).toContain("at least 2 clients, up to 30 by one of them");
    for (const kind of others) expect(kind).toContain("<dd>none</dd>");
    expect(body).toContain("or would have: it only reports");
  });

  it("says that a limit is passed also when the other source fails", () => {
    const failure = { since: NOW, reason: "HTTP 403" };
    const past = report(A, HOUR, "principal", "requests", { past_ceiling: 1 });
    const near = report(A, HOUR, "principal", "requests", {
      max: 9,
      ceiling: 10,
    });
    const status = (row: string[], which: "routersFailure" | "aiFailure") =>
      usageDetailsPage({
        routers: routersOf(row),
        ai: readAiUsage([]),
        [which]: failure,
      }, NOW).status;
    expect(status(past, "aiFailure")).toBe("warn");
    expect(status(near, "aiFailure")).toBe("warn");
    expect(status(report(A, HOUR, "principal", "requests"), "aiFailure"))
      .toBe("unknown");
    // What was read before the fault may no longer hold.
    expect(status(past, "routersFailure")).toBe("unknown");
    expect(usageDetailsPage({
      routersFailure: failure,
      ai: readAiUsage([reachedLine(HOUR, 0, "loom", 6, 5, true)]),
    }, NOW).status).toBe("bad");
  });

  it("says when a limit starts again", () => {
    const { body, status } = page(
      [ceilingLine(A, HOUR + HOUR_MS, NOW - 60_000)],
      [reachedLine(NOW - 60_000, 0, "loom", 600, 500)],
    );
    expect(status).toBe("warn");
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

  describe("on the blocks of several routers", () => {
    const B = "memory-router-x-bbbb";
    const until = HOUR / 1000 + 7 * 86_400;
    const held = (
      host: string,
      at: number,
      sha256: string,
      blocks_held: number,
      verdict = "applied",
    ) =>
      settingsLine(host, verdict, at, {
        sha256,
        blocks_held,
        blocks_until: Array(blocks_held).fill(until),
      });
    const table = (...lines: string[][]) =>
      page(lines).body.split('class="blocks"')[1].split("</table>")[0]
        .replaceAll("2026-12-29 05:00 UTC", "T");

    it("goes by the last line of a router that started again", () => {
      const before = held(A, HOUR - 9 * HOUR_MS, "a", 1);
      const refused = held(A, HOUR - 8 * HOUR_MS, "b", 1, "refused");
      const after = held(A, HOUR, "b", 0, "refused");
      expect(table(before, refused)).toContain("<td>1, until T</td>");
      expect(table(before, refused, after)).toContain("<td>none</td>");
    });

    it("gives one row for routers that agree, and one each for others", () => {
      const agree = table(held(A, HOUR, "a", 1), held(B, HOUR + 1, "a", 1));
      expect(agree).toContain("<td>memory-router-x</td><td>1, until T</td>");
      expect(agree).not.toContain(A);
      for (const other of [["a", 2], ["b", 1], ["", 0]] as const) {
        const differ = table(
          held(A, HOUR, "a", 1),
          held(B, HOUR + 1, other[0], other[1]),
        );
        expect(differ).toContain("its routers hold different settings");
        expect(differ).toContain(`<td>${A}</td><td>1, until T</td>`);
        expect(differ).toContain(`<td>${B}</td>`);
      }
    });

    it("leaves out a router that stopped or was replaced", () => {
      const old = held(A, HOUR - 9 * HOUR_MS, "a", 2);
      const [, labels, text] = report(A, HOUR, "everything", "requests", {
        covered_secs: 600,
      });
      const stopped = [String(HOUR + 600_000), labels, text];
      expect(table(old, stopped)).toContain("no router is known to run");
      expect(table(old, stopped, held(A, HOUR + 660_000, "a", 1)))
        .toContain("<td>1, until T</td>");
      expect(table(old, held(B, HOUR - HOUR_MS, "b", 1)))
        .toContain("<td>memory-router-x</td><td>1, until T</td>");
      // Both may run while one replaces the other.
      expect(table(held(A, HOUR, "a", 2), held(B, HOUR + 1, "b", 1)))
        .toContain(A);
    });

    it("names a silent router that it leaves out", () => {
      const at = HOUR - 9 * HOUR_MS;
      const old = held(A, at - 24 * HOUR_MS, "a", 2);
      const last = report(A, at - HOUR_MS, "space", "requests");
      // The new router starts before the old one goes.
      const both = table(old, last, held(B, at - 600_000, "b", 1));
      expect(both).toContain("<td>memory-router-x</td><td>1, until T</td>");
      expect(both).toContain(
        `<td>${A}</td><td>left out: silent since 2026-12-21 20:01 UTC, and probably replaced</td>`,
      );
      // A start long before the last line replaces nothing.
      expect(table(old, held(B, at - 2 * HOUR_MS, "b", 1), last))
        .toContain("its routers hold different settings");
      // Of two that started together and serve nobody, one is always kept.
      expect(table(held(A, at, "a", 1), held(B, at + 240_000, "a", 1)))
        .toContain("<td>memory-router-x</td><td>1, until T</td>");
      const days = 3 * 24 * HOUR_MS;
      expect(table(held(A, at - days, "a", 1), held(B, at - days + 1, "a", 1)))
        .not.toContain("left out");
    });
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
      address = body.match(/href="\/usage-details\?([^"#]*)#history">older/)?.[1]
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

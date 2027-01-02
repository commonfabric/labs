import { expect } from "@std/expect";

import { describe, it } from "@commonfabric/test-support/test";

import { aiSql } from "../ai-usage.ts";
import { routerSql } from "../router-usage.ts";
import {
  ceilingLine,
  HOUR_MS,
  line,
  report,
  settingsLine,
} from "./router-usage-reports.ts";

const HOUR = Date.parse("2026-12-22T05:00:00Z");
const HOST = "memory-router-x-aaaa";

/**
 * Whether the query keeps a line of any age, from the conditions in its text.
 * BigQuery and JavaScript read these regular expressions alike.
 */
function kept(text: string): boolean {
  const sql = routerSql("p.d.t");
  const before = "OR NOT (COALESCE(";
  const start = sql.indexOf(before) + before.length;
  const end = sql.indexOf(", FALSE) OR ", start);
  const quiet = sql.slice(start, end);
  const [, times, waited, many, left, answered, refusals, refused] = sql.slice(end).match(
    /^, FALSE\) OR \(REGEXP_CONTAINS\(textPayload, '(.*?)'\) AND NOT COALESCE\(SAFE_CAST\(REGEXP_EXTRACT\(textPayload, r'(.*?)'\) AS INT64\) >= ([0-9]+) AND SAFE_CAST\(REGEXP_EXTRACT\(textPayload, r'(.*?)'\) AS INT64\) > SAFE_CAST\(REGEXP_EXTRACT\(textPayload, r'(.*?)'\) AS INT64\), FALSE\)\) OR COALESCE\(REGEXP_CONTAINS\(textPayload, '(.*?)'\) AND \(NOT REGEXP_CONTAINS\(textPayload, r'(.*?)'\) OR ROW_NUMBER/,
  )!;
  const has = (pattern: string) => new RegExp(pattern).test(text);
  const numberOf = (pattern: string) =>
    Number(text.match(new RegExp(pattern))?.[1]);
  if (has(times)) {
    return numberOf(waited) >= Number(many) && numberOf(left) > numberOf(answered);
  }
  if (has(refusals) && !has(refused)) return false;
  const terms = quiet.split(/ AND (?![^(]*IS NULL)/);
  const value = (term: string): number | undefined => {
    const [, pattern] = term.match(/REGEXP_EXTRACT\(textPayload, r'(.*?)'\)/)!;
    const found = text.match(new RegExp(pattern))?.[1];
    return found === undefined ? undefined : Number(found);
  };
  const holds = (term: string): boolean => {
    const contains = term.match(/^(NOT )?REGEXP_CONTAINS\(textPayload, r?'(.*)'\)$/);
    if (contains) {
      return new RegExp(contains[2]).test(text) === !contains[1];
    }
    const number = value(term);
    if (term.endsWith("= '0'")) return number === 0;
    if (term.endsWith(">= 3599")) return number !== undefined && number >= 3599;
    const [, most, share, ceiling] = term.match(
      /IS NULL OR (SAFE_CAST.*) < ([0-9.]+) \* (SAFE_CAST.*)\)$/,
    )!;
    return value(ceiling) === undefined ||
      value(most)! < Number(share) * value(ceiling)!;
  };
  expect(terms).toHaveLength(7);
  return !terms.every(holds);
}

const hourly = (numbers: Record<string, unknown>, resource = "requests") =>
  report(HOST, HOUR, "principal", resource, numbers)[2];

describe("routerSql()", () => {
  it("leaves out an old hourly line only when no event needs it", () => {
    const quiet = { settings: "applied", max: 7, ceiling: 10 };
    for (
      const numbers of [quiet, { ...quiet, ceiling: null }, {
        ...quiet,
        settings: null,
      }, { ...quiet, covered_secs: 3599 }]
    ) {
      expect(kept(hourly(numbers))).toBe(false);
    }
    for (
      const numbers of [
        { max: 8 },
        { max: 80 },
        { past_ceiling: 1 },
        { uncounted: 10 },
        { covered_secs: 3598 },
        { covered_secs: 60 },
        { settings: "missing" },
        { settings: "refused" },
      ]
    ) {
      expect(kept(hourly({ ...quiet, ...numbers }))).toBe(true);
    }
    expect(kept(hourly(quiet, "connections-past-limit"))).toBe(true);
    const minutes = (kind: string, fields = {}) =>
      kept(line(HOST, HOUR, { event: `memory-router-usage-${kind}`, ...fields })[2]);
    expect(["times", "time-ranges"].map((kind) => minutes(kind)))
      .toEqual([false, false]);
    const waited = { waited: 3, waited_over_ms: 2000, unanswered: 4 };
    expect(minutes("times", { answered: 0, ...waited })).toBe(true);
    expect(minutes("times", { answered: 3, ...waited })).toBe(true);
    expect(minutes("times", { answered: 4, ...waited })).toBe(false);
    expect(minutes("times", { answered: 0, ...waited, waited: 2 })).toBe(false);
    expect(["refused", "not-found", "client-left", "would-refuse"]
      .map((outcome) => minutes("refusals", { outcome })))
      .toEqual([true, false, false, false]);
    expect(kept(settingsLine(HOST, "applied", HOUR)[2])).toBe(true);
    expect(kept(
      line(HOST, HOUR + HOUR_MS, { event: "memory-router-usage-ceiling" })[2],
    )).toBe(true);
  });

  it("reads every line of 72 hours, and the first of each router in 90 days", () => {
    const sql = routerSql("p.d.t");
    expect(sql).toContain("FROM `p.d.t` WHERE timestamp >= ");
    expect(sql).toMatch(/WHERE [^W]*INTERVAL 90 DAY\) AND REGEXP_CONTAINS/);
    expect(sql).toMatch(/QUALIFY timestamp >= [^Q]*INTERVAL 72 HOUR\) OR NOT /);
    expect(sql).toContain(
      "OR ROW_NUMBER() OVER (PARTITION BY TO_JSON_STRING(labels) " +
        "ORDER BY timestamp) = 1 ORDER BY timestamp",
    );
  });

  it("takes of the old lines on one reason in one hour the one with the most clients", () => {
    const sql = routerSql("p.d.t");
    expect(sql).toMatch(
      /PARTITION BY TO_JSON_STRING\(labels\), [^;]*reason[^;]*group[^;]*outcome[^;]*scope[^;]*from[^;]*, 3600\) ORDER BY SAFE_CAST\([^;]*clients[^;]*DESC\) > 1/,
    );
    // A number that is too large fails the whole query with the plain CAST.
    expect(sql).not.toMatch(/[^_]CAST\(/);
  });

  it("asks for the events that the reader knows, and for no other", () => {
    const [, pattern] = routerSql("p.d.t").match(
      /AND REGEXP_CONTAINS\(textPayload, '(memory-router-[^']*)'\) QUALIFY/,
    )!;
    const asked = (text: string) => new RegExp(pattern).test(text);
    expect(asked(hourly({}))).toBe(true);
    expect(asked(ceilingLine(HOST, HOUR, HOUR)[2])).toBe(true);
    expect(asked(settingsLine(HOST, "applied", HOUR)[2])).toBe(true);
    for (const kind of ["times", "time-ranges", "refusals"]) {
      const minutes = { event: `memory-router-usage-${kind}`, from: 1 };
      expect(asked(line(HOST, HOUR, minutes)[2])).toBe(true);
    }
    for (const kind of ["usage-client", "usage-refusal", "crab-session"]) {
      const other = { event: `memory-router-${kind}` };
      expect(asked(line(HOST, HOUR, other)[2])).toBe(false);
    }
  });
});

describe("aiSql()", () => {
  const sql = aiSql("p.d.t");

  it("reads 90 days, and numbers the runs by their starts", () => {
    expect(sql).toMatch(/FROM `p\.d\.t` WHERE timestamp >= [^F]*INTERVAL 90 DAY/);
    expect(sql).toContain(
      "COUNTIF(message = 'starting') OVER (ORDER BY timestamp) AS run",
    );
  });

  it("names each message that the reader takes", () => {
    expect(sql.match(/message IN \((.*?)\)/)?.[1].split(", ")).toEqual([
      "'starting'",
      "'AI token ceiling reached'",
      "'AI tokens so far'",
      "'AI tokens of a service'",
      "'AI tokens of every service'",
    ]);
  });

  it("takes the last total so far, and the first one near a limit", () => {
    const group = "PARTITION BY run, message, ends, service";
    expect(sql).toContain("QUALIFY message != 'AI tokens so far' OR ");
    expect(sql).toContain(`(${group} ORDER BY timestamp DESC) = 1`);
    expect(sql).toContain(`(near AND ROW_NUMBER() OVER (${group}, near ORDER BY timestamp) = 1)`);
    expect(sql).toMatch(/'\$\.tokens'\) AS FLOAT64\) >= 0\.8 \* /);
    expect(sql).toMatch(/ORDER BY timestamp$/);
  });
});

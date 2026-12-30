/**
 * Usage reports of Memory routers as BigQuery returns them, for the tests of
 * the usage tile and its pages. The lines have the shape of those in
 * the infra repository's `memory-router/scripts/test_usage_report.py`.
 */

export const HOUR_MS = 3_600_000;

type Row = string[];

/** One line of a report, as Cloud Logging holds a serial port's text. */
export function line(
  host: string,
  written: number,
  event: Record<string, unknown>,
): Row {
  return [
    String(written),
    JSON.stringify({ compute_googleapis_com_resource_name: host }),
    JSON.stringify(event).replaceAll('"', '\\"') + "\\n",
  ];
}

/** An hourly report line, written a minute after its hour. */
export function report(
  host: string,
  hour: number,
  scope: string,
  resource: string,
  numbers: Record<string, unknown> = {},
): Row {
  return line(host, hour + HOUR_MS + 60_000, {
    event: "memory-router-usage-hour",
    hour: hour / 1000,
    scope,
    resource,
    covered_secs: 3600,
    scopes: 1,
    median: 1,
    p90: 1,
    p99: 1,
    max: 1,
    past_ceiling: 0,
    uncounted: 0,
    settings: null,
    ...numbers,
  });
}

/** A line that says everything together passed the ceiling on requests. */
export function ceilingLine(host: string, hour: number, written: number): Row {
  return line(host, written, {
    event: "memory-router-usage-ceiling",
    hour: hour / 1000,
    scope: "everything",
    scope_hash: null,
    resource: "requests",
    ceiling: 5,
    used: 6,
  });
}

/** The line that says what came of a router's settings file. */
export function settingsLine(
  host: string,
  verdict: string,
  at: number,
  more: Record<string, unknown> = {},
): Row {
  return line(host, at, {
    event: "memory-router-client-settings",
    verdict,
    sha256: null,
    faulty_block: null,
    in_force: false,
    connections: null,
    sessions_ended: 0,
    ...more,
  });
}

/** What `jobs.query` answers with `rows`. */
export function queryResult(rows: readonly Row[]): Response {
  return Response.json({
    jobComplete: true,
    rows: rows.map((row) => ({ f: row.map((v) => ({ v })) })),
  });
}

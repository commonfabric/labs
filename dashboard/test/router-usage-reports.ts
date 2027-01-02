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

/** A line on one reason in the ten minutes from `from`, written after them. */
export function refusalLine(
  host: string,
  from: number,
  reason: string,
  group: string,
  fields: Record<string, unknown> = {},
): Row {
  return line(host, from + 11 * 60_000, {
    event: "memory-router-usage-refusals",
    from: from / 1000,
    covered_secs: 600,
    reason,
    group,
    outcome: "refused",
    scope: "principal",
    clients: 1,
    requests: 1,
    most: 1,
    times: 1,
    came_through: 0,
    median_ms: null,
    longest_ms: null,
    end_unknown: 0,
    refused_for_good: 0,
    not_followed: 0,
    uncounted: 0,
    ...fields,
  });
}

/**
 * The lines on one kind of request in the ten minutes from `from`: a summary,
 * and the ranges of time if there was an answer.
 */
export function timesLines(
  host: string,
  from: number,
  request: string,
  who: string,
  [first_bucket, ...buckets]: number[],
  fields: Record<string, unknown> = {},
): Row[] {
  const answered = buckets.reduce((sum, count) => sum + count, 0);
  const written = from + 11 * 60_000;
  const same = { from: from / 1000, request, who };
  const summary = line(host, written, {
    event: "memory-router-usage-times",
    ...same,
    covered_secs: 600,
    clients: 3,
    waited: 0,
    waited_over_ms: 2000,
    asked: answered,
    answered,
    busy: 0,
    refused: 0,
    unanswered: 0,
    untimed: 0,
    p50_ms: null,
    p95_ms: null,
    p99_ms: null,
    max_ms: answered > 0 ? 60_000 : null,
    to_host_p50_ms: null,
    to_host_p95_ms: null,
    client_p50_ms: null,
    client_max_ms: null,
    top_requests_percent: 40,
    top_bytes_percent: 30,
    uncounted: 0,
    ...fields,
  });
  const ranges = line(host, written, {
    event: "memory-router-usage-time-ranges",
    ...same,
    first_bucket,
    buckets,
  });
  return answered > 0 ? [summary, ranges] : [summary];
}

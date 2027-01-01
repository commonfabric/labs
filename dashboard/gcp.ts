/**
 * Reaches Google Cloud over REST, and runs the one small BigQuery query the
 * spend tiles need, without the bq or gcloud command-line tools.
 *
 * Access tokens come from one of two sources, in this order:
 *   - GCP_SA_KEY: a service-account key, the whole JSON file as the value of
 *     the environment variable. Its private key signs a JWT that is exchanged
 *     for a short-lived access token. This is the local-development path.
 *   - the metadata server on GCE and GKE, which returns an access token for
 *     the workload's own service account. This is the in-cluster path,
 *     Workload Identity, where no key is stored anywhere.
 *
 * BigQuery has no API-key authentication: a key does not identify a principal,
 * and every query runs as some service account. So this is the closest
 * analog to the bearer token the GitHub tiles use — a token obtained without
 * a command-line tool.
 */

import {
  saAssertion as signAssertion,
  type ServiceAccountKey,
  tokenFromKey,
  tokenFromMetadata,
} from "@commonfabric/test-support/records";

export { METADATA_TOKEN_URL } from "@commonfabric/test-support/records";

export type SaKey = ServiceAccountKey;

// Running a query is jobs.query, which does not accept the bigquery.readonly
// scope; cloud-platform.read-only is the narrowest scope it does accept, and
// being read-only the token cannot mutate anything. IAM on the service account
// (Data Viewer + Job User) is the real limit on what it can reach.
const BQ_SCOPE = "https://www.googleapis.com/auth/cloud-platform.read-only";

// The signed service-account assertion: a JWT claiming the read-only scope,
// signed with the key's private key. `nowSec` is the current time in whole
// seconds. Exported for tests (its signature can be verified with the public key).
export function saAssertion(key: SaKey, nowSec: number): Promise<string> {
  return signAssertion(key, nowSec, BQ_SCOPE);
}

async function accessToken(env: (k: string) => string | undefined): Promise<string> {
  const raw = env("GCP_SA_KEY");
  return raw ? await tokenFromKey(JSON.parse(raw) as SaKey, BQ_SCOPE) : await tokenFromMetadata();
}

// Flatten a jobs.query response to a grid of string cells (BigQuery returns every
// scalar as a string). Exported for tests.
export function bqRows(json: unknown): string[][] {
  const j = json as { jobComplete?: boolean; rows?: { f?: { v?: unknown }[] }[] };
  if (j.jobComplete !== true) throw new Error("bigquery job did not complete in time");
  return (j.rows ?? []).map((r) => (r.f ?? []).map((c) => (c.v == null ? "" : String(c.v))));
}

/** A query that BigQuery answered with an error, such as one on a missing table. */
export class BigQueryError extends Error {
  constructor(readonly status: number) {
    super(`bigquery query failed: HTTP ${status}`);
    this.name = "BigQueryError";
  }
}

// Run one standard-SQL query in `project` and return its rows, from every page
// of the answer. Uses the synchronous jobs.query endpoint with a server-side
// wait, so there is no client polling loop; a query that outlives the wait
// surfaces as an error and the caller retries on its next refresh.
export async function bigQuery(
  project: string,
  sql: string,
  env: (k: string) => string | undefined,
): Promise<string[][]> {
  const token = await accessToken(env);
  const queries =
    `https://bigquery.googleapis.com/bigquery/v2/projects/${encodeURIComponent(project)}/queries`;
  const ask = async (url: string, init: RequestInit, failed: (status: number) => Error) => {
    const res = await fetch(url, {
      ...init,
      headers: { authorization: `Bearer ${token}`, "content-type": "application/json" },
      signal: AbortSignal.timeout(30_000),
    });
    if (!res.ok) throw failed(res.status);
    return await res.json() as {
      pageToken?: string;
      jobReference?: { jobId?: string; location?: string };
    };
  };
  let page = await ask(queries, {
    method: "POST",
    body: JSON.stringify({ query: sql, useLegacySql: false, timeoutMs: 25_000 }),
  }, (status) => new BigQueryError(status));
  const { jobId, location } = page.jobReference ?? {};
  const pages = [bqRows(page)];
  while (page.pageToken) {
    if (!jobId) throw new Error("bigquery returned a further page without its job");
    const next = new URLSearchParams({ pageToken: page.pageToken });
    if (location) next.set("location", location);
    page = await ask(
      `${queries}/${encodeURIComponent(jobId)}?${next}`,
      { method: "GET" },
      (status) => new Error(`a further page of a bigquery answer failed: HTTP ${status}`),
    );
    if (page.pageToken === next.get("pageToken")) throw new Error("bigquery returned the same page again");
    pages.push(bqRows(page));
  }
  return pages.flat();
}

/** Whether `name` has the form `project.dataset.table`, and nothing else. */
export const isTableName = (name: string): boolean =>
  /^[A-Za-z0-9-]+(\.[A-Za-z0-9_]+){2}$/.test(name);

/** The rows of `sql` on `table`: none while the table is not made yet. */
export async function tableRows(
  table: string,
  sql: string,
  env: (k: string) => string | undefined,
): Promise<string[][]> {
  try {
    return await bigQuery(table.split(".")[0], sql, env);
  } catch (error) {
    if (error instanceof BigQueryError && error.status === 404) return [];
    throw error;
  }
}

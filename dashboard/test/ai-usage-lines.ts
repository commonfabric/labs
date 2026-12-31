/**
 * The AI token counter's lines as BigQuery returns them, for the tests of the
 * usage tile and its page. They have the shape of the lines that common-cluster's
 * `v2/crates/cf-ai-usage` logs.
 */

type Row = string[];

const line = (
  at: number,
  run: number,
  message: string,
  fields: Record<string, unknown> = {},
): Row => [String(at), String(run), JSON.stringify({ message, ...fields })];

/** The first line of a run. */
export const startLine = (at: number, run: number): Row =>
  line(at, run, "starting", { config: "Config" });

export const reachedLine = (
  at: number,
  run: number,
  service: string,
  tokens: number,
  ceiling: number,
  refusing = false,
): Row =>
  line(at, run, "AI token ceiling reached", {
    service,
    tokens,
    ceiling,
    refusing,
  });

/** A service's total during the day that ends at `ends`. */
export const soFarLine = (
  at: number,
  run: number,
  ends: number,
  service: string,
  tokens: number,
  ceiling: number,
  more: Record<string, unknown> = {},
): Row =>
  line(at, run, "AI tokens so far", {
    period_ends: ends / 1000,
    service,
    tokens,
    refused: 0,
    ceiling,
    refusing: false,
    ...more,
  });

/** The final totals of the day that ends at `ends`, by service. */
export function finalLines(
  at: number,
  run: number,
  ends: number,
  services: Record<string, number>,
  more: Record<string, unknown> = {},
): Row[] {
  const period_ends = ends / 1000;
  const all = Object.values(services).reduce((sum, tokens) => sum + tokens, 0);
  return [
    ...Object.entries(services).map(([service, tokens]) =>
      line(at, run, "AI tokens of a service", {
        period_ends,
        service,
        tokens,
        refused: 0,
      })
    ),
    line(at, run, "AI tokens of every service", {
      period_ends,
      tokens: all,
      refused: 0,
      dropped_lines: 0,
      ...more,
    }),
  ];
}

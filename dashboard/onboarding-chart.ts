/**
 * Draws the onboarding tile's chart: a bar for each step of a tester's
 * onboarding, divided among the states the testers are in.
 */

// From the render values rather than lib.ts, so the browser layout tests can
// bundle this module without pulling the server-side half of the package in.
import { escapeHtml } from "./tile-render-values.ts";

/** How the testers stand at each step, as the onboarding app reports it. */
export interface StepProgress {
  /** How many testers are in each state of each step. */
  steps: Record<string, Record<string, number>>;

  /** The steps whose provider last answered with an error, or not at all. */
  failing: string[];

  /** The steps that lack a setting or a credential. */
  notSetUp: string[];

  /** Whether each provider's connection for pushing news is `up` or `down`. */
  live: Record<string, string>;
}

/** The steps' names, short enough to fit seven across the tile. */
const STEP_NAMES = new Map([
  ["tailnet", "Tailnet"],
  ["github", "GitHub"],
  ["discord", "Discord"],
  ["apple", "Apple"],
  ["email", "E-mail"],
  ["host", "Host"],
  ["index", "Index"],
]);

/** Returns the name of the step `id`, or the id of one that has none here. */
export const stepName = (id: string): string => STEP_NAMES.get(id) ?? id;

/** The style of each state's part of a step's bar, from the top down. */
const STATE_STYLES = new Map([
  ["failed", "background:var(--status-bad)"],
  ["waiting", "background:var(--status-unknown);opacity:.4"],
  ["invited", "background:var(--status-unknown)"],
  ["working", "background:var(--running)"],
  ["done", "background:var(--status-good)"],
]);

/**
 * Returns a chart with a bar for each step, divided among the states the
 * testers are in. A bar's tooltip gives the numbers, and what is wrong with the
 * step's provider.
 */
export function stepChart(
  { steps, failing, notSetUp, live }: StepProgress,
): string {
  const bars = Object.entries(steps).map(([id, counts]) => {
    const states = [
      ...new Set([...STATE_STYLES.keys(), ...Object.keys(counts)]),
    ].filter((state) => counts[state] > 0);
    const troubled = failing.includes(id) || live[id] === "down";
    return {
      name: stepName(id),
      detail: [
        ...(failing.includes(id) ? ["provider failing"] : []),
        ...(live[id] === "down" ? ["live updates down"] : []),
        ...(notSetUp.includes(id) ? ["not set up"] : []),
        ...states.map((state) => `${counts[state]} ${state}`),
      ].join(", ") || "no testers",
      color: troubled ? "var(--status-warn-text)" : "var(--text-muted)",
      parts: states.map((state) =>
        `<div style="flex:${counts[state]} 1 0;min-height:3px;${
          STATE_STYLES.get(state) ?? "background:var(--text-muted)"
        }"></div>`
      ).join(""),
    };
  });
  const description = bars.map(({ name, detail }) => `${name}: ${detail}`)
    .join("; ");
  return `<div role="img" aria-label="${
    escapeHtml(`Testers at each step. ${description}`)
  }" style="display:grid;grid-template-columns:repeat(${bars.length},minmax(0,1fr));gap:3px;margin-top:6px;font-size:8.5px;line-height:10px;text-align:center">${
    bars.map(({ name, detail, color, parts }) =>
      `<div title="${
        escapeHtml(`${name}: ${detail}`)
      }"><div style="display:flex;flex-direction:column;gap:1px;height:19px;border-radius:2px;overflow:hidden;background:var(--divider)">${parts}</div><div style="margin-top:2px;white-space:nowrap;overflow:hidden;color:${color}">${
        escapeHtml(name)
      }</div></div>`
    ).join("")
  }</div>`;
}

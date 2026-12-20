/** Display fields for one agent run at a caller-supplied observation time. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

/** States the runner can publish on the request record. */
export type AgentRunState =
  | "queued"
  | "claimed"
  | "running"
  | "completed"
  | "failed"
  | "cancelled"
  | "refused";

/** Indicates whether the runner has finished processing a request. */
export function isTerminalAgentRunState(
  state: AgentRunState | undefined,
): boolean {
  return (state === "completed" || state === "failed" ||
    state === "cancelled" || state === "refused");
}

/** Tests finiteness using the IEEE 754 result of subtracting equal operands. */
function finite(value: number): boolean {
  return value - value === 0;
}

/** Formats elapsed time from a UTC submission timestamp and a clock in milliseconds. */
export function formatAgentRunAge(submittedAt: string, nowMs?: number): string {
  const submitted = Date.parse(submittedAt);
  const time = nowMs ?? 0;
  if (nowMs === undefined || !finite(submitted) || !finite(time)) {
    return "unknown";
  }
  const minutes = Math.floor(Math.max(0, time - submitted) / 60000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes}m ago`;
  const hours = Math.floor(minutes / 60);
  return hours < 24 ? `${hours}h ago` : `${Math.floor(hours / 24)}d ago`;
}

/** The subset of the run and clock used to derive status. */
interface Input {
  /** Lifecycle state when the run is available. */
  run?: { state: AgentRunState };

  /** ISO timestamp written when the request committed. */
  submittedAt: string;

  /** Observation time in milliseconds since the epoch. */
  nowMs?: number;
}

/** Derives age and completion without reading the request, its result, or its usage. */
export default pattern((s: PatternState<Input>) => ({
  terminal: s.run !== undefined && isTerminalAgentRunState(s.run.state),
  age: formatAgentRunAge(s.submittedAt, s.nowMs),
}));

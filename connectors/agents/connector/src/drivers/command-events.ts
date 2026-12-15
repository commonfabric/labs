import type { CommandExecutionOptions, DriverEvent } from "../types.ts";

/** Hands one provider event of a command to the command's `onEvent`. */
export type CommandEventSink = (
  native: unknown,
  view?: Pick<DriverEvent, "message">,
) => void;

/**
 * Makes the sink for one command's events. The sink numbers the events,
 * returns without waiting for the callback, and contains a callback that
 * throws or rejects, so that a consumer cannot change the command's outcome.
 */
export function commandEventSink(
  nativeSessionId: string,
  onEvent: CommandExecutionOptions["onEvent"],
): CommandEventSink {
  if (!onEvent) return () => {};
  let sequence = 0;
  return (native, view = {}) => {
    const event: DriverEvent = {
      nativeSessionId,
      sequence: sequence++,
      native,
      ...(view.message ? { message: view.message } : {}),
    };
    try {
      const delivered = onEvent(event);
      if (delivered instanceof Promise) delivered.catch(() => {});
    } catch {
      // The consumer's failure is its own.
    }
  };
}

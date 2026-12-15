import type {
  CommandExecutionOptions,
  DriverEvent,
  PermissionDecision,
  PermissionOption,
  PermissionRequest,
} from "../types.ts";

/** Hands one provider event of a command to the command's `onEvent`. */
export type CommandEventSink = (
  native: unknown,
  view?: Pick<DriverEvent, "message" | "usage">,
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
      ...(view.usage ? { usage: view.usage } : {}),
    };
    try {
      const delivered = onEvent(event);
      if (delivered instanceof Promise) delivered.catch(() => {});
    } catch {
      // The consumer's failure is its own.
    }
  };
}

/**
 * Asks `decide` about `request` and returns its decision, or `undefined` once
 * `signal` aborts first. A callback that throws or rejects denies the request.
 */
export function permissionDecision(
  decide: NonNullable<CommandExecutionOptions["onPermissionRequest"]>,
  request: PermissionRequest,
  signal: AbortSignal,
): Promise<PermissionDecision | undefined> {
  if (signal.aborted) return Promise.resolve(undefined);
  return new Promise((resolve) => {
    const onAbort = () => resolve(undefined);
    signal.addEventListener("abort", onAbort, { once: true });
    const denied = (error: unknown): PermissionDecision => ({
      outcome: "deny",
      message: `The permission request could not be decided: ${error}`,
    });
    let decision: Promise<PermissionDecision>;
    try {
      decision = Promise.resolve(decide(request, signal));
    } catch (error) {
      decision = Promise.resolve(denied(error));
    }
    decision.catch(denied).then((value) => {
      signal.removeEventListener("abort", onAbort);
      resolve(
        value?.outcome === "allow" || value?.outcome === "deny"
          ? value
          : denied("the callback returned no outcome"),
      );
    });
  });
}

/**
 * The permission requests of one running command: who decides them, and the
 * controller a driver aborts once the command is cancelled or has ended.
 */
export interface CommandPermissions {
  decide: NonNullable<CommandExecutionOptions["onPermissionRequest"]>;
  controller: AbortController;
}

/**
 * The option of `request` that `decision` selects: the one `optionId` names
 * unless it contradicts the outcome, and otherwise the first once-only option
 * for the outcome. A denial of a request with no once-only denial selects the
 * first option that denies. An allowance is never widened this way: a lasting
 * grant is selected only by name. `undefined` when the request offers no
 * such option.
 */
export function chosenPermissionOption(
  request: PermissionRequest,
  decision: PermissionDecision,
): PermissionOption | undefined {
  const named = request.options.find((option) =>
    option.id === decision.optionId
  );
  if (
    named && (named.kind === "other" || named.kind.startsWith(decision.outcome))
  ) {
    return named;
  }
  return request.options.find((option) =>
    option.kind === `${decision.outcome}-once`
  ) ??
    (decision.outcome === "deny"
      ? request.options.find((option) => option.kind.startsWith("deny"))
      : undefined);
}

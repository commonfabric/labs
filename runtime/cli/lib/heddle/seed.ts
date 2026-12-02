/**
 * Fills a running pattern through its own actions, as people would, before
 * any client connects: a plan's steps in order, each an event sent to an
 * action, some as a named person.
 *
 * A plan is JSON:
 *
 *   { "identity": "<action>",       claims who acts, as { profile, name }
 *     "steps": [{ "as"?: "<name>", "action": "<action>", "event"?: {...} }] }
 *
 * A person's profile is a cell holding `{ name }`, made once per name. In
 * an event, `{ "$id": [field, key, value] }` stands for the `id` of the
 * item of `field` whose `key` is `value`, read when its step runs.
 */

import { sendEvent } from "@commonfabric/runner";
import type { Running } from "./server.ts";

export interface Plan {
  identity: string;
  steps: { as?: string; action: string; event?: unknown }[];
}

export async function seed(running: Running, plan: Plan): Promise<void> {
  const { result } = running;
  const profiles = new Map<string, unknown>();
  const send = async (action: string, event: unknown) => {
    const committed = Promise.withResolvers<void>();
    sendEvent(result.key(action), event, () => committed.resolve());
    await committed.promise;
    await running.idle();
  };
  const resolve = (value: unknown): unknown => {
    if (Array.isArray(value)) return value.map(resolve);
    if (typeof value !== "object" || value === null) return value;
    const ref = (value as { $id?: [string, string, unknown] }).$id;
    if (ref) {
      const [field, key, wanted] = ref;
      const items = result.key(field).get() as Record<string, unknown>[];
      return items?.find((item) => item?.[key] === wanted)?.id;
    }
    return Object.fromEntries(
      Object.entries(value).map(([key, inner]) => [key, resolve(inner)]),
    );
  };
  const { runtime } = running;
  for (const step of plan.steps) {
    if (step.as !== undefined) {
      let profile = profiles.get(step.as);
      if (profile === undefined) {
        const tx = runtime.edit();
        const cell = runtime.getCell<{ name: string }>(
          result.space,
          `heddle profile ${step.as}`,
          undefined,
          tx,
        );
        cell.set({ name: step.as });
        await tx.commit().settled;
        profile = cell;
        profiles.set(step.as, profile);
      }
      await send(plan.identity, { profile, name: step.as });
    }
    await send(step.action, resolve(step.event ?? {}));
  }
}

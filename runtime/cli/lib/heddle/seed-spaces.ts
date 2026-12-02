/**
 * Fills a running pattern through its own actions as `seed.ts` does, except
 * that a person a step acts as may name the space their profile lives in: a
 * DID, so a link to their profile carries that space as a real profile's
 * does, and a client can tell who they are from the link rather than the
 * name.
 *
 *   { "identity": "<action>",
 *     "steps": [{ "as"?: "<name>" | { "name": "<name>", "space"?: "<did>" },
 *                 "action": "<action>", "event"?: {...} }] }
 *
 * A person named without a space keeps their profile in the pattern's own
 * space, as `seed.ts` makes it. Each step's own event is sent by `seed.ts`.
 */

import { sendEvent } from "@commonfabric/runner";
import { seed } from "./seed.ts";
import type { Running } from "./server.ts";

export interface Person {
  name: string;
  space?: string;
}

export interface SpacedPlan {
  identity: string;
  steps: { as?: string | Person; action: string; event?: unknown }[];
}

export async function seedInSpaces(
  running: Running,
  plan: SpacedPlan,
): Promise<void> {
  const { result, runtime } = running;
  const profiles = new Map<string, unknown>();
  for (const step of plan.steps) {
    if (step.as !== undefined) {
      const person = typeof step.as === "string" ? { name: step.as } : step.as;
      const space = person.space ?? result.space;
      const key = `${space} ${person.name}`;
      let profile = profiles.get(key);
      if (profile === undefined) {
        const tx = runtime.edit();
        const cell = runtime.getCell<{ name: string }>(
          space as typeof result.space,
          `heddle profile ${person.name}`,
          undefined,
          tx,
        );
        cell.set({ name: person.name });
        await tx.commit().settled;
        profile = cell;
        profiles.set(key, profile);
      }
      const claimed = Promise.withResolvers<void>();
      sendEvent(
        result.key(plan.identity),
        { profile, name: person.name },
        () => claimed.resolve(),
      );
      await claimed.promise;
      await running.idle();
    }
    await seed(running, {
      identity: plan.identity,
      steps: [{ action: step.action, event: step.event }],
    });
  }
}

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { componentHost } from "./mod.ts";

describe("componentHost()", () => {
  it("observes an edit during the first render and releases a failed binding", () => {
    const host = componentHost(new EventTarget());
    const listeners = new Set<(value: number | undefined) => void>();
    const source = {
      read: () => 1,
      subscribe(listener: (value: number | undefined) => void) {
        listeners.add(listener);
        return () => listeners.delete(listener);
      },
    };
    const seen: (number | undefined)[] = [];
    const stop = host.follow(source, (value) => {
      seen.push(value);
      if (value === 1) listeners.forEach((notify) => notify(2));
    });
    expect(seen).toEqual([1, 2]);
    stop();
    expect(() =>
      host.follow(source, () => {
        throw new Error("Render failed");
      })
    ).toThrow("Render failed");
    expect(listeners.size).toBe(0);
  });

  it("stops delivering both edits and gestures on teardown", () => {
    const element = new EventTarget();
    const host = componentHost(element);
    const values: (number | undefined)[] = [];
    let notify: ((value: number | undefined) => void) | undefined;
    const stop = host.follow<number>({
      read: () => 1,
      subscribe(listener) {
        notify = listener;
        return () => notify = undefined;
      },
    }, (value) => values.push(value));
    const cancel = host.listen("edit", {
      send: (value: number) => notify?.(value),
    }, () => 2);
    element.dispatchEvent(new Event("edit"));
    cancel();
    element.dispatchEvent(new Event("edit"));
    notify?.(undefined);
    stop();
    expect(notify).toBeUndefined();
    expect(values).toEqual([1, 2, undefined]);
  });
});

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { componentHost } from "./mod.ts";

describe("componentHost()", () => {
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

import { test } from "@commonfabric/test-support/test";
import { assertEquals } from "@std/assert";
import { bindComponentEvent, emitComponentEvent } from "../src/index.ts";

test("a component gesture retains its detail and dispatch options", () => {
  const target = new EventTarget();
  const received: { value: string }[] = [];
  const unbind = bindComponentEvent<{ value: string }>(target, "submit", {
    send: (detail) => received.push(detail),
  });
  const observed: boolean[][] = [];
  target.addEventListener("submit", (event) => {
    observed.push([event.bubbles, event.composed, event.cancelable]);
    event.preventDefault();
  }, { once: true });
  assertEquals(
    emitComponentEvent(target, "submit", { value: "first" }, {
      cancelable: true,
      composed: false,
    }),
    false,
  );
  assertEquals(observed, [[true, false, true]]);
  assertEquals(received, [{ value: "first" }]);

  target.dispatchEvent(new Event("submit"));
  unbind();
  emitComponentEvent(target, "submit", { value: "after unbind" });
  assertEquals(received, [{ value: "first" }]);
});

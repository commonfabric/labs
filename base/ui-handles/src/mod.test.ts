import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { componentHost, forwardActivation, takeActivation } from "./mod.ts";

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

describe("forwardActivation()", () => {
  // Deno dispatches Event on a real EventTarget. Supply only the fields a
  // browser fills when the user clicks or presses a key.
  function origin(type: string, fields: Partial<KeyboardEventInit> = {}) {
    const event = new Event(type, { cancelable: true });
    Object.defineProperty(event, "isTrusted", { value: true });
    return Object.assign(event, {
      key: "Enter",
      repeat: false,
      isComposing: false,
    }, fields);
  }

  it("spends one click across a component and its enclosing binding", () => {
    const host = new EventTarget();
    const accepted: boolean[] = [];
    const submit = new Event("cf-submit");
    host.addEventListener(
      "cf-submit",
      (event) => accepted.push(takeActivation(event)),
    );
    host.addEventListener("click", (event) => {
      forwardActivation(host, event, submit);
      accepted.push(takeActivation(event));
    });
    host.dispatchEvent(origin("click"));
    host.dispatchEvent(submit);
    host.dispatchEvent(new Event("click"));
    expect(accepted).toEqual([true, false, false, false, false]);
  });

  it("accepts only the first binding to a live browser click", () => {
    const host = new EventTarget();
    const seen: boolean[] = [];
    const click = origin("click");
    host.addEventListener("click", (e) => seen.push(takeActivation(e)));
    host.addEventListener("click", (e) => seen.push(takeActivation(e)));
    host.dispatchEvent(click);
    expect(seen).toEqual([true, false]);
    expect(takeActivation(origin("click"))).toBe(false);
  });

  it("cancels native activation for a forwarded key and ignores composition and repeats", () => {
    const host = new EventTarget();
    const seen: boolean[] = [];
    host.addEventListener(
      "keydown",
      (event) => forwardActivation(host, event, new Event("cf-submit")),
    );
    host.addEventListener(
      "cf-submit",
      (event) => seen.push(takeActivation(event)),
    );
    for (const key of ["Enter", " "]) {
      const press = origin("keydown", { key });
      host.dispatchEvent(press);
      expect(press.defaultPrevented).toBe(true);
      host.dispatchEvent(origin("keydown", { key, repeat: true }));
      host.dispatchEvent(origin("keydown", { key, isComposing: true }));
    }
    host.dispatchEvent(origin("keydown", { key: "a" }));
    expect(seen).toEqual([true, false, false, true, false, false, false]);
  });

  it("keeps a forwarded key on its host through a nested submit", () => {
    const child = new EventTarget();
    const form = new EventTarget();
    const seen: boolean[] = [];
    child.addEventListener(
      "keydown",
      (event) => forwardActivation(child, event, new Event("click")),
    );
    child.addEventListener("click", (click) => {
      // Model the composed path and the current listener on the parent.
      Object.defineProperty(click, "currentTarget", { value: form });
      Object.defineProperty(click, "composedPath", {
        value: () => [child, form],
      });
      seen.push(takeActivation(click));
      forwardActivation(form, click, new Event("cf-send"));
    });
    form.addEventListener(
      "cf-send",
      (event) => seen.push(takeActivation(event)),
    );
    child.dispatchEvent(origin("keydown"));
    expect(seen).toEqual([false, true]);
  });

  it("declines a key when the listener cannot suppress the native click", () => {
    const host = new EventTarget();
    const key = origin("keydown");
    key.preventDefault = () => {};
    let approved: boolean | undefined;
    host.addEventListener(
      "keydown",
      (e) => forwardActivation(host, e, new Event("cf-submit")),
    );
    host.addEventListener("cf-submit", (e) => approved = takeActivation(e));
    host.dispatchEvent(key);
    expect(approved).toBe(false);
  });

  it("cannot forward a key after dispatch or to an unrelated host", () => {
    const host = new EventTarget();
    const other = new EventTarget();
    const seen: boolean[] = [];
    const press = origin("keydown");
    other.addEventListener(
      "cf-submit",
      (event) => seen.push(takeActivation(event)),
    );
    host.addEventListener(
      "keydown",
      (event) => forwardActivation(other, event, new Event("cf-submit")),
    );
    host.dispatchEvent(press);
    forwardActivation(other, press, new Event("cf-submit"));
    expect(seen).toEqual([false, false]);
  });
});

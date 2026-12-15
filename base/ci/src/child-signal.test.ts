import { expect } from "@std/expect";

import { signalChild } from "./child-signal.ts";
import { describe, it } from "@commonfabric/test-support/test";

describe("signalChild()", () => {
  it("sends the signal to a running child and returns true", () => {
    const sent: (Deno.Signal | undefined)[] = [];
    const child = { kill: (signal?: Deno.Signal) => void sent.push(signal) };
    expect(signalChild(child, "SIGHUP")).toBe(true);
    expect(sent).toEqual(["SIGHUP"]);
  });

  it("returns false for a child that has exited", () => {
    const child = {
      kill: () => {
        throw new TypeError("Child process has already terminated");
      },
    };
    expect(signalChild(child, "SIGTERM")).toBe(false);
  });
});

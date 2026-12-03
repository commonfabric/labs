import { expect } from "@std/expect";
import { afterEach, describe, it } from "@commonfabric/test-support/test";

import { consumeJoinLink } from "../src/lib/join-link.ts";
import { installGlobals } from "./browser-globals.ts";

describe("consumeJoinLink()", () => {
  const ORIGIN = "https://shell.test";
  const LINK =
    `${ORIGIN}/join?host=https%3A%2F%2Fapi.test&space=did%3Akey%3Az6Mk` +
    "&invite=inv-1#code=secret";

  let restore: (() => void) | undefined;

  afterEach(() => {
    restore?.();
    restore = undefined;
  });

  /**
   * Opens the page on `href`, framed by another page when `framed`, and
   * returns the addresses a scrub replaced the page's with.
   */
  function openedOn(href: string, framed = false): string[] {
    const replaced: string[] = [];
    const self = {};
    restore = installGlobals({
      location: { href },
      history: {
        replaceState: (_state: unknown, _title: string, url: string) => {
          replaced.push(new URL(url, href).href);
        },
      },
      self,
      top: framed ? {} : self,
    });
    return replaced;
  }

  it("returns the link the page was opened on, secret included, and takes it out of the address", () => {
    const replaced = openedOn(LINK);

    expect(consumeJoinLink()).toBe(LINK);
    expect(replaced).toEqual([`${ORIGIN}/`]);
  });

  it("returns `undefined`, leaving the address alone, for a page opened on anything else", () => {
    const replaced = openedOn(`${ORIGIN}/did:key:z6Mk/piece#code=x`);

    expect(consumeJoinLink()).toBeUndefined();
    expect(replaced).toEqual([]);
  });

  it("returns `undefined` for a `/join` address naming no invitation", () => {
    const replaced = openedOn(`${ORIGIN}/join`);

    expect(consumeJoinLink()).toBeUndefined();
    expect(replaced).toEqual([]);
  });

  it("returns the link, the code left in the address, where the history refuses the change", () => {
    restore = installGlobals({
      location: { href: LINK },
      history: {
        replaceState: () => {
          throw new Error("refused");
        },
      },
    });

    expect(consumeJoinLink()).toBe(LINK);
  });

  it("returns `undefined` where there is no location, as outside a page", () => {
    restore = installGlobals({ location: undefined });

    expect(consumeJoinLink()).toBeUndefined();
  });

  it("takes the link out of the address and returns `undefined` inside a frame", () => {
    const replaced = openedOn(LINK, true);

    expect(consumeJoinLink()).toBeUndefined();
    expect(replaced).toEqual([`${ORIGIN}/`]);
  });
});

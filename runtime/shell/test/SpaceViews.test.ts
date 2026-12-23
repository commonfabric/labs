// First, so that the document it installs is there for the modules under test.
import "../../ui/src/v2/test-utils/dom.ts";

import { expect } from "@std/expect";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import { type MountInline, SpaceViews } from "../src/row/space-view.ts";

const did = "did:peer:3zQmT4JxRtWPPM2TusnCTeLHX1oTXbt9y9LB3RzuGoYxvnQm";
const space = "22".repeat(32);

type Bind = SpaceViews["bind"];

/** Names an instance on this deployment. */
function address(instance: string) {
  return `cf://${location.host}/${did}/${instance}`;
}

/** Answers for the server. An address's last segment names its instance. */
function connect() {
  const driver = {
    resolve: (address: string) => {
      const entity = address.split("/").at(-1);
      return Promise.resolve(
        entity === "missing"
          ? { kind: "missing" }
          : { kind: "found", space, entity, target: { kind: "instance" } },
      );
    },
    describe: (instance: string) => {
      const ui = { kind: "view", id: 1, name: "[UI]", parameters: [] };
      return Promise.resolve({
        exports: instance === "viewless"
          ? []
          // The view of `delegate` belongs to the page's own instance.
          : [
            instance === "delegate"
              ? { ...ui, origin: { instance: "page" } }
              : ui,
          ],
      });
    },
  };
  return Promise.resolve({ driver });
}

/** Lets every step that waits only on the stand-ins finish. */
function settled() {
  return new Promise<void>((resolve) => setTimeout(resolve));
}

/** Asks for a view in a new element of `root`, and waits for the answer. */
async function show(bind: Bind, value: unknown, root: Element = document.body) {
  const host = document.createElement("cf-space-view");
  root.append(host);
  const binding = bind(host);
  if (!binding) throw new Error("The element was not claimed");
  binding.write(value as Parameters<typeof binding.write>[0]);
  await settled();
  return { host, binding };
}

describe("SpaceViews", () => {
  /** What the views did, in order. */
  let log: string[];
  /** The elements and bindings of the mounted views, in order. */
  let mounted: { root: HTMLElement; bind: Bind }[];
  let mount: MountInline;
  let views: SpaceViews;

  beforeEach(() => {
    log = [];
    mounted = [];
    mount = (root, _sub, address, bind) => {
      const name = address.split("/").at(-1);
      log.push(`open ${name}`);
      mounted.push({ root, bind });
      root.textContent = `View of ${name}`;
      return Promise.resolve(() => {
        log.push(`close ${name}`);
        return Promise.resolve();
      });
    };
    views = new SpaceViews(
      { space, instance: "page" },
      connect as unknown as ConstructorParameters<typeof SpaceViews>[1],
      (...args) => mount(...args),
    );
  });

  afterEach(async () => {
    await views.close();
    document.body.replaceChildren();
  });

  describe("bind()", () => {
    it("draws the view an element asks for", async () => {
      const { host } = await show(views.bind, ` ${address("one")} `);
      expect(host.textContent).toBe("View of one");
      expect(log).toEqual(["open one"]);
    });

    it("claims nothing but an HTML element", () => {
      const svg = document.createElementNS("http://www.w3.org/2000/svg", "g");
      expect(views.bind(svg)).toBe(undefined);
    });

    for (
      const [name, value] of [
        ["an address on another deployment", `cf://other.invalid/${did}/one`],
        ["text that is no address", "one"],
        ["a value that is not text", 1],
      ]
    ) {
      it(`draws nothing for ${name}`, async () => {
        const { host } = await show(views.bind, value);
        expect(host.childElementCount).toBe(0);
        expect(log).toEqual([]);
      });
    }

    it("keeps the view when the same address is written again", async () => {
      const { binding } = await show(views.bind, address("one"));
      binding.write(address("one"));
      await settled();
      expect(log).toEqual(["open one"]);
    });

    it("replaces the view when the address changes", async () => {
      const { host, binding } = await show(views.bind, address("one"));
      binding.write(address("two"));
      await settled();
      expect(host.textContent).toBe("View of two");
      expect(host.childElementCount).toBe(1);
      expect(log).toEqual(["open one", "close one", "open two"]);
    });

    it("removes the view when its address no longer has a value", async () => {
      const { host, binding } = await show(views.bind, address("one"));
      binding.write(undefined);
      await settled();
      expect(host.childElementCount).toBe(0);
      expect(log).toEqual(["open one", "close one"]);
    });

    it("removes the view when its element goes away", async () => {
      const { host, binding } = await show(views.bind, address("one"));
      binding.dispose?.();
      expect(host.childElementCount).toBe(0);
      expect(log).toEqual(["open one", "close one"]);
    });

    it("stops a gesture on a view that cannot be seen", async () => {
      const warnings: unknown[] = [];
      const { warn } = console;
      console.warn = (...values: unknown[]) => void warnings.push(values);
      try {
        await show(views.bind, address("one"));
        const button = document.createElement("button");
        mounted[0].root.append(button);
        let clicks = 0;
        button.addEventListener("click", () => clicks++);
        // The test document has no layout, so the view has no size.
        button.click();
        expect(clicks).toBe(0);
        expect(warnings).toHaveLength(1);
      } finally {
        console.warn = warn;
      }
    });

    for (
      const [name, instance] of [
        ["a missing instance", "missing"],
        ["an instance without a view", "viewless"],
      ]
    ) {
      it(`says that ${name} is unavailable`, async () => {
        const { host } = await show(views.bind, address(instance));
        expect(host.querySelector("p")?.textContent)
          .toBe("Embedded view unavailable.");
        expect(log).toEqual([]);
      });
    }

    it("says why a view failed, and draws it on another attempt", async () => {
      const working = mount;
      mount = () => Promise.reject(new Error("The server refused."));
      const { host } = await show(views.bind, address("one"));
      expect(host.querySelector("p")?.textContent).toBe("The server refused.");
      mount = working;
      host.querySelector("button")?.click();
      await settled();
      expect(host.textContent).toBe("View of one");
    });

    it("says that a view is unavailable when nothing was mounted", async () => {
      mount = () => Promise.resolve(undefined);
      const { host } = await show(views.bind, address("one"));
      expect(host.querySelector("p")?.textContent)
        .toBe("Embedded view unavailable.");
    });

    it("ignores the failure of a view that was replaced", async () => {
      const working = mount;
      const first = Promise.withResolvers<undefined>();
      mount = () => first.promise;
      const { host, binding } = await show(views.bind, address("one"));
      mount = working;
      binding.write(address("two"));
      await settled();
      first.reject(new Error("The server refused."));
      await settled();
      expect(host.textContent).toBe("View of two");
    });
  });

  describe("a view inside another", () => {
    it("refuses the instance that fills the page", async () => {
      for (const instance of ["page", "delegate"]) {
        const { host } = await show(views.bind, address(instance));
        expect(host.querySelector("p")?.textContent)
          .toBe("This view is already open around it.");
      }
      expect(log).toEqual([]);
    });

    it("refuses an instance around it and draws another", async () => {
      await show(views.bind, address("one"));
      const { root, bind } = mounted[0];
      const same = await show(bind, address("one"), root);
      expect(same.host.querySelector("p")?.textContent)
        .toBe("This view is already open around it.");
      const other = await show(bind, address("two"), root);
      expect(other.host.textContent).toBe("View of two");
    });

    it("refuses a view inside more than four others", async () => {
      let bind = views.bind;
      for (const name of ["one", "two", "three", "four"]) {
        await show(bind, address(name));
        bind = mounted.at(-1)!.bind;
      }
      const { host } = await show(bind, address("five"));
      expect(host.querySelector("p")?.textContent)
        .toBe("This view is too deep inside other views to open here.");
      expect(log).toHaveLength(4);
    });
  });

  it("draws at most 32 views, and another once one has closed", async () => {
    const shown = [];
    for (let i = 0; i < 32; i++) {
      shown.push(await show(views.bind, address(`view${i}`)));
    }
    const { host } = await show(views.bind, address("last"));
    expect(host.querySelector("p")?.textContent)
      .toBe("This page already shows 32 embedded views.");
    shown[0].binding.dispose?.();
    host.querySelector("button")?.click();
    await settled();
    expect(host.textContent).toBe("View of last");
  });

  describe("close()", () => {
    it("waits until every view has closed, and draws no more", async () => {
      const closing = Promise.withResolvers<void>();
      mount = () => Promise.resolve(() => closing.promise);
      const { host, binding } = await show(views.bind, address("one"));
      let closed = false;
      const done = views.close().then(() => closed = true);
      await settled();
      expect(closed).toBe(false);
      closing.resolve();
      await done;
      expect(host.childElementCount).toBe(0);
      binding.write(address("two"));
      expect(host.childElementCount).toBe(0);
    });

    it("closes a view that arrives later", async () => {
      const opening = Promise.withResolvers<() => Promise<void>>();
      mount = () => opening.promise;
      await show(views.bind, address("one"));
      await views.close();
      let closed = false;
      opening.resolve(() => {
        closed = true;
        return Promise.resolve();
      });
      await settled();
      expect(closed).toBe(true);
    });
  });
});

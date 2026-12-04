// deno-lint-ignore-file cf-imports/no-inline-module-import -- the view's module
// graph reaches @commonfabric/ui, whose components extend a bare HTMLElement as
// they load, so it can only load once the test has installed one.

import { expect } from "@std/expect";
import { nothing } from "lit";
import type { DID } from "@commonfabric/identity";
import type {
  SpaceInviteJoinResponse,
  SpaceInvitePreviewResponse,
} from "@commonfabric/runtime-client";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { Command } from "../src/views/BaseView.ts";
import type { XJoinView } from "../src/views/JoinView.ts";
import { installBrowserGlobals } from "./browser-globals.ts";
import { templateListeners, templateMarkup } from "./lit-template-markup.ts";

describe("XJoinView", () => {
  const space = "did:key:z6Mk-shell-join-view-space" as DID;
  const link = "http://localhost:8000/join?host=h&space=s&invite=i#code=c";

  /** A view under test, and what it has asked of the world around it. */
  interface Mounted {
    view: XJoinView;

    /** The requests the view made of its runtime, by name, with the link. */
    requests: [string, string][];

    /** The commands the view sent. */
    commands: Command[];

    /** The navigations the view asked for. */
    navigations: unknown[];

    /**
     * Calls `act`, and resolves with the markup of the first render `holds`
     * is true of.
     */
    until(act: () => void, holds: (markup: string) => boolean): Promise<string>;
  }

  let restoreGlobals: () => void;
  let JoinView: typeof XJoinView;
  let commandEvent: string;
  let navigateEvent: string;
  let stopListening: (() => void)[] = [];

  beforeEach(async () => {
    restoreGlobals = installBrowserGlobals("http://localhost:8000/");
    ({ XJoinView: JoinView } = await import("../src/views/JoinView.ts"));
    ({ SHELL_COMMAND: commandEvent } = await import(
      "../src/views/BaseView.ts"
    ));
    ({ NAVIGATE_EVENT: navigateEvent } = await import(
      "@commonfabric/navigation"
    ));
  });

  afterEach(() => {
    for (const stop of stopListening) stop();
    stopListening = [];
    restoreGlobals();
  });

  /**
   * Builds a view of `link` over a runtime whose preview of it is `preview`,
   * and whose join with it is `joined`, and asks it to read the invitation.
   * The view is never connected, so nothing renders it: Lit's request for an
   * update is where a case learns that its state moved.
   */
  function mount(
    preview: SpaceInvitePreviewResponse,
    joined: SpaceInviteJoinResponse = { space },
  ): Mounted {
    const requests: [string, string][] = [];
    const navigations: unknown[] = [];
    let moved = () => {};
    class Observed extends JoinView {
      override requestUpdate(...args: unknown[]): void {
        super.requestUpdate(...args as []);
        moved();
      }
    }
    const view = new Observed();
    view.rt = {
      runtime: () => ({
        previewSpaceInvite: (asked: string) => {
          requests.push(["previewSpaceInvite", asked]);
          return Promise.resolve(preview);
        },
        joinSpaceInvite: (asked: string) => {
          requests.push(["joinSpaceInvite", asked]);
          return Promise.resolve(joined);
        },
      }),
    } as unknown as XJoinView["rt"];
    view.link = link;
    const commands: Command[] = [];
    view.addEventListener(commandEvent, (event) => {
      commands.push((event as CustomEvent<Command>).detail);
    });
    const onNavigate = (event: Event) =>
      navigations.push((event as CustomEvent).detail);
    globalThis.addEventListener(navigateEvent, onNavigate);
    stopListening.push(() =>
      globalThis.removeEventListener(navigateEvent, onNavigate)
    );
    const markup = () =>
      templateMarkup(view.render(), { elideListeners: true });
    const until: Mounted["until"] = (act, holds) => {
      const held = Promise.withResolvers<string>();
      moved = () => {
        const now = markup();
        if (holds(now)) held.resolve(now);
      };
      act();
      moved();
      return held.promise;
    };
    return { view, requests, commands, navigations, until };
  }

  /** Tells `view` that `names` changed, as Lit does before an update. */
  function changed(view: XJoinView, names: string[]): void {
    (view as unknown as {
      willUpdate(changed: Map<string, unknown>): void;
    }).willUpdate(new Map(names.map((name) => [name, undefined])));
  }

  /** Mounts a view, and resolves with its markup once it shows `shown`. */
  async function shown(
    preview: SpaceInvitePreviewResponse,
    shown: string,
    joined?: SpaceInviteJoinResponse,
  ): Promise<Mounted & { markup: string }> {
    const mounted = mount(preview, joined);
    const markup = await mounted.until(
      () => changed(mounted.view, ["rt", "link"]),
      (markup) => markup.includes(shown),
    );
    return { ...mounted, markup };
  }

  /** Clicks the `cf-button` whose tag has `id`. */
  function click(view: XJoinView, id: string): unknown {
    const [button] = templateListeners(view.render(), "click", view).filter((
      { tag },
    ) => tag.includes(`id="${id}"`));
    return button.dispatch(new Event("click"));
  }

  const roomPreview: SpaceInvitePreviewResponse = {
    space,
    preview: {
      access: "WRITE",
      spaceName: "Lunch",
      issuerName: "Ada",
      spaceKind: "fabrichat-room",
    },
    member: false,
  };

  it("shows what the invitation says of itself, and redeems nothing", async () => {
    const { markup, requests } = await shown(roomPreview, 'id="join-accept"');

    expect(markup).toContain("Join Lunch?");
    expect(markup).toContain("Ada invited you.");
    expect(markup).toContain("take part in this chat");
    expect(requests).toEqual([["previewSpaceInvite", link]]);
  });

  it("calls a space the invitation names as a Loom a Loom, and one of another kind a space", async () => {
    const loom = await shown({
      space,
      preview: { access: "WRITE", spaceKind: "loom" },
      member: false,
    }, 'id="join-accept"');
    const other = await shown({
      space,
      preview: { access: "WRITE", spaceKind: "notebook" },
      member: false,
    }, 'id="join-accept"');

    expect(loom.markup).toContain("Join this Loom?");
    expect(other.markup).toContain("Join this space?");
  });

  it("says the invitation can't be read when reading its preview fails", async () => {
    const mounted = mount(roomPreview);
    mounted.view.rt = {
      runtime: () => ({
        previewSpaceInvite: () => Promise.reject(new Error("worker gone")),
      }),
    } as unknown as XJoinView["rt"];

    const markup = await mounted.until(
      () => changed(mounted.view, ["rt", "link"]),
      (markup) => markup.includes('id="join-refused"'),
    );

    expect(markup).toContain("This invitation can't be read.");
  });

  it("says joining failed when the runtime fails the join, and joins once for two presses", async () => {
    const mounted = await shown(roomPreview, 'id="join-accept"');
    const joining = Promise.withResolvers<SpaceInviteJoinResponse>();
    let joins = 0;
    mounted.view.rt = {
      runtime: () => ({
        joinSpaceInvite: () => {
          joins++;
          return joining.promise;
        },
      }),
    } as unknown as XJoinView["rt"];

    const first = click(mounted.view, "join-accept") as Promise<void>;
    await click(mounted.view, "join-accept");
    joining.reject(new Error("worker gone"));
    await first;

    expect(joins).toBe(1);
    expect(templateMarkup(mounted.view.render())).toContain(
      "Joining failed.",
    );
  });

  it("offers to close while the preview is still being read, and closes", () => {
    const mounted = mount(roomPreview);
    mounted.view.rt = {
      runtime: () => ({ previewSpaceInvite: () => new Promise(() => {}) }),
    } as unknown as XJoinView["rt"];
    changed(mounted.view, ["rt", "link"]);

    expect(templateMarkup(mounted.view.render(), { elideListeners: true }))
      .toContain("Reading the invitation");
    click(mounted.view, "join-decline");

    expect(mounted.commands).toEqual([{ type: "close-join" }]);
  });

  it("shows its dialog in the top layer once, and puts itself away on Escape", () => {
    const { view, commands } = mount(roomPreview);
    const listeners = new Map<string, (event: Event) => void>();
    let shows = 0;
    const dialog = {
      showModal: () => void shows++,
      setAttribute: () => {},
      addEventListener: (type: string, listener: (event: Event) => void) =>
        listeners.set(type, listener),
    };
    Object.defineProperty(view, "renderRoot", {
      value: { querySelector: () => dialog },
    });
    const updated = () => (view as unknown as { updated(): void }).updated();

    updated();
    updated();
    listeners.get("cancel")!(new Event("cancel"));

    expect(shows).toBe(1);
    expect(commands).toEqual([{ type: "close-join" }]);
  });

  it("calls a space the invitation names no kind of a Loom", async () => {
    const { markup } = await shown({
      space,
      preview: { access: "READ" },
      member: false,
    }, 'id="join-accept"');

    expect(markup).toContain("Join this Loom?");
    expect(markup).toContain("read this Loom");
  });

  it("joins when Join is pressed, then opens the space and puts itself away", async () => {
    const { view, requests, commands, navigations } = await shown(
      roomPreview,
      'id="join-accept"',
    );

    await click(view, "join-accept");

    expect(requests).toEqual([
      ["previewSpaceInvite", link],
      ["joinSpaceInvite", link],
    ]);
    expect(navigations).toEqual([{ spaceDid: space }]);
    expect(commands).toEqual([{ type: "close-join" }]);
  });

  it("opens the space and puts itself away when the join had the chat manager accept the room", async () => {
    const { view, commands, navigations } = await shown(
      roomPreview,
      'id="join-accept"',
      {
        space,
        joined: { decision: "registered", listed: true, accept: "sent" },
      },
    );

    await click(view, "join-accept");

    expect(navigations).toEqual([{ spaceDid: space }]);
    expect(commands).toEqual([{ type: "close-join" }]);
  });

  it("says a joined chat couldn't be added to the user's chats, and stays, offering it to open", async () => {
    const mounted = await shown(roomPreview, 'id="join-accept"', {
      space,
      joined: { decision: "registered", listed: true, accept: "missing" },
    });

    const markup = await mounted.until(
      () => void click(mounted.view, "join-accept"),
      (markup) => markup.includes('id="join-shortfall"'),
    );

    expect(markup).toContain("Joined Lunch");
    expect(markup).toContain(
      "You've joined this chat, but it couldn't be added to your chats.",
    );
    expect(mounted.commands).toEqual([]);
    expect(mounted.navigations).toEqual([]);
    click(mounted.view, "join-open-joined");
    expect(mounted.navigations).toEqual([{ spaceDid: space }]);
    expect(mounted.commands).toEqual([{ type: "close-join" }]);
  });

  it("says a joined space may not have been added to the user's spaces when its registration failed, and stays", async () => {
    const mounted = await shown(
      {
        space,
        preview: { access: "WRITE", spaceKind: "loom" },
        member: false,
      },
      'id="join-accept"',
      {
        space,
        joined: { decision: "registration-failed", detail: "withheld" },
      },
    );

    const markup = await mounted.until(
      () => void click(mounted.view, "join-accept"),
      (markup) => markup.includes('id="join-shortfall"'),
    );

    expect(markup).toContain(
      "You've joined this Loom, but it may not have been added to your spaces.",
    );
    expect(mounted.navigations).toEqual([]);
  });

  it("says a joined space couldn't be added to the user's spaces when its registration conflict wrote nothing, and stays", async () => {
    const mounted = await shown(roomPreview, 'id="join-accept"', {
      space,
      joined: { decision: "conflict", listed: true },
    });

    const markup = await mounted.until(
      () => void click(mounted.view, "join-accept"),
      (markup) => markup.includes('id="join-shortfall"'),
    );

    expect(markup).toContain(
      "You've joined this chat, but it couldn't be added to your spaces.",
    );
    expect(mounted.navigations).toEqual([]);
  });

  it("opens the space when a conflict over the profile registered it all the same", async () => {
    const { view, navigations } = await shown(roomPreview, 'id="join-accept"', {
      space,
      joined: {
        decision: "conflict",
        registration: "existing",
        listed: true,
        accept: "sent",
      },
    });

    await click(view, "join-accept");

    expect(navigations).toEqual([{ spaceDid: space }]);
  });

  it("says why a join was refused, and stays", async () => {
    const mounted = await shown(roomPreview, 'id="join-accept"', {
      refused: "invite-unavailable",
    });

    const markup = await mounted.until(
      () => void click(mounted.view, "join-accept"),
      (markup) => markup.includes('role="alert"'),
    );

    expect(markup).toContain("This invitation can no longer be used.");
    expect(mounted.commands).toEqual([]);
    expect(mounted.navigations).toEqual([]);
  });

  it("says an invitation for someone else is, offering only to close", async () => {
    const { markup, view, commands } = await shown(
      { refused: "not-addressee" },
      'id="join-refused"',
    );

    expect(markup).toContain("This invitation is for someone else.");
    expect(markup).not.toContain('id="join-accept"');
    click(view, "join-decline");
    expect(commands).toEqual([{ type: "close-join" }]);
  });

  it("offers a space the user is in already to open, which joins without redeeming", async () => {
    const { view, markup, requests, navigations } = await shown(
      { ...roomPreview, member: true },
      'id="join-open"',
    );

    expect(markup).toContain("You're in this chat already");
    expect(markup).not.toContain('id="join-accept"');
    await click(view, "join-open");
    expect(requests).toContainEqual(["joinSpaceInvite", link]);
    expect(navigations).toEqual([{ spaceDid: space }]);
  });

  it("puts itself away when declined, joining nothing", async () => {
    const { view, requests, commands } = await shown(
      roomPreview,
      'id="join-decline"',
    );

    click(view, "join-decline");

    expect(commands).toEqual([{ type: "close-join" }]);
    expect(requests).toEqual([["previewSpaceInvite", link]]);
  });

  it("asks nothing of a runtime it doesn't have, and shows nothing", async () => {
    const mounted = mount(roomPreview);
    mounted.view.rt = undefined;

    changed(mounted.view, ["rt", "link"]);
    await Promise.resolve();

    expect(mounted.requests).toEqual([]);
    expect(mounted.view.render()).toBe(nothing);
  });

  it("says why opening a space the user is in already failed, and stays", async () => {
    const mounted = await shown(
      { ...roomPreview, member: true },
      'id="join-open"',
      { refused: "invite-unavailable" },
    );

    const markup = await mounted.until(
      () => void click(mounted.view, "join-open"),
      (markup) => markup.includes('role="alert"'),
    );

    expect(markup).toContain("This invitation can no longer be used.");
    expect(mounted.navigations).toEqual([]);
  });
});

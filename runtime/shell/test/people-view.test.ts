// deno-lint-ignore-file cf-imports/no-inline-module-import -- the view's module
// graph reaches @commonfabric/ui, whose components extend a bare HTMLElement as
// they load, so it can only load once the test has installed one.

import { expect } from "@std/expect";
import type { DID } from "@commonfabric/identity";
import type { SocialSpaceRemoval } from "@commonfabric/piece/ops";
import {
  CellHandle,
  type SocialSpaceDescribeResponse,
  type SocialSpaceInviteResponse,
  type SocialSpaceOfferResponse,
} from "@commonfabric/runtime-client";
import {
  afterEach,
  beforeEach,
  describe,
  it,
} from "@commonfabric/test-support/test";

import type { Command } from "../src/views/BaseView.ts";
import type { XPeopleView } from "../src/views/PeopleView.ts";
import { installBrowserGlobals } from "./browser-globals.ts";
import { templateListeners, templateMarkup } from "./lit-template-markup.ts";

describe("XPeopleView", () => {
  const space = "did:key:z6Mk-shell-people-view-space" as DID;
  const owner = "did:key:z6Mk-shell-people-view-owner" as DID;
  const member = "did:key:z6Mk-shell-people-view-member" as DID;
  const profile = "did:key:z6Mk-shell-people-view-profile" as DID;

  /** Each request the view made of its runtime, by name, with its arguments. */
  type Request = [string, ...unknown[]];

  /** A view under test, and what it has asked of the world around it. */
  interface Mounted {
    view: XPeopleView;

    /** The requests the view made of its runtime. */
    requests: Request[];

    /** The commands the view sent. */
    commands: Command[];

    /** Hands the view the members its subscription to the root delivers. */
    deliver(members: unknown): void;

    /** Tells the view's subscription to the root that the read is refused. */
    refuse(): void;

    /**
     * Calls `act`, and resolves with the markup of the first render `holds`
     * is true of.
     */
    until(act: () => void, holds: (markup: string) => boolean): Promise<string>;
  }

  let restoreGlobals: () => void;
  let PeopleView: typeof XPeopleView;
  let commandEvent: string;

  beforeEach(async () => {
    restoreGlobals = installBrowserGlobals("http://localhost:8000/");
    ({ XPeopleView: PeopleView } = await import(
      "../src/views/PeopleView.ts"
    ));
    ({ SHELL_COMMAND: commandEvent } = await import(
      "../src/views/BaseView.ts"
    ));
  });

  afterEach(() => restoreGlobals());

  /**
   * Builds a view of `space`, read by `principal`, over a runtime that
   * describes the space as `described`, and answers each act with what
   * `answers` gives. The view is never connected, so nothing renders it:
   * Lit's request for an update is where a case learns that its state moved.
   */
  function mount(
    principal: DID,
    described: SocialSpaceDescribeResponse | Error = {
      kind: "fabrichat-room",
    },
    answers: {
      offer?: SocialSpaceOfferResponse | Error;
      removal?: SocialSpaceRemoval;
      invite?: SocialSpaceInviteResponse;
      unreadable?: boolean;
      noRoot?: boolean;
    } = {},
  ): Mounted {
    const requests: Request[] = [];
    let subscriber: ((value: unknown) => void) | undefined;
    let refuser: (() => void) | undefined;
    let moved = () => {};
    class Observed extends PeopleView {
      override requestUpdate(...args: unknown[]): void {
        super.requestUpdate(...args as []);
        moved();
      }
    }
    const view = new Observed();
    const handle = {
      asSchema: () => handle,
      subscribe: (
        callback: (value: unknown) => void,
        options: { onRefused: () => void },
      ) => {
        requests.push(["subscribe"]);
        subscriber = callback;
        refuser = options.onRefused;
        return () => requests.push(["unsubscribe"]);
      },
      sync: () =>
        answers.unreadable
          ? Promise.reject(new Error("the root can't be read"))
          : Promise.resolve(undefined),
    };
    // The kind of space, its root, and the acts are all these cases ask of
    // the runtime.
    view.rt = {
      runtime: () => ({
        describeSocialSpace: (asked: DID) => {
          requests.push(["describeSocialSpace", asked]);
          return described instanceof Error
            ? Promise.reject(described)
            : Promise.resolve(described);
        },
        offerSocialSpace: (...args: unknown[]) => {
          requests.push(["offerSocialSpace", ...args]);
          return answers.offer instanceof Error
            ? Promise.reject(answers.offer)
            : Promise.resolve(
              answers.offer ??
                { granted: true, listed: true, delivered: true },
            );
        },
        removeFromSocialSpace: (...args: unknown[]) => {
          requests.push(["removeFromSocialSpace", ...args]);
          return Promise.resolve(answers.removal ?? { removed: true });
        },
        inviteToSocialSpace: (...args: unknown[]) => {
          requests.push(["inviteToSocialSpace", ...args]);
          return Promise.resolve(
            answers.invite ?? { link: "http://localhost:8000/join?x#code=y" },
          );
        },
      }),
      getSpaceRootPattern: (asked: DID) => {
        requests.push(["getSpaceRootPattern", asked]);
        return Promise.resolve(
          answers.noRoot ? undefined : { cell: () => handle },
        );
      },
    } as unknown as XPeopleView["rt"];
    view.space = space;
    view.principal = principal;
    const commands: Command[] = [];
    view.addEventListener(commandEvent, (event) => {
      commands.push((event as CustomEvent<Command>).detail);
    });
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
    return {
      view,
      requests,
      commands,
      until,
      deliver: (members) => subscriber!({ members }),
      refuse: () => refuser!(),
    };
  }

  /** Tells `view` that `names` changed, as Lit does before an update. */
  function changed(view: XPeopleView, names: string[]): void {
    (view as unknown as {
      willUpdate(changed: Map<string, unknown>): void;
    }).willUpdate(new Map(names.map((name) => [name, undefined])));
  }

  /**
   * Mounts a view read by `principal`, and resolves once it lists the room's
   * owner as an `OWNER` and `member` as a member with `WRITE`.
   */
  async function listed(principal: DID): Promise<Mounted> {
    const mounted = mount(principal);
    await mounted.until(
      () => changed(mounted.view, ["rt", "space"]),
      () => mounted.requests.some(([name]) => name === "subscribe"),
    );
    await mounted.until(
      () =>
        mounted.deliver([
          { principal: owner, level: "OWNER", profiles: [] },
          { principal: member, level: "WRITE", profiles: [] },
        ]),
      (markup) => markup.includes(`data-principal="${member}"`),
    );
    return mounted;
  }

  /** Fires the listener `name` binds on the element whose tag has `mark`. */
  function fire(
    view: XPeopleView,
    name: string,
    mark: string,
    event: Event = new Event(name),
  ): void {
    const [listener] = templateListeners(view.render(), name, view).filter((
      { tag },
    ) => tag.includes(mark));
    listener.dispatch(event);
  }

  /** An `input` or `change` event from the field `name`, holding `value`. */
  function fieldEvent(type: string, name: string, value: string): Event {
    const event = new Event(type);
    Object.defineProperty(event, "target", { value: { name, value } });
    return event;
  }

  describe("the member list", () => {
    it("lists each member the space's root derives, marking the reader", async () => {
      const { view } = await listed(member);

      const markup = templateMarkup(view.render(), { elideListeners: true });

      expect(markup).toContain(`data-principal="${owner}"`);
      expect(markup).toContain(`data-principal="${member}"`);
      expect(markup).toContain("(you)");
    });

    it("says only a chat room or a Loom has people, following no root, for a space that is no social space", async () => {
      const mounted = mount(owner, { refusal: "space-not-social" });

      const markup = await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        (markup) => markup.includes('id="people-not-social"'),
      );

      expect(markup).toContain("Only a chat room or a Loom");
      expect(mounted.requests).toEqual([["describeSocialSpace", space]]);
    });

    it("names each member by their first profile's name, beside their principal", async () => {
      const mounted = await listed(owner);
      const profile = Object.assign(Object.create(CellHandle.prototype), {
        space: () => "did:key:z6Mk-shell-people-view-grace",
        id: () => "of:grace",
        asSchema: () => ({ sync: () => Promise.resolve({ name: "Grace" }) }),
      });

      const markup = await mounted.until(
        () =>
          mounted.deliver([
            { principal: owner, level: "OWNER", profiles: [] },
            { principal: member, level: "WRITE", profiles: [profile] },
          ]),
        (markup) => markup.includes("Grace"),
      );

      expect(markup).toContain("Member · did:key:z6Mk-");
    });

    it("leaves out a member whose principal is no DID, and names no one by a profile that shows no name or can't be read", async () => {
      const mounted = await listed(owner);
      const profile = (id: string, sync: () => Promise<unknown>) =>
        Object.assign(Object.create(CellHandle.prototype), {
          space: () => "did:key:z6Mk-shell-people-view-grace",
          id: () => id,
          asSchema: () => ({ sync }),
        });
      const unnamed = profile(
        "of:unnamed",
        () => Promise.resolve({ name: "" }),
      );
      const unreadable = profile(
        "of:unreadable",
        () => Promise.reject(new Error("refused")),
      );

      const markup = await mounted.until(
        () =>
          mounted.deliver([
            { principal: "not a DID", level: "WRITE", profiles: [] },
            { principal: owner, level: "OWNER", profiles: [unnamed] },
            { principal: member, level: "WRITE", profiles: [unreadable] },
          ]),
        (markup) => markup.includes(`data-principal="${member}"`),
      );
      await Promise.resolve();

      expect(markup).not.toContain("not a DID");
      expect(markup).not.toContain(" · did:key:");
    });

    it("lists no one while the root holds no member list, and no one once the read is refused", async () => {
      const mounted = await listed(member);

      const unlisted = await mounted.until(
        () => mounted.deliver(undefined),
        (markup) => markup.includes("Reading who belongs"),
      );
      const refused = await mounted.until(
        () => mounted.refuse(),
        (markup) => markup.includes('aria-label="Members of this space"'),
      );

      expect(unlisted).not.toContain("data-principal");
      expect(refused).not.toContain("data-principal");
    });

    it("follows no members of a social space that has no root yet", async () => {
      const mounted = mount(owner, { kind: "loom" }, { noRoot: true });

      const markup = await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        () => mounted.requests.some(([name]) => name === "getSpaceRootPattern"),
      );
      await Promise.resolve();

      expect(mounted.requests.some(([name]) => name === "subscribe")).toBe(
        false,
      );
      expect(markup).not.toContain("data-principal");
    });

    it("says the space's people can't be read when describing it fails", async () => {
      const mounted = mount(owner, new Error("no worker"));

      const markup = await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        (markup) => markup.includes('role="alert"'),
      );

      expect(markup).toContain("This space's people can't be read.");
    });

    it("stops following the space's members once taken out of the page", async () => {
      const { view, requests } = await listed(member);

      view.disconnectedCallback();

      expect(requests.at(-1)).toEqual(["unsubscribe"]);
    });

    it("asks nothing of a runtime it doesn't have", async () => {
      const mounted = mount(owner);
      mounted.view.rt = undefined;

      changed(mounted.view, ["rt", "space"]);
      await Promise.resolve();

      expect(mounted.requests).toEqual([]);
    });
  });

  describe("an owner's controls", () => {
    it("shows an owner the controls to add a person, make a link, and remove anyone but themself", async () => {
      const { view } = await listed(owner);

      const markup = templateMarkup(view.render(), { elideListeners: true });

      expect(markup).toContain('id="people-add"');
      expect(markup).toContain('id="people-link"');
      expect(markup.split('class="remove"')).toHaveLength(2);
      const memberRow = markup.slice(
        markup.indexOf(`data-principal="${member}"`),
      );
      expect(memberRow).toContain('class="remove"');
    });

    it("shows a member who is no owner no control to add a person, make a link, or remove anyone", async () => {
      const { view } = await listed(member);

      const markup = templateMarkup(view.render(), { elideListeners: true });

      expect(markup).not.toContain('id="people-add"');
      expect(markup).not.toContain('id="people-link"');
      expect(markup).not.toContain('class="remove"');
    });

    it("offers the space to the profile its field holds, at the access its select holds, and says it was added", async () => {
      const mounted = await listed(owner);
      const { view } = mounted;
      fire(
        view,
        "input",
        'name="add-profile"',
        fieldEvent("input", "add-profile", profile),
      );
      fire(
        view,
        "change",
        'name="add-access"',
        fieldEvent("change", "add-access", "OWNER"),
      );

      const markup = await mounted.until(
        () => fire(view, "click", 'id="people-add-button"'),
        (markup) => markup.includes("Added. The offer is in their inbox."),
      );

      expect(mounted.requests).toContainEqual([
        "offerSocialSpace",
        space,
        profile,
        "OWNER",
      ]);
      expect(markup).toContain('id="people-outcome"');
    });

    it("says why an offer failed, with what the runtime said of it", async () => {
      const mounted = mount(owner, { kind: "fabrichat-room" }, {
        offer: {
          granted: true,
          listed: false,
          delivered: false,
          error: "roster",
          detail: "the root refused it",
        },
      });
      await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        () => mounted.requests.some(([name]) => name === "subscribe"),
      );
      await mounted.until(
        () =>
          mounted.deliver([{ principal: owner, level: "OWNER", profiles: [] }]),
        (markup) => markup.includes('id="people-add"'),
      );
      const { view } = mounted;
      fire(
        view,
        "input",
        'name="add-profile"',
        fieldEvent("input", "add-profile", profile),
      );

      const markup = await mounted.until(
        () => fire(view, "click", 'id="people-add-button"'),
        (markup) => markup.includes('id="people-outcome"'),
      );

      expect(markup).toContain(
        "They were granted access, but couldn't be listed here. the root refused it",
      );
    });

    it("offers nothing for a profile field that holds no DID", async () => {
      const { view, requests, until } = await listed(owner);
      fire(
        view,
        "input",
        'name="add-profile"',
        fieldEvent("input", "add-profile", "Grace"),
      );

      await until(
        () => fire(view, "click", 'id="people-add-button"'),
        (markup) => markup.includes("Name a profile by its space DID."),
      );

      expect(requests.some(([name]) => name === "offerSocialSpace")).toBe(
        false,
      );
    });

    it("says a member it was asked to remove was not on the access list", async () => {
      const mounted = mount(owner, { kind: "fabrichat-room" }, {
        removal: { removed: false },
        unreadable: true,
      });
      await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        () => mounted.requests.some(([name]) => name === "subscribe"),
      );
      await mounted.until(
        () =>
          mounted.deliver([
            { principal: owner, level: "OWNER", profiles: [] },
            { principal: member, level: "WRITE", profiles: [] },
          ]),
        (markup) => markup.includes('class="remove"'),
      );

      const markup = await mounted.until(
        () => fire(mounted.view, "click", 'class="remove"'),
        (markup) => markup.includes('id="people-outcome"'),
      );

      expect(markup).toContain("They weren't on the access list.");
    });

    it("says an offer that granted nothing, and named no step that failed, could not grant access", async () => {
      const mounted = mount(owner, { kind: "fabrichat-room" }, {
        offer: { granted: false, listed: false, delivered: false },
      });
      await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        () => mounted.requests.some(([name]) => name === "subscribe"),
      );
      await mounted.until(
        () =>
          mounted.deliver([{ principal: owner, level: "OWNER", profiles: [] }]),
        (markup) => markup.includes('id="people-add"'),
      );
      fire(
        mounted.view,
        "input",
        'name="add-profile"',
        fieldEvent("input", "add-profile", profile),
      );

      const markup = await mounted.until(
        () => fire(mounted.view, "click", 'id="people-add-button"'),
        (markup) => markup.includes('id="people-outcome"'),
      );

      expect(markup).toContain("Their access couldn't be granted.");
    });

    it("acts on nothing once it has no runtime", async () => {
      const mounted = await listed(owner);
      mounted.view.rt = undefined;

      fire(mounted.view, "click", 'id="people-add-button"');
      fire(mounted.view, "click", 'class="remove"');
      fire(mounted.view, "click", 'id="people-link-button"');

      expect(
        mounted.requests.filter(([name]) =>
          name !== "describeSocialSpace" && name !== "getSpaceRootPattern" &&
          name !== "subscribe"
        ),
      ).toEqual([]);
    });

    it("says why a removal was refused", async () => {
      const mounted = mount(owner, { kind: "fabrichat-room" }, {
        removal: { refused: "no-concrete-owner" },
      });
      await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        () => mounted.requests.some(([name]) => name === "subscribe"),
      );
      await mounted.until(
        () =>
          mounted.deliver([
            { principal: owner, level: "OWNER", profiles: [] },
            { principal: member, level: "OWNER", profiles: [] },
          ]),
        (markup) => markup.includes('class="remove"'),
      );

      const markup = await mounted.until(
        () => fire(mounted.view, "click", 'class="remove"'),
        (markup) => markup.includes('id="people-outcome"'),
      );

      expect(markup).toContain("The space needs another owner first.");
    });

    it("says something went wrong when the runtime fails an act", async () => {
      const mounted = mount(owner, { kind: "fabrichat-room" }, {
        offer: new Error("the worker went away"),
      });
      await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        () => mounted.requests.some(([name]) => name === "subscribe"),
      );
      await mounted.until(
        () =>
          mounted.deliver([{ principal: owner, level: "OWNER", profiles: [] }]),
        (markup) => markup.includes('id="people-add"'),
      );
      fire(
        mounted.view,
        "input",
        'name="add-profile"',
        fieldEvent("input", "add-profile", profile),
      );

      const markup = await mounted.until(
        () => fire(mounted.view, "click", 'id="people-add-button"'),
        (markup) => markup.includes('id="people-outcome"'),
      );

      expect(markup).toContain("Something went wrong.");
    });

    it("removes the member whose Remove it was given", async () => {
      const mounted = await listed(owner);

      await mounted.until(
        () => fire(mounted.view, "click", 'class="remove"'),
        (markup) => markup.includes("Removed."),
      );

      expect(mounted.requests).toContainEqual([
        "removeFromSocialSpace",
        space,
        member,
      ]);
    });

    it("makes a link on the page's origin, for the profile its field holds, and shows it", async () => {
      const mounted = await listed(owner);
      const { view } = mounted;
      fire(
        view,
        "input",
        'name="link-profile"',
        fieldEvent("input", "link-profile", profile),
      );

      const markup = await mounted.until(
        () => fire(view, "click", 'id="people-link-button"'),
        (markup) => markup.includes('id="people-outcome"'),
      );

      expect(mounted.requests).toContainEqual([
        "inviteToSocialSpace",
        space,
        "WRITE",
        "http://localhost:8000",
        { profile },
      ]);
      expect(markup).toContain("http://localhost:8000/join?x#code=y");
      expect(markup).toContain(
        "Only that profile's owner can join with this link.",
      );
    });

    it("makes an open link when no profile is named, and says why one was refused", async () => {
      const mounted = mount(owner, { kind: "fabrichat-room" }, {
        invite: { refused: "space-not-social" },
      });
      await mounted.until(
        () => changed(mounted.view, ["rt", "space"]),
        () => mounted.requests.some(([name]) => name === "subscribe"),
      );
      await mounted.until(
        () =>
          mounted.deliver([{ principal: owner, level: "OWNER", profiles: [] }]),
        (markup) => markup.includes('id="people-link"'),
      );
      fire(
        mounted.view,
        "change",
        'name="link-access"',
        fieldEvent("change", "link-access", "READ"),
      );

      const markup = await mounted.until(
        () => fire(mounted.view, "click", 'id="people-link-button"'),
        (markup) => markup.includes('id="people-outcome"'),
      );

      expect(mounted.requests).toContainEqual([
        "inviteToSocialSpace",
        space,
        "READ",
        "http://localhost:8000",
        {},
      ]);
      expect(markup).toContain("No link was made (space-not-social).");
      expect(markup).not.toContain('id="people-link-value"');
    });

    it("makes no link for a profile field that holds no DID", async () => {
      const { view, requests, until } = await listed(owner);
      fire(
        view,
        "input",
        'name="link-profile"',
        fieldEvent("input", "link-profile", "Grace"),
      );

      await until(
        () => fire(view, "click", 'id="people-link-button"'),
        (markup) => markup.includes("Name a profile by its space DID."),
      );

      expect(requests.some(([name]) => name === "inviteToSocialSpace")).toBe(
        false,
      );
    });

    it("sends the command that hides the panel from its close button", async () => {
      const { view, commands } = await listed(owner);

      fire(view, "click", 'aria-label="Close people"');

      expect(commands).toEqual([
        { type: "set-config", key: "showPeopleView", value: false },
      ]);
    });
  });
});

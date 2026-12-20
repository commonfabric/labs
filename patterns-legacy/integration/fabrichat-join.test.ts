/**
 * FabriChat's way in, driven through the page alone by two people, each in a
 * browser of their own, on a home that holds the real FabriChat manager. Each
 * person opens the manager as a page of its own, at its path in home's result.
 * The second person creates a profile and reads their chat address off their
 * manager. The first creates a profile, starts a direct chat with that address,
 * sees the room listed in their manager, and follows the link their notice
 * shows to the room's page. The second opens that page and sends a message,
 * which the first sees on the room's page. Sending it joins the second to the
 * room, so each sees the other among its participants, and the second's manager
 * then lists the room too. Last, the first opens their manager again, creates a
 * group from the group controls of that new page, and starts another chat,
 * whose row's link opens the new room. Then someone who creates a group adds a
 * person to it from the people panel of its page, by that person's profile,
 * and the person's own manager lists it once they open it. And someone a
 * group's space admits by address alone, who is offered nothing, finds it in
 * their chats once they have only opened its page, which joins them to it.
 */

import type { JSONSchema } from "@commonfabric/api";
import type { DID } from "@commonfabric/identity";
import { Identity } from "@commonfabric/identity";
import { env, type Page, waitForCondition } from "@commonfabric/integration";
import { ShellIntegration } from "@commonfabric/integration/shell-utils";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import { ACLManager } from "@commonfabric/runner";
import { beforeAll, describe, it } from "@commonfabric/test-support/test";
import { expect } from "@std/expect";
import {
  clickCfButton,
  clickTrustedAction,
  collectBrowserLoadSummary,
  fillCfInput,
  waitForRuntimeIdle,
  waitForSettledText,
  waitForText,
} from "./cfc-browser-helpers.ts";
import { directRoomLabel } from "./fabrichat-room-fixture.ts";
import { clickButtonWithExactText } from "./note-button-helpers.ts";
import { fill, openPanel, outcomeOf } from "./people-panel-helpers.ts";
import { initializePiecesController } from "./pieces-controller.ts";
import { clickCellLink } from "./topics-navigation-helpers.ts";

const { API_URL, FRONTEND_URL } = env;

// Trusted action names: the runtime's profile create form, and FabriChat's
// chat start and message write (`system/fabrichat/schemas.tsx`).
const PROFILE_CREATE_ACTION = "CreateProfile";
const START_ACTION = "ChatStart";
const SEND_ACTION = "ChatSend";

// What a direct room calls itself, which is also what a link to it shows.
const DIRECT_ROOM_NAME = "Direct chat";

// What a room with no messages shows in place of them.
const EMPTY_ROOM_TEXT = "No messages yet";

/** The part of Home's result a profile's space is read from. */
const PROFILES_SCHEMA = {
  type: "object",
  properties: {
    profiles: { type: "array", items: { type: "object" } },
  },
} as const satisfies JSONSchema;

describe("fabrichat-join", () => {
  const firstShell = new ShellIntegration();
  firstShell.bindLifecycle();
  const secondShell = new ShellIntegration();
  secondShell.bindLifecycle();

  let firstIdentity: Identity;
  let secondIdentity: Identity;

  // Someone the first person chats with second, who never opens a page.
  let thirdIdentity: Identity;

  // Two people who share a group room and nothing else, so that a direct chat
  // between them is new.
  let groupOwnerIdentity: Identity;
  let groupMemberIdentity: Identity;

  // A group's creator, and someone they add to it from its people panel.
  let pickerIdentity: Identity;
  let pickedIdentity: Identity;

  // A group's owner, and someone its space admits by address, who only opens
  // it.
  let visitedOwnerIdentity: Identity;
  let visitorIdentity: Identity;

  beforeAll(async () => {
    firstIdentity = await Identity.generate({ implementation: "noble" });
    secondIdentity = await Identity.generate({ implementation: "noble" });
    thirdIdentity = await Identity.generate({ implementation: "noble" });
    groupOwnerIdentity = await Identity.generate({ implementation: "noble" });
    groupMemberIdentity = await Identity.generate({ implementation: "noble" });
    pickerIdentity = await Identity.generate({ implementation: "noble" });
    pickedIdentity = await Identity.generate({ implementation: "noble" });
    visitedOwnerIdentity = await Identity.generate({ implementation: "noble" });
    visitorIdentity = await Identity.generate({ implementation: "noble" });
  });

  it("lets two people start a direct chat from home, join it from its link, and exchange a message", async () => {
    const first = firstShell.page();
    const second = secondShell.page();

    // The second person's address, as their own manager shows it. It is
    // the principal their profile attests, which is their identity's DID.
    await gotoHome(secondShell, secondIdentity);
    await createProfileAtHome(second, "Grace Hopper");
    await openChatManager(secondShell, secondIdentity);
    const address = await readChatAddress(second);
    expect(address).toBe(secondIdentity.did());

    // The first person starts a direct chat with that address, and their
    // manager lists it.
    await gotoHome(firstShell, firstIdentity);
    await createProfileAtHome(first, "Ada Lovelace");
    await openChatManager(firstShell, firstIdentity);
    await fillCfInput(first, "#fabrichat-start-direct", address);
    await clickTrustedAction(first, START_ACTION);
    await waitForSettledText(
      first,
      "#fabrichat-rooms",
      directRoomLabel(address),
    );

    // The notice for the second person links to the room, and following it
    // opens the room's page.
    const roomId = await clickCellLink(first, DIRECT_ROOM_NAME);
    const roomView = await waitForPieceSelected(first, roomId);
    expect(roomView.spaceDid).not.toBe(firstIdentity.did());
    await waitForSettledText(first, "#fabrichat-messages", EMPTY_ROOM_TEXT);

    // The second person opens the room's page, which their manager does not
    // list yet, and sends, and the first sees the message on the room's page.
    await secondShell.goto({
      frontendUrl: FRONTEND_URL,
      view: roomView,
      identity: secondIdentity,
    });
    await waitForSettledText(second, "#fabrichat-messages", EMPTY_ROOM_TEXT);
    const body = "Hello from Grace";
    await fillCfInput(second, "#fabrichat-message", body);
    await clickTrustedAction(second, SEND_ACTION);
    await waitForText(second, "#fabrichat-messages", body);
    await waitForSettledText(first, "#fabrichat-messages", body);

    // Each person is among the room's participants: the first joined it by
    // creating it, and the second by writing in it. A page shows its own
    // viewer's badge whatever the room lists, so each checks for the other.
    await waitForSettledText(second, "cf-profile-badge", "Ada Lovelace");
    await waitForSettledText(first, "cf-profile-badge", "Grace Hopper");

    // Both people are now looking at the room. What each runtime does while
    // nothing more happens says whether their views of it fight.
    await reportChurn(first, second, "both viewing the room");

    // The second person's manager lists the room they joined, under the first
    // person's address.
    await openChatManager(secondShell, secondIdentity);
    await waitForSettledText(
      second,
      "#fabrichat-rooms",
      directRoomLabel(firstIdentity.did()),
    );

    // The first person starts a second chat, whose row's link opens the new
    // room. The manager renders no room, so its start control is the only one
    // on the page, where a room would offer a chat with each of its
    // participants as well.
    await openChatManager(firstShell, firstIdentity);
    await waitForSettledText(
      first,
      "#fabrichat-rooms",
      directRoomLabel(address),
    );

    // A reloaded page is a new session, whose group draft starts out empty,
    // and a group composed there is created with the title typed into it.
    const groupTitle = "Reload team";
    await fillCfInput(first, "#fabrichat-group-title", groupTitle);
    await clickButtonWithExactText(first, "Create group");
    await waitForSettledText(first, "#fabrichat-rooms", groupTitle);

    const thirdAddress = thirdIdentity.did();
    await fillCfInput(first, "#fabrichat-start-direct", thirdAddress);
    await clickTrustedAction(first, START_ACTION);
    await waitForSettledText(
      first,
      "#fabrichat-rooms",
      directRoomLabel(thirdAddress),
    );
    const newRoomId = await clickCellLink(
      first,
      directRoomLabel(thirdAddress),
    );
    const newRoomView = await waitForPieceSelected(first, newRoomId);
    expect(newRoomView.spaceDid).not.toBe(roomView.spaceDid);
    expect(newRoomView.spaceDid).not.toBe(firstIdentity.did());
  });

  it("starts a direct chat from a participant's chip in a group room", async () => {
    const owner = firstShell.page();
    const member = secondShell.page();

    await gotoHome(secondShell, groupMemberIdentity);
    await createProfileAtHome(member, "Grace Hopper");
    await openChatManager(secondShell, groupMemberIdentity);
    const memberAddress = await readChatAddress(member);

    // The owner creates a group, opens its page, and grants the member its
    // space.
    const groupTitle = "Chip team";
    await gotoHome(firstShell, groupOwnerIdentity);
    await createProfileAtHome(owner, "Ada Lovelace");
    await openChatManager(firstShell, groupOwnerIdentity);
    await fillCfInput(owner, "#fabrichat-group-title", groupTitle);
    await clickButtonWithExactText(owner, "Create group");
    await waitForSettledText(owner, "#fabrichat-rooms", groupTitle);
    const roomId = await clickCellLink(owner, groupTitle);
    const roomView = await waitForPieceSelected(owner, roomId);
    await grantOwner(groupOwnerIdentity, roomView.spaceDid, memberAddress);

    // The member opens the group's page, and sees the owner among its
    // participants.
    await secondShell.goto({
      frontendUrl: FRONTEND_URL,
      view: roomView,
      identity: groupMemberIdentity,
    });
    await waitForSettledText(member, "#fabrichat-messages", EMPTY_ROOM_TEXT);
    await waitForSettledText(member, "cf-profile-badge", "Ada Lovelace");

    // The owner's chip is the page's one chat start: the member's own chip
    // offers none. Its click names the owner by their profile, and the
    // member's manager lists the direct room it starts under the owner's
    // address, which it reads off that profile.
    await clickTrustedAction(member, START_ACTION);
    await openChatManager(secondShell, groupMemberIdentity);
    await waitForSettledText(
      member,
      "#fabrichat-rooms",
      directRoomLabel(groupOwnerIdentity.did()),
    );
  });

  it("offers a group to someone its creator adds from the people panel of its page", async () => {
    const picker = firstShell.page();
    const picked = secondShell.page();

    await gotoHome(secondShell, pickedIdentity);
    await createProfileAtHome(picked, "Grace Hopper");
    const pickedProfile = await profileSpaceOf(pickedIdentity);

    // The creator creates a group, which admits them alone, and opens its
    // page.
    const title = "Added team";
    await gotoHome(firstShell, pickerIdentity);
    await createProfileAtHome(picker, "Ada Lovelace");
    await openChatManager(firstShell, pickerIdentity);
    await fillCfInput(picker, "#fabrichat-group-title", title);
    await clickButtonWithExactText(picker, "Create group");
    await waitForSettledText(picker, "#fabrichat-rooms", title);
    const roomId = await clickCellLink(picker, title);
    await waitForPieceSelected(picker, roomId);
    await waitForSettledText(picker, "#fabrichat-messages", EMPTY_ROOM_TEXT);

    // From the group's people panel, the creator adds the person by their
    // profile, which grants them its space and offers it to them through the
    // private inbox their profile points at.
    await openPanel(picker, pickerIdentity.did());
    await fill(picker, 'input[name="add-profile"]', pickedProfile);
    await clickCfButton(picker, "#people-add-button");
    expect(await outcomeOf(picker)).toBe("Added. The offer is in their inbox.");

    // The person opens their manager, and finds the room offered to them in
    // their chats.
    await openChatManager(secondShell, pickedIdentity);
    await waitForSettledText(picked, "#fabrichat-rooms", title);
  });

  it("lists a group in the chats of someone who only opens its page", async () => {
    const owner = firstShell.page();
    const visitor = secondShell.page();

    await gotoHome(secondShell, visitorIdentity);
    await createProfileAtHome(visitor, "Grace Hopper");
    await openChatManager(secondShell, visitorIdentity);
    const visitorAddress = await readChatAddress(visitor);

    // The owner creates a group, opens its page, and grants the visitor its
    // space by address alone, so their manager is offered nothing.
    const title = "Visited team";
    await gotoHome(firstShell, visitedOwnerIdentity);
    await createProfileAtHome(owner, "Ada Lovelace");
    await openChatManager(firstShell, visitedOwnerIdentity);
    await fillCfInput(owner, "#fabrichat-group-title", title);
    await clickButtonWithExactText(owner, "Create group");
    await waitForSettledText(owner, "#fabrichat-rooms", title);
    const roomId = await clickCellLink(owner, title);
    const roomView = await waitForPieceSelected(owner, roomId);
    await grantOwner(visitedOwnerIdentity, roomView.spaceDid, visitorAddress);

    // The visitor opens the group's page and writes nothing there. Visiting it
    // joins them to it, so their manager then lists it.
    await secondShell.goto({
      frontendUrl: FRONTEND_URL,
      view: roomView,
      identity: visitorIdentity,
    });
    await waitForSettledText(visitor, "#fabrichat-messages", EMPTY_ROOM_TEXT);
    await openChatManager(secondShell, visitorIdentity);
    await waitForSettledText(visitor, "#fabrichat-rooms", title);
  });
});

/** Opens `identity`'s home on `shell`. */
async function gotoHome(
  shell: ShellIntegration,
  identity: Identity,
): Promise<void> {
  await shell.goto({
    frontendUrl: FRONTEND_URL,
    view: { builtin: "home" },
    identity,
  });
}

/**
 * Opens `identity`'s chat manager on `shell`, as a page of its own at its path
 * in home's result. Home must already exist.
 */
async function openChatManager(
  shell: ShellIntegration,
  identity: Identity,
): Promise<void> {
  const controller = await initializePiecesController({
    space: identity.did(),
    apiUrl: new URL(API_URL),
    identity,
  });
  let pieceId: string;
  try {
    const home = await controller.getDefaultPattern(false);
    if (home === undefined) {
      throw new Error("The home space has no default pattern.");
    }
    pieceId = home.getAsNormalizedFullLink().id;
  } finally {
    await controller.dispose();
  }
  await shell.goto({
    frontendUrl: FRONTEND_URL,
    view: { spaceDid: identity.did(), pieceId, piecePath: ["chatManager"] },
    identity,
  });
}

/**
 * Has `owner` grant `principal` OWNER of `space`, as offering them the space
 * does, through a runtime of the owner's own.
 */
async function grantOwner(
  owner: Identity,
  space: DID,
  principal: string,
): Promise<void> {
  const controller = await initializePiecesController({
    space,
    apiUrl: new URL(API_URL),
    identity: owner,
  });
  try {
    await new ACLManager(controller.runtime, space).set(
      principal as DID,
      "OWNER",
    );
    await controller.runtime.storageManager.synced();
  } finally {
    await controller.dispose();
  }
}

/** The space of the first profile `identity`'s Home holds. */
async function profileSpaceOf(identity: Identity): Promise<string> {
  const controller = await initializePiecesController({
    space: identity.did(),
    apiUrl: new URL(API_URL),
    identity,
  });
  try {
    const home = await controller.getDefaultPattern(false);
    if (home === undefined) {
      throw new Error("The home space has no default pattern.");
    }
    const profiles = home.asSchema(PROFILES_SCHEMA).key("profiles");
    await waitForCellValue<unknown[]>(
      controller.runtime,
      profiles,
      (value) => (value?.length ?? 0) > 0,
      { stuckLabel: "the Home's first profile" },
    );
    return profiles.resolveAsCell().key(0).resolveAsCell().space;
  } finally {
    await controller.dispose();
  }
}

/** Creates the viewer's profile from their home's Profile tab. */
async function createProfileAtHome(page: Page, name: string): Promise<void> {
  await clickCfButton(page, 'cf-tab[value="profile"]');
  await fillCfInput(page, "#wish-profile-picker-name-input", name);
  await clickTrustedAction(page, PROFILE_CREATE_ACTION);
  await waitForRuntimeIdle(page);
  await waitForText(page, "#home-profile-summary", name);
}

/** Waits for the manager to show the viewer's chat address, and reads it. */
async function readChatAddress(page: Page): Promise<string> {
  const address = await waitForCondition(page, (probe) => {
    for (const element of probe.collect("#fabrichat-my-address")) {
      const found = probe.deepText(element).match(
        /did:key:z[1-9A-HJ-NP-Za-km-z]+/,
      );
      if (found) return found[0];
    }
    return false;
  });
  if (typeof address !== "string") {
    throw new Error("The chat address wait resolved with no address.");
  }
  return address;
}

/**
 * Waits for the shell to select the piece `pieceId` names, in whatever space,
 * and returns the view it selected. A piece is addressed both bare (`fid1:…`)
 * and in storage form (`of:fid1:…`); either spelling matches.
 */
async function waitForPieceSelected(
  page: Page,
  pieceId: string,
): Promise<{ spaceDid: DID; pieceId: string }> {
  const view = await waitForCondition(
    page,
    (_probe, expectedPieceId: string) => {
      const fid = (id: string | undefined) => id?.replace(/^of:/, "");
      const view = (globalThis.app?.serialize() as
        | { view?: { spaceDid?: string; pieceId?: string } }
        | undefined)?.view;
      return view?.spaceDid !== undefined &&
          view.pieceId !== undefined &&
          fid(view.pieceId) === fid(expectedPieceId)
        ? { spaceDid: view.spaceDid, pieceId: view.pieceId }
        : false;
    },
    { args: [pieceId] },
  );
  if (view === undefined) {
    throw new Error("The piece view wait resolved with no view.");
  }
  return { spaceDid: view.spaceDid as DID, pieceId: view.pieceId };
}

/**
 * Logs how much each page's runtime ran and conflicted across a settle of
 * both pages with no stimulus between, so that two runtimes overwriting each
 * other's view of a shared room shows as counts that keep climbing.
 */
async function reportChurn(
  first: Page,
  second: Page,
  label: string,
): Promise<void> {
  const churnOf = async (page: Page, name: string) =>
    (await collectBrowserLoadSummary(page, name)).churn;
  const before = [
    await churnOf(first, "first"),
    await churnOf(second, "second"),
  ];
  await waitForRuntimeIdle(first);
  await waitForRuntimeIdle(second);
  const after = [
    await churnOf(first, "first"),
    await churnOf(second, "second"),
  ];
  ["first", "second"].forEach((name, index) => {
    const was = before[index];
    const now = after[index];
    console.log(
      `[fabrichat-join] ${label}, ${name} page: ` +
        `actionRuns ${was.actionRuns} -> ${now.actionRuns}, ` +
        `commitConflicts ${was.commitConflicts} -> ${now.commitConflicts}, ` +
        `commitReverts ${was.commitReverts} -> ${now.commitReverts}, ` +
        `scheduleRunErrors ${was.scheduleRunErrors} -> ` +
        `${now.scheduleRunErrors}`,
    );
  });
}

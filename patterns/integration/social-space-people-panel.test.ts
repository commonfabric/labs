/**
 * The shell's people panel for a social space, and joining one from an
 * invitation link in the shell, against a real server and in real browsers.
 * The owner of a room's space adds Grace by her profile from the panel, which
 * grants her, lists her and delivers the offer to her private inbox, and
 * removes her. In a room of its own, the owner makes a link for Grace's
 * profile with the invitation client, as an issuer outside the shell does, and
 * Grace opens it in her shell: opening it redeems nothing, and
 * pressing Join redeems it, lists her profile on the room's roster, registers
 * the room in her Home and opens it; opened again, it offers the room she is
 * in to open. A member who is no owner sees the space's people and none of
 * the owner's controls. The space declares `fabrichat-room`, and its root, at
 * the address the space's genesis reserves, is a stand-in deriving its
 * members as a room's root does. Grace makes her profile from Home's Profile
 * tab, as a person does, so it is the real one, pointing at the private inbox
 * Home gives her.
 */

import { expect } from "@std/expect";
import { join } from "@std/path";

import type { JSONSchema } from "@commonfabric/api";
import { type DID, Identity } from "@commonfabric/identity";
import { env, type Page, waitForCondition } from "@commonfabric/integration";
import { login, ShellIntegration } from "@commonfabric/integration/shell-utils";
import { waitForCellValue } from "@commonfabric/integration/wait-for-cell-value";
import { inboxPieceLinkSchema } from "@commonfabric/piece/ops";
import { ACLManager, type Cell, inSpaceRootCause } from "@commonfabric/runner";
import { resolveLocalProgram } from "@commonfabric/runner/local-program.deno";
import {
  buildInviteLink,
  normalizeInviteHost,
  SpaceInviteClient,
} from "@commonfabric/runner/space-invites";
import { isObjectNotArray } from "@commonfabric/js-values/types";
import { describe, it } from "@commonfabric/test-support/test";

import {
  clickCfButton,
  clickTrustedAction,
  fillCfInput,
  waitForRuntimeIdle,
  waitForText,
} from "./cfc-browser-helpers.ts";
import {
  initializePiecesController,
  type PiecesController,
} from "./pieces-controller.ts";

const { API_URL, FRONTEND_URL } = env;

const ROOT = join(import.meta.dirname!, "..");

/** The stand-in for a social space's root. */
const ROOM_PATH = join(
  import.meta.dirname!,
  "fixtures",
  "social-space-people",
  "room.tsx",
);

/** Trusted action name of the runtime's profile create form. */
const PROFILE_CREATE_ACTION = "CreateProfile";

/** An inbox pointer, as Home holds one and as a profile holds one. */
const pointerSchema = {
  type: "object",
  properties: { piece: inboxPieceLinkSchema },
} as const satisfies JSONSchema;

/** The part of Home's result this test reads: its profiles. */
const homeSchema = {
  type: "object",
  properties: {
    profiles: {
      type: "array",
      items: { type: "object", properties: { inbox: pointerSchema } },
    },
  },
} as const satisfies JSONSchema;

/** The part of Home's result a catalog entry is read from. */
const catalogSchema = {
  type: "object",
  properties: {
    sharedSpaceCatalog: {
      type: "object",
      properties: {
        entries: { type: "object", additionalProperties: true },
      },
    },
  },
} as const satisfies JSONSchema;

/** A root's roster, each profile as a cell. */
const participantsSchema = {
  type: "array",
  items: { asCell: ["cell"] },
} as const satisfies JSONSchema;

/** Every row of an inbox's offers, as stored. */
const offersSchema = {
  type: "array",
  items: { type: "object", additionalProperties: true },
} as const satisfies JSONSchema;

/** Sets the value of the plain input `selector` names in the page. */
async function fill(page: Page, selector: string, value: string) {
  const input = await page.waitForSelector(selector, { strategy: "pierce" });
  await input.evaluate((el: HTMLInputElement, value: string) => {
    el.value = value;
    el.dispatchEvent(new Event("input", { bubbles: true, composed: true }));
  }, { args: [value] });
}

/** Clicks the element `selector` names in the page, past shadow roots. */
async function click(page: Page, selector: string) {
  const target = await page.waitForSelector(selector, { strategy: "pierce" });
  await target.click();
}

/**
 * Opens the people panel from the header's menu, and waits until it lists
 * `principal` among the space's members. The menu's item is clicked where it
 * is rather than where it is laid out, since the menu is still sliding into
 * place as it opens, and a click at a point can land on its neighbor.
 */
async function openPanel(page: Page, principal: DID) {
  await click(page, ".nav-picker");
  const item = await page.waitForSelector('[test-id="header-toggle-people"]', {
    strategy: "pierce",
  });
  await item.evaluate((el: HTMLElement) => el.click());
  await waitForListed(page, principal, true);
}

/** Waits until the panel lists `principal` as a member, or does not. */
async function waitForListed(page: Page, principal: DID, listed: boolean) {
  await waitForCondition(page, (probe, principal, listed) => {
    if (probe.collect('ul[aria-label="Members of this space"]').length === 0) {
      return false;
    }
    const found = probe.collect(`li[data-principal="${principal}"]`).length > 0;
    return found === listed;
  }, { args: [principal, listed] });
}

/**
 * Waits until the panel has answered the act it was last asked for, and
 * returns what it says of it.
 */
async function outcomeOf(page: Page): Promise<string | undefined> {
  return await waitForCondition(page, (probe) => {
    const panel = probe.collect("x-people-view")[0];
    if (panel?.shadowRoot?.querySelector("cf-button[disabled]")) return false;
    const said = probe.collect("#people-outcome")[0];
    return said === undefined ? false : probe.deepText(said).trim();
  });
}

/** Waits until the shell in `page` shows a view of `space`. */
async function waitForViewedSpace(page: Page, space: DID) {
  await waitForCondition(page, (_probe, space) => {
    const app = Reflect.get(globalThis, "app") as
      | { serialize(): { view: { spaceDid?: string } } }
      | undefined;
    return app?.serialize().view.spaceDid === space &&
      globalThis.location.pathname === `/${space}`;
  }, { args: [space] });
}

/** The entry Home's catalog, read through its root `home`, keeps for `space`. */
function catalogEntry(home: Cell<unknown>, space: DID): Cell<unknown> {
  return home.asSchema(catalogSchema).key("sharedSpaceCatalog").key("entries")
    .key(space);
}

/**
 * Makes a room's space owned by `owner`, granting `grants`, whose root is the
 * stand-in room at the address the space's genesis reserves, and runs `run`
 * with its DID and a controller over it, which is disposed after.
 */
async function withRoom(
  owner: Identity,
  grants: Record<string, "READ" | "WRITE" | "OWNER">,
  run: (room: { space: DID; pieces: PiecesController }) => Promise<void>,
): Promise<void> {
  const home = await initializePiecesController({
    space: owner.did(),
    apiUrl: new URL(API_URL),
    identity: owner,
  });
  let space: DID;
  try {
    space = await home.runtime.createSpace({
      grants,
      root: (created) => ({ cause: inSpaceRootCause(created) }),
      spaceKind: "fabrichat-room",
    });
  } finally {
    await home.dispose();
  }
  const pieces = await initializePiecesController({
    space,
    apiUrl: new URL(API_URL),
    identity: owner,
  });
  try {
    const program = await resolveLocalProgram(
      (resolver) => pieces.runtime.harness.resolve(resolver),
      { main: ROOM_PATH, root: ROOT },
    );
    const root = await pieces.create(program, {}, inSpaceRootCause(space));
    await pieces.linkDefaultPattern(root.getCell());
    await pieces.runtime.storageManager.synced();
    await run({ space, pieces });
  } finally {
    await pieces.dispose();
  }
}

describe("social space people panel", () => {
  describe("an owner's acts", () => {
    const ownerShell = new ShellIntegration();
    const graceShell = new ShellIntegration();
    ownerShell.bindLifecycle();
    graceShell.bindLifecycle();

    /**
     * Has `grace` make her profile from Home's Profile tab in her browser,
     * and runs `run` with the profile's space and the inbox it points at,
     * read through a controller over her home space, which is disposed
     * after.
     */
    async function withGraceProfile(
      grace: Identity,
      run: (
        profile: {
          space: DID;
          inbox: Cell<unknown>;
          home: { runtime: PiecesController["runtime"]; root: Cell<unknown> };
        },
      ) => Promise<void>,
    ): Promise<void> {
      const page = graceShell.page();
      await graceShell.goto({
        frontendUrl: FRONTEND_URL,
        view: { builtin: "home" },
        identity: grace,
      });
      await clickCfButton(page, 'cf-tab[value="profile"]');
      await fillCfInput(page, "#wish-profile-picker-name-input", "Grace");
      await clickTrustedAction(page, PROFILE_CREATE_ACTION);
      await waitForRuntimeIdle(page);
      await waitForText(page, "#home-profile-summary", "Grace");

      const controller = await initializePiecesController({
        space: grace.did(),
        apiUrl: new URL(API_URL),
        identity: grace,
      });
      try {
        const root = await controller.getDefaultPattern(false);
        if (root === undefined) throw new Error("Grace has no Home.");
        const home = root.asSchema(homeSchema);
        await home.key("profiles").pull();
        const profile = home.key("profiles").resolveAsCell().key(0)
          .resolveAsCell();
        const pointer = profile.key("inbox").resolveAsCell().key("piece");
        await waitForCellValue(
          controller.runtime,
          pointer,
          () => pointer.getRaw() !== undefined,
          { stuckLabel: "the profile's inbox pointer" },
        );
        await pointer.pull();
        await run({
          space: profile.space as DID,
          inbox: pointer.resolveAsCell() as Cell<unknown>,
          home: { runtime: controller.runtime, root: root as Cell<unknown> },
        });
      } finally {
        await controller.dispose();
      }
    }

    it("adds a person by their profile and removes them", async () => {
      const owner = await Identity.generate({ implementation: "noble" });
      const grace = await Identity.generate({ implementation: "noble" });
      await withGraceProfile(grace, async ({ space: profile, inbox }) => {
        await withRoom(owner, {}, async ({ space, pieces }) => {
          const acl = new ACLManager(pieces.runtime, space);
          const page = ownerShell.page();
          await ownerShell.goto({
            frontendUrl: FRONTEND_URL,
            view: { spaceDid: space },
            identity: owner,
          });
          await openPanel(page, owner.did());

          await fill(page, 'input[name="add-profile"]', profile);
          await clickCfButton(page, "#people-add-button");
          expect(await outcomeOf(page)).toBe(
            "Added. The offer is in their inbox.",
          );
          await waitForListed(page, grace.did(), true);
          expect((await acl.get())?.[grace.did()]).toBe("WRITE");
          const offers = await inbox.key("offers" as never).asSchema(
            offersSchema,
          ).pull() as Record<string, unknown>[] | undefined;
          expect(offers).toContainEqual(
            expect.objectContaining({
              kind: "fabrichat-room",
              space,
              from: owner.did(),
              toProfile: { space: profile },
            }),
          );

          await clickCfButton(
            page,
            `li[data-principal="${grace.did()}"] .remove`,
          );
          expect(await outcomeOf(page)).toBe("Removed.");
          await waitForListed(page, grace.did(), false);
          expect((await acl.get())?.[grace.did()]).toBeUndefined();
        });
      });
    });

    it("redeems a link for a profile when its owner opens it in the shell and presses Join, joining the room", async () => {
      const owner = await Identity.generate({ implementation: "noble" });
      const grace = await Identity.generate({ implementation: "noble" });
      await withGraceProfile(grace, async ({ space: profile, home }) => {
        await withRoom(owner, {}, async ({ space, pieces }) => {
          // The link is made as an issuer outside the shell makes one, for
          // Grace's profile.
          const host = normalizeInviteHost(API_URL);
          const ledger = new SpaceInviteClient({ host, space, signer: owner });
          const invite = await ledger.create({
            access: "WRITE",
            ttlSeconds: 60 * 60,
            maxUses: 1,
            spaceKind: "fabrichat-room",
            addressee: { principal: grace.did(), profile },
          });
          const link = buildInviteLink(FRONTEND_URL, {
            host,
            space,
            inviteId: invite.inviteId,
            code: invite.code,
          }).toString();

          // Opening the link, as a pattern's navigation or an agent's open of
          // an address can, shows the invitation and redeems nothing.
          const gracePage = graceShell.page();
          await gracePage.goto(link);
          await login(gracePage, grace);
          const offered = await waitForCondition(gracePage, (probe) => {
            const accept = probe.collect("#join-accept").length > 0;
            const open = probe.collect("#join-open").length > 0;
            return accept || open ? { accept, open } : false;
          });
          expect(await ledger.receipts(invite.inviteId)).toEqual([]);
          expect(offered).toEqual({ accept: true, open: false });

          await clickCfButton(gracePage, "#join-accept");
          await waitForViewedSpace(gracePage, space);
          expect(await ledger.receipts(invite.inviteId)).toEqual([
            expect.objectContaining({ did: grace.did() }),
          ]);
          const participants = pieces.runtime.getSpaceCell(space)
            .key("defaultPattern").resolveAsCell().key("participants")
            .asSchema(participantsSchema);
          await participants.pull();
          await waitForCellValue(
            pieces.runtime,
            participants,
            (listed) =>
              Array.isArray(listed) &&
              listed.some((each) =>
                (each as Cell<unknown>).resolveAsCell().space === profile
              ),
            { stuckLabel: "Grace's profile on the room's roster" },
          );
          await waitForCellValue(
            home.runtime,
            catalogEntry(home.root, space),
            (entry) =>
              isObjectNotArray(entry) && entry.kind === "fabrichat-room",
            { stuckLabel: "Grace's catalog entry for the room" },
          );

          // Opened again, the link offers the space she is in to open, and
          // redeems nothing more.
          await gracePage.goto(link);
          await login(gracePage, grace);
          await waitForCondition(
            gracePage,
            (probe) => probe.collect("#join-open").length > 0,
          );
          await clickCfButton(gracePage, "#join-open");
          await waitForViewedSpace(gracePage, space);
          expect(await ledger.receipts(invite.inviteId)).toHaveLength(1);
        });
      });
    });
  });

  describe("a member who is no owner", () => {
    const shell = new ShellIntegration();
    shell.bindLifecycle();

    it("shows the space's people and none of the owner's controls", async () => {
      const owner = await Identity.generate({ implementation: "noble" });
      const member = await Identity.generate({ implementation: "noble" });
      await withRoom(
        owner,
        { [member.did()]: "WRITE" },
        async ({ space }) => {
          const page = shell.page();
          await shell.goto({
            frontendUrl: FRONTEND_URL,
            view: { spaceDid: space },
            identity: member,
          });
          await openPanel(page, owner.did());
          await waitForListed(page, member.did(), true);

          const controls = await waitForCondition(page, (probe) => ({
            add: probe.collect("#people-add").length,
            link: probe.collect("#people-link").length,
            remove: probe.collect(".remove").length,
          }));
          expect(controls).toEqual({ add: 0, link: 0, remove: 0 });
        },
      );
    });
  });
});

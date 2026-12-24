/** Exercises Web Weaver on a separate origin with the compiled system Loom. */

import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";
import { dirname, join } from "@std/path";

import { didFromDigest, RowDriver } from "@commonfabric/lib-shell/row";
import {
  emptyPlanLockForTestingOnly as emptyPlanLock,
} from "@commonfabric/pattern-language/for-testing-only";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import { describe, it } from "@commonfabric/test-support/test";

import { chrome } from "../../client/integration/browser.ts";
import {
  createSpace,
  instantiate,
} from "../../client/integration/directory.ts";
import { SigningKey } from "../../client/src/identity/mod.ts";
import { webWeaver } from "../scripts/web-weaver.ts";
import { rowLocation } from "../src/row/location.ts";
import {
  installBuild,
  invite,
  loseRedemptionReceipt,
  withDirectory,
} from "./row-shell-directory.ts";

/** Installs the system pattern as the root of a fresh space. */
async function createLoom(url: string, identity: string, owner: SigningKey) {
  const lineage = crypto.getRandomValues(new Uint8Array(32)).toHex();
  const { space, instance: route } = await createSpace(
    url,
    identity,
    owner,
    lineage,
  );
  const driver = await RowDriver.connectDirectory(url, owner, identity, space);
  const base = "cf://" + new URL(url).host + "/" +
    didFromDigest(Uint8Array.fromHex(space));
  try {
    const modules = new Map<string, Uint8Array<ArrayBuffer>>();
    for (const name of ["main.tsx", "note.tsx"]) {
      modules.set(
        name,
        await Deno.readFile(
          new URL("../../../patterns/system/loom/" + name, import.meta.url),
        ),
      );
    }
    const lock = new TextEncoder().encode(
      emptyPlanLock(lineage),
    );
    const { result } = await driver.save(
      { entry: "main.tsx", modules, lock },
      "update",
      undefined,
      {
        condition: { kind: "first" },
        clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      },
    );
    if (result.kind !== "accepted" || result.outcome.kind !== "committed") {
      throw new Error(Deno.inspect(result));
    }
    const instance = await instantiate(driver, lineage);
    return {
      deployment: { url, identity, space, instance: route },
      address: base + "/~root",
      instance: base + "/cfrow1:" + instance,
    };
  } finally {
    await driver.close();
  }
}

const noChrome = Deno.build.os === "linux" &&
  !existsSync("/opt/google/chrome/chrome");

/** Hosts an owner and a separate prospective member on a real directory. */
async function withLoom(
  visit: (fixture: {
    owner: SigningKey;
    loom: Awaited<ReturnType<typeof createLoom>>;
    origin: string;
    link: URL;
    key: string;
    other: string;
    serve: Awaited<ReturnType<typeof webWeaver>>;
  }) => Promise<void>,
) {
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const owner = new SigningKey(seed);
  const visitor = crypto.getRandomValues(new Uint8Array(32));
  let serve: Awaited<ReturnType<typeof webWeaver>> | undefined;
  const host = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    (request) => serve?.(request) ?? new Response(null, { status: 503 }),
  );
  const origin = "http://127.0.0.1:" + host.addr.port;
  try {
    await withDirectory(
      owner,
      new SigningKey(visitor).did,
      async ({ url, identity }, _, dir) => {
        const loom = await createLoom(url, identity, owner);
        serve = await webWeaver(new URL(url), identity);
        const link = new URL("/space", origin);
        link.searchParams.set("address", loom.address);
        const key = join(dirname(dir), "owner.key");
        await Deno.writeFile(key, seed, { mode: 0o600 });
        const other = join(dirname(dir), "visitor.key");
        await Deno.writeFile(other, visitor, { mode: 0o600 });

        await visit({ owner, loom, origin, link, key, other, serve });
      },
      installBuild("../shell/src/row/start.ts"),
      false,
      { host_origins: [origin] },
      "cf",
      3,
      1,
    );
  } finally {
    await host.shutdown();
  }
}

describe("Unnamed profile", { ignore: noChrome }, () => {
  it("joins and reopens a Loom as the same profile after recovery", () =>
    withLoom(async ({ origin, loom, owner, link, key }) => {
      const invitation = await invite(loom.deployment, owner);
      await chrome(async (page) => {
        const ownerContext = await page.context().browser()!.newContext();
        const host = await ownerContext.newPage();
        await host.goto(link.href);
        await host.getByLabel("Identity key file").setInputFiles(key);
        await host.getByRole("heading", { name: "Members" }).waitFor();
        await page.goto(origin + "/join" + invitation.search + invitation.hash);
        const button = (name: string) =>
          page.getByRole("button", { name, exact: true });
        await button("Preview invitation").click();
        await button("Create New Identity").click();
        const person = await page.locator("dialog code").innerText();
        const phrase = await page.locator("dialog .words").innerText();
        await page.getByLabel("I've saved my recovery phrase").check();
        await button("Create identity & sign in").click();
        await page.getByText(/Role writer|Invitation unavailable/).waitFor();
        expect(await page.locator("body").innerText()).toContain("Role writer");
        await page.reload();
        await button("Preview invitation").click();
        await button("Join").click();
        const members = page.getByRole("heading", { name: "Members" });
        await page.getByText(/Members|Could not|Session ended|Space not found/)
          .first().waitFor();
        expect(await page.locator("body").innerText()).toContain("Members");
        const writer = host.locator("p").filter({ hasText: "writer" });
        const principal = await writer.locator("cf-principal").textContent();
        expect(principal).toMatch(/^did:peer:/);
        expect(principal).not.toBe(person);
        expect(await writer.innerText()).not.toContain("Not yet joined");
        expect(
          await page.locator("p").filter({ hasText: "writer" }).locator(
            "cf-principal",
          ).textContent(),
        ).toBe(principal);
        expect(await host.locator("body").innerText()).not.toContain(person);
        await page.reload();
        await members.waitFor();
        await button("Sign out").click();
        await button("Use Passphrase").click();
        await page.getByLabel("24-word recovery phrase").fill(phrase);
        await button("Sign in with passphrase").click();
        await members.waitFor();
        expect(page.url()).toBe(link.href);
        expect(await writer.count()).toBe(1);
        expect(await writer.locator("cf-principal").textContent()).toBe(
          principal,
        );
        await ownerContext.close();
      });
    }));
});

describe("Web Weaver", { ignore: noChrome }, () => {
  it("links a device and keeps a Loom rename across reload", () =>
    withLoom(async ({ loom, origin, link, key, other, serve }) => {
      const { address, instance, deployment: { url } } = loom;
      const external = new URL(link);
      external.searchParams.set(
        "address",
        address.replace(new URL(url).host, "unknown.example"),
      );
      const noncanonical = new URL(link);
      noncanonical.searchParams.set(
        "address",
        address.replace("~root", "%7Eroot"),
      );
      for (
        const invalid of [
          external.href,
          origin + "/space",
          link.href + "&address=x",
          link.href + "&extra=y",
          noncanonical.href,
        ]
      ) {
        expect(serve(new Request(invalid)).status).toBe(400);
      }
      await chrome(async (page) => {
        const errors: string[] = [];
        page.on("pageerror", (error) => errors.push(error.message));
        await page.goto(link.href + "#unexpected");
        await page.getByText("Invalid space link.").waitFor();
        expect(page.url()).toBe(link.href);
        expect(await page.getByRole("dialog").count()).toBe(0);
        await page.reload();
        await page.getByLabel("Identity key file").setInputFiles(key);
        await page.getByRole("heading", { name: "Untitled" }).waitFor();
        await page.getByRole("heading", { name: "Members" }).waitFor();
        await page.locator("cf-input input").fill("Studio");
        await page.getByRole("button", { name: "Rename" }).click();
        const title = page.getByRole("heading", { name: "Studio" });
        await title.waitFor();
        await page.reload();
        await title.waitFor();
        expect(page.url()).toBe(link.href);
        const direct = new URL(link);
        direct.searchParams.set("address", instance);
        await page.goto(direct.href);
        await title.waitFor();
        await page.route(
          url + "/.well-known/cf-server",
          (route) => route.abort(),
        );
        await page.reload();
        await page.getByText("Could not open the space.", { exact: false })
          .waitFor();
        expect(errors).toEqual([]);
      });
      await chrome(async (page) => {
        await page.goto(link.href);
        await page.getByLabel("Identity key file").setInputFiles(other);
        await page.getByText("Space not found or you do not have access.")
          .waitFor();
        expect(await page.getByText("Studio").count()).toBe(0);
      });
    }));
  it("signs out across tabs and lets another identity open the same space", () =>
    withLoom(async ({ link, key, other }) => {
      await chrome(async (page) => {
        await page.goto(link.href);
        const file = page.getByLabel("Identity key file");
        const signOut = page.getByRole("button", { name: "Sign out" });
        await file.waitFor();
        expect(await signOut.count()).toBe(0);
        await file.setInputFiles(other);
        await page.getByText("Space not found or you do not have access.")
          .waitFor();
        await signOut.click();
        await file.setInputFiles(key);
        const members = page.getByRole("heading", { name: "Members" });
        await members.waitFor();
        const second = await page.context().newPage();
        await second.goto(link.href);
        await second.getByRole("heading", { name: "Members" }).waitFor();
        await signOut.click();
        await file.waitFor();
        await second.getByLabel("Identity key file").waitFor();
        expect(await members.count()).toBe(0);
        expect(page.url()).toBe(link.href);
        await page.reload();
        await file.waitFor();
        expect(await signOut.count()).toBe(0);
      });
    }));
  it("keeps shell and Web Weaver sign-outs on their own origins", () =>
    withLoom(async ({ loom, link, key, other, owner }) => {
      const members = rowLocation(new URL(loom.deployment.url), {
        address: loom.address,
        panel: "members",
        embed: false,
      });
      const invitation = await invite(loom.deployment, owner);
      await chrome(async (shell) => {
        const weaver = await shell.context().newPage();
        await weaver.goto(link.href);
        await weaver.getByLabel("Identity key file").setInputFiles(key);
        const title = weaver.getByRole("heading", { name: "Members" });
        await title.waitFor();

        await shell.goto(members.href);
        const file = shell.getByLabel("Identity key file");
        await file.setInputFiles(other);
        const menu = shell.getByRole("button", { name: "My Spaces" });
        await menu.click();
        const preview = await shell.context().newPage();
        await preview.goto(invitation.href);
        await preview.getByRole("button", { name: "Preview invitation" })
          .click();
        await preview.getByText(/Role writer/).waitFor();

        await shell.getByRole("button", { name: "Sign out" }).click();
        await file.waitFor();
        expect(shell.url()).toBe(members.href);
        await preview.getByLabel("Identity key file").waitFor();
        expect(
          await preview.evaluate(() => sessionStorage.getItem("cf-row-join")),
        )
          .toBeNull();
        await weaver.reload();
        await title.waitFor();

        await file.setInputFiles(key);
        const make = shell.getByRole("button", {
          name: "Make single-use link",
        });
        await make.waitFor();
        await weaver.getByRole("button", { name: "Sign out" }).click();
        await weaver.getByLabel("Identity key file").waitFor();
        await shell.reload();
        await make.waitFor();
      });
    }));
  it("clears a preview on sign-out without spending the invitation", () =>
    withLoom(async ({ origin, loom, owner, other }) => {
      const invitation = await invite(loom.deployment, owner);
      const url = origin + "/join" + invitation.search + invitation.hash;
      await chrome(async (page) => {
        const preview = page.getByRole("button", {
          name: "Preview invitation",
        });
        const file = page.getByLabel("Identity key file");
        const join = page.getByRole("button", { name: "Join", exact: true });
        await page.goto(url);
        await preview.click();
        await file.setInputFiles(other);
        await join.waitFor();
        await page.getByRole("button", { name: "Sign out" }).click();
        await page.getByText(
          "Signed out. Reopen the invitation link to sign in.",
        )
          .waitFor();
        expect(await page.evaluate(() => sessionStorage.getItem("cf-row-join")))
          .toBeNull();
        expect(await join.count()).toBe(0);
        await page.goto(url);
        await preview.click();
        await file.setInputFiles(other);
        await join.waitFor();
      });
    }));
  for (const explicit of [true, false]) {
    it(
      explicit
        ? "previews and joins a Loom on another origin"
        : "joins a Loom without an instance after a reload",
      () =>
        withLoom(async ({ origin, loom, owner, other, link }) => {
          const invitation = await invite(loom.deployment, owner);
          if (!explicit) invitation.searchParams.delete("instance");
          const url = new URL(
            "/join" + invitation.search + invitation.hash,
            origin,
          );
          await chrome(async (page) => {
            const errors: string[] = [];
            page.on("pageerror", (error) => errors.push(error.message));
            const requests: string[] = [];
            page.on("request", (request) => requests.push(request.url()));
            const preview = page.getByRole("button", {
              name: "Preview invitation",
            });
            const confirm = page.getByRole("button", {
              name: "Join",
              exact: true,
            });
            const pending = () =>
              page.evaluate(() =>
                sessionStorage.getItem("cf-row-join") !== null
              );
            await page.goto(url.href);
            await preview.waitFor();
            expect(page.url()).toBe(origin + "/join");
            expect(await pending()).toBe(true);
            expect(await confirm.count()).toBe(0);
            await preview.click();
            const file = page.getByLabel("Identity key file");
            await file.waitFor();
            if (!explicit) {
              await page.reload();
              await preview.click();
            }
            await file.setInputFiles(other);
            await page.getByText(/Role writer|Invitation unavailable/)
              .waitFor();
            const body = await page.locator("body").innerText();
            expect(body).toContain("Role writer");
            expect(body).toContain(owner.did);
            expect(body).toContain("Café");
            expect(body).not.toContain(invitation.hash.slice(1));
            expect(page.url()).toBe(origin + "/join");
            if (explicit) {
              await page.getByRole("button", { name: "Cancel" }).click();
              expect(await pending()).toBe(false);
              await page.goto(url.href);
              await preview.click();
            }
            await confirm.click();
            await page.getByText(/Members|Could not finish joining/).first()
              .waitFor();
            expect(await page.locator("body").innerText()).toContain("Members");
            expect(page.url()).toBe(link.href);
            expect(await pending()).toBe(false);
            await page.reload();
            await page.getByRole("heading", { name: "Members" }).waitFor();
            expect(await page.getByRole("button", { name: "Rename" }).count())
              .toBe(0);
            expect(
              requests.some((request) =>
                request.includes(invitation.hash.slice(1))
              ),
            ).toBe(false);
            expect(errors).toEqual([]);
          });
        }),
    );
  }
  it("scrubs malformed and unsupported invitations before sign-in or discovery", () =>
    withLoom(async ({ origin, loom, owner }) => {
      const invitation = await invite(loom.deployment, owner);
      const link = new URL(
        "/join" + invitation.search + invitation.hash,
        origin,
      );
      const foreign = new URL(link);
      foreign.searchParams.set(
        "address",
        loom.address.replace(
          new URL(loom.deployment.url).host,
          "unsupported.example",
        ).replace("~root", "~space"),
      );
      const wrong = new URL(link);
      wrong.searchParams.set("address", loom.address);
      await chrome(async (page) => {
        const external: string[] = [];
        page.on("request", (request) => {
          if (new URL(request.url()).origin !== origin) {
            external.push(request.url());
          }
        });
        page.on("websocket", (socket) => external.push(socket.url()));
        for (
          const href of [
            foreign.href,
            wrong.href,
            link.href.replace("/join?", "/join/invalid?"),
            link.href.replace("#", "&invite=invalid#"),
            link.href.replace("#", "&tracking=1#"),
            link.href.replace(link.hash, "#short"),
          ]
        ) {
          await page.goto(href);
          await page.getByRole("alert").waitFor();
          expect(page.url()).toBe(origin + "/join");
          expect(await page.getByRole("alert").innerText()).toContain(
            href === foreign.href ? "does not support" : "Invalid",
          );
          expect(await page.getByRole("button").count()).toBe(0);
          expect(await page.getByRole("dialog").count()).toBe(0);
          expect(
            await page.evaluate(() => sessionStorage.getItem("cf-row-join")),
          ).toBeNull();
        }
        expect(external).toEqual([]);
      });
    }));
});
describe("Recovery", { ignore: noChrome }, () => {
  it("records the writer after losing the redemption receipt without a second redeem", () =>
    withLoom(async ({ origin, loom, owner, other, link }) => {
      const invitation = await invite(loom.deployment, owner);
      invitation.searchParams.delete("instance");
      await chrome(async (page) => {
        const { calls, committed } = await loseRedemptionReceipt(
          page,
          loom.deployment.space,
        );
        await page.goto(origin + "/join" + invitation.search + invitation.hash);
        const preview = page.getByRole("button", {
          name: "Preview invitation",
        });
        await preview.click();
        await page.getByLabel("Identity key file").setInputFiles(other);
        await page.getByRole("button", { name: "Join", exact: true }).click();
        await withStuckNet(
          committed,
          "Commit the invitation before reloading",
        );
        await page.reload();
        await preview.click();
        await page.getByRole("button", { name: "Resume join" }).click();
        await page.getByRole("heading", { name: "Members" }).waitFor();
        expect(page.url()).toBe(link.href);
        expect(calls).toEqual({ previews: 1, redemptions: 1 });
      });
    }));
});

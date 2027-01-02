/**
 * A single-use invitation whose fragment never enters the event journal or
 * the address bar. Until the person acts, the tab's session storage holds it.
 */

import {
  DirectoryBusy,
  refusalMessage,
  RowUnavailable,
} from "@commonfabric/lib-shell/row";
import { parseAddressStrict } from "@commonfabric/client/address";
import type { Bytes } from "@commonfabric/client/protocol";

import { ActionRefused } from "../../../client/src/driver/mod.ts";

type Invitation = {
  address: string;
  instance?: string;
  arguments: { invitationId: string; secret: Bytes };
};

/** Public terms shown before joining a space. */
export interface Preview {
  /** Issuer's message. */
  note: string;

  /** Space name claimed by the issuer. */
  spaceName?: string;

  /** Inviter name claimed by the issuer. */
  inviterName?: string;

  /** Membership offered by the invitation. */
  role: string;

  /** End of the redemption window. */
  expires: bigint;

  /** Inviter's principal. */
  issuer: string;

  /** Lineage of the space's root. */
  rootLineage: string;
}

/** Keeps each issuer claim on its own line beside the authenticated principal. */
export function invitationClaims(
  terms: Pick<Preview, "spaceName" | "inviterName">,
) {
  const claims = [];
  if (terms.spaceName !== undefined) {
    claims.push(
      "Space name claimed by issuer " + JSON.stringify(terms.spaceName),
    );
  }
  if (terms.inviterName !== undefined) {
    claims.push(
      "Inviter name claimed by issuer " + JSON.stringify(terms.inviterName),
    );
  }
  return claims;
}

/** Authenticated space-instance operations that consume ephemeral arguments. */
export interface InvitationClient {
  /** Reads the terms without spending a use. */
  preview(request: Invitation & { view: "invitation" }): Promise<Preview>;

  /** Starts a durable run and resolves after the directory records membership. */
  join(request: Invitation): Promise<void>;
}

/** Names the tab's copy of a join link that the person has not yet acted on. */
const pendingKey = "cf-row-join";

/** The longest a copy lives before a preview shows the invitation's expiry. */
const pendingWindowMs = 60 * 60 * 1000;

type Pending = Pick<Storage, "getItem" | "setItem" | "removeItem">;

/**
 * Keeps only decoded bytes alive between explicit user actions. A request that
 * fails leaves the invitation as it was, so the person can try again.
 */
function invitation(
  address: string,
  invitationId: string,
  secret: Bytes,
  client: InvitationClient,
  keep: (until: number) => void,
  forget: () => void,
  ended: () => boolean,
  instance?: string,
) {
  let active = true;
  let busy = false;
  function begin() {
    if (!active || busy) throw new Error("Invitation unavailable");
    busy = true;
    return {
      address,
      ...(instance ? { instance } : {}),
      arguments: { invitationId, secret },
    };
  }
  // The tab's copy outlives a reload, which fires `pagehide` as leaving does.
  function release() {
    active = false;
    secret.fill(0);
  }
  function cancel() {
    forget();
    release();
  }
  return {
    address,
    cancel,
    ended,
    release,
    async preview() {
      const request = begin();
      try {
        const terms = await client.preview({ view: "invitation", ...request });
        if (active) keep(Number(terms.expires));
        return terms;
      } catch (error) {
        if (
          error instanceof ActionRefused || error instanceof DirectoryBusy ||
          error instanceof RowUnavailable
        ) throw error;
        throw new Error("Invitation unavailable");
      } finally {
        busy = false;
      }
    },
    async join() {
      const request = begin();
      try {
        await client.join(request);
        cancel();
      } catch (error) {
        if (
          error instanceof ActionRefused || error instanceof DirectoryBusy ||
          error instanceof RowUnavailable
        ) throw error;
        throw new Error("Invitation unavailable");
      } finally {
        busy = false;
      }
    },
  };
}

/** Returns whether a reload of the join page opens the invitation again. */
export const hasPendingInvitation = () =>
  restore(sessionStorage, Date.now()) !== undefined;

/** Reads the tab's copy of a link while its window lasts (SHARE-27). */
function restore(storage: Pending, now: number) {
  const saved = storage.getItem(pendingKey);
  if (saved === null) return;
  try {
    const copy: { link?: unknown; until?: unknown } = JSON.parse(saved);
    const { link, until } = copy ?? {};
    if (typeof link === "string" && typeof until === "number" && now < until) {
      return { link, until };
    }
  } catch {
    // A copy that does not parse is removed with an expired one.
  }
  storage.removeItem(pendingKey);
}

/** Checks every part of a join link as SHARE-26 says. */
function readJoinLink(url: URL, topLevel: boolean) {
  const fragment = url.hash.slice(1);
  const address = url.searchParams.get("address");
  const id = url.searchParams.get("invite");
  const instance = url.searchParams.get("instance");
  if (
    url.pathname !== "/join" || !topLevel || !address || !id ||
    !/^[0-9a-f]{32}$/.test(id) ||
    (instance !== null && !/^[0-9a-f]{64}$/.test(instance)) ||
    url.searchParams.size !== (instance ? 3 : 2) ||
    !/^[A-Za-z0-9_-]+$/.test(fragment)
  ) throw new Error("Invalid invitation");
  const target = parseAddressStrict(address);
  if (target.entity?.kind !== "spaceInstance" || target.tokens.length) {
    throw new Error("Invalid invitation target");
  }
  const secret = Uint8Array.fromBase64(fragment, { alphabet: "base64url" });
  if (
    secret.length < 16 ||
    secret.toBase64({ alphabet: "base64url", omitPadding: true }) !== fragment
  ) {
    secret.fill(0);
    throw new Error("Invalid invitation");
  }
  return { address, id, instance, secret };
}

/**
 * Consumes a row join URL synchronously before boot. The query contains only
 * the address of `~space`, its optional public route and the invitation ID. The fragment is the
 * unpadded base64url secret. A failed history replacement stops startup.
 *
 * The validated link stays in the tab's session storage until the person
 * joins, dismisses it, or its window ends, so a reload of the bare `/join`
 * page, or one during the screens that make an identity, opens it again. Any
 * other start in the tab removes it.
 */
export function consumeRowJoin(
  client: InvitationClient,
  page: Pick<
    Window,
    "location" | "history" | "top" | "self" | "sessionStorage"
  > = globalThis,
  initialUrl = page.location.href,
  now = Date.now(),
) {
  const opened = new URL(initialUrl);
  if (opened.pathname !== "/join" && !opened.pathname.startsWith("/join/")) {
    page.sessionStorage.removeItem(pendingKey);
    return;
  }
  page.history.replaceState(null, "", new URL("/join", opened).href);
  // Read only after the scrub: a browser that blocks storage throws here.
  const storage = page.sessionStorage;
  const saved = opened.pathname === "/join" && !opened.search && !opened.hash
    ? restore(storage, now)
    : undefined;
  if (!saved) storage.removeItem(pendingKey);
  const url = saved ? new URL(saved.link, opened) : opened;
  let parts;
  try {
    parts = readJoinLink(url, page.top === page.self);
  } catch (error) {
    // A copy that fails again would refuse every reload until its window ends.
    storage.removeItem(pendingKey);
    throw error;
  }
  const { address, id, instance, secret } = parts;
  const link = url.pathname + url.search + url.hash;
  let until = saved?.until ?? now + pendingWindowMs;
  function keep(expires: number) {
    until = Math.min(until, expires);
    storage.setItem(pendingKey, JSON.stringify({ link, until }));
  }
  keep(until);
  return invitation(
    address,
    id,
    secret,
    client,
    keep,
    () => storage.removeItem(pendingKey),
    () => Date.now() >= until,
    instance ?? undefined,
  );
}

/** Opens a join page before any ordinary shell startup or session activity. */
export function mountJoinPage(client: InvitationClient, initialUrl?: string) {
  const link = consumeRowJoin(client, globalThis, initialUrl);
  if (!link) return false;
  const heading = document.createElement("h1");
  heading.textContent = "Join a space";
  const details = document.createElement("pre");
  details.textContent = link.address;
  const preview = document.createElement("button");
  preview.textContent = "Preview invitation";
  const problem = document.createElement("p");
  problem.role = "alert";
  const join = document.createElement("button");
  join.textContent = "Join";
  const cancel = document.createElement("button");
  cancel.textContent = "Cancel";
  document.body.replaceChildren(
    heading,
    details,
    problem,
    preview,
    join,
    cancel,
  );
  globalThis.addEventListener("pagehide", () => {
    link.release();
    // A page that the browser brings back has no secret, but the tab has a copy.
    globalThis.addEventListener("pageshow", () => {
      if (join.isConnected) location.reload();
    }, { once: true });
  }, { once: true });
  function finish(status: string) {
    link!.cancel();
    details.textContent = status;
    problem.remove();
    preview.remove();
    join.remove();
    cancel.remove();
  }
  /** Disables what would start another request while one runs. */
  function begin() {
    problem.textContent = "";
    preview.disabled = join.disabled = true;
  }
  function fail(error: unknown) {
    // The person can dismiss the invitation during a preview.
    if (!join.isConnected) return;
    if (link!.ended()) {
      return finish("Invitation ended. Ask for a new one.");
    }
    problem.textContent = error instanceof ActionRefused
      ? refusalMessage(error.reason)
      : error instanceof DirectoryBusy
      ? refusalMessage({ class: "unavailable" })
      : error instanceof RowUnavailable && error.code
      ? error.message
      : "Invitation unavailable. It may have ended, or your " +
        "connection may have failed. If trying again does not help, ask for a " +
        "new invitation.";
    preview.disabled = join.disabled = cancel.disabled = false;
  }
  cancel.onclick = () => finish("Invitation dismissed");
  preview.onclick = async (event) => {
    if (!event.isTrusted) return;
    begin();
    try {
      const terms = await link.preview();
      if (!join.isConnected) return;
      details.textContent = [
        link.address,
        terms.note,
        "From " + terms.issuer,
        ...invitationClaims(terms),
        "Role " + terms.role,
        "Expires " + new Date(Number(terms.expires)).toISOString(),
        "Root " + terms.rootLineage,
      ].join("\n");
      join.disabled = false;
    } catch (error) {
      fail(error);
    }
  };
  join.onclick = async (event) => {
    if (!event.isTrusted) return;
    begin();
    cancel.disabled = true;
    try {
      await link.join();
      finish("Joined");
    } catch (error) {
      fail(error);
    }
  };
  return true;
}

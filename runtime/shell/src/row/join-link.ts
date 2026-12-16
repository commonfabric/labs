/** A single-use invitation whose fragment never enters the event journal. */

import { parseAddressStrict } from "@commonfabric/row-client/address";
import type { Bytes } from "@commonfabric/row-client/protocol";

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

/** Keeps only decoded bytes alive between explicit user actions. */
function invitation(
  address: string,
  invitationId: string,
  secret: Bytes,
  client: InvitationClient,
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
  function cancel() {
    active = false;
    secret.fill(0);
  }
  return {
    address,
    cancel,
    async preview() {
      const request = begin();
      try {
        return await client.preview({ view: "invitation", ...request });
      } catch {
        throw new Error("Invitation unavailable");
      } finally {
        busy = false;
      }
    },
    async join() {
      const request = begin();
      try {
        await client.join(request);
      } catch {
        throw new Error("Invitation unavailable");
      } finally {
        cancel();
      }
    },
  };
}

/**
 * Consumes a row join URL synchronously before boot. The query contains only
 * the address of `~space`, its optional public route and the invitation ID. The fragment is the
 * unpadded base64url secret. A failed history replacement stops startup.
 */
export function consumeRowJoin(
  client: InvitationClient,
  page: Pick<Window, "location" | "history" | "top" | "self"> = globalThis,
  initialUrl = page.location.href,
) {
  const url = new URL(initialUrl);
  if (url.pathname !== "/join" && !url.pathname.startsWith("/join/")) {
    return;
  }
  const fragment = url.hash.slice(1);
  page.history.replaceState(null, "", new URL("/join", url).href);
  const address = url.searchParams.get("address");
  const id = url.searchParams.get("invite");
  const instance = url.searchParams.get("instance");
  if (
    url.pathname !== "/join" || page.top !== page.self || !address || !id ||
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
  return invitation(address, id, secret, client, instance ?? undefined);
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
  const join = document.createElement("button");
  join.textContent = "Join";
  const cancel = document.createElement("button");
  cancel.textContent = "Cancel";
  document.body.replaceChildren(heading, details, preview, join, cancel);
  globalThis.addEventListener("pagehide", link.cancel, { once: true });
  function finish(status: string) {
    link!.cancel();
    details.textContent = status;
    preview.remove();
    join.remove();
    cancel.remove();
  }
  cancel.onclick = () => finish("Invitation dismissed");
  preview.onclick = async (event) => {
    if (!event.isTrusted) return;
    preview.disabled = join.disabled = true;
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
    } catch {
      finish("Invitation unavailable");
    }
  };
  join.onclick = async (event) => {
    if (!event.isTrusted) return;
    preview.disabled = join.disabled = cancel.disabled = true;
    try {
      await link.join();
      finish("Joined");
    } catch {
      finish("Invitation unavailable");
    }
  };
  return true;
}

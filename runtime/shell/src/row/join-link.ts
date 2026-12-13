/** A single-use invitation whose fragment never enters the event journal. */

import { createHasher } from "@commonfabric/content-hash";
import { parseAddressStrict } from "@commonfabric/row-client/address";
import type { Bytes } from "@commonfabric/row-client/protocol";

type Invitation = {
  address: string;
  arguments: { invitationId: string; secret: Bytes };
};

/** Public terms shown before joining a space. */
export interface Preview {
  /** Issuer's message. */
  note: string;

  /** Membership offered by the invitation. */
  role: string;

  /** End of the redemption window. */
  expires: bigint;

  /** Inviter's principal. */
  issuer: string;

  /** Lineage of the space's root. */
  rootLineage: string;
}

/** Authenticated space-instance operations that consume ephemeral arguments. */
export interface InvitationClient {
  /** Reads the terms without spending a use. */
  preview(request: Invitation & { view: "invitation" }): Promise<Preview>;

  /** Resolves after redemption or redelivery of its original outcome. */
  redeem(
    request: Invitation & { verb: "redeem"; clientEventId: string },
  ): Promise<void>;
}

/** Matches the cross-device join protocol's first step for a 16-byte ID. */
function redemptionId(id: string) {
  const hash = createHasher();
  const encode = new TextEncoder();
  const bytes = Uint8Array.fromHex(id);
  hash.update(encode.encode(`commonfabric/home/v1\0${bytes.length}\0`));
  hash.update(bytes);
  hash.update(encode.encode("redeem"));
  return hash.digest().toHex();
}

/** Keeps only decoded bytes alive between explicit user actions. */
function invitation(
  address: string,
  invitationId: string,
  secret: Bytes,
  client: InvitationClient,
) {
  let active = true;
  let busy = false;
  function begin() {
    if (!active || busy) throw new Error("Invitation unavailable");
    busy = true;
    return { address, arguments: { invitationId, secret } };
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
        await client.redeem({
          verb: "redeem",
          clientEventId: redemptionId(invitationId),
          ...request,
        });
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
 * the address of `~space` and a lowercase invitation ID. The fragment is the
 * unpadded base64url secret. A failed history replacement stops startup.
 */
export function consumeRowJoin(
  client: InvitationClient,
  page: Pick<Window, "location" | "history" | "top" | "self"> = globalThis,
) {
  const url = new URL(page.location.href);
  if (url.pathname !== "/row/join" && !url.pathname.startsWith("/row/join/")) {
    return;
  }
  const fragment = url.hash.slice(1);
  page.history.replaceState(null, "", new URL("/row/join", url).href);
  const address = url.searchParams.get("address");
  const id = url.searchParams.get("invite");
  if (
    url.pathname !== "/row/join" || page.top !== page.self || !address || !id ||
    !/^[0-9a-f]{32}$/.test(id) ||
    url.searchParams.size !== 2 || !/^[A-Za-z0-9_-]+$/.test(fragment)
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
  return invitation(address, id, secret, client);
}

/** Opens a join page before any ordinary shell startup or session activity. */
export function mountJoinPage(client: InvitationClient) {
  const link = consumeRowJoin(client);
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

/** The words and fixed presentation of one membership change. */

import { parseDid } from "@commonfabric/identity/peer";

/** The act inherits neither the pattern's palette nor its typography. */
export const accessStyle = `
  :host { display:inline-block; max-width:100%; vertical-align:middle }
  article { all:initial; display:block; box-sizing:border-box; padding:8px 12px;
    font:500 16px/1.5 system-ui,sans-serif; color:#142136; background:#fff;
    -webkit-text-fill-color:currentColor; text-shadow:none;
    border:1px solid #50627b; border-radius:8px; overflow-wrap:anywhere;
    direction:ltr; unicode-bidi:isolate }
  b { display:inline-grid; place-items:center; vertical-align:middle;
    margin-right:6px; padding:3px; border-radius:50%; background:#687485 }
  i { display:grid; place-items:center; width:24px; height:24px;
    font:600 14px system-ui; color:white; background:#263955; border-radius:50% }
`;

/** One face and the name the viewer's host supplied for it. */
export interface AccessFace {
  readonly name: string;
  readonly ring: string;
  readonly initial: string;
  readonly unfamiliar: boolean;
}

/** The complete act, or a notice while any required field is unavailable. */
export function drawAccess(
  fields: ReadonlyMap<string, unknown>,
  space: string | undefined,
  face: AccessFace | undefined,
): HTMLElement {
  const body = document.createElement("article");
  body.textContent = "Membership change unavailable";
  if (!space?.trim()) return body;
  const act = fields.get("accessAct");
  const subject = fields.get("accessSubject");
  const role = fields.get("accessRole");
  const members = fields.get("accessMembers");
  const limit = fields.get("accessLimit");
  const until = fields.get("accessUntil");
  const ability = role === "reader"
    ? "can read"
    : role === "writer"
    ? "can read and change"
    : role === "owner"
    ? "can do everything, also remove you"
    : undefined;
  const place = document.createElement("bdi");
  place.textContent = space;
  const count = (n: unknown): n is number =>
    typeof n === "number" && Number.isSafeInteger(n) && n > 0;
  if (act === "delete" && fields.size === 3 && count(members)) {
    body.replaceChildren(
      "Delete ",
      place,
      `, for all ${members} ${members === 1 ? "member" : "members"}`,
    );
  } else if (
    act === "link" && fields.size === 5 && ability && count(limit) &&
    count(until) &&
    until <= 8.64e15
  ) {
    const end = new Date(until).toLocaleString(undefined, {
      dateStyle: "full",
      timeStyle: "long",
    });
    body.replaceChildren(
      `Whoever opens the link, up to ${limit} ${
        limit === 1 ? "person" : "people"
      }, until ${end}, ${ability} · `,
      place,
      " and everything already in it",
    );
  } else if (
    (((act === "give" || act === "invite") && fields.size === 4) ||
      (act === "take" && fields.size === 3)) &&
    typeof subject === "string" &&
    (subject === "everyone" || parseDid(subject) && face)
  ) {
    if (subject === "everyone") {
      face = { name: "Everyone", initial: "*", ring: "", unfamiliar: false };
    }
    if (!face) return body;
    const badge = document.createElement("b");
    badge.setAttribute("aria-hidden", "true");
    if (face.ring) badge.style.background = face.ring;
    const initial = document.createElement("i");
    initial.textContent = face.initial || "?";
    badge.append(initial);
    const who = document.createElement("bdi");
    who.textContent = face.name || "Not known to you · " + subject.slice(-6);
    if (face.name && face.unfamiliar) {
      who.append(" · Not known to you · " + subject.slice(-6));
    }
    if (act === "take") {
      body.replaceChildren("Remove ", badge, who, " from ", place);
    } else if (ability) {
      body.replaceChildren(
        act === "invite" ? "Invite " : "Give access to ",
        badge,
        who,
        ` · ${ability} · `,
        place,
        " and everything already in it",
      );
    } else return body;
  } else return body;
  body.dataset.shown = "";
  return body;
}

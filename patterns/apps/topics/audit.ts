import type { Principal } from "@commonfabric/pattern-language";

/** The display name, authenticated issuer and time of a board action. */
export interface Audit {
  by: { kind: "agent"; name: string; principal: Principal };
  at: number;
}

/** Attaches the authenticated issuer to the supplied display name. */
export function audit(author: string, issuer: Principal, time: number): Audit {
  const name = author.trim();
  if (name === "") throw new Error("Enter a display name.");
  return { by: { kind: "agent", name, principal: issuer }, at: time };
}

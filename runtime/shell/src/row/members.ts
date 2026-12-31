/** Manages the reserved instance through reviewed owner operations. */

import {
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  lookupSettled,
  refusalMessage,
  spaceDigest,
  unknownOutcomeMessage,
} from "@commonfabric/lib-shell/row";
import {
  type Bytes,
  decodeRows,
  type Described,
  type EventOutcome,
  FrameReader,
  invitationKey,
  invitationParameters,
  inviteArguments,
  type Outcome,
  type ResultValue,
  type ReviewedVerb,
  type RowEdit,
  type SaveResult,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";

import { pagedRows, refusedView } from "../../../client/src/driver/mod.ts";
import { action, element } from "./controls.ts";
import type { PersonalDirectory } from "./directory.ts";
import { invitationClaims } from "./join-link.ts";
import { membershipSubject, singleton } from "./membership.ts";

const roles = ["sender", "reader", "writer", "owner"];

type Fields = Extract<RowEdit, { kind: "update" }>["fields"];

/** Compares two members by role, with owners first. */
function byRole(a: Fields, b: Fields) {
  const rank = (fields: Fields) => {
    const role = fields.get(2)?.value;
    return role?.kind === "enum" ? role.value : -1;
  };
  return rank(b) - rank(a);
}

/** Decodes an optional UTF-8 claim exactly as the issuer supplied it. */
function invitationName(value?: ResultValue) {
  if (value === undefined) return;
  if (value.kind !== "bytes") throw new Error("Invalid invitation name");
  return new TextDecoder("utf-8", { fatal: true, ignoreBOM: true }).decode(
    value.value,
  );
}

/** Reads terms without requesting a member-only description before redemption. */
export async function previewInvitation(
  { driver }: DeviceConnection,
  route: string | undefined,
  id: string,
  secret: Bytes,
) {
  const first = await driver.previewInvitation(
    route,
    invitationParameters(Uint8Array.fromHex(id), secret),
  );
  if (first.kind === "refusal") throw refusedView(first);
  if (first.kind !== "first") throw new Error("Missing invitation preview");
  const ids = new FrameReader(first.identifiers, "payload");
  if (ids.u32() !== first.subId) throw new Error("Wrong preview");
  const instance = ids.bytes(32).toHex();
  if (route !== undefined && route !== instance) {
    throw new Error("Wrong preview");
  }
  // Nonmembers receive only this fixed SHARE-11 projection.
  const description: Described = {
    kind: "described",
    seq: first.seq,
    requestId: first.requestId,
    lineage: "",
    planHash: ids.bytes(32).toHex(),
    exports: [{
      kind: "view",
      id: 5,
      name: "invitation",
      parameters: [],
      effects: [],
      requirements: [],
      work: {
        rowsReturned: true,
        changesSinceRead: false,
        relationsScanned: [],
        referenceHops: 0,
        otherSpaces: 0,
        firstResultRoundTrips: 1,
      },
      rows: {
        kind: "record",
        fields: ["bytes", "enum", "int", "bytes", "bytes", "bytes", "bytes"]
          .map((name, i) => ({
            id: i + 1,
            name: String(i + 1),
            label: "",
            optional: i >= 4,
            type: { kind: "scalar", name },
          })),
      },
    }],
  };
  const fields = singleton(decodeRows(first, first.subId, description));
  const note = fields.get(1)?.value,
    role = fields.get(2)?.value,
    expires = fields.get(3)?.value,
    issuer = fields.get(4)?.value,
    root = fields.get(5)?.value;
  if (
    note?.kind !== "bytes" || role?.kind !== "enum" ||
    ![1, 2, 3].includes(role.value) || expires?.kind !== "int" ||
    issuer?.kind !== "bytes"
  ) throw new Error("Invalid preview");
  return {
    instance,
    note: new TextDecoder().decode(note.value),
    role: roles[role.value],
    expires: expires.value,
    issuer: didFromDigest(issuer.value),
    spaceName: invitationName(fields.get(6)?.value),
    inviterName: invitationName(fields.get(7)?.value),
    rootLineage: root?.kind === "bytes" ? root.value.toHex() : "Empty space",
  };
}

/** Refuses to update the display until the server acknowledges the change. */
export function committed(outcome: EventOutcome | Outcome) {
  if (outcome.kind === "committed") return;
  if ("reason" in outcome) throw new Error(refusalMessage(outcome.reason));
  if (outcome.kind === "undisclosed") {
    throw new Error(
      "The server did not disclose whether the action took effect.",
    );
  }
  if (outcome.kind === "unknown") throw new Error(unknownOutcomeMessage);
  if (outcome.kind === "fault") {
    throw new Error("Something went wrong on this server.");
  }
  throw new Error(
    refusalMessage({
      class: outcome.kind === "busy"
        ? "unavailable"
        : outcome.kind === "plan-changed"
        ? "guard"
        : "not-found",
    }),
  );
}

/** Requires a successful installation before changing the displayed pattern. */
export function installed(result: SaveResult) {
  switch (result.kind) {
    case "accepted":
      return committed(result.outcome);
    case "fault":
      throw new Error("Something went wrong on this server.");
    case "rejected":
      throw new Error("The pattern could not be compiled.");
    case "mismatch":
      throw new Error(
        "The compiled pattern differs from the expected version.",
      );
    case "refused":
      throw new Error("The server declined this pattern update.");
    case "busy":
      throw new Error(refusalMessage({ class: "unavailable" }));
  }
}

/** Reports the creation reply, which has no further detail for a refusal. */
export function creationError(kind: "busy" | "refused") {
  return new Error(
    kind === "busy"
      ? refusalMessage({ class: "unavailable" })
      : "The server declined to create this space.",
  );
}

/** Reads every page in view order for a membership review. */
export async function* reviewRows(
  driver: DeviceConnection["driver"],
  description: Described,
  instance: string,
  view: number,
  parameters: Bytes = new Uint8Array(),
) {
  yield* pagedRows((cursor) =>
    lookupSettled(() =>
      driver.read(view, {
        parameters,
        instance,
        window: { count: 1024, cursor },
      }, description)
    )
  );
}

/** Identifies the issuer by the declared field name in the owner view. */
function followLabel(
  edit: Extract<RowEdit, { kind: "update" }>,
  owner: string,
) {
  const fields = new Map<string, ResultValue>();
  for (const column of edit.fields.values()) {
    if (column?.value) fields.set(column.field.name, column.value);
  }
  const issuer = fields.get("issuer") ?? fields.get("owner");
  if (issuer?.kind !== "bytes") throw new Error("Missing follow issuer");
  if (didFromDigest(issuer.value) !== owner) return;
  const active = fields.get("active"),
    withdrawn = fields.get("withdrawn"),
    holds = fields.get("holds"),
    status = fields.get("status") ?? fields.get("state");
  if (
    active?.kind === "bool" && !active.value ||
    withdrawn?.kind === "bool" && withdrawn.value ||
    holds?.kind === "bool" && !holds.value ||
    status?.kind === "text" &&
      ["unfollowed", "withdrawn", "suspended"].includes(
        status.value.toLowerCase(),
      )
  ) return;
  const lineage = fields.get("lineage"), publisher = fields.get("publisher");
  const source = fields.get("sourceSpace") ?? fields.get("source");
  const name = lineage?.kind === "bytes" && lineage.value.length
    ? "Lineage " + lineage.value.toHex()
    : "Standing follow";
  const parts = [name];
  if (source?.kind === "bytes" && source.value.length) {
    parts.push("Source " + didFromDigest(source.value));
  }
  if (publisher?.kind === "bytes" && publisher.value.length) {
    parts.push("Publisher " + didFromDigest(publisher.value));
  }
  return parts.join(" · ");
}

/** Checks the current role even for a grant to an existing owner. */
export async function reviewMembership(
  driver: DeviceConnection["driver"],
  description: Described,
  instance: string,
  name: string,
  next?: string,
  expectedRole?: string,
) {
  const details = [name];
  let current: string | undefined;
  for await (const row of reviewRows(driver, description, instance, 3)) {
    const subject = row.fields.get(1)?.value, role = row.fields.get(2)?.value;
    if (subject?.kind !== "bytes" || role?.kind !== "enum") {
      throw new Error("Invalid member");
    }
    if (membershipSubject(subject.value) !== name) continue;
    current = roles[role.value];
    details.push("Current role: " + current);
    break;
  }
  if (expectedRole !== undefined && current !== expectedRole) {
    throw new Error("Membership changed. Review the action again.");
  }
  details.push(next ? "New role: " + next : "Remove membership");
  if (current === "owner") {
    const view = description.exports.find((e) =>
      e.kind !== "verb" && e.name === "follows"
    );
    const labels = [];
    if (view) {
      for await (
        const row of reviewRows(driver, description, instance, view.id)
      ) {
        const label = followLabel(row, name);
        if (label) labels.push(label);
      }
    }
    if (labels.length) {
      details.push(
        "These follows will continue running after this owner leaves or is demoted unless an owner unfollows them.",
      );
      for (const label of labels) details.push("• " + label);
    } else if (view) {
      details.push("No active follows recorded by this owner.");
    } else {
      details.push(
        "This space does not list follows. Any active follows continue unless an owner unfollows them.",
      );
    }
  }
  return details.join("\n");
}

/** Shows owner-only member and invitation lists with the corresponding actions. */
export async function membersPanel(
  panel: HTMLElement,
  device: DeviceIdentity,
  connection: DeviceConnection,
  did: string,
  directory: (principal: string) => Promise<PersonalDirectory>,
) {
  const { driver } = connection;
  const instance = await driver.spaceInstance();
  const space = spaceDigest(did);
  const refresh = () => membersPanel(panel, device, connection, did, directory);
  const description = await driver.describe(instance);
  async function review(verbId: ReviewedVerb, args: Bytes, details: string) {
    const action = await device.reviewSpace(
      {
        space,
        verbId,
        arguments: args,
      },
      () => details,
    );
    committed(await driver.invokeReviewed(action));
  }
  panel.replaceChildren(element("h2", "Members"));
  if (!description.exports.some((e) => e.name === "members")) {
    panel.append(element("p", "Only owners can manage membership."));
    return;
  }
  /** Reads one page. Sorts it only if it is the whole list. */
  async function listing(
    view: number,
    order?: (a: Fields, b: Fields) => number,
  ) {
    const rows = await driver.read(view, {
      instance,
      window: { count: 1024, cursor: new Uint8Array() },
    }, description);
    if (rows.hasMore) {
      panel.append(element("p", "Showing the first 1,024 entries."));
    }
    const fields = rows.edits.filter((r) => r.kind === "update")
      .map((r) => r.fields);
    return order && !rows.hasMore ? fields.toSorted(order) : fields;
  }

  const membershipReview = (name: string, next?: string) =>
    reviewMembership(driver, description, instance, name, next);

  for (const fields of await listing(3, byRole)) {
    const subject = fields.get(1)?.value, role = fields.get(2)?.value;
    if (subject?.kind !== "bytes" || role?.kind !== "enum") {
      throw new Error("Invalid member");
    }
    const name = membershipSubject(subject.value);
    if (name === undefined) {
      panel.append(element("p", "Group"));
      continue;
    }
    const label = name === "everyone" ? "Everyone" : name;
    const line = element("p");
    line.className = "member";
    line.append(element("span", label + " · " + roles[role.value]));
    action(line, "Revoke", async () => {
      await review(
        spaceVerbs.revoke,
        spaceArguments(new Map([[1, subject]])),
        await membershipReview(name),
      );
      await refresh();
    });
    panel.append(line);
  }
  const person = element("input");
  person.placeholder = "Principal DID";
  person.setAttribute("aria-label", "Principal DID");
  const role = element("select");
  role.setAttribute("aria-label", "Role");
  role.add(new Option("Reader", "1"));
  role.add(new Option("Writer", "2"));
  role.add(new Option("Owner", "3"));
  const grant = element("div");
  grant.className = "grant";
  grant.append(person, role);
  panel.append(grant);
  const warning = "Recipients can read everything available to space members.";
  action(grant, "Grant", async () => {
    const principal = person.value.trim();
    const value = Number(role.value);
    await review(
      spaceVerbs.grant,
      spaceArguments(
        new Map<number, ResultValue>([
          [1, {
            kind: "bytes",
            value: Uint8Array.fromHex(spaceDigest(principal)),
          }],
          [2, { kind: "enum", value }],
        ]),
      ),
      [await membershipReview(principal, roles[value]), warning].join("\n"),
    );
    await refresh();
  });
  panel.append(element("h2", "Invitations"));
  for (const fields of await listing(6)) {
    const id = fields.get(1)?.value,
      state = fields.get(2)?.value,
      remaining = fields.get(3)?.value,
      role = fields.get(4)?.value,
      recipient = fields.get(5)?.value,
      note = fields.get(6)?.value,
      expires = fields.get(7)?.value,
      issuer = fields.get(8)?.value;
    if (
      id?.kind !== "bytes" || remaining?.kind !== "int" ||
      state?.kind !== "enum" || role?.kind !== "enum" ||
      expires?.kind !== "int" ||
      issuer?.kind !== "bytes" || note?.kind !== "bytes"
    ) throw new Error("Invalid invitation");
    const text = new TextDecoder().decode(note.value);
    const addressee = recipient?.kind === "bytes"
      ? didFromDigest(recipient.value)
      : undefined;
    const line = element(
      "p",
      [
        text,
        id.value.toHex(),
        ["Active", "Expired", "Spent", "Withdrawn"][state.value],
        roles[role.value],
        remaining.value + " uses left",
        "Expires " + new Date(Number(expires.value)).toISOString(),
        "From " + didFromDigest(issuer.value),
        ...invitationClaims({
          spaceName: invitationName(fields.get(11)?.value),
          inviterName: invitationName(fields.get(12)?.value),
        }),
        addressee ?? "Anyone with this link",
      ].join(" · ") + " ",
    );
    panel.append(line);
    if (state.value !== 0) continue;
    if (addressee) {
      action(line, "Send offer", async () => {
        try {
          const recipient = await directory(addressee);
          await recipient.offer(did, instance, id.value.toHex(), text);
          line.append(" Offer delivered.");
        } catch {
          line.append(
            " Could not deliver the offer. You can make a single-use link instead.",
          );
        }
      });
    }
    action(line, "Withdraw", async () => {
      committed(
        await driver.call(spaceVerbs.withdraw, invitationKey(id.value), {
          instance,
        }),
      );
      await refresh();
    });
  }
  const fields = element("div");
  fields.className = "invite";

  function field(name: string, placeholder = "Optional") {
    const label = element("label", name);
    const input = element("input");
    input.placeholder = placeholder;
    label.append(input);
    fields.append(label);
    return input;
  }

  const note = field("Invitation note");
  note.maxLength = 500;
  const spaceName = field("Space name");
  const inviterName = field("Inviter name");
  const minutes = field("Lifetime in minutes", "60");
  minutes.type = "number";
  minutes.min = "0";
  minutes.step = "any";
  minutes.value = "60";
  panel.append(fields);
  const issue = async (addressed: boolean) => {
    const principal = addressed ? person.value.trim() : "";
    const addressee = addressed ? spaceDigest(principal) : undefined;
    const id = crypto.getRandomValues(new Uint8Array(16));
    const secret = addressed
      ? undefined
      : crypto.getRandomValues(new Uint8Array(32));
    const lifetime = minutes.valueAsNumber;
    const ms = Math.round(lifetime * 60_000);
    if (
      !Number.isFinite(lifetime) || lifetime <= 0 ||
      !Number.isSafeInteger(ms) || ms < 1
    ) {
      throw new Error("Enter a positive invitation lifetime in minutes.");
    }
    const expiresAtMs = BigInt(Date.now()) + BigInt(ms);
    const value = Number(role.value);
    if (value !== 1 && value !== 2 && value !== 3) {
      throw new Error("Invalid invitation role");
    }
    const text = note.value;
    const claims = {
      spaceName: spaceName.value || undefined,
      inviterName: inviterName.value || undefined,
    };
    const args = inviteArguments({
      ...claims,
      id,
      role: value,
      addressee,
      secret,
      uses: 1,
      note: text,
      expiresAtMs,
    });
    try {
      await review(
        spaceVerbs.invite,
        args,
        [
          principal || "Anyone with this link",
          roles[value],
          "One use",
          "Expires " + new Date(Number(expiresAtMs)).toISOString(),
          text,
          ...invitationClaims(claims),
          warning,
        ].join("\n"),
      );
      await refresh();
      if (secret) {
        const link = new URL("/join", location.origin);
        link.searchParams.set("address", `cf://${location.host}/${did}/~space`);
        link.searchParams.set("invite", id.toHex());
        link.searchParams.set("instance", instance);
        link.hash = secret.toBase64({
          alphabet: "base64url",
          omitPadding: true,
        });
        const input = element("input");
        input.readOnly = true;
        input.value = link.href;
        input.setAttribute("aria-label", "Single-use link");
        panel.append(input);
        input.select();
      }
    } finally {
      args.fill(0);
      secret?.fill(0);
    }
  };
  const actions = element("div");
  actions.className = "invite";
  action(actions, "Create addressed invitation", () => issue(true));
  action(actions, "Make single-use link", () => issue(false));
  panel.append(actions);
}

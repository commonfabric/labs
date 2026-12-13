/** Manages the reserved instance through reviewed owner operations. */

import {
  type DeviceConnection,
  type DeviceIdentity,
  didFromDigest,
  spaceDigest,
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
  type ResultValue,
  type ReviewedVerb,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/row-client/protocol";

import { action, element } from "./controls.ts";
import type { PersonalDirectory } from "./directory.ts";
import { singleton } from "./membership.ts";

const roles = ["sender", "reader", "writer", "owner"];

/** Reads terms without requesting a member-only description before redemption. */
export async function previewInvitation(
  { driver }: DeviceConnection,
  instance: string,
  id: string,
  secret: Bytes,
) {
  const first = await driver.subscribe(1, undefined, {
    view: 5,
    instance,
    once: true,
    parameters: invitationParameters(Uint8Array.fromHex(id), secret),
  });
  if (first.kind !== "first") throw new Error("Invitation unavailable");
  const ids = new FrameReader(first.identifiers, "payload");
  if (ids.u32() !== 1 || ids.bytes(32).toHex() !== instance) {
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
        fields: ["bytes", "enum", "int", "bytes", "bytes"].map((name, i) => ({
          id: i + 1,
          name: String(i + 1),
          label: "",
          optional: i === 4,
          type: { kind: "scalar", name },
        })),
      },
    }],
  };
  const fields = singleton(decodeRows(first, 1, description));
  const note = fields.get(1)?.value,
    role = fields.get(2)?.value,
    expires = fields.get(3)?.value,
    issuer = fields.get(4)?.value,
    root = fields.get(5)?.value;
  if (
    note?.kind !== "bytes" || role?.kind !== "enum" ||
    ![1, 2].includes(role.value) || expires?.kind !== "int" ||
    issuer?.kind !== "bytes"
  ) throw new Error("Invalid preview");
  return {
    note: new TextDecoder().decode(note.value),
    role: roles[role.value],
    expires: expires.value,
    issuer: didFromDigest(issuer.value),
    rootLineage: root?.kind === "bytes" ? root.value.toHex() : "Empty space",
  };
}

/** Refuses to update the display until the server acknowledges the change. */
export function committed(outcome: EventOutcome) {
  if (outcome.kind !== "committed") {
    throw new Error("Space action " + outcome.kind);
  }
}

/** Shows owner-only member and invitation lists with the corresponding actions. */
export async function membersPanel(
  panel: HTMLElement,
  device: DeviceIdentity,
  connection: DeviceConnection,
  did: string,
  directory: (principal: string) => Promise<PersonalDirectory>,
) {
  const { driver, exchange, nextRequest } = connection;
  const instance = await driver.spaceInstance();
  const space = spaceDigest(did);
  const refresh = () => membersPanel(panel, device, connection, did, directory);
  const description = await driver.describe(instance);
  async function review(verbId: ReviewedVerb, args: Bytes, details: string) {
    const { evidence } = await device.reviewSpace(
      {
        space,
        verbId,
        arguments: args,
        requestId: nextRequest(),
      },
      () => details,
      exchange,
    );
    committed(await driver.call(verbId, args, { instance, evidence }));
  }
  panel.replaceChildren(element("h2", "Members"));
  if (!description.exports.some((e) => e.name === "members")) {
    panel.append(element("p", "Only owners can manage membership."));
    return;
  }
  async function listing(view: number) {
    const rows = await driver.read(view, {
      instance,
      window: { count: 1024, cursor: new Uint8Array() },
    }, description);
    if (rows.hasMore) {
      panel.append(element("p", "Showing the first 1,024 entries."));
    }
    return rows.edits.filter((r) => r.kind === "update").map((r) => r.fields);
  }
  for (const fields of await listing(3)) {
    const subject = fields.get(1)?.value, role = fields.get(2)?.value;
    if (subject?.kind !== "bytes" || role?.kind !== "enum") {
      throw new Error("Invalid member");
    }
    const name = subject.value.length
      ? didFromDigest(subject.value)
      : "Everyone";
    const line = element("p", name + " · " + roles[role.value] + " ");
    action(line, "Revoke", async () => {
      await review(
        spaceVerbs.revoke,
        spaceArguments(new Map([[1, subject]])),
        name,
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
  panel.append(person, role);
  const warning = "Recipients can read everything available to space members.";
  action(panel, "Grant", async () => {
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
      [principal, roles[value], warning].join("\n"),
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
  const note = element("input");
  note.placeholder = "Invitation note";
  note.setAttribute("aria-label", "Invitation note");
  note.maxLength = 500;
  const minutes = element("input");
  minutes.type = "number";
  minutes.min = "1";
  minutes.value = "60";
  minutes.setAttribute("aria-label", "Lifetime in minutes");
  panel.append(note, minutes, " minutes ");
  const issue = async (addressed: boolean) => {
    const principal = addressed ? person.value.trim() : "";
    const addressee = addressed ? spaceDigest(principal) : undefined;
    const id = crypto.getRandomValues(new Uint8Array(16));
    const secret = addressed
      ? undefined
      : crypto.getRandomValues(new Uint8Array(32));
    const expiresAtMs = BigInt(Date.now() + minutes.valueAsNumber * 60000);
    const value = role.value === "2" ? 2 : 1;
    const text = note.value;
    const args = inviteArguments({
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
          warning,
        ].join("\n"),
      );
      await refresh();
      if (secret) {
        const link = new URL("/row/join", location.origin);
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
  action(panel, "Create addressed invitation", () => issue(true));
  action(panel, "Make single-use link", () => issue(false));
}

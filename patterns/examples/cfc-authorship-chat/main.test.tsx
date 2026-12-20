/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Authorship follows the stored message and its displayed text. */

import { control, test } from "@commonfabric/pattern-language/test";

import Chat from "./main.tsx";

/** The signer matches only the first claim. */
export const claims =
  test("Alice signs two messages and Casey's import stays unsigned", (t) => {
    const alice = t.owner("alice");
    const bob = t.writer("bob");
    const casey = t.reader("casey");
    const page = Chat({
      alice,
      bob,
      casey,
      verifiedMessage: {
        id: "",
        channel: "",
        sender: { id: alice, name: "", avatar: "https://example.com/blank" },
        body: "",
      },
      forgedMessage: {
        id: "",
        channel: "",
        sender: { id: bob, name: "", avatar: "https://example.com/blank" },
        body: "",
      },
      unsignedMessage: {
        id: "msg-unsigned",
        channel: "Imported ticket thread",
        sender: {
          id: casey,
          name: "Casey Morgan",
          avatar:
            "https://images.unsplash.com/photo-1507003211169-0a1dd7228f2d?w=96&h=96&fit=crop",
        },
        body:
          "This imported comment has no persisted authorship integrity yet, so it stays uncertified.",
      },
    });
    return [
      alice.sends(page.write, undefined),
      alice.sees(page.name, "CFC authorship chat demo"),
      alice.sees(page.verifiedAuthor, "Alice Nguyen"),
      alice.sees(page.forgedClaim, "Bob Patel"),
      alice.sees(page.unsignedState, "Casey Morgan"),
      alice.sees(
        control("group", "verified")["data-authorship-surface"],
        "verified",
      ),
      alice.sees(
        control("group", "verified").requiredTextIntegrity,
        ({ read }) => ({ kind: "authored-by", subject: read(page.alice) }),
      ),
      alice.sees(control("group", "verified").verifyTextIntegrity, true),
      alice.sees(control("group", "verified").allowLiteralText, false),
      alice.sees(
        control("region", "verified card")["data-authorship-card"],
        "verified",
      ),
      alice.sees(
        control("region", "verified card").textContent,
        "Project chatAlice NguyenI reviewed the launch copy and signed off on the customer-facing wording.",
      ),
      alice.sees(
        control("group", "verified").textContent,
        "Alice NguyenI reviewed the launch copy and signed off on the customer-facing wording.",
      ),
      alice.sees(control("group", "verified").authorshipState, "verified"),
      alice.sees(
        control("note", "verified channel").textContent,
        "Project chat",
      ),
      alice.sees(
        control("group", "forged")["data-authorship-surface"],
        "forged",
      ),
      alice.sees(
        control("group", "forged").requiredTextIntegrity,
        ({ read }) => ({ kind: "authored-by", subject: read(page.bob) }),
      ),
      alice.sees(control("group", "forged").verifyTextIntegrity, true),
      alice.sees(control("group", "forged").allowLiteralText, false),
      alice.sees(
        control("region", "forged card")["data-authorship-card"],
        "forged",
      ),
      alice.sees(
        control("region", "forged card").textContent,
        "Project chatBob PatelI definitely authored Alice's approval, and the UI should not certify this claim.",
      ),
      alice.sees(
        control("group", "forged").textContent,
        "Bob PatelI definitely authored Alice's approval, and the UI should not certify this claim.",
      ),
      alice.sees(control("group", "forged").authorshipState, "unverified"),
      alice.sees(control("note", "forged channel").textContent, "Project chat"),
      alice.sees(
        control("group", "unsigned")["data-authorship-surface"],
        "unsigned",
      ),
      alice.sees(
        control("group", "unsigned").requiredTextIntegrity,
        ({ read }) => ({ kind: "authored-by", subject: read(page.casey) }),
      ),
      alice.sees(control("group", "unsigned").verifyTextIntegrity, true),
      alice.sees(control("group", "unsigned").allowLiteralText, false),
      alice.sees(
        control("region", "unsigned card")["data-authorship-card"],
        "unsigned",
      ),
      alice.sees(
        control("region", "unsigned card").textContent,
        "Imported ticket threadCasey MorganThis imported comment has no persisted authorship integrity yet, so it stays uncertified.",
      ),
      alice.sees(
        control("group", "unsigned").textContent,
        "Casey MorganThis imported comment has no persisted authorship integrity yet, so it stays uncertified.",
      ),
      alice.sees(control("group", "unsigned").authorshipState, "unknown"),
      alice.sees(
        control("note", "unsigned channel").textContent,
        "Imported ticket thread",
      ),
      casey.sees(control("group", "verified").authorshipState, "verified"),
      bob.sees(control("group", "forged").authorshipState, "unverified"),
    ];
  });

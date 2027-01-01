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
        sender: { id: alice, name: "" },
        body: "",
      },
      forgedMessage: {
        id: "",
        channel: "",
        sender: { id: bob, name: "" },
        body: "",
      },
      unsignedMessage: {
        id: "msg-unsigned",
        channel: "Imported ticket thread",
        sender: {
          id: casey,
          name: "Casey Morgan",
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
      alice.sees(control("note", "verified").textContent, "You"),
      alice.sees(control("note", "forged").textContent, "You"),
      alice.sees(control("note", "unsigned").textContent, "Unknown author"),
      bob.sees(
        control("note", "forged").textContent,
        (name) => name !== "You" && name !== "Unknown author",
      ),
      casey.sees(
        control("note", "verified").textContent,
        (name) => name !== "You" && name !== "Unknown author",
      ),
    ];
  });

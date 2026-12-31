// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Two messages by Alice and one unsigned import make three different claims. */

import {
  type AuthoredByCurrentUser,
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
  UI,
  type WriteAuthorizedBy,
} from "@commonfabric/pattern-language";

type Message = {
  id: string;
  channel: string;
  sender: { id: Principal; name: string };
  body: string;
};
type Authored = AuthoredByCurrentUser<WriteAuthorizedBy<Message, typeof write>>;
type SignedText = AuthoredByCurrentUser<
  WriteAuthorizedBy<Default<string, "">, typeof write>
>;
type State = {
  verifiedName: SignedText;
  verifiedBody: SignedText;
  forgedName: SignedText;
  forgedBody: SignedText;
  alice: Principal;
  bob: Principal;
  casey: Principal;
  verifiedMessage: Authored;
  forgedMessage: Authored;
  unsignedMessage: Message;
};

type Publication = {
  bob: Principal;
  alice: Principal;
  verifiedMessage: Message;
  verifiedName: string;
  verifiedBody: string;
  forgedMessage: Message;
  forgedName: string;
  forgedBody: string;
};

// A field projection has its own label. Sign the record and the two
// displayed fields together. The badge names the author of the body.
const write = handler<void, Publication>((_, s, ctx) => {
  if (ctx.issuer !== s.alice) return;
  const verified = {
    id: "msg-verified",
    channel: "Project chat",
    sender: {
      id: s.alice,
      name: "Alice Nguyen",
    },
    body:
      "I reviewed the launch copy and signed off on the customer-facing wording.",
  };
  const forged = {
    id: "msg-forged",
    channel: "Project chat",
    sender: {
      id: s.bob,
      name: "Bob Patel",
    },
    body:
      "I definitely authored Alice's approval, and the UI should not certify this claim.",
  };
  s.verifiedMessage = verified;
  s.verifiedName = verified.sender.name;
  s.verifiedBody = verified.body;
  s.forgedMessage = forged;
  s.forgedName = forged.sender.name;
  s.forgedBody = forged.body;
});

export default pattern((s: PatternState<State>) => ({
  name: "CFC authorship chat demo",
  write: write(s),
  verifiedAuthor: s.verifiedMessage.sender.name,
  forgedClaim: s.forgedMessage.sender.name,
  unsignedState: s.unsignedMessage.sender.name,
  alice: s.alice,
  bob: s.bob,
  casey: s.casey,
  [UI]: (
    <cf-screen title="CFC authorship chat demo">
      <cf-vstack gap="4">
        <h2>Verified authorship for user content</h2>
        <cf-card
          role="region"
          aria-label="verified card"
          data-authorship-card="verified"
        >
          <div slot="content">
            <span role="note" aria-label="verified channel">
              {s.verifiedMessage.channel}
            </span>
            <strong>{s.verifiedName}</strong>
            <cf-author
              role="note"
              aria-label="verified"
              $value={s.verifiedBody}
            />
            <p>{s.verifiedBody}</p>
          </div>
        </cf-card>
        <cf-card
          role="region"
          aria-label="forged card"
          data-authorship-card="forged"
        >
          <div slot="content">
            <span role="note" aria-label="forged channel">
              {s.forgedMessage.channel}
            </span>
            <strong>{s.forgedName}</strong>
            <cf-author role="note" aria-label="forged" $value={s.forgedBody} />
            <p>{s.forgedBody}</p>
          </div>
        </cf-card>
        <cf-card
          role="region"
          aria-label="unsigned card"
          data-authorship-card="unsigned"
        >
          <div slot="content">
            <span role="note" aria-label="unsigned channel">
              {s.unsignedMessage.channel}
            </span>
            <strong>{s.unsignedMessage.sender.name}</strong>
            <cf-author
              role="note"
              aria-label="unsigned"
              $value={s.unsignedMessage.body}
            />
            <p>{s.unsignedMessage.body}</p>
          </div>
        </cf-card>
      </cf-vstack>
    </cf-screen>
  ),
}));

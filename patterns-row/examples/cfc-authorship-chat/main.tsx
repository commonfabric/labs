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
  sender: { id: Principal; name: string; avatar: string };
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
// displayed fields together so the badge checks all three.
const write = handler<void, Publication>((_, s, ctx) => {
  if (ctx.issuer !== s.alice) return;
  const verified = {
    id: "msg-verified",
    channel: "Project chat",
    sender: {
      id: s.alice,
      name: "Alice Nguyen",
      avatar:
        "https://images.unsplash.com/photo-1494790108377-be9c29b29330?w=96&h=96&fit=crop",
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
      avatar:
        "https://images.unsplash.com/photo-1500648767791-00dcc994a43e?w=96&h=96&fit=crop",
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
            <cf-cfc-authorship
              role="group"
              aria-label="verified"
              data-authorship-surface="verified"
              $value={s.verifiedMessage}
              author={s.verifiedMessage.sender.id}
              avatar={s.verifiedMessage.sender.avatar}
              verifyTextIntegrity
              allowLiteralText={false}
              requiredTextIntegrity={{
                kind: "authored-by",
                subject: s.verifiedMessage.sender.id,
              }}
            >
              <strong>{s.verifiedName}</strong>
              <p>{s.verifiedBody}</p>
            </cf-cfc-authorship>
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
            <cf-cfc-authorship
              role="group"
              aria-label="forged"
              data-authorship-surface="forged"
              $value={s.forgedMessage}
              author={s.forgedMessage.sender.id}
              avatar={s.forgedMessage.sender.avatar}
              verifyTextIntegrity
              allowLiteralText={false}
              requiredTextIntegrity={{
                kind: "authored-by",
                subject: s.forgedMessage.sender.id,
              }}
            >
              <strong>{s.forgedName}</strong>
              <p>{s.forgedBody}</p>
            </cf-cfc-authorship>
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
            <cf-cfc-authorship
              role="group"
              aria-label="unsigned"
              data-authorship-surface="unsigned"
              $value={s.unsignedMessage}
              author={s.unsignedMessage.sender.id}
              avatar={s.unsignedMessage.sender.avatar}
              verifyTextIntegrity
              allowLiteralText={false}
              requiredTextIntegrity={{
                kind: "authored-by",
                subject: s.unsignedMessage.sender.id,
              }}
            >
              <strong>{s.unsignedMessage.sender.name}</strong>
              <p>{s.unsignedMessage.body}</p>
            </cf-cfc-authorship>
          </div>
        </cf-card>
      </cf-vstack>
    </cf-screen>
  ),
}));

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
  type Verb,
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
/** A message that `write` signed, with the author that it claims. */
type Signed = {
  claim: string;
  message: Authored;
  name: SignedText;
  body: SignedText;
};
type State = {
  alice: Principal;
  bob: Principal;
  casey: Principal;
  signed: Default<Signed[], []>;
  unsignedMessage: Message;
};

// A field projection has its own label. Sign the record and the two
// displayed fields together so the badge checks all three.
const write: (s: State) => Verb<void> = handler<void, State>((_, s, ctx) => {
  if (ctx.issuer !== s.alice || s.signed.length > 0) return;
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
  s.signed.push({
    claim: "verified",
    message: verified,
    name: verified.sender.name,
    body: verified.body,
  });
  s.signed.push({
    claim: "forged",
    message: forged,
    name: forged.sender.name,
    body: forged.body,
  });
});

export default pattern((s: PatternState<State>) => ({
  name: "CFC authorship chat demo",
  write: write(s),
  claimedAuthors: s.signed.map((m) => m.message.sender.name),
  unsignedState: s.unsignedMessage.sender.name,
  alice: s.alice,
  bob: s.bob,
  casey: s.casey,
  [UI]: (
    <cf-screen title="CFC authorship chat demo">
      <cf-vstack gap="4">
        <h2>Verified authorship for user content</h2>
        {s.signed.map((m) => (
          <cf-card
            role="region"
            aria-label={`${m.claim} card`}
            data-authorship-card={m.claim}
          >
            <div slot="content">
              <span role="note" aria-label={`${m.claim} channel`}>
                {m.message.channel}
              </span>
              <cf-cfc-authorship
                role="group"
                aria-label={m.claim}
                data-authorship-surface={m.claim}
                $value={m.message}
                author={m.message.sender.id}
                avatar={m.message.sender.avatar}
                verifyTextIntegrity
                allowLiteralText={false}
                requiredTextIntegrity={{
                  kind: "authored-by",
                  subject: m.message.sender.id,
                }}
              >
                <strong>{m.name}</strong>
                <p>{m.body}</p>
              </cf-cfc-authorship>
            </div>
          </cf-card>
        ))}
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

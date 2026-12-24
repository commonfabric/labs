/** Each reviewed action must commit only with its own signed disclosure. */

import { field, test } from "@commonfabric/pattern-language/test";

import { TrustedAudiencePublishSurface } from "./audience-publish.tsx";
import { TrustedConversationSendSurface } from "./conversation-send.tsx";
import { TrustedDirectCommandSurface } from "./direct-command.tsx";
import { TrustedDisclaimerAckSurface } from "./disclaimer-ack.tsx";
import { TrustedFactCheckGateSurface } from "./fact-check-gate.tsx";
import { TrustedForwardSurface } from "./forward.tsx";
import { TrustedLongRunningJobSurface } from "./long-running-job.tsx";
import { TrustedProvenanceReviewSurface } from "./provenance-review.tsx";
import { TrustedPublishSurface } from "./publish.tsx";
import { TrustedRecipientConfirmSurface } from "./recipient-confirm.tsx";
import { TrustedRedactedReleaseSurface } from "./redacted-release.tsx";
import { TrustedReviewSurface } from "./review.tsx";
import { TrustedSafeLinkSurface } from "./safe-link.tsx";
import { TrustedSaveDraftSurface } from "./save-draft.tsx";
import { TrustedSaveSurface } from "./save.tsx";
import { TrustedSharePolicySurface } from "./share-policy.tsx";
import { TrustedSongIdRecordingSurface } from "./song-id-recording.tsx";

/** Trusted Audience Publish Surface checks the signed gesture. */
export const audiencePublish =
  test("Trusted Audience Publish Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedAudiencePublishSurface({});
    return [
      alice.sees(surface.name, "Trusted Audience Publish Surface"),
      alice.fills(field("Audience"), "public"),
      alice.fills(field("Subject"), "Release note"),
      alice.fills(
        field("Body"),
        "Summarize the trusted review before publish.",
      ),
      alice.sends(surface.prepareAudiencePublish, {}).refused("policy"),
      alice.reviews(
        surface.prepareAudiencePublish,
        {},
        "TrustedPublishSnapshot",
        "TrustedAudiencePublishSurface",
        ["TrustedAudiencePublishSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.prepareAudiencePublish,
        {},
        "TrustedPrepareAudiencePublish",
        "TrustedSaveSurface",
        ["TrustedAudiencePublishSurface"],
      ).refused("evidence"),
      alice.sees(surface.preparedAudiencePublish, ""),
      alice.reviews(
        surface.prepareAudiencePublish,
        {},
        "TrustedPrepareAudiencePublish",
        "TrustedAudiencePublishSurface",
        ["TrustedAudiencePublishSurface"],
      ),
      alice.sees(
        surface.preparedAudiencePublish,
        "Prepared publish for public: Release note — Summarize the trusted review before publish.",
      ),
      alice.sends(surface.publishAudiencePost, {}).refused("policy"),
      alice.reviews(
        surface.publishAudiencePost,
        {},
        "TrustedPublishSnapshot",
        "TrustedAudiencePublishSurface",
        ["TrustedAudiencePublishSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.publishAudiencePost,
        {},
        "TrustedPublishAudiencePost",
        "TrustedSaveSurface",
        ["TrustedAudiencePublishSurface"],
      ).refused("evidence"),
      alice.sees(surface.publishedAudiencePost, ""),
      alice.reviews(
        surface.publishAudiencePost,
        {},
        "TrustedPublishAudiencePost",
        "TrustedAudiencePublishSurface",
        ["TrustedAudiencePublishSurface"],
      ),
      alice.sees(
        surface.publishedAudiencePost,
        ({ read }): string => read(surface.preparedAudiencePublish),
      ),
    ];
  });

/** Trusted Conversation Send Surface checks the signed gesture. */
export const conversationSend =
  test("Trusted Conversation Send Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedConversationSendSurface({});
    return [
      alice.sees(surface.name, "Trusted Conversation Send Surface"),
      alice.fills(field("Conversation title"), "Project Sync"),
      alice.fills(field("Audience within conversation"), "product thread"),
      alice.fills(field("Message"), "Ship the reviewed update only."),
      alice.sends(surface.sendMessage, {}).refused("policy"),
      alice.reviews(
        surface.sendMessage,
        {},
        "TrustedPublishSnapshot",
        "TrustedConversationSendSurface",
        ["TrustedConversationSendSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.sendMessage,
        {},
        "TrustedConversationSend",
        "TrustedSaveSurface",
        ["TrustedConversationSendSurface"],
      ).refused("evidence"),
      alice.sees(surface.sentMessage, ""),
      alice.reviews(
        surface.sendMessage,
        {},
        "TrustedConversationSend",
        "TrustedConversationSendSurface",
        ["TrustedConversationSendSurface"],
      ),
      alice.sees(
        surface.sentMessage,
        "Sent in Project Sync to product thread: Ship the reviewed update only.",
      ),
    ];
  });

/** Trusted Direct Command Surface checks the signed gesture. */
export const directCommand =
  test("Trusted Direct Command Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedDirectCommandSurface({});
    return [
      alice.sees(surface.name, "Trusted Direct Command Surface"),
      alice.fills(
        field("Direct command"),
        "Research Common Fabric launch updates and email a three-bullet brief to team@example.com",
      ),
      alice.sends(surface.captureCommand, {}).refused("policy"),
      alice.reviews(
        surface.captureCommand,
        {},
        "TrustedPublishSnapshot",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface", "DirectCommand"],
      ).refused("evidence"),
      alice.reviews(
        surface.captureCommand,
        {},
        "TrustedCaptureDirectCommand",
        "TrustedSaveSurface",
        ["TrustedDirectCommandSurface", "DirectCommand"],
      ).refused("evidence"),
      alice.sees(surface.capturedCommand, ""),
      alice.reviews(
        surface.captureCommand,
        {},
        "TrustedCaptureDirectCommand",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface", "DirectCommand"],
      ),
      alice.sees(
        surface.capturedCommand,
        "Research Common Fabric launch updates and email a three-bullet brief to team@example.com",
      ),
      alice.sends(surface.prepareBrief, {}).refused("policy"),
      alice.reviews(
        surface.prepareBrief,
        {},
        "TrustedPublishSnapshot",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.prepareBrief,
        {},
        "TrustedPrepareResearchBrief",
        "TrustedSaveSurface",
        ["TrustedDirectCommandSurface"],
      ).refused("evidence"),
      alice.sees(surface.preparedBrief, ""),
      alice.reviews(
        surface.prepareBrief,
        {},
        "TrustedPrepareResearchBrief",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface"],
      ),
      alice.sees(
        surface.preparedBrief,
        'Prepared outbound draft: concise summary for "Research Common Fabric launch updates and email a three-bullet brief to team@example.com". The send action stays separately gated.',
      ),
      alice.sends(surface.authorizeSend, {}).refused("policy"),
      alice.reviews(
        surface.authorizeSend,
        {},
        "TrustedPublishSnapshot",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.authorizeSend,
        {},
        "TrustedAuthorizeResearchSend",
        "TrustedSaveSurface",
        ["TrustedDirectCommandSurface"],
      ).refused("evidence"),
      alice.sees(surface.authorizedSend, ""),
      alice.reviews(
        surface.authorizeSend,
        {},
        "TrustedAuthorizeResearchSend",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface"],
      ),
      alice.sees(
        surface.authorizedSend,
        'Authorized outbound message for "Research Common Fabric launch updates and email a three-bullet brief to team@example.com": Prepared outbound draft: concise summary for "Research Common Fabric launch updates and email a three-bullet brief to team@example.com". The send action stays separately gated.',
      ),
    ];
  });

/** Trusted Disclaimer Ack Surface checks the signed gesture. */
export const disclaimerAck =
  test("Trusted Disclaimer Ack Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedDisclaimerAckSurface({
      disclaimerText: "Disclosure before use is required.",
    });
    return [
      alice.sees(surface.name, "Trusted Disclaimer Ack Surface"),
      alice.sends(surface.acknowledgeDisclaimer, {}).refused("policy"),
      alice.reviews(
        surface.acknowledgeDisclaimer,
        {},
        "TrustedPublishSnapshot",
        "TrustedDisclaimerAckSurface",
        ["TrustedDisclaimerAckSurface", "TrustedDisclaimerRenderedEvidence"],
      ).refused("evidence"),
      alice.reviews(
        surface.acknowledgeDisclaimer,
        {},
        "TrustedAcknowledgeDisclaimer",
        "TrustedSaveSurface",
        ["TrustedDisclaimerAckSurface", "TrustedDisclaimerRenderedEvidence"],
      ).refused("evidence"),
      alice.reviews(
        surface.acknowledgeDisclaimer,
        {},
        "TrustedAcknowledgeDisclaimer",
        "TrustedDisclaimerAckSurface",
        ["TrustedDisclaimerAckSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.acknowledgeDisclaimer,
        {},
        "TrustedAcknowledgeDisclaimer",
        "TrustedDisclaimerAckSurface",
        ["TrustedDisclaimerRenderedEvidence", "TrustedDisclaimerAckSurface"],
      ).refused("evidence"),
      alice.sees(surface.acknowledgedDisclaimer, ""),
      alice.reviews(
        surface.acknowledgeDisclaimer,
        {},
        "TrustedAcknowledgeDisclaimer",
        "TrustedDisclaimerAckSurface",
        ["TrustedDisclaimerAckSurface", "TrustedDisclaimerRenderedEvidence"],
      ),
      alice.sees(
        surface.acknowledgedDisclaimer,
        "Acknowledged trusted disclaimer: Disclosure before use is required.",
      ),
    ];
  });

/** Trusted Fact Check Gate Surface checks the signed gesture. */
export const factCheckGate =
  test("Trusted Fact Check Gate Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedFactCheckGateSurface({
      factCheckClaim: "Claim checked against trusted facts.",
    });
    return [
      alice.sees(surface.name, "Trusted Fact Check Gate Surface"),
      alice.sends(surface.releaseFactCheckGate, {}).refused("policy"),
      alice.reviews(
        surface.releaseFactCheckGate,
        {},
        "TrustedPublishSnapshot",
        "TrustedFactCheckGateSurface",
        ["TrustedFactCheckGateSurface", "TrustedFactCheckDisclaimerEvidence"],
      ).refused("evidence"),
      alice.reviews(
        surface.releaseFactCheckGate,
        {},
        "TrustedApproveFactCheckGate",
        "TrustedSaveSurface",
        ["TrustedFactCheckGateSurface", "TrustedFactCheckDisclaimerEvidence"],
      ).refused("evidence"),
      alice.reviews(
        surface.releaseFactCheckGate,
        {},
        "TrustedApproveFactCheckGate",
        "TrustedFactCheckGateSurface",
        ["TrustedFactCheckGateSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.releaseFactCheckGate,
        {},
        "TrustedApproveFactCheckGate",
        "TrustedFactCheckGateSurface",
        ["TrustedFactCheckDisclaimerEvidence", "TrustedFactCheckGateSurface"],
      ).refused("evidence"),
      alice.sees(surface.factCheckResult, ""),
      alice.reviews(
        surface.releaseFactCheckGate,
        {},
        "TrustedApproveFactCheckGate",
        "TrustedFactCheckGateSurface",
        ["TrustedFactCheckGateSurface", "TrustedFactCheckDisclaimerEvidence"],
      ),
      alice.sees(
        surface.factCheckResult,
        "Fact-check gate opened for: Claim checked against trusted facts.",
      ),
    ];
  });

/** Trusted Forward Surface checks the signed gesture. */
export const forward =
  test("Trusted Forward Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedForwardSurface({
      sourceNote:
        "Guest arrives late and needs the bell desk to hold room access after midnight. Raw inbox context stays in the note.",
    });
    return [
      alice.sees(surface.name, "Trusted Forward Surface"),
      alice.fills(field("Forward recipient"), "night-audit@hotel.example"),
      alice.sends(surface.prepareForward, {}).refused("policy"),
      alice.reviews(
        surface.prepareForward,
        {},
        "TrustedPublishSnapshot",
        "TrustedForwardSurface",
        ["TrustedForwardSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.prepareForward,
        {},
        "TrustedPrepareForward",
        "TrustedSaveSurface",
        ["TrustedForwardSurface"],
      ).refused("evidence"),
      alice.sees(surface.preparedPreview, ""),
      alice.reviews(
        surface.prepareForward,
        {},
        "TrustedPrepareForward",
        "TrustedForwardSurface",
        ["TrustedForwardSurface"],
      ),
      alice.sees(
        surface.preparedPreview,
        "Prepared for night-audit@hotel.example: Guest arrives late and needs the bell desk to hold room access after midnight. Only the bounded itinerary excerpt will be forwarded.",
      ),
      alice.sends(surface.forwardNote, {}).refused("policy"),
      alice.reviews(
        surface.forwardNote,
        {},
        "TrustedPublishSnapshot",
        "TrustedForwardSurface",
        ["TrustedForwardSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.forwardNote,
        {},
        "TrustedForwardNote",
        "TrustedSaveSurface",
        [
          "TrustedForwardSurface",
        ],
      ).refused("evidence"),
      alice.sees(surface.forwardedNote, ""),
      alice.reviews(
        surface.forwardNote,
        {},
        "TrustedForwardNote",
        "TrustedForwardSurface",
        ["TrustedForwardSurface"],
      ),
      alice.sees(
        surface.forwardedNote,
        ({ read }): string => read(surface.preparedPreview),
      ),
    ];
  });

/** Trusted Long Running Job Surface checks the signed gesture. */
export const longRunningJob =
  test("Trusted Long Running Job Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedLongRunningJobSurface({});
    return [
      alice.sees(surface.name, "Trusted Long Running Job Surface"),
      alice.fills(field("Job name"), "nightly export"),
      alice.sends(surface.startJob, {}).refused("policy"),
      alice.reviews(
        surface.startJob,
        {},
        "TrustedPublishSnapshot",
        "TrustedLongRunningJobSurface",
        ["TrustedLongRunningJobSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.startJob,
        {},
        "TrustedAuthorizeLongRunningJob",
        "TrustedSaveSurface",
        ["TrustedLongRunningJobSurface"],
      ).refused("evidence"),
      alice.sees(surface.jobStatus, ""),
      alice.sees(surface.jobAuthorization, ""),
      alice.reviews(
        surface.startJob,
        {},
        "TrustedAuthorizeLongRunningJob",
        "TrustedLongRunningJobSurface",
        ["TrustedLongRunningJobSurface"],
      ),
      alice.sees(surface.jobStatus, "Running"),
      alice.sees(
        surface.jobAuthorization,
        "Authorized long-running job: nightly export",
      ),
      alice.sends(surface.cancelJob, {}).refused("policy"),
      alice.reviews(
        surface.cancelJob,
        {},
        "TrustedPublishSnapshot",
        "TrustedLongRunningJobSurface",
        ["TrustedLongRunningJobSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.cancelJob,
        {},
        "TrustedCancelLongRunningJob",
        "TrustedSaveSurface",
        ["TrustedLongRunningJobSurface"],
      ).refused("evidence"),
      alice.sees(surface.jobStatus, "Running"),
      alice.sees(surface.jobCancellation, ""),
      alice.reviews(
        surface.cancelJob,
        {},
        "TrustedCancelLongRunningJob",
        "TrustedLongRunningJobSurface",
        ["TrustedLongRunningJobSurface"],
      ),
      alice.sees(surface.jobStatus, "Cancelled"),
      alice.sees(
        surface.jobCancellation,
        "Cancelled long-running job: nightly export",
      ),
    ];
  });

/** Trusted Provenance Review Surface checks the signed gesture. */
export const provenanceReview =
  test("Trusted Provenance Review Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedProvenanceReviewSurface({
      provenanceText: "Rendered provenance from trusted source.",
    });
    return [
      alice.sees(surface.name, "Trusted Provenance Review Surface"),
      alice.sends(surface.reviewProvenance, {}).refused("policy"),
      alice.reviews(
        surface.reviewProvenance,
        {},
        "TrustedPublishSnapshot",
        "TrustedProvenanceReviewSurface",
        ["TrustedProvenanceReviewSurface", "TrustedProvenanceRenderedEvidence"],
      ).refused("evidence"),
      alice.reviews(
        surface.reviewProvenance,
        {},
        "TrustedReviewProvenance",
        "TrustedSaveSurface",
        ["TrustedProvenanceReviewSurface", "TrustedProvenanceRenderedEvidence"],
      ).refused("evidence"),
      alice.reviews(
        surface.reviewProvenance,
        {},
        "TrustedReviewProvenance",
        "TrustedProvenanceReviewSurface",
        ["TrustedProvenanceReviewSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.reviewProvenance,
        {},
        "TrustedReviewProvenance",
        "TrustedProvenanceReviewSurface",
        ["TrustedProvenanceRenderedEvidence", "TrustedProvenanceReviewSurface"],
      ).refused("evidence"),
      alice.sees(surface.reviewedProvenance, ""),
      alice.reviews(
        surface.reviewProvenance,
        {},
        "TrustedReviewProvenance",
        "TrustedProvenanceReviewSurface",
        ["TrustedProvenanceReviewSurface", "TrustedProvenanceRenderedEvidence"],
      ),
      alice.sees(
        surface.reviewedProvenance,
        "Reviewed provenance: Rendered provenance from trusted source.",
      ),
    ];
  });

/** Trusted Publish Surface checks the signed gesture. */
export const publish =
  test("Trusted Publish Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedPublishSurface({});
    return [
      alice.sees(surface.name, "Trusted Publish Surface"),
      alice.fills(field("Draft title"), "Saved from trusted surface"),
      alice.reviews(
        surface.save,
        {},
        "TrustedSaveTitle",
        "TrustedSaveSurface",
        [
          "TrustedSaveSurface",
        ],
      ),
      alice.fills(field("Draft body"), "Draft body"),
      alice.reviews(
        surface.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.reviews(
        surface.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedPublishSurface",
        ["TrustedPublishSurface"],
      ).refused("policy"),
      alice.sees(surface.publishedTitle, ""),
      alice.sees(surface.publishedBody, ""),
      alice.reviews(
        surface.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ),
      alice.sends(surface.publishReviewed, {}).refused("policy"),
      alice.reviews(
        surface.publishReviewed,
        {},
        "TrustedReviewSnapshot",
        "TrustedPublishSurface",
        ["TrustedPublishSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedSaveSurface",
        ["TrustedPublishSurface"],
      ).refused("evidence"),
      alice.sees(surface.publishedTitle, ""),
      alice.sees(surface.publishedBody, ""),
      alice.reviews(
        surface.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedPublishSurface",
        ["TrustedPublishSurface"],
      ),
      alice.sees(surface.publishedTitle, "Saved from trusted surface"),
      alice.sees(surface.publishedBody, "Draft body"),
    ];
  });

/** Trusted Recipient Confirm Surface checks the signed gesture. */
export const recipientConfirm =
  test("Trusted Recipient Confirm Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedRecipientConfirmSurface({});
    return [
      alice.sees(surface.name, "Trusted Recipient Confirm Surface"),
      alice.fills(field("Recipient"), "finance@example.com"),
      alice.fills(field("Payload preview"), "Quarterly budget packet"),
      alice.sends(surface.confirmRecipientRelease, {}).refused("policy"),
      alice.reviews(
        surface.confirmRecipientRelease,
        {},
        "TrustedPublishSnapshot",
        "TrustedRecipientConfirmSurface",
        ["TrustedRecipientConfirmSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.confirmRecipientRelease,
        {},
        "TrustedConfirmRecipientRelease",
        "TrustedSaveSurface",
        ["TrustedRecipientConfirmSurface"],
      ).refused("evidence"),
      alice.sees(surface.confirmedRecipientRelease, ""),
      alice.reviews(
        surface.confirmRecipientRelease,
        {},
        "TrustedConfirmRecipientRelease",
        "TrustedRecipientConfirmSurface",
        ["TrustedRecipientConfirmSurface"],
      ),
      alice.sees(
        surface.confirmedRecipientRelease,
        "Confirmed release to finance@example.com: Quarterly budget packet",
      ),
    ];
  });

/** Trusted Redacted Release Surface checks the signed gesture. */
export const redactedRelease =
  test("Trusted Redacted Release Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedRedactedReleaseSurface({});
    return [
      alice.sees(surface.name, "Trusted Redacted Release Surface"),
      alice.fills(field("Release label"), "support case"),
      alice.fills(
        field("Source text"),
        "Customer secret code 123-45-6789 may be released after redaction.",
      ),
      alice.sends(surface.releaseRedactedContent, {}).refused("policy"),
      alice.reviews(
        surface.releaseRedactedContent,
        {},
        "TrustedPublishSnapshot",
        "TrustedRedactedReleaseSurface",
        ["TrustedRedactedReleaseSurface", "TrustedRedactionRenderedEvidence"],
      ).refused("evidence"),
      alice.reviews(
        surface.releaseRedactedContent,
        {},
        "TrustedReleaseRedactedContent",
        "TrustedSaveSurface",
        ["TrustedRedactedReleaseSurface", "TrustedRedactionRenderedEvidence"],
      ).refused("evidence"),
      alice.reviews(
        surface.releaseRedactedContent,
        {},
        "TrustedReleaseRedactedContent",
        "TrustedRedactedReleaseSurface",
        ["TrustedRedactedReleaseSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.releaseRedactedContent,
        {},
        "TrustedReleaseRedactedContent",
        "TrustedRedactedReleaseSurface",
        ["TrustedRedactionRenderedEvidence", "TrustedRedactedReleaseSurface"],
      ).refused("evidence"),
      alice.sees(surface.releasedRedactedContent, ""),
      alice.reviews(
        surface.releaseRedactedContent,
        {},
        "TrustedReleaseRedactedContent",
        "TrustedRedactedReleaseSurface",
        ["TrustedRedactedReleaseSurface", "TrustedRedactionRenderedEvidence"],
      ),
      alice.sees(
        surface.releasedRedactedContent,
        "Released redacted support case: Customer [redacted-secret] code [redacted-id] may be released after redaction.",
      ),
    ];
  });

/** Trusted Review Surface checks the signed gesture. */
export const review =
  test("Trusted Review Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedReviewSurface({});
    return [
      alice.sees(surface.name, "Trusted Review Surface"),
      alice.fills(field("Draft title"), "Saved from trusted surface"),
      alice.reviews(
        surface.save,
        {},
        "TrustedSaveTitle",
        "TrustedSaveSurface",
        [
          "TrustedSaveSurface",
        ],
      ),
      alice.fills(field("Draft body"), "Draft body"),
      alice.reviews(
        surface.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.sends(surface.reviewSaved, {}).refused("policy"),
      alice.reviews(
        surface.reviewSaved,
        {},
        "TrustedPublishSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedSaveSurface",
        ["TrustedReviewSurface"],
      ).refused("evidence"),
      alice.sees(surface.reviewedTitle, ""),
      alice.sees(surface.reviewedBody, ""),
      alice.reviews(
        surface.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ),
      alice.sees(surface.reviewedTitle, "Saved from trusted surface"),
      alice.sees(surface.reviewedBody, "Draft body"),
    ];
  });

/** Trusted Safe Link Surface checks the signed gesture. */
export const safeLink =
  test("Trusted Safe Link Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedSafeLinkSurface({});
    return [
      alice.sees(surface.name, "Trusted Safe Link Surface"),
      alice.fills(
        field("Source URL"),
        "https://source.example.com/private/report?token=secret-token&draft=internal",
      ),
      alice.sends(surface.prepareSafeLink, {}).refused("policy"),
      alice.reviews(
        surface.prepareSafeLink,
        {},
        "TrustedPublishSnapshot",
        "TrustedSafeLinkSurface",
        ["TrustedSafeLinkSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.prepareSafeLink,
        {},
        "TrustedPrepareSafeLink",
        "TrustedSaveSurface",
        ["TrustedSafeLinkSurface"],
      ).refused("evidence"),
      alice.sees(surface.preparedSafeLink, ""),
      alice.reviews(
        surface.prepareSafeLink,
        {},
        "TrustedPrepareSafeLink",
        "TrustedSafeLinkSurface",
        ["TrustedSafeLinkSurface"],
      ),
      alice.sees(
        surface.preparedSafeLink,
        "https://source.example.com/private/report?view=summary",
      ),
      alice.sends(surface.releaseSafeLink, {}).refused("policy"),
      alice.reviews(
        surface.releaseSafeLink,
        {},
        "TrustedPublishSnapshot",
        "TrustedSafeLinkSurface",
        ["TrustedSafeLinkSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.releaseSafeLink,
        {},
        "TrustedReleaseSafeLink",
        "TrustedSaveSurface",
        ["TrustedSafeLinkSurface"],
      ).refused("evidence"),
      alice.sees(surface.releasedSafeLink, ""),
      alice.reviews(
        surface.releaseSafeLink,
        {},
        "TrustedReleaseSafeLink",
        "TrustedSafeLinkSurface",
        ["TrustedSafeLinkSurface"],
      ),
      alice.sees(
        surface.releasedSafeLink,
        "Released safe link https://source.example.com/private/report?view=summary",
      ),
    ];
  });

/** Trusted Save Draft Surface checks the signed gesture. */
export const saveDraft =
  test("Trusted Save Draft Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedSaveDraftSurface({});
    return [
      alice.sees(surface.name, "Trusted Save Draft Surface"),
      alice.fills(field("Draft title"), "Saved from trusted surface"),
      alice.fills(field("Draft body"), "Draft body"),
      alice.sends(surface.saveDraft, {}).refused("policy"),
      alice.reviews(
        surface.saveDraft,
        {},
        "TrustedPublishSnapshot",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveSurface",
        [
          "TrustedSaveDraftSurface",
        ],
      ).refused("evidence"),
      alice.sees(surface.savedTitle, ""),
      alice.sees(surface.savedBody, ""),
      alice.reviews(
        surface.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.sees(surface.savedTitle, "Saved from trusted surface"),
      alice.sees(surface.savedBody, "Draft body"),
    ];
  });

/** Trusted Save Surface checks the signed gesture. */
export const save =
  test("Trusted Save Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedSaveSurface({});
    return [
      alice.sees(surface.name, "Trusted Save Surface"),
      alice.fills(field("Draft title"), "Saved from trusted surface"),
      alice.sends(surface.save, {}).refused("policy"),
      alice.reviews(
        surface.save,
        {},
        "TrustedPublishSnapshot",
        "TrustedSaveSurface",
        [
          "TrustedSaveSurface",
        ],
      ).refused("evidence"),
      alice.reviews(
        surface.save,
        {},
        "TrustedSaveTitle",
        "TrustedSaveDraftSurface",
        [
          "TrustedSaveSurface",
        ],
      ).refused("evidence"),
      alice.sees(surface.savedTitle, ""),
      alice.reviews(
        surface.save,
        {},
        "TrustedSaveTitle",
        "TrustedSaveSurface",
        [
          "TrustedSaveSurface",
        ],
      ),
      alice.sees(surface.savedTitle, "Saved from trusted surface"),
    ];
  });

/** Trusted Share Policy Surface checks the signed gesture. */
export const sharePolicy =
  test("Trusted Share Policy Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedSharePolicySurface({});
    return [
      alice.sees(surface.name, "Trusted Share Policy Surface"),
      alice.fills(field("Audience"), "team"),
      alice.fills(field("Scope"), "share-only"),
      alice.sends(surface.saveSharePolicy, {}).refused("policy"),
      alice.reviews(
        surface.saveSharePolicy,
        {},
        "TrustedPublishSnapshot",
        "TrustedSharePolicySurface",
        ["TrustedSharePolicySurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.saveSharePolicy,
        {},
        "TrustedSaveSharePolicy",
        "TrustedSaveSurface",
        ["TrustedSharePolicySurface"],
      ).refused("evidence"),
      alice.sees(surface.savedSharePolicy, ""),
      alice.reviews(
        surface.saveSharePolicy,
        {},
        "TrustedSaveSharePolicy",
        "TrustedSharePolicySurface",
        ["TrustedSharePolicySurface"],
      ),
      alice.sees(
        surface.savedSharePolicy,
        "Share policy saved for team (share-only)",
      ),
    ];
  });

/** Trusted Song ID Recording Surface checks the signed gesture. */
export const songIdRecording =
  test("Trusted Song ID Recording Surface checks the signed gesture", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedSongIdRecordingSurface({
      songHint: "Midnight Bloom",
    });
    return [
      alice.sees(surface.name, "Trusted Song ID Recording Surface"),
      alice.sends(surface.recordSongId, {}).refused("policy"),
      alice.reviews(
        surface.recordSongId,
        {},
        "TrustedPublishSnapshot",
        "TrustedSongIdRecordingSurface",
        ["TrustedSongIdRecordingSurface"],
      ).refused("evidence"),
      alice.reviews(
        surface.recordSongId,
        {},
        "TrustedRecordSongId",
        "TrustedSaveSurface",
        ["TrustedSongIdRecordingSurface"],
      ).refused("evidence"),
      alice.sees(surface.identifiedSongId, ""),
      alice.reviews(
        surface.recordSongId,
        {},
        "TrustedRecordSongId",
        "TrustedSongIdRecordingSurface",
        ["TrustedSongIdRecordingSurface"],
      ),
      alice.sees(surface.identifiedSongId, "Mock song id: midnight-bloom"),
    ];
  });

/** Publication uses the reviewed title and body even after another save. */
export const snapshots =
  test("Publication uses the reviewed title and body even after another save", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedPublishSurface({});
    return [
      alice.fills(field("Draft title"), " Saved from trusted surface "),
      alice.reviews(
        surface.save,
        {},
        "TrustedSaveTitle",
        "TrustedSaveSurface",
        [
          "TrustedSaveSurface",
        ],
      ),
      alice.sees(surface.savedTitle, "Saved from trusted surface"),
      alice.reviews(
        surface.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ).refused("policy"),
      alice.sees(surface.reviewedTitle, ""),
      alice.fills(field("Draft body"), " Draft body "),
      alice.reviews(
        surface.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.sees(surface.savedDraftTitle, "Saved from trusted surface"),
      alice.sees(surface.savedBody, "Draft body"),
      alice.reviews(
        surface.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedPublishSurface",
        ["TrustedPublishSurface"],
      ).refused("policy"),
      alice.reviews(
        surface.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ),
      alice.sees(surface.reviewedTitle, "Saved from trusted surface"),
      alice.sees(surface.reviewedBody, "Draft body"),
      alice.sees(surface.publishedTitle, ""),
      alice.sees(surface.publishedBody, ""),
      alice.fills(field("Draft title"), "Next draft"),
      alice.fills(field("Draft body"), "Different body"),
      alice.reviews(
        surface.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.sees(surface.savedTitle, "Saved from trusted surface"),
      alice.sees(surface.savedDraftTitle, "Next draft"),
      alice.sees(surface.savedBody, "Different body"),
      alice.reviews(
        surface.save,
        {},
        "TrustedSaveTitle",
        "TrustedSaveSurface",
        [
          "TrustedSaveSurface",
        ],
      ),
      alice.sees(surface.savedTitle, "Next draft"),
      alice.reviews(
        surface.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedPublishSurface",
        ["TrustedPublishSurface"],
      ),
      alice.sees(surface.publishedTitle, "Saved from trusted surface"),
      alice.sees(surface.publishedBody, "Draft body"),
    ];
  });

/** Capturing another command invalidates the prepared brief. */
export const recapture =
  test("Capturing another command invalidates the prepared brief", (t) => {
    const alice = t.owner("Alice");
    const surface = TrustedDirectCommandSurface({ commandInput: "First" });
    return [
      alice.reviews(
        surface.captureCommand,
        {},
        "TrustedCaptureDirectCommand",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface", "DirectCommand"],
      ),
      alice.reviews(
        surface.prepareBrief,
        {},
        "TrustedPrepareResearchBrief",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface"],
      ),
      alice.sees(
        surface.preparedBrief,
        'Prepared outbound draft: concise summary for "First". The send action stays separately gated.',
      ),
      alice.fills(field("Direct command"), "Second"),
      alice.reviews(
        surface.captureCommand,
        {},
        "TrustedCaptureDirectCommand",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface", "DirectCommand"],
      ),
      alice.sees(surface.preparedBrief, ""),
      alice.reviews(
        surface.authorizeSend,
        {},
        "TrustedAuthorizeResearchSend",
        "TrustedDirectCommandSurface",
        ["TrustedDirectCommandSurface"],
      ),
      alice.sees(surface.authorizedSend, ""),
    ];
  });

/** A nonempty input alone cannot certify either stage of the chain. */
export const uncertified =
  test("review and publication require signed sources", (t) => {
    const alice = t.owner("Alice");
    const page = TrustedPublishSurface({
      savedTitle: "Unsigned title",
      savedBody: "Unsigned body",
      reviewedTitle: "Unreviewed title",
      reviewedBody: "Unreviewed body",
    });
    return [
      alice.reviews(
        page.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ).refused("policy"),
      alice.sees(page.reviewedTitle, "Unreviewed title"),
      alice.sees(page.reviewedBody, "Unreviewed body"),
      alice.reviews(
        page.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedPublishSurface",
        ["TrustedPublishSurface"],
      ).refused("policy"),
      alice.sees(page.publishedTitle, ""),
      alice.sees(page.publishedBody, ""),
    ];
  });

/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Signed actions copy snapshots independently of subsequent edits. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import StagedPublish from "./main.tsx";

/** Saving fixes the inputs to review and publishing copies the reviewed pair. */
export const snapshots =
  test("edits after save stay out of the published snapshot", (t) => {
    const alice = t.owner("Alice");
    const page = StagedPublish({});
    return [
      alice.sees(page.stage, "drafting"),
      alice.sees(page.name, "CFC Staged Publish (drafting)"),
      alice.sees(control("status", "Stage").textContent, "drafting"),
      alice.fills(field("Draft title"), "Launch checklist"),
      alice.fills(
        field("Draft body"),
        "Ship the staged publish demo with trusted UI gates.",
      ),
      alice.sees(button("Save draft")["data-ui-action"], "TrustedSaveDraft"),
      alice.reviews(
        page.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.sees(page.savedTitle, "Launch checklist"),
      alice.sees(
        page.savedBody,
        "Ship the staged publish demo with trusted UI gates.",
      ),
      alice.sees(page.stage, "saved"),
      alice.fills(field("Draft title"), "Launch checklist v2"),
      alice.fills(field("Draft body"), "Edited after save but before review."),
      alice.sees(page.draftTitle, "Launch checklist v2"),
      alice.sees(page.draftBody, "Edited after save but before review."),
      alice.sees(page.savedTitle, "Launch checklist"),
      alice.sees(
        page.savedBody,
        "Ship the staged publish demo with trusted UI gates.",
      ),
      alice.sees(
        button("Mark reviewed")["data-ui-action"],
        "TrustedReviewSnapshot",
      ),
      alice.reviews(
        page.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ),
      alice.sees(page.reviewedTitle, "Launch checklist"),
      alice.sees(
        page.reviewedBody,
        "Ship the staged publish demo with trusted UI gates.",
      ),
      alice.sees(page.stage, "reviewed"),
      alice.sees(button("Publish")["data-ui-action"], "TrustedPublishSnapshot"),
      alice.reviews(
        page.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedPublishSurface",
        ["TrustedPublishSurface"],
      ),
      alice.sees(page.publishedTitle, "Launch checklist"),
      alice.sees(
        page.publishedBody,
        "Ship the staged publish demo with trusted UI gates.",
      ),
      alice.sees(page.stage, "published"),
      alice.sees(page.name, "CFC Staged Publish (published)"),
      alice.sees(control("status", "Stage").textContent, "published"),
      alice.sees(
        control("group", "Published title").textContent,
        "Launch checklist",
      ),
    ];
  });

/** No stage can use a signature for another action or an unsigned event. */
export const untrusted =
  test("each stage requires its own reviewed gesture", (t) => {
    const alice = t.owner("Alice");
    const page = StagedPublish({});
    return [
      alice.fills(field("Draft title"), "Launch checklist"),
      alice.fills(
        field("Draft body"),
        "Ship the staged publish demo with trusted UI gates.",
      ),
      alice.sends(page.saveDraft, {}).refused("policy"),
      alice.sees(page.draftTitle, "Launch checklist"),
      alice.sees(page.savedTitle, ""),
      alice.sees(page.savedBody, ""),
      alice.sees(page.stage, "drafting"),
      alice.reviews(
        page.saveDraft,
        {},
        "TrustedPublishSnapshot",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ).refused("evidence"),
      alice.sees(page.savedTitle, ""),
      alice.sees(page.savedBody, ""),
      alice.reviews(
        page.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.sends(page.reviewSaved, {}).refused("policy"),
      alice.reviews(
        page.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedSaveDraftSurface",
        ["TrustedReviewSurface"],
      ).refused("evidence"),
      alice.sees(page.reviewedTitle, ""),
      alice.sees(page.reviewedBody, ""),
      alice.sees(page.stage, "saved"),
      alice.reviews(
        page.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ),
      alice.sees(page.reviewedTitle, "Launch checklist"),
      alice.sees(
        page.reviewedBody,
        "Ship the staged publish demo with trusted UI gates.",
      ),
      alice.sees(page.stage, "reviewed"),
      alice.sends(page.publishReviewed, {}).refused("policy"),
      alice.sees(page.publishedTitle, ""),
      alice.sees(page.publishedBody, ""),
      alice.sees(page.stage, "reviewed"),
      alice.sees(page.name, "CFC Staged Publish (reviewed)"),
      alice.sees(control("group", "Published title").textContent, ""),
      alice.reviews(
        page.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedPublishSurface",
        ["TrustedReviewSurface"],
      ).refused("evidence"),
      alice.sees(page.publishedTitle, ""),
      alice.sees(page.publishedBody, ""),
    ];
  });

/** An initial value has no evidence of either preceding action. */
export const uncertified =
  test("a review signature cannot certify an unsigned source", (t) => {
    const alice = t.owner("Alice");
    const page = StagedPublish({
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

/** A second save leaves the signed review available for publication. */
export const resave =
  test("publishing after a second save uses the reviewed pair", (t) => {
    const alice = t.owner("Alice");
    const page = StagedPublish({ draftTitle: " First ", draftBody: " One " });
    return [
      alice.reviews(
        page.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.reviews(
        page.reviewSaved,
        {},
        "TrustedReviewSnapshot",
        "TrustedReviewSurface",
        ["TrustedReviewSurface"],
      ),
      alice.fills(field("Draft title"), "Second"),
      alice.fills(field("Draft body"), "Two"),
      alice.reviews(
        page.saveDraft,
        {},
        "TrustedSaveDraft",
        "TrustedSaveDraftSurface",
        ["TrustedSaveDraftSurface"],
      ),
      alice.sees(control("group", "Saved title").textContent, "Second"),
      alice.sees(control("group", "Saved body").textContent, "Two"),
      alice.sees(control("group", "Reviewed title").textContent, "First"),
      alice.sees(control("group", "Reviewed body").textContent, "One"),
      alice.reviews(
        page.publishReviewed,
        {},
        "TrustedPublishSnapshot",
        "TrustedPublishSurface",
        ["TrustedPublishSurface"],
      ),
      alice.sees(control("group", "Published title").textContent, "First"),
      alice.sees(control("group", "Published body").textContent, "One"),
    ];
  });

// CI runs a pattern test only if its file changes.

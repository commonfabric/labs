# Going on with a deployment of the last published cf

A new `cf` starts on spaces, plans and queues that an earlier `cf` wrote. The
tests of a pull request make their data with the code under test, so they do not
show whether the new server can read earlier data. This check does. It lets the
last published `cf` write a deployment, starts the new one on it, and fails when
something no longer works.

```sh
deno task open-previous-deployment --next PATH/TO/cf
deno task open-previous-deployment --previous 1a2b3c4d5e --next PATH/TO/cf
```

`--previous` and `--next` take the path of a `cf`, or a commit whose publication
succeeded. `--previous` defaults to the last successful publication. The check
downloads a published binary with `gh`, for the platform it runs on, and
verifies its digest and commit. The path of a previous `cf` needs the
publication's `SOURCE_COMMIT` beside it, because the check takes patterns from
that commit. With `--keep` the deployments stay in the temporary folder that the
check prints.

The exit code is 0 when everything works and 1 when something fails. It is 2
when nothing fails but the check ran without a part of its content or the
control broke off, and when the check could not run. A missing earlier artifact
is such a case. After a run without a part, the heading of the report begins
with "Checked only in part", also when the exit code is 1.

## Where it runs

The `open-previous-deployment` job of
[the publication workflow](../../.github/workflows/compiled-row-publish.yml)
runs the check on each new Linux binary, beside the browser tests. The job
reports and does not stop a publication. When it fails, the run shows an error
annotation, the summary of the run has the whole report, and the binary is
published all the same. The step ends after 15 minutes, because Watershed waits
for the end of the run.

After ten publications without a wrong alarm the job becomes a condition of the
publication, with the change in
[Making the check binding](#making-the-check-binding). A wrong alarm is a
failure that the new `cf` did not cause.

## How the result is judged

The previous server writes the content, stops, starts again, and stops with work
still waiting. The check copies the folder and lets three servers go on, one
after the other:

1. The previous server goes on with the copy. This is the control.
2. The new server goes on with the original. It stops and starts once more, and
   shows the same content again.
3. The previous server opens what the new one left, as in a rollback.

Each server gets the same requests with the same event identifiers. An item
fails when the control has the expected result and the new server does not. When
the control does not have it either, the report lists the item without failing.
A kind of log line that the control did not write is a failure too. The list
`EXPECTED_LINES` in
[`report.ts`](../../tasks/open-previous-deployment/report.ts) names the
exceptions.

In the third step, a space whose pattern the new server saved again may differ,
because the previous server may not know the new form of its plan. The report
lists the difference. A space that was not saved again has to show the same
content. This also holds for a pattern that the new server compiled again by
itself (LIFE-99), so the check fails if the previous server does not know a form
of such a plan.

The report also lists what works with the new server only, and a table shows
every item with both servers.

After a failure the report has what helps to find its cause:

- the state of the calls between spaces at the moment an item failed: which
  spaces are open, which space watches which, and the calls that wait
- the last 200 lines of the log of each server, with the time of each line
- the last delivery of a view that did not reach the expected value

The check prints the time and the name of each item when it starts it, so a line
of a server's log can be matched with the item. The servers hold nothing but the
content that the check has written.

## What the deployment contains

[`parts.ts`](../../tasks/open-previous-deployment/parts.ts) describes each part.
The check goes on without a part that the previous server cannot write, and the
report names it. The exit code is then 2, except for Topics and the lunch poll.

- A bakery with a second member, private drafts and references between rows. A
  listener in another space reads it. The listener's calls wait in the queue at
  the stop, and the bakery's space is parked. The calls have to run although
  nobody opens the bakery. Later the new server saves the bakery's pattern with
  three new indexes, one of them over private rows.
- Pages that ask a local web service, three with an answer and one that still
  waits for it. The check counts how often each server sends an answered request
  again. `server.json` names the service in `sinks` and in `services`, so that a
  server finds it in the field that it reads.
- A publisher with two releases, a follower on the first, an updated instance
  and a removed one.
- A space that is restored to an earlier position.
- An uploaded file. The new server adds a picture that it downloads from a web
  address, so the check needs a connection to the internet. The previous server
  then has to show the page with that picture.
- Two Homes with proposals of an agent, one of them on the release that the
  previous server published. One proposal is approved and one is rejected on the
  new server.
- Topics and the lunch poll, as the previous commit has them.
- A space that nobody opens before the check does.

## What it does not cover

- Data from before the last publication, and a Home or a follower that is more
  than one release behind.
- Branches, invitations, revoked grants, retired identities, deletions, moved
  spaces, and a publisher on another deployment.
- Model calls, agent runs, connectors that need an account, and deliveries with
  a retry pending.
- The nested parts of a page: the check compares the fields that `cf read`
  returns for `[UI]`, and no browser renders the page.
- Large spaces and long queues. A queue that is longer than one batch of a rule
  is not tried.
- A server that is killed while it writes.

## Which client makes the requests

Each server gets most requests from its own `cf`. A few actions need a person's
confirmation in the shell: granting a role, restoring a space, and deciding
about a proposal. The check makes them with the TypeScript client of the
checkout, and it sends and fetches files with that client too. After a change to
the wire protocol, that client may not be able to talk to the previous server.
The report then names the parts that the previous server did not write, and the
exit code is 2.

No command of `cf` records a grant to send to a web service. The check writes
that grant into the store of its own space while the server is stopped.

## Changing the content

The previous compiler compiles the check's own patterns in
[`patterns/`](../../tasks/open-previous-deployment/patterns), so they use only
what the last publication knows. Extend them with a new language feature one
publication after the feature itself. When Topics or the lunch poll change a
verb that `parts.ts` calls, change the call with it. The next run reports that
part as not checked, because it still takes the earlier pattern, and the run
after it covers the part again.

## Making the check binding

This change makes the check a condition of the publication. It also adds an input
with which a person can publish without the check, because some changes are not
meant to keep earlier data usable. Whoever uses it first decides what happens to
the spaces of the running deployments.

```diff
diff --git a/.github/workflows/compiled-row-publish.yml b/.github/workflows/compiled-row-publish.yml
--- a/.github/workflows/compiled-row-publish.yml
+++ b/.github/workflows/compiled-row-publish.yml
@@ -22,2 +22,10 @@ on:
   workflow_dispatch:
+    inputs:
+      without_previous_deployment:
+        description: >-
+          Publish without starting this cf on a deployment of the last
+          published one. Use it only for a change that such a deployment is
+          known not to survive, or when no earlier artifact exists.
+        type: boolean
+        default: false
 
@@ -217,9 +225,5 @@ jobs:
 
-  # Watershed starts the new cf on data that the published one wrote. This job
-  # reports whether the new cf can go on with such data. It does not stop a
-  # publication: `publish` does not need it, and `continue-on-error` keeps the
-  # run successful, which notify-watershed.yml asks for. After ten publications
-  # without a wrong alarm, `publish` needs this job. The change is in
-  # docs/development/open-previous-deployment.md, "Making the check binding".
-  # The token reads the artifact of the last successful publication.
+  # Watershed starts the new cf on data that the published one wrote, so a cf
+  # that cannot go on with such data is not published. The token reads the
+  # artifact of the last successful publication.
   open-previous-deployment:
@@ -229,3 +233,2 @@ jobs:
     timeout-minutes: *job-timeout
-    continue-on-error: true
     permissions:
@@ -239,2 +242,3 @@ jobs:
       - name: 🧪 Go on with a deployment of the last published cf
+        if: ${{ !inputs.without_previous_deployment }}
         timeout-minutes: *check-timeout
@@ -257,3 +261,3 @@ jobs:
     if: *release
-    needs: [build, test]
+    needs: [build, test, open-previous-deployment]
     runs-on: ubuntu-24.04
diff --git a/tasks/ci-workflow.test.ts b/tasks/ci-workflow.test.ts
--- a/tasks/ci-workflow.test.ts
+++ b/tasks/ci-workflow.test.ts
@@ -1854,3 +1854,3 @@ test("compiled row releases pin both binaries while Watershed consumes Linux", a
   assertEquals(release.jobs.test["continue-on-error"], undefined);
-  assertEquals(publish.needs, ["build", "test"]);
+  assertEquals(publish.needs, ["build", "test", "open-previous-deployment"]);
   assertEquals(mac.needs, undefined);
@@ -1900,3 +1900,3 @@ test("compiled row releases pin both binaries while Watershed consumes Linux", a
 
-test("the check of a published deployment reports and stops no publication", async () => {
+test("a cf that cannot go on with a published deployment is not published", async () => {
   const release = await parsedWorkflow("compiled-row-publish.yml");
@@ -1904,10 +1904,3 @@ test("the check of a published deployment reports and stops no publication", asy
   assertEquals(job.needs, "build");
-  // Watershed rolls a run that is successful as a whole.
-  assertEquals(job["continue-on-error"], true);
-  for (const [id, { needs }] of Object.entries(release.jobs)) {
-    assert(
-      ![needs].flat().includes("open-previous-deployment"),
-      `${id} waits for a check that only reports`,
-    );
-  }
+  assertEquals(job["continue-on-error"], undefined);
   const check = job.steps!.find((step) =>
@@ -1916,3 +1909,4 @@ test("the check of a published deployment reports and stops no publication", asy
   assertStringIncludes(check.run!, "--next publication/cf");
-  assertEquals(check.if, undefined);
+  // Only a person who starts the workflow can leave the check out.
+  assertEquals(check.if, "${{ !inputs.without_previous_deployment }}");
   // The job shows as failed only when its step does.
```

The same change replaces the paragraphs under [Where it runs](#where-it-runs)
and the sentence about the check in [deploying.md](deploying.md), and removes
this section.

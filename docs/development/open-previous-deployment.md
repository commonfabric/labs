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
when the check could not run, when it ran without a part of its content, or when
the control broke off. A missing earlier artifact is such a case.

## Where it runs

The `open-previous-deployment` job of
[the publication workflow](../../.github/workflows/compiled-row-publish.yml)
runs the check on each new Linux binary, beside the browser tests. The binary is
not attested or published when the job fails.

Some changes are not meant to keep earlier data usable, and then no publication
can succeed. A person can start the workflow on `main` with
`without_previous_deployment` set. The run warns that nobody tried an earlier
deployment. Before doing this, decide what happens to the spaces of the running
deployments.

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
content.

The report also lists what works with the new server only. After a failure the
output ends with the log of the new server.

## What the deployment contains

[`parts.ts`](../../tasks/open-previous-deployment/parts.ts) describes each part.
The check goes on without a part that the previous server cannot write, and the
report names it. The exit code is then 2, except for Topics and the lunch poll.

- A bakery with a second member, private drafts and references between rows. A
  listener in another space reads it. The listener's calls wait in the queue at
  the stop, and the bakery's space is parked. The calls have to run although
  nobody opens the bakery. Later the new server saves the bakery's pattern with
  three new indexes, one of them over private rows.
- Pages that ask a local web service, one with an answer and one that still
  waits for it.
- A publisher with two releases, a follower on the first, an updated instance
  and a removed one.
- A space that is restored to an earlier position.
- An uploaded file.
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

## Changing the content

The previous compiler compiles the check's own patterns in
[`patterns/`](../../tasks/open-previous-deployment/patterns), so they use only
what the last publication knows. Extend them with a new language feature one
publication after the feature itself. When Topics or the lunch poll change a
verb that `parts.ts` calls, change the call with it. The next run reports that
part as not checked, because it still takes the earlier pattern, and the run
after it covers the part again.

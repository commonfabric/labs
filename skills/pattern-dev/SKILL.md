---
name: pattern-dev
description: Write a new compiled Common Fabric pattern from scratch, change its views or policy, test the result and install a lineage.
---

# Developing a compiled pattern

Start with `docs/common/patterns/compiled.md` for a complete entry and the
commands to run it. Read `patterns/README.md` for the source layout and
`base/pattern-language/README.md` for the authoring surface. Check language
questions against `docs/specs/compiled-row-runtime/02-pattern-language.md`. For
a port, also use `skills/pattern-rewrite/SKILL.md` and keep `patterns-legacy/`
read-only.

## Start with one observable change

Choose a category in `tasks/package-layout.ts`. Import only from that category
or earlier ones. In a new directory write `main.tsx` using
`@commonfabric/pattern-language`, extract shared types into `schemas.ts` as
needed and put the first actor scenario in `main.test.tsx`. A file named
`test.tsx` needs an explicit path in the test command.

Decide what survives a reload, what other people can see and who may act. Choose
scopes and labels separately. If members may read different rows of one list,
follow "Show each reader the rows they may read" in
`docs/common/patterns/compiled.md`. Bind a synchronous handler to a control,
return a view that shows the change and expose only intended verbs. Check the
same operation as a second viewer. For reviewed writes, test a refusal without
the required evidence. Trace a link or title all the way to the host.
`patterns/examples/counter/main.tsx` shows a small entry and
`patterns/system/fabrichat/rows.tsx` shows reviewed writes.

`patterns/examples/learn/README.md` lists examples by what a pattern has to do.
Read `patterns/examples/learn/REFUSALS.md` before the first draft: it has the
common compiler messages, each with a source that compiles, and the forms that
compile and then fail in a browser.

## Verify and install

Use `docs/development/pattern-tests.md` for actor steps. Run `bin/cf test` with
the directory, then `deno task check-row-patterns` for authoring types, plans
and locks. Exercise changed controls in a browser across a reload and with
another viewer. See `skills/cf/SKILL.md` for setup and
`skills/pattern-deploy/SKILL.md` for installation. Preview with `cf check`
before `cf save`. Preserve the lineage lock and resolve each rename or
retirement explicitly.

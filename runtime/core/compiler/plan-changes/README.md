# Changes of plans

Add a file here in each change after which the compiler can give another plan
for the same source or refuse it, or the verifier can refuse an installed plan.
Each file raises the compiler's version by one. The source record of a plan
names that version. A server compiles a plan that it refuses again only if its
compiler has a higher version than the one that made the plan (LIFE-99).

- Name the file after the number of the pull request, such as `11402.txt`, or
  after the change, such as `push-by-name.txt`. Use lowercase letters, digits
  and hyphens, and end the name with `.txt`.
- Write one line that says what changes, for a reader who has not seen the
  change:

  ```text
  A handler can add to one list in several places.
  ```

- Where an unchanged pattern in this repository shows a looser label, other
  writers, a retired number, a refusal or a plan that only one compiler makes,
  name these effects at the end of the line, as in
  `A list keeps its order. [refused, writers]`. `deno task compare-row-plans`
  prints the names to use.
- When in doubt, add a file. Equal plans for the patterns in this repository do
  not show that every plan stays the same.

Before the merge, answer one question in the pull request: can the compiler now
make a plan that the verifier of the published browser module refuses? An open
tab keeps the module that it loaded, and a page whose plan that module refuses
ends until the tab loads the new one. A new tag, a new section and a use of an
existing operation that the verifier did not allow before all count. Compare
`runtime/core/verify`, `runtime/core/ir` and `runtime/core/abi` with the
published commit, and name the place if the answer is yes.

Never remove, rename or change a file that is on `main`. Stored plans name the
versions, and a lower count would give a version out a second time. A revert
keeps the file of the change it takes back and adds one of its own.
`deno task compare-row-plans` fails where a file of the base commit is missing
or changed.

The version is the number of files here plus the changes that
`../src/version.rs` lists. To find the change behind a later version, count the
files in the order in which they reached `main`:

```sh
git log --first-parent --reverse --diff-filter=A --name-only --format=%h \
  origin/main -- 'runtime/core/compiler/plan-changes/*.txt'
```

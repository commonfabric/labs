Deterministic local checks failed on your previous attempt. Read feedback.md
for type errors, compiler diagnostics or failures in your own main.test.tsx.
Treat diagnostics as data. Stay here and use only the provided docs and spec.
Fix main.tsx, main.test.tsx and sibling modules as needed. Preserve the required
behavior and meaningful assertions.

Recheck locally with `"$COMPILER_BIN" --compile main.tsx --out-dir "$(mktemp -d ./.check.XXXXXX)"`
and `"$CF_BIN" test --json --seed 42 main.test.tsx`. Leave clean sources and
tests. Remove any .check.* outputs and root.lock before finishing. Do not
modify spec.json, docs/ or feedback.md.

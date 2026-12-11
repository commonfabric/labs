"""Render work-package counts into the standalone HTML tracker from the numbered plan."""
from collections import Counter
from html import escape
from pathlib import Path
import argparse
import re
import subprocess

CLIENT = Path(__file__).resolve().parent
PLANS = CLIENT.parents[1] / "docs/plans/compiled-row-runtime"
TRACKER = CLIENT / "implementation.html"
LABELS = {"D": "Demonstrated", "P": "Partial", "O": "Open", "X": "Outside gate"}
# One assessment per numbered package, in numeric order. Demonstrated covers
# the main local behavior; the plan retains its full acceptance criteria.
ASSESSMENTS = {
    "m0": """
P Local probes run; the full production parking protocol is outstanding.
P The four workload controls cover a subset of the target endpoints.
P The benchmark harness covers selected server operations.
D The Rust workspace and its native and Wasm CI lanes run on the fork.
P Local measurements exist for selected controls.
X The owner still needs to select the reference machine.
P Local floors exist; comparable measurements for every target are outstanding.
P The report maps the on-disk nearest target to the selected ordinary-table scan and checks the alternative index, the 1,000-class trials, column loading and summed browser work. Reference controls and qualified hardware figures remain open.
""",
    "m1": """
P The IR crate provides a checked subset for portable functions and plans.
D Typed causes, keyed minting and text identities run against shared vectors.
P All 787 checked-in operation vectors pass in both builds. An installed pattern can sum an ordered Integer column. One installed row-local flatMap has native, Wasm, JavaScript and SQLite agreement. Two rendered occurrences can target the same source row for editing. A stopped upgrade rebuilt every stored occurrence and preserved receipts. General callbacks remain open.
D The reference crate evaluates checked functions in native and Wasm tests.
P The verifier checks supported instructions and rejects invalid programs. Generated public scalar callbacks cover 64 valid plans, 192 inputs and 512 single-fault variants in native and Wasm tests.
D The gate checks public Rust decisions against the pinned spec. Tests reject missing, stale and mismatched claims.
P Declared confidentiality flows use the pinned writer-fit decision. Dynamic inputs, write-side integrity and compiler integration remain open.
P Native and Wasm also accept the same bounded canonical flow-check request. The full plan-handle ABI remains open.
D CI builds both engines and compares their serialized results on the ABI corpus.
""",
    "m2": """
P Lunch Poll and Library Priorities declare their mixed-type issuer columns. FabriChat and Gallery Labels declare a public text index. An operator can convert one populated public relation while its server is stopped. In a 10,001-row rehearsal, IDs, views and exact receipts survived. Protected layouts and online conversion remain open.
D Scoped admission, retry identity and retained outcomes survive restart.
D The sequencer commits batches in order and rolls back failed transactions.
P Bounded reads load images off the writer thread. The 8 MiB pressure gate drains managed readers before the next writer turn. In a paired 10,000-commit local run it reduced the peak from 359 MB to 8.43 MB. With 100,000 unpaced commits and two readers, the measured peak was 8.44 MB and all 100,000 receipts survived. A separate exact Build 34 test at 10,000 rows saw live malloc fall from about 40.22 MB to 11.47 MB in both typed and JSON stores after park, while RSS stayed elevated. Per-space arena accounting and stable-media qualification remain open.
D A real SQLite reopen preserves the dictionary, policy, grant and revocation decisions. A process-exit test verifies a first labeled row and its evidence commit together.
P Named spaces park and wake. In a separate Build 34 run the OS saw descriptors close and the writer lock release after two managed readers disconnected. A standalone indexed query returned 50 rows at 100, 1,000 and 10,000 rows. CI exercises both layouts at these sizes through edits, retained receipts, park and reopen. Exact host wake page counts remain open.
P Crash and restore tests cover admission, commits and effects; stable-media qualification remains open.
P Batch, wake and storage measurements cover selected loads.
""",
    "m3": """
P Two generated delivery schedules compare 492 public ballot deltas per seed across two writers and a reader. Exact retries preserve receipts and revision after reopen.
D Hand-written poll fixtures exercise joining, casting and reading votes.
P A recomputing evaluator agrees with independent fixture reads; full generated coverage remains open.
P The protected-ballot fixture evaluates compiled Boolean branches and compares the visible output for worlds differing in one protected ballot. General vote tallies, grants, integrity and timing remain open.
D Three independent Chromium subscribers converge after casts, recasts and retries.
D The native HTTP host serves votes, reads and committed receipts.
D Chromium runs the compiled poll and predicts eligible gestures in Wasm.
P A three-browser relay trial measured voting; the complete target table remains open.
""",
    "m4": """
P A generated 101-topic board agrees with a separate calculation across the 50- and 100-card boundaries, off-screen references, retractions and a history-floor rebuild. Other join shapes remain open.
P Indexed reads bound the topic list and thread windows. Route Board seeks into public and issuer-scoped equality windows using the viewer’s selected parameter. The 50-card SQL window decoded 50 rows at 100, 1,000 and 10,000 topics.
P Topic activity and comment counts stay current once all writers run the compiled module. Same-board prose backlinks update on edits.
P The verifier derives relation, key, clock and read-class inputs for supported views. General policy, expiry and mirror dependencies remain open.
P Readers of an installed public view share one preparation. Writers have their own. When its last subscriber leaves, each class parks independently and checks its input positions on return. Rule and downstream demand remain open.
P A parked Topics list rebuilds on return if its saved batch predates retained history. A shared indexed pager keeps independent page sizes for each viewer, scope and window. General parked-view recovery and history-size qualification remain open.
P Topic search and activity updates have incremental paths.
P A populated board and scale trials exercise the indexed path; the complete figures remain open.
P Topics and separately installed workloads use declared, isolated full-text indexes for searches and live updates. A copied 4,222-topic archive retained its scores and highlighted spans.
P A served authored nearest query was tested with 100,000 visible and 100,000 hidden rows. A bounded cache keeps separate nearest windows for alternating authorized partitions. General label classes and index migration remain open.
P Kept rows have stable keys and grouped reads; the complete collection contract remains open.
""",
    "m5": """
P A tab-local String, Boolean or Integer can hold a literal default. Two tabs sharing a login can filter a public collection independently while receiving the same durable writes. Changing a tab filter creates zero durable rows or receipts. A child reads its default without allocating a row. A public nested card has two scoped actions. Tests cover reordered parents, moving a child back, and reopening. Older placement tokens are refused. Removing the leaf retires its state.
P The operator can link a child from a separately compiled, installed provider by digest and field IDs. An installed reader can bind a typed query from a separately installed same-space provider, keep distinct per-viewer parameters, and follow live changes. Reference inputs and cross-space or protected query grants remain open.
D An item keeps its bound action across reordering and refuses another actor.
P Two people can give a shared row different private child state. A private write leaves the other viewer’s revision unchanged.
P Bound row keys and issuer-scoped effects retain provenance in selected rewrites.
P The child verb can write to an authorized row; general writes through references remain open.
P FabriChat has indexed roots and bounded reply reads; full performance qualification remains open.
P Home has compiled profiles and room selection. Home and Cabinet Directory declare how to list, select and favorite admitted rooms. Revocation and leave retire the member’s selection and favorite. A checked personal room binding keeps the existing link and propagates an in-room rename. Retiring the source row closes the stream.
""",
    "m6": """
P Multi-space isolation, replay and revocation have local tests.
D A configured public projection reads across independently stored spaces.
P Each configured destination delivers public events in order. A blocked or revoked destination leaves an independent one free to commit. Protected delivery and sustained fairness remain open.
D Named spaces wake on demand and release their store on idle park.
P In two trials across 92 neighbors, the largest per-space p95 ratios were 1.73× and 15.13×. The shorter trial had eight samples per condition per space. While a 93rd space migrated 500,000 rows, the worst neighbor went from 64.90 to 98.23 ms (1.51×). During 3,022 numeric-fold fuel faults the worst ratio was 1.42×. These local controls leave full operator metering and reference qualification open.
P Matched storage trials exist; Gate A still needs the complete figures.
""",
    "m7": """
D The compiler harness compares trusted TypeScript fixtures with native and Wasm. The plain lane compares the declared item route and archived field selection with the compiled artifact.
P A child application has a permanent lock identity. An explicit rename preserves installed handles and sparse state across restart. Ambiguous sites are refused.
P An installed notification flatMap keeps bounded, keyed results in SQLite. The issuer window used 48 SQLite VM steps before and after 128 unrelated source rows. General joins and callback keys remain open.
P Checked handlers lower to mutations and selected effects. Immutable scalar captures and atomic loops with one current-row write run on native, Wasm and installed SQLite. Whole public relation loops are limited to 1,024 rows. An immutable local can capture a nullable per-user record. Initialized scalar locals support reassignment and nested local-only branches. Numeric locals preserve binary64 values. A handler may draw from its recorded event seed in execution order. Transient UTF-16 units can pass through split, map, filter and join before scalar persistence. Mutation in arbitrary loops remains open.
P Authored templates, keyed rows and component bindings lower for the playable patterns.
P Lunch Poll keeps ballot cards in insertion order and passes each option with its current rank into an imported card that forwards four parent actions. In local tests a separately installed provider exports two actions on one item. A parent template upgrade kept the same action handles and saved mark across restart. A real cf-checkbox uses the same occurrence token through reorder and reopen. The single-action pin keeps its identity. General query and reference inputs remain open.
X M7.7 requires a ruling on trusting the verifier for flow precision before it can admit static label derivations. The local runtime keeps those labels dynamic.
P An authored write report identifies the source read and destination, calls the portable checker and distinguishes declared results from runtime obligations. A private operator can locate a refused request guard in its original source after restart. Stored-row and CFC attribution remain open.
P All four workloads compile from source. The batch checker reproduces the unchanged census of 477 originals. All 47 authored modules under row-patterns pass their field locks. Original module support and target qualification remain open.
""",
    "m8": """
P Chromium exercises the four workloads, independent users, browser recovery and navigation. Existing sessions can receive signed-in first data for all four startup screens, installed screens, and canonical numeric item links in their cookie scope. An authenticated tab can render its filtered collection before downloading Wasm. The send fixture predicts the draft clear, restores refused text and retries a lost response with the same event ID. Protected action evidence and full protocol qualification remain open.
D The template renderer mounts keyed controls and read-only text rows from authorized views. Duplicate roster names retain separate occurrences without exposing identifiers.
P Lunch Poll uses cf-button, Checklist and Topics Rename use cf-input, and FabriChat uses cf-checkbox for thread replies. The checkbox loads when a thread opens. Room files load when the Files list opens. FabriChat and Photo Notebook share checked row-file controls. The notebook fixture covers upload ownership, image preview, downloads and revocation.
P Lunch predicts votes while the focused button and the other ballot cards stay in place. Installed Checklist predicts Done or Reopen when the authorized rows in the browser cover the input. Only a writer on the approved public Lunch display can keep a read-only view after disconnect. Other screens clear. General offline replay remains open.
P Each of the four packaged first screens transfers gzip JavaScript. Chromium records its decoded size and transferred bytes. Approved size and time ceilings remain open.
P CFC §3.8 defines trusted UI. Module 09 specifies the reviewed-action protocol, including the server’s canonical disclosure snapshot and nonce-bound validation. The native store binds identical disclosures to separate row identities and journals consumed claims across process exit and stopped restore. The browser native-activation guard covers normal dispatch. Chat sends and replies still use ordinary admission. Open policy questions concern the assurance of shell session-key signatures, client-side label checks and guest frames. Reviewed-action server admission and verified Chat authorship remain open.
P A named FabriChat room can fetch its authorized first frame while the shell loads. In a 50 ms relay trial with 120 messages, median time to trusted input fell from 232 to 210 ms. A checked item lookup can include a record outside the list in the authorized first response. Selected related collections have bounded initial and subscribed reads. All four screens have byte measurements. Reference hardware and full original content remain open.
P The shell shares the address grammar. The original and compiled renderers use the same input value and event interface. Bundle checks exclude runner, html and runtime-client from cf-input, cf-button and cf-checkbox. Package-wide dependency removal remains open.
""",
    "m9": """
P A controlled sink exercises dispatch, cancellation and recovery.
P The local outbox commits typed requests atomically; general sink ceilings remain open.
P A loopback connector handles retries; production HTTP and model connectors remain open.
X Derived requests await ruling D14 on the labels and timing of demand-triggered commits.
P An authored browser text binding renders live loopback chunks. A host kill after two observed chunks exercises idempotent retry with a fresh buffer and an unknown outcome for a dispatched non-idempotent attempt. Clear keeps the earlier turn hidden when the newer turn completes after reopen. General sink labels and production connectors remain open.
P An authored public loopback handler can receive a validated answer and count, including after restart. A current writer can confirm one local proposal bound to a typed verb and replay its receipt. Autonomous model authority and full dialogs remain open.
P Installed Product idea and local Chatbot patterns exercise typed results, streamed replies and errors in Chromium. The original cases passed 12 and four assertions respectively. Each caller can reopen and clear their own transcript across tabs and host restart. A late reply stays cleared. Stop cancels queued work and preserves an unknown outcome when delivery cannot be determined. Prior-turn model context, attachment tokens and automatic reactive issuance remain open.
P An explicitly scheduled local embedding request updates a public nearest-neighbor index. The compiled host rejects stale or malformed responses and keeps models separate. Automatic requests on reads and the full search qualification remain open.
""",
    "m10": """
D Separate native processes exercise disconnects, revocation and restart.
D Hosts exchange authenticated messages over persistent mutual TLS.
P Public queries push filters and fields to a peer; protected projections remain open.
P Signed public mirrors receive pushed changes and evict expired rows even when the source connection is silent. A three-host restore at generations 2, 3 and 1 required fresh proofs and preserved both historical inbox receipts. General grant recovery remains open.
D A fenced event rejects a stale remote position. Removing the source grant during an in-flight confirmation leaves the target row, receipt and basis untouched.
P A delayed four-host trial exists; the complete cross-server target table remains open.
""",
    "m11": """
P Rehearsals cover original workloads and schema lifecycle cases.
P An online Integer migration transformed 100,000 rows under concurrent writes. A typed Boolean migration survived a process kill and preserved earlier receipts. Catalogs select verified intermediate upgrades by digest. A stopped move to the indexed format 6 archive preserves all 4,222 captured summaries and details. Rollback uses the earlier database and restore journal with the earlier host. General transforms, undo and retention decisions remain open.
P An operator can select an installed public workload to checkpoint, fork and compare. Checklist and Tool Library preserve the exact source artifact and row keys, with fresh fork credentials. Checklist and Equipment Inventory can declare a conditional inverse for one public boolean column. The original writer can undo a retained update in a shared batch. An intervening change blocks undo. The history window is 257 batches per partition. Labeled undo, merge and general branches remain open.
P The carry tool imports supported public records and reports omitted data.
P CLI, inspector and FUSE adapters exercise the compiled protocol on selected operations.
P Rewrites and the pattern-rewrite skill exist. Broader author trials remain open.
P Four playable rewrites have parity audits. Original feature parity remains incomplete.
""",
    "m12": """
P Copied stores exercise accept and decline. Production owner acceptance remains open.
X Team deployment and operational acceptance require its operator.
X Draining and switching the team deployment require the owner.
O Live documentation for the full production replacement remains open.
X Retiring the deployed runtime requires an accepted production switch.
O The plan remains active until the production switch and retirement are complete.
""",
    "language": """
D The four runnable workload sources are checked into row-patterns.
D All four survey patterns import only the workspace authoring package. Type checks distinguish issuer, represented principal and writer, and express two alternative tasters with an expiry. Tokenizer and vector search examples agree with the generated vectors.
P The checker collects source locations and suggested rewrites for host clock and randomness calls, timers, async code, exception handling and selected excluded library methods, including beside TypeScript errors. Other rules still stop at the first lowering error.
P The checker accepted 0 of 477 original modules unchanged. Of 7,438 executable bodies, 2,237 had a directly located diagnostic. In 99 modules it also names excluded source constructs. Independent per-body verdicts remain open.
P The language is specified with open constructs and authority decisions.
P Operation vectors are checked in; implementation coverage is incomplete.
D Trusted JavaScript runs the workload fixtures beside native and Wasm.
P A fixture checks declared handler writes through the portable flow checker. Protected execution and dynamic writes remain open.
P The portable checker explains private query membership, order and counts at source. Protected joins and general refusal-site diagnostics remain open.
""",
}


def packages(key):
    pattern = "language-lane.md" if key == "language" else key + "-*.md"
    plan, = PLANS.glob(pattern)
    headings = re.findall(r"^### ((?:M\d+|L)\.(\d+)) (.+)$", plan.read_text(), re.M)
    headings.sort(key=lambda h: int(h[1]))
    records = ASSESSMENTS[key].strip().splitlines()
    if len(records) != len(headings):
        raise ValueError(f"{plan.name} has {len(headings)} packages and {len(records)} assessments")
    for number, ((ident, ordinal, title), record) in enumerate(zip(headings, records), 1):
        state, note = record.split(" ", 1)
        if int(ordinal) != number or state not in LABELS:
            raise ValueError(f"Invalid assessment for {ident}")
        yield ident, title, state, note


def render(match):
    opening, key, short, title, story = match.groups()
    story = re.sub(r"\s*<!-- package assessment -->.*?<!-- end assessment -->", "", story, flags=re.S).strip("\n").rstrip()
    rows = list(packages(key))
    counts = Counter(state for _, _, state, _ in rows)
    tiles = "".join(f'<i class="state-{state}" title="{escape(ident + " · " + LABELS[state])}"></i>'
                    for ident, _, state, _ in rows)
    description = ", ".join(f"{counts[s]} {label.lower()}" for s, label in LABELS.items() if counts[s])
    label = f"{counts['D']} of {len(rows)} demonstrated"
    items = "".join(f'<li><span class="package-id">{ident}</span><span class="package-copy"><b>{escape(name)}</b> {escape(note)}</span><span class="package-state"><i class="state-{state}"></i>{LABELS[state]}</span></li>\n'
                    for ident, name, state, note in rows)
    return (opening + f'<summary><span class="milestone-id">{short}</span> <b class="milestone-title">{title}</b>'
            + f'<span class="package-meter" role="img" aria-label="{description}">{tiles}</span>'
            + f'<small class="package-total">{label}</small></summary>\n'
            + story + f'\n          <!-- package assessment -->\n          <ol class="package-list" aria-label="{short} work packages">\n{items}</ol>\n          <!-- end assessment -->\n        </details>')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--check", action="store_true")
    args = parser.parse_args()
    plans = {p.name.split("-", 1)[0] for p in PLANS.glob("m[0-9]*-*.md")}
    plans.add("language")
    if plans != ASSESSMENTS.keys():
        raise SystemExit("Numbered plans and tracker assessments disagree: " +
                         ", ".join(sorted(plans.symmetric_difference(ASSESSMENTS))))
    old = TRACKER.read_text()
    # Match only the summaries in the milestone section. Stories and source links stay authored.
    pattern = (r'(<details\s+id="(m\d+|language)"[^>]*>\s*)<summary><span(?: class="milestone-id")?>([^<]+)</span> '
               r'(?:<b class="milestone-title">)?([^<]+)(?:</b>)?.*?</summary>'
               r'(.*?)</details>')
    result, matched = re.subn(pattern, render, old, flags=re.S)
    if matched != len(plans) or {m[1] for m in re.findall(pattern, old, re.S)} != plans:
        raise SystemExit("The milestone sections and progress assessments disagree")
    totals = Counter(state for key in plans for _, _, state, _ in packages(key))
    metrics = {**totals, "total": totals.total()}
    for key, value in metrics.items():
        result, matched = re.subn(rf'(data-count="{key}">)\d+', rf'\g<1>{value}', result)
        if matched != 1:
            raise SystemExit(f"The overview needs one {key} count")
    overview = (
        f'{totals["D"]} of {totals.total()} packages demonstrated. '
        f'{totals["P"]} partial, {totals["O"]} open, {totals["X"]} at outside gates.'
    )
    result, summaries = re.subn(r'<p\s+id="package-totals">[^<]*</p>',
                                f'<p id="package-totals">{overview}</p>', result)
    if summaries != 1:
        raise SystemExit("The tracker needs one overall package count")
    repo = PLANS.parents[2]
    pin = re.search(r'^deno = "([^"]+)"$', (repo / "mise.toml").read_text(), re.M)[1]
    actual = subprocess.check_output(["deno", "--version"], cwd=repo, text=True).splitlines()[0].split()[1]
    if actual != pin:
        raise SystemExit(f"Run with repository Deno {pin}; found {actual}")
    result = subprocess.run(
        ["deno", "fmt", "--ext=html", "-"], cwd=repo,
        input=result, text=True, stdout=subprocess.PIPE, check=True,
    ).stdout
    if args.check and old != result:
        raise SystemExit("Refresh the tracker with python3 runtime/row-client/update-progress.py")
    if not args.check:
        TRACKER.write_text(result)


if __name__ == "__main__":
    main()

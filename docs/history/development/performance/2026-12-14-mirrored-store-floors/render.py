"""Renders the floor experiments' JSON lines as Markdown tables.

python3 render.py results-1000.jsonl results-10000.jsonl ...
"""
import json, statistics, sys

runs = {}
for path in sys.argv[1:]:
    rows = [json.loads(line) for line in open(path) if line.strip()]
    size = next(r["messages"] for r in rows if r["figure"] == "fill.total")
    runs[size] = rows
sizes = sorted(runs)

def one(size, figure, **where):
    out = [r for r in runs[size] if r["figure"] == figure and all(r.get(k) == v for k, v in where.items())]
    return out

def ms(value):
    if value is None: return ""
    return f"{value:.3f}" if value < 10 else (f"{value:.1f}" if value < 100 else f"{value:,.0f}")

def n(value):
    return f"{value:,}"

def head(first):
    print("| " + first + " | " + " | ".join(n(s) for s in sizes) + " |")
    print("| --- | " + " | ".join("---:" for _ in sizes) + " |")

def timed(label, figure, extra=None, **where):
    cells = []
    for s in sizes:
        r = one(s, figure, **where)
        if not r: cells.append("not run"); continue
        r = r[0]
        cell = ms(r["median_ms"])
        if "p95_ms" in r: cell += " / " + ms(r["p95_ms"])
        if extra: cell += " (" + extra(r) + ")"
        cells.append(cell)
    print("| " + label + " | " + " | ".join(cells) + " |")

print("### Reads\n")
print("Milliseconds, as median / 95th percentile of 300 samples, or the median\nalone where fewer were taken.\n")
head("Read, by messages stored")
timed("The 50 newest messages, by the index on the time", "read.window")
timed("The same with each message's body", "read.window_with_bodies")
timed("The 50 newest messages of one sender, by one index on sender and time", "read.key_window.compound_index", lambda r: n(r["rows_with_key"]) + " hold the key")
timed("The same by an index on the sender alone, then a sort", "read.key_window.equality_index_then_sort")
timed("One conversation with its bodies", "read.conversation_with_bodies")
timed("One message by its key", "read.by_key")
timed("The newest message of each of the 50 newest conversations, by walking the time index and probing the conversation index", "read.newest_per_key.walk_order_index")
timed("The same from a kept table of conversations with an index on the newest time", "read.newest_per_key.kept_relation")
timed("The same by grouping every row", "read.newest_per_key.group_every_row")
timed("Opening the file on a new connection and reading the 50 newest messages", "wake.window")

print("\n### Text search\n")
print("Milliseconds for a 50-row window, or for 1,000 rows where the row says so,\nas median / 95th percentile where 300 samples were taken, with the rows that\nmatch. A row of this table matches when it holds every word of the query,\nwhich is the default of a search.\n")
head("Search, by messages stored")
timed("One token that one message holds, ranked", "search.one_match")
timed("The first three words of a stored subject, ranked", "search.subject_words.ranked", lambda r: "median " + n(r["matches_median"]) + " match, most " + n(r["matches_max"]))
timed("The same, the first 50 matches unranked", "search.subject_words.first_50_unranked")
timed("Three of the most frequent words, ranked", "search.common_words.ranked", lambda r: n(r["matches"]) + " match")
timed("The same, the first 50 matches unranked", "search.common_words.first_50_unranked")
timed("A prefix that 1,000 tokens begin with, ranked", "search.prefix.ranked")
timed("The first three words of a stored subject, the 1,000 best rows", "search.subject_words.ranked_1000")
timed("Three of the most frequent words, the 1,000 best rows", "search.common_words.ranked_1000")
timed("Three of the most frequent words, the best 50 of the newest 1,000 matches", "search.common_words.newest_scored", scored=1000)
timed("The same, of the newest 10,000 matches", "search.common_words.newest_scored", scored=10000)

print("\n### A search for any of its words\n")
print("Milliseconds for the scores of the best rows among those that hold any word\nof the query, as the median of 20 queries, or of three runs of the one query\nfor the frequent words. The second row of each pair reads the whole list of\na word only where the word can change the best rows, and gives the same\nscores as the first.\n")
head("Search, by messages stored")
def lists(r):
    return f"{r['lists_read_whole_mean']:.1f} of 3 lists read whole"
for limit in (50, 1000):
    timed(f"The first three words of a stored subject, the {n(limit)} best rows, every match scored", "search.any.subject_words.every_match", lambda r: "median " + n(r["matches_median"]) + " match", limit=limit)
    timed("The same, the lists of frequent words skipped", "search.any.subject_words.frequent_words_skipped", lists, limit=limit)
timed("Three of the most frequent words, the 50 best rows, every match scored", "search.any.common_words.every_match", limit=50)
timed("The same, the lists of frequent words skipped", "search.any.common_words.frequent_words_skipped", lists, limit=50)

print("\n### Writes\n")
print("Each transaction ends with one sync that reaches stable media (`fullfsync`).\nA rate is the median of four rounds. A round takes each transaction size\nonce, one after another, and the four rounds follow one another. The three\nlines that compare what is kept are taken the same way in four rounds of\ntheir own. The lines that are compared are therefore spread over the same\nminutes, and the result files hold every round with its number.\n")
head("Write, by messages stored")
timed("One message with its body, its text index entries, and its conversation's kept row, in milliseconds", "write.one_message")
timed("One field of a row found by its key, in milliseconds", "write.update_by_key.row_only")
timed("The same where the field is in the text index, removing and writing that field's entries", "write.update_by_key.with_text_index.changed_field")
timed("The same, removing and writing the entries of every field of the row", "write.update_by_key.with_text_index.every_field")
timed("One transaction of 1,000 records found or not found by key, 500 changed and 500 created, in milliseconds", "write.upsert_1000_records")
timed("One message whose body is 1 MiB, in milliseconds", "write.one_text_of_1_mib")
timed("Reading that body back, in milliseconds", "read.one_text_of_1_mib")
def rate(label, figure, field, **where):
    cells = []
    for s in sizes:
        r = one(s, figure, **where)
        cells.append(ms(statistics.median(x[field] for x in r)) if r else "not run")
    print("| " + label + " | " + " | ".join(cells) + " |")
for size in (1, 10, 100, 1000):
    unit = "message" if size == 1 else "messages"
    rate(f"{n(size)} {unit} per transaction: messages a second", "write.rate", "messages_per_s", rows_per_transaction=size)
    rate(f"{n(size)} {unit} per transaction: MB of text a second", "write.rate", "text_mb_per_s", rows_per_transaction=size)
    rate(f"{n(size)} {unit} per transaction: milliseconds per transaction", "write.rate", "ms_per_transaction", rows_per_transaction=size)
rate("100 per transaction, everything kept: messages a second", "write.rate.all_kept", "messages_per_s")
rate("100 per transaction, no kept table of conversations", "write.rate.no_kept_relation", "messages_per_s")
rate("100 per transaction, no text index", "write.rate.no_text_index", "messages_per_s")

print("\n### Writing the store\n")
print("The store is written 1,000 messages to a transaction. A rate is the messages\nor the megabytes of text divided by the time inside the transactions.\n")
head("Writing the store, by messages stored")
def fill(label, f):
    print("| " + label + " | " + " | ".join(f(s) for s in sizes) + " |")
fill("Messages a second, whole store", lambda s: n(int(one(s, "fill.total")[0]["messages_per_s"])))
fill("MB of text a second, whole store", lambda s: ms(one(s, "fill.total")[0]["text_mb_per_s"]))
def decile(s, k):
    # A store written in fewer than ten transactions has no tenths.
    d = one(s, "fill.decile")
    if len(d) != 10:
        return ""
    rates = [r["messages_per_s"] for r in d if k is None or r["decile"] == k]
    return n(int(min(rates)))
fill("Messages a second, first tenth", lambda s: decile(s, 1))
fill("Messages a second, last tenth", lambda s: decile(s, 10))
fill("Messages a second, slowest tenth", lambda s: decile(s, None))

print("\n### Disk and memory\n")
head("By messages stored")
fill("Text held, MB", lambda s: n(round(one(s, "disk")[0]["text_bytes"] / 1e6)))
fill("File, MB", lambda s: n(round(one(s, "disk")[0]["store_bytes"] / 1e6)))
fill("File as a multiple of the text", lambda s: f'{one(s, "disk")[0]["ratio"]:.2f}')
def part(s, names):
    d = one(s, "disk")[0]; c = d.get("components") or {}
    return f'{sum(v for k, v in c.items() if k in names or (names == "rest" )) / d["text_bytes"]:.2f}' if c else ""
def rest(s):
    d = one(s, "disk")[0]; c = d.get("components") or {}
    return f'{sum(v for k, v in c.items() if k not in ("bodies", "search")) / d["text_bytes"]:.2f}' if c else ""
fill("of which the bodies", lambda s: part(s, ("bodies",)))
fill("of which the text index", lambda s: part(s, ("search",)))
fill("of which the rows, their five indexes, and the kept table", rest)
for label, figure in (("Resident memory of the reading process after the windows and lookups, MB", "memory.after_windows"), ("after grouping every row, MB", "memory.after_a_pass"), ("after the searches, MB", "memory.after_search")):
    fill(label, lambda s, figure=figure: n(round(one(s, figure)[0]["resident_bytes"] / 1e6)) if one(s, figure) else "not run")

print("\n### The runs\n")
head("By messages stored")
for mode in ("fill", "read", "write"):
    fill(f"Seconds for `{mode}`, and the machine's load averages after it", lambda s: next((f'{r["seconds"]}, {r["load"].strip("{} ")}' for r in runs[s] if r["figure"] == "mode.seconds" and r["mode"] == mode), "not run"))

## Summary

If a page refers to other instances, and those refer to further ones, the server composed an instance again for each path that leads to it. It also read everything behind an instance if the page takes only its title. Two changes repair this:

1. The server composes an instance once for each read.
2. It follows the references of an instance only if the values that are taken from it read through them.

## What a person noticed

Everybody in a space waits while one page or one title is read there. With only 8 notes that all link to each other in both directions, saving one more link took 29 seconds and reading one title 38 seconds. Every other read and write in that space waited as long. (Build 57846c0882 on a busy Mac. With 6 notes it was about one second.)

The time grew with the number of paths between the notes and not with the number of notes. From 18 notes on, where each links only to those after it, a page would have needed more than the 16,384 compositions that one read may do. References beyond that number were shown as unavailable.

@FIGURES@

Another space waits only if each worker of the server is busy with such a read. With two workers and two such spaces of 8 notes, a read in an idle space took 2.77 s on main and 0.01 s with this change. With three requests in each of the two spaces it took 5.96 s and 0.01 s. (Main at ca9613eeaa, one run on a GitHub runner.)

## Which layer decides what

The server composes instances, so the repair is there and covers every pattern. No pattern has to change.

**Refusals added:** none. An instance that fails is still withdrawn alone (#11235), also where its result is kept. **Refusals removed:** references that were unavailable only because one read had followed 16,384 paths. The limit stays at 16,384, and a reference that leads to a kept result counts too. So a read follows no more references than on main. A page that reaches the limit shows everything that it showed on main, with the same values, and usually more, because a kept result counts once and stands for all that lies below it. How much more it shows is not promised.

## How it works

**Follow only what is needed.** The plan of an instance says which functions each of its exports reaches. If none of the exports that the reader takes reads anything of another instance, the server composes the instance alone. "Anything" includes parts of a text, and whether a linked instance has a page that can be drawn. A drawn instance is a page of its own and follows its references as before. The check comes from #11140, which needs it for the engine, and its author agreed. This pull request adds `reads_through_references`, which counts more operations than the check of #11140.

**Compose once.** `Trail` is the path from a page to the instance that is being composed. It now also keeps the finished compositions of the read. Another path uses one of them only if it would get the same result:

- A reference that closes a cycle is unavailable to its reader (XSPACE-59). So the path must contain the same instances that ended a reference there, and none that the composition was led to.
- A path has at most 12 levels. So the result is used at another level only if everything behind it fits there too.
- The labels of a composition are in the dictionary of its read. A composition with another dictionary keeps its own results.
- What the reader's update depends on, and the time until which a value holds, are kept with the result and passed on for each path.

Each reference that is followed counts toward the limit, also if its result was kept. The first version of this change counted only new compositions. In a ring of 50 notes, each linked to three others and back, few results can be shared, and one read then took values from kept results 52,000 times and compared 6 million of them. That was slower than main. It now follows the same number of references as main there and composes a quarter as often, but in this ring that alone is not faster than main. The second change is, so both come together.

Results are kept for one read by one reader, at most 256 for one instance and 64 MiB in all. Nothing is kept between two reads.

**Labels.** A kept composition has the labels of the instance's own values. The label of the reference that leads to it, and the label of the instance's existence, are added at each reference, after the composition. A test reads one note through an open reference and through one that only its owner may know of, in both orders: another person sees the title only through the open one, and the owner can copy only that one into a field that everybody reads.

## Not covered

- A text that contains the texts of other notes, which contain its own, still depends on the path to it. Many compositions remain there, up to the limit. If a read reaches it, the server writes one line to its log.
- An instance found through a lookup is still composed for each path.
- The engine follows inputs in a similar way, at most 12 levels deep. #11140 changes that code, so it comes after it.

## Tests

- `a_page_composes_each_linked_instance_once_and_shows_them_all` (server): 8, 14, 18 and 24 notes, each linked to all after it, need 7, 33, 77 and 143 compositions. The page shows every note with its whole text.
- `a_cycle_is_cut_for_the_path_that_it_is_on_and_for_no_other` and `a_note_has_the_label_of_the_path_that_it_was_read_through` (server) test that a result is used again only where it holds.
- `readers_of_one_instance_get_the_lists_that_their_interfaces_name` (server): two instances take different lists from one shelf, which takes them from two boxes. Each reader shows its own list, and the shelf is composed once.
- Unit tests cover which paths may share a result, the two limits on kept results, that dropped results no longer count, and that a result which ends exactly at the limit of 16,384 is kept.
- `a_read_of_many_links_ends_at_its_limit_with_kept_results_too` (unit) has the ring of 50 notes.
- `a_read_with_kept_results_has_all_that_its_limit_leaves_without_them` (unit) compares a read with and without kept results for 320 places of the limit.
- `a_note_that_cannot_be_loaded_leaves_the_notes_that_link_to_it` (server): a damaged note is unavailable to two notes that link to it, and these and a third one keep their texts.
- `a_page_follows_every_instance_that_passes_its_values_on` (server): an open page changes when any instance in a chain gets another source.
- @TESTS@

## Updating a server and going back

Nothing is stored and no message changes.

## Size

The code does not reach the browser.

🤖 Generated with [Claude Code](https://claude.com/claude-code)

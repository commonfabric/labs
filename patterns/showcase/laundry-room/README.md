# Laundry room

Eighteen flats share two washing machines. Three neighbors use the same bookings
through three separate patterns:

- `main.tsx` is Kamil's board. It stores the bookings and shows the week as
  clotheslines. Its owner can add a dryer, which nobody has to book.
- `zofia/main.tsx` shows Zofia her next wash in very large Polish type, with one
  button to finish it and one to change it.
- `lena/main.tsx` gives Lena one line of text. `lena/laundry.sh` prints that
  line in a terminal and keeps it up to date.

The two views store no bookings. Each has a `connect` verb that takes a
reference to an installed board, and calls the board's own verbs to change
anything. Each declares what it needs in its `laundry.ts` and does not import
the board, so the board can gain outputs without a change to the views.

## People and flats

The server knows who sent an event, so nobody chooses who they are. A person
says once which flat is theirs, on the board, on Zofia's screen or with
`cf call "$board/settle" '{"flat":7}'`. The board stores that together with the
person's principal, and every verb acts for the sender's own flat. The views ask
the board who is looking (`myFlat` and `me`) and store nothing about people.
Zofia's screen also asks for her profile. Without that request, the server gives
the board no profile in a call from her screen, and she would appear as "Flat
3".

- Names and pictures come from the profile that each person's home offers
  (`Wish<InstanceRef<ProfileView>, "home", "profile">`). The board keeps a
  reference to the profile, so a changed name or picture shows without another
  event. It also keeps the name from the day the person settled in, for a viewer
  who cannot read the profile.
- The board and Zofia's screen show the picture from a profile, and the person's
  initial until the picture arrives. A person without a picture appears by name
  only.
- A person without a profile appears as "Flat 7". When their home offers a
  profile later, the board shows them a button that takes it over.
- Bookings belong to a flat. The first person in a flat is in at once. The next
  one waits until somebody who lives there lets them in, and then has the same
  rights. The bookings are removed when the last person moves out.
- The owner of the board can remove a person who took somebody else's flat.
- Whoever has booked a washer for today can put their wash in, also while the
  board still shows somebody else's. People forget to say that they took theirs
  out.
- A new board shows example neighbors, so that the week is not empty. They are
  marked with `*` in the week and with "(example)" elsewhere, and nobody can
  change their bookings. One leaves when a person moves into the flat, and the
  owner can take all of them down.

A view must match every field of a record that it reads. The board therefore
exports several small records and lists their fields one by one. A new kind of
information gets a new output, and the existing records keep their fields.

A change appears when the server has made it. Until then the board and Zofia's
screen show a few words at the bottom of the window, such as "Booking…". They
come from `data-pending-text` on the button and `data-pending-output` on the
line that shows them.

## Install

Install the board and the two views in one space, because a view cannot change a
board in another space. The people who use them need the `writer` role. Then
connect each view. `SPACE` is the address of the space, and the commands need
`jq`. Zofia's screen imports a file from the directory above it, so its bundle
starts there.

```sh
dir=patterns/showcase/laundry-room
lineage=$(cf save "$SPACE" "$dir/main.tsx" --first | jq -er .lineage)
board=$(cf instantiate "$SPACE" "$lineage" | jq -er .instance)
lineage=$(cf save "$SPACE" "$dir/zofia/main.tsx" --root "$dir" --first |
  jq -er .lineage)
zofia=$(cf instantiate "$SPACE" "$lineage" | jq -er .instance)
lineage=$(cf save "$SPACE" "$dir/lena/main.tsx" --first | jq -er .lineage)
lena=$(cf instantiate "$SPACE" "$lineage" | jq -er .instance)
cf call "$zofia/connect" "{\"laundry\":\"$board\"}"
cf call "$lena/connect" "{\"laundry\":\"$board\"}"
```

`lena/laundry.sh` reads the address of the installed line from `LAUNDRY_LINE`,
so run `export LAUNDRY_LINE="$lena"` before you use it.

## Test

```sh
cf test patterns/showcase/laundry-room
```

`cf test` cannot press a button that sends to another instance. The tests of
Zofia's screen check that the button is shown and send its event to the board.

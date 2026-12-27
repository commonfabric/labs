# Mika's Shop

A child who cannot read yet draws things and sells them to relatives. The first
person who presses one of the two buttons under "Who keeps this shop?" becomes
the keeper and from then on sees a shop without words. Everybody else comes in
as a customer, under the name of their profile.

## What moves when somebody buys

A thing is one row, and it never moves. A `Sale` row says whose it is. While
that row exists, the thing stands on the buyer's shelf, and every handler
refuses the keeper and the other customers. `buy` checks the price, the coins
and the shelf, takes the coins and adds the sale in one commit, so two people
cannot buy the same thing.

Giving a thing back removes the sale, returns the coins and puts the thing into
Mika's tray with the reason. Putting it on the shelf again counts as mending it.

The rows stay in the space of the shop. The owner of the space can install a new
version of this pattern or delete the space, and with it what others have
bought.

## Who can read what

| What                                                      | Who                    |
| --------------------------------------------------------- | ---------------------- |
| Things on the shelf                                       | Everybody, if open     |
| The shelf of a closed shop, and the tray                  | The keeper             |
| The paper on the desk                                     | The person who draws   |
| Portraits, names, coins, sales, messages, returned things | Everybody in the space |

The page says so beside the field for a message: Mika's bell reads it aloud, and
the other customers can read it too.

## The two frames

`iframe-paper/` is the sheet of paper, because a native view does not say where
a pointer is. It receives the crayon, the width and the present drawing, and
sends the whole drawing after each stroke. The arrow keys move the crayon, Shift
makes larger steps, and Space puts it down or lifts it.

`iframe-bell/` rings when somebody buys and reads a message aloud with a voice
of the device. A native view has no sound.

Everything else is native. A drawing is a list of round dots that one element
shows as its `box-shadow`, so a drawing keeps its shape at every size.

## Changing the pictures

`art/samples.mts` holds the nine first things and `art/icons.mts` the icons.
From this directory, `deno run --allow-write=. art/write.mts` writes
`samples.ts` and `icons.ts`. `deno task bundle-iframe-guests` rebuilds the
frames.

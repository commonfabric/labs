/** Saved providers behind the FabriChat picker. */

import { button, controlTest } from "@commonfabric/pattern-language/test";
import { Home } from "./home/main.tsx";
import { Poll } from "./fabrichat/poll.fixture.tsx";

/** Home lists saved references for its owner across sessions. */
export const library = controlTest(
  "only the Home owner saves and forgets a piece",
  (t) => {
    const owner = t.owner("Owner");
    const reopened = owner.session("Reopened");
    const visitor = t.writer("Visitor");
    const home = Home({ owner });
    const poll = Poll({});
    const second = Poll({ pinned: true });
    return [
      owner.sees(home.shareablePieces, []),
      visitor.sends(home.savePiece, { item: poll }).refused("role"),
      owner.sends(home.savePiece, { item: poll }),
      owner.sends(home.savePiece, { item: poll }),
      visitor.sees(home.shareablePieces, []),

      reopened.sees(home.shareablePieces, [{ item: poll }]),
      visitor.sees(home.shareablePiece, undefined),
      visitor.lacks(button("Forget · Best day?", home)),
      owner.sends(home.savePiece, { item: second }),
      owner.sees(home.shareablePiece, poll),
      visitor.lacks(button("Choose · Poll · Pinned", home)),
      reopened.presses(button("Choose · Poll · Pinned", home)),
      owner.sees(home.shareablePiece, second),
      reopened.presses(button("Forget · Poll · Pinned", home)),
      owner.sees(home.shareablePiece, poll),
      reopened.presses(button("Forget · Best day?", home)),
      owner.sees(home.shareablePiece, undefined),
      owner.sees(home.shareablePieces, []),
    ];
  },
);

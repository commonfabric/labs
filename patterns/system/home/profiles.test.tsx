/** Delivers real profile references through Home's shell callback. */
import { button, control, test } from "@commonfabric/pattern-language/test";

import { Home } from "./main.tsx";
import { ProfileFixture as Profile } from "./profile.fixture.tsx";

/** Each new session reads the owner's directory and has its own tab selection. */
export const profiles =
  test("keeps registered profiles across Home sessions", (t) => {
    const owner = t.owner("Owner");
    const other = owner.session("Reopen");
    const last = owner.session("Latest");
    const home = Home({ owner });
    const ada = Profile({});
    const bea = Profile({});
    const cleo = Profile({});
    const dina = Profile({});
    return [
      owner.presses(control("tab", "Profile", home)),
      owner.sees(home.profile, undefined),
      owner.sends(ada.rename, { displayName: "Ada" }),
      owner.sends(home.addProfile, {
        root: "cf://localhost/ada/~root",
        target: ada,
      }),
      owner.sees(home.profile, ada),
      owner.sees(home.profileNames, [{ name: "Ada" }]),
      other.sees(home.profile, ada),
      other.presses(control("tab", "Profile", home)),
      other.sends(bea.rename, { displayName: "Bea" }),
      other.sends(home.addProfile, {
        root: "cf://localhost/bea/~root",
        target: bea,
      }),
      other.sends(home.addProfile, {
        root: "cf://localhost/bea/~root",
        target: bea,
      }),
      other.sees(home.profiles, [{ target: ada, isDefault: true }, {
        target: bea,
        isDefault: false,
      }]),
      other.presses(button("Set default", home)),
      owner.sees(home.profile, bea),
      other.sends(ada.rename, { displayName: "Edited" }),
      owner.sees(ada.profile, { displayName: "Edited" }),
      last.sees(home.profileNames, [{ name: "Edited", isDefault: false }, {
        name: "Bea",
        isDefault: true,
      }]),
      owner.sees(home.profile, bea),
      other.sends(home.addProfile, {
        root: "cf://localhost/cleo/~root",
        target: cleo,
      }),
      other.sends(home.addProfile, {
        root: "cf://localhost/dina/~root",
        target: dina,
      }),
      last.presses(control("tab", "Profile", home)),
      last.sees(home.profiles, [
        { target: ada },
        { target: bea, isDefault: true },
        { target: cleo },
        { target: dina },
      ]),
      last.sees(home.profile, bea),
    ];
  });

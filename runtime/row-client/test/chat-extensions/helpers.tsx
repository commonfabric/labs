/** Live provider of the Team interface used by Installer and OfferHelp. */
import {
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

interface DirectoryTeam {
  name: string;
  members: Principal[];
}

/** A named group whose membership the reaction reads from the provider. */
export const Helpers = pattern((state: PatternState<DirectoryTeam>) => ({
  name: state.name,
  members: state.members,
}));

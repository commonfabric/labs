/**
 * The real people around the machine, as opposed to the invented builders on
 * the covers. A person is whoever is signed in, and their name and picture are
 * the ones in their own profile.
 */

import {
  type BlobRef,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

/** As much of somebody's profile as these patterns read. */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** The picture in a profile, for whoever can open the profile. */
export function pictureOf(
  profile: InstanceRef<ProfileView>,
): BlobRef | undefined {
  if (isUnavailable(profile.profile)) return undefined;
  const card = profile.profile;
  return card === undefined ? undefined : card.picture;
}

/** The round letter that stands for a person. */
export function circle(size: number): string {
  return `position:relative;display:inline-block;width:${size}px;height:${size}px;border-radius:50%;background-color:#2f6f9f;color:#f7efe0;text-align:center;font-size:${
    size / 2
  }px;line-height:${size}px;font-weight:700`;
}

/** The letter in the circle. */
export function letter(name: string): string {
  return name === "" ? "?" : name.slice(0, 1).toUpperCase();
}

/** Stands for somebody whose profile has no picture, next to their name. */
export const Initial = pattern((
  s: PatternState<{ name: string; size: number }>,
) => ({
  [UI]: (
    <span style={circle(s.size)}>
      {letter(s.name)}
    </span>
  ),
}));

/**
 * The picture from somebody's profile, next to their name. It lies over the
 * letter, which stays visible if the picture does not arrive. This is a
 * component of its own because one with an optional picture cannot be embedded.
 */
export const Portrait = pattern((
  s: PatternState<{ name: string; size: number; picture: BlobRef }>,
) => ({
  [UI]: (
    <span style={circle(s.size)}>
      {letter(s.name)}
      <img
        src={s.picture}
        alt=""
        style={`position:absolute;left:0px;top:0px;width:${s.size}px;height:${s.size}px;border-radius:50%;object-fit:cover`}
      />
    </span>
  ),
}));

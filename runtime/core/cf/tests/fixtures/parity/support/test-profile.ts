/** Supplies a local attested profile for the viewer who submits the name. */
import {
  type Default,
  handler,
  type PerUser,
  type Principal,
  type RepresentsCurrentUser,
} from "@commonfabric/pattern-language";
interface TestProfile {
  principal: RepresentsCurrentUser<Principal>;
  displayName: string;
}
export interface TestView {
  profile?: TestProfile;
}
export interface TestProfiles {
  testProfiles: Default<TestProfile[], []>;
  testViews: Default<TestView[], []>;
  profile?: PerUser<TestView>;
}
export const setTestProfile = handler<
  { detail: { value: string } },
  TestProfiles
>(({ detail }, s, { issuer }) => {
  s.testProfiles.push({ principal: issuer, displayName: detail.value });
  s.testViews.push({ profile: s.testProfiles.at(-1) });
  s.profile = s.testViews.at(-1);
});

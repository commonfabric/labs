/** @jsxImportSource @commonfabric/pattern-language */
import {
  type BlobRef,
  type Default,
  handler,
  type InstanceRef,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  type PerUser,
  type Principal,
  TITLE,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

interface Entry {
  name: string;
  kind: number;
  file: BlobRef;
}

interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

interface State {
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  files: PerSpace<Default<Entry[], []>>;
  user: PerUser<Default<number, 0>>;
  session: PerSession<Default<number, 0>>;
}

const add = handler<{ files: { name: string; file: BlobRef }[] }, State>(
  ({ files }, s) => {
    for (const f of files) {
      s.files.push({ name: f.name, kind: 1, file: f.file });
    }
  },
);

const show = handler<{ kind: number }, State>(({ kind }, s) => {
  s.user = kind;
  s.session = kind;
});

export default pattern((s: PatternState<State>) => {
  const open = show(s);
  const known = s.profile === undefined || isUnavailable(s.profile.profile)
    ? undefined
    : s.profile.profile;
  return {
    [TITLE]: "Files",
    [UI]: (
      <main>
        <h1>Files of {known?.displayName ?? "nobody"}</h1>
        <cf-file oncf-files={add(s)} />
        <button type="button" onClick={() => open({ kind: 1 })}>Show</button>
        {s.files.filter((e) => e.kind === 1).map((e) => (
          <p>
            <audio controls src={e.file} aria-label="always" />
          </p>
        ))}
        {s.user !== 0 && (
          <section>
            {s.files.filter((e) => e.kind === 1).map((e) => (
              <p>
                <audio controls src={e.file} aria-label="user condition" />
              </p>
            ))}
          </section>
        )}
        {s.session !== 0 && (
          <section>
            {s.files.filter((e) => e.kind === 1).map((e) => (
              <p>
                <audio controls src={e.file} aria-label="session condition" />
              </p>
            ))}
          </section>
        )}
        {s.files.filter((e) => e.kind === s.user).map((e) => (
          <p>
            <audio controls src={e.file} aria-label="user filter" />
          </p>
        ))}
        {s.files.filter((e) => e.kind === s.session).map((e) => (
          <p>
            <audio controls src={e.file} aria-label="session filter" />
          </p>
        ))}
      </main>
    ),
  };
});

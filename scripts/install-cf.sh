#!/usr/bin/env bash
# Install a checkout-aware copy of bin/cf. Outside any checkout it uses the
# primary worktree when that contains the Rust client.
set -euo pipefail

target_dir=""
dry_run=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --dir)
      target_dir="${2:-}"
      if [ -z "${target_dir}" ]; then
        echo "install-cf: --dir requires a path" >&2
        exit 2
      fi
      shift 2
      ;;
    --dry-run)
      dry_run=1
      shift
      ;;
    -h | --help)
      cat <<'USAGE'
Usage: deno task install-cf [--dir <path>] [--dry-run]

  --dir <path>   Install into <path> instead of an auto-detected directory.
  --dry-run      Report what would happen; change nothing.

Installs bin/cf on PATH with a default checkout for use outside the repository.
USAGE
      exit 0
      ;;
    *)
      echo "install-cf: unknown argument: $1" >&2
      exit 2
      ;;
  esac
done

repo_root="$(git rev-parse --show-toplevel)"

# Two separate questions, deliberately not conflated.
#
# WHICH SCRIPT to copy: this checkout's, always. You invoked this checkout's
# task, so this is the version you meant — including one carrying changes that
# have not landed on main yet.
source_path="${repo_root}/bin/cf"
if [ ! -f "${source_path}" ]; then
  echo "install-cf: ${source_path} not found." >&2
  exit 1
fi

# WHICH DEFAULT to bake in for when you are outside every checkout: the primary
# checkout, so it survives `git worktree remove`. The common dir is
# <primary>/.git for a normal clone. A primary that is not a usable checkout (a
# bare repo, say) leaves this one, which is worth saying out loud.
common_dir="$(cd "$(git rev-parse --git-common-dir)" && pwd -P)"
primary="$(dirname "${common_dir}")"
fell_back=0
if [ ! -f "${primary}/runtime/core/cf/Cargo.toml" ]; then
  fell_back=1
  primary="${repo_root}"
fi

on_path() {
  case ":${PATH}:" in
    *":$1:"*) return 0 ;;
    *) return 1 ;;
  esac
}

# Only ever choose a directory already on PATH — installing somewhere unreachable
# reproduces the silent failure this exists to prevent.
if [ -z "${target_dir}" ]; then
  for candidate in "${HOME}/.local/bin" "${HOME}/bin"; do
    if on_path "${candidate}"; then
      target_dir="${candidate}"
      break
    fi
  done
fi

if [ -z "${target_dir}" ]; then
  cat >&2 <<EOF
install-cf: no install directory found on your PATH.

  Checked: ${HOME}/.local/bin, ${HOME}/bin

  Add one to PATH and re-run, for example:

    mkdir -p "${HOME}/.local/bin"
    echo 'export PATH="\${HOME}/.local/bin:\${PATH}"' >> ~/.zshrc

  Or choose a directory explicitly:

    deno task install-cf --dir /somewhere/on/your/path
EOF
  exit 1
fi

install_path="${target_dir}/cf"
# Checked before the dry-run exit, so a dry run predicts the real run rather
# than reporting a success the real run would not deliver.
if [ ! -d "${target_dir}" ]; then
  echo "install-cf: ${target_dir} does not exist." >&2
  exit 1
fi

# Auto-detection only ever picks a directory already on PATH; an explicit --dir
# can point anywhere, and installing somewhere unreachable is precisely the
# silent failure this exists to prevent. Explicit intent is honored, but not
# quietly.
if ! on_path "${target_dir}"; then
  echo "install-cf: warning: ${target_dir} is not on your PATH," >&2
  echo "            so \`cf\` will not be runnable by name from it." >&2
fi

if [ "${dry_run}" -eq 1 ]; then
  echo "install-cf: would install ${install_path} (default checkout: ${primary})"
  echo "install-cf: would install ${shell_install_path}"
  exit 0
fi

# Replace only something this script wrote. A file someone put there by hand is
# not ours to clobber, and neither is a symlink pointing somewhere unrelated.
refuse_foreign_file() {
  if [ -e "$1" ] || [ -L "$1" ]; then
    if ! grep -q '^# installed by scripts/install-cf.sh$' "$1" 2>/dev/null; then
      echo "install-cf: $1 exists and was not installed by this script;" >&2
      echo "            leaving it alone. Remove it first, or use --dir." >&2
      exit 1
    fi
  fi
}

refuse_foreign_file "${install_path}"
tmp_path="${install_path}.install-cf.$$"
trap 'rm -f "${tmp_path}"' EXIT

{
  head -n 1 "${source_path}"
  echo "# installed by scripts/install-cf.sh"
  tail -n +2 "${source_path}" |
    sed "s|^DEFAULT_LABS_ROOT=\"\"$|DEFAULT_LABS_ROOT=\"${primary}\"|"
} >"${tmp_path}"

if ! grep -q "^DEFAULT_LABS_ROOT=\"${primary}\"$" "${tmp_path}"; then
  echo "install-cf: could not set the default checkout in the copy." >&2
  echo "            ${source_path} no longer has the expected DEFAULT_LABS_ROOT line." >&2
  exit 1
fi

chmod +x "${tmp_path}"
mv "${tmp_path}" "${install_path}"
trap - EXIT

echo "install-cf: installed ${install_path}"
echo "install-cf: default checkout ${primary} (used only outside any checkout)"

if [ "${fell_back}" -eq 1 ] && [ "${primary}" != "$(dirname "${common_dir}")" ]; then
  cat >&2 <<EOF

Warning: the default checkout is this one, not the primary, because
  $(dirname "${common_dir}")/runtime/core/cf/Cargo.toml
does not exist there yet. If this is a worktree and you later remove it, \`cf\`
will still work inside any other checkout, but not outside all of them. Update
the primary checkout and re-run for a stable default.
EOF
fi

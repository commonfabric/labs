#!/usr/bin/env bash
#
# Runs the FUSE tests that depend on the installed libfuse on each of several
# Linux distributions, each in a container of its own. It takes the container
# images to run them in. Where it is given none, it runs them in every image
# below, and where it is given `--released`, in all but those of distributions
# that change from day to day, which hold the libfuse that later releases will
# have.
#
# It runs the Deno on the path inside each container, so it needs a Linux
# machine, and an x86-64 one for the images that exist for no other processor.
# It needs Docker and `jq` as well.

set -uo pipefail
trap 'exit 130' INT TERM

if [ "$(uname -s)" != Linux ]; then
  echo "This runs the machine's Deno in Linux containers, and needs Linux." >&2
  exit 1
fi

released=(
  almalinux:8 almalinux:9 almalinux:10
  debian:12 debian:13
  fedora:latest
  ubuntu:22.04 ubuntu:24.04 ubuntu:26.04
)
changing=(archlinux:latest debian:sid fedora:rawhide ubuntu:devel)

if [ $# -eq 0 ]; then
  set -- "${released[@]}" "${changing[@]}"
elif [ "$1" = --released ]; then
  set -- "${released[@]}"
fi

root=$(cd "$(dirname "$0")/../../.." && pwd)
tests=(verify-structs.test.ts test/linux-mount.test.ts)
cd "$root/runtime/fuse" || exit 1
deno install --quiet --frozen --entrypoint "${tests[@]}" \
  test/linux-mount-daemon.ts || exit 1
deno=$(deno eval 'console.log(Deno.execPath())') || exit 1
cache=$(deno info --json | jq -er .denoDir) || exit 1
seed=$(deno task -q test-seed) || exit 1

# What each container runs: the packages the tests need, and the tests. The
# tests run as a user who is not root, so that `fusermount3` mounts for them.
commands=$(cat << 'CONTAINER'
if command -v apt-get > /dev/null; then
  apt-get update -qq
  apt-get install -qq --no-install-recommends \
    fuse3 gcc libc6-dev libfuse3-dev pkg-config > /dev/null
elif command -v dnf > /dev/null; then
  dnf install -q -y \
    fuse3 fuse3-devel gcc pkgconf-pkg-config shadow-utils util-linux > /dev/null
else
  pacman -Syu --noconfirm --needed fuse3 gcc pkgconf > /dev/null
fi
. /etc/os-release
echo "$PRETTY_NAME: libfuse $(pkg-config --modversion fuse3)"
useradd --create-home tester
chmod 666 /dev/fuse
runuser -u tester -- deno task deno-test --cached-only "$@"
CONTAINER
)

failed=()
for image in "$@"; do
  echo "::group::$image"
  # Mounting needs the device and the privilege to mount. The checkout and
  # Deno's cache are read-only, so that no container changes them.
  if docker run --rm --init --privileged --pull always --quiet \
    --env CI=true --env DEBIAN_FRONTEND=noninteractive \
    --env DENO_DIR=/deno-dir --env CF_TEST_SHUFFLE_SEED="$seed" \
    --volume "$root:/checkout:ro" --workdir /checkout/runtime/fuse \
    --volume "$deno:/usr/local/bin/deno:ro" --volume "$cache:/deno-dir:ro" \
    "$image" sh -ec "$commands" sh "${tests[@]}"; then
    result=passed
  else
    result=failed
    failed+=("$image")
  fi
  echo "::endgroup::"
  echo "$image: $result"
done

if [ ${#failed[@]} -gt 0 ]; then
  echo "::error::The FUSE tests failed on ${failed[*]}."
  exit 1
fi

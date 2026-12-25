#!/bin/sh
# Make a release on a Mac when GitHub gives no macOS machine: release/local.sh 0.2.0 [--publish]
# Takes the pushed tag from GitHub, runs the checks and builds all four archives into
# target/release-0.2.0. Publishes them only with --publish, by the account of `gh` or GH_TOKEN.
set -eu
repo=dzyga-lang/dzyga

usage() {
  echo "usage: release/local.sh VERSION [--publish]" >&2
  exit 2
}

fail() {
  echo "release/local.sh: $1" >&2
  exit 1
}

[ $# -eq 1 ] || { [ $# -eq 2 ] && [ "$2" = --publish ]; } || usage
version=${1#v}
publish=${2:-}
case $version in "" | *[!0-9.]*) usage ;; esac
[ "$(uname -s)" = Darwin ] || fail "macOS archives can only be built on a Mac"

cd "$(dirname "$0")/.."
dist=$PWD/target/release-$version
if [ -n "$publish" ]; then
  gh auth status >/dev/null || fail "\`gh\` is not signed in"
  if gh release view "v$version" -R "$repo" >/dev/null 2>&1; then
    fail "the release v$version already exists"
  fi
fi

# A clean copy of the tag: local changes and other builds do not get into the release.
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 1' HUP INT TERM
git clone -q --depth 1 -c advice.detachedHead=false --branch "v$version" \
  "https://github.com/$repo.git" "$work/dzyga"
cd "$work/dzyga"
grep -qx "version = \"$version\"" Cargo.toml || fail "Cargo.toml in v$version has another version"

# The same Rust as in the workflow.
RUSTUP_TOOLCHAIN=$(sed -n 's/^  RUSTUP_TOOLCHAIN: "\(.*\)"$/\1/p' .github/workflows/release.yml)
[ -n "$RUSTUP_TOOLCHAIN" ] || fail "no RUSTUP_TOOLCHAIN in release.yml"
export RUSTUP_TOOLCHAIN
targets="aarch64-apple-darwin x86_64-apple-darwin
  aarch64-unknown-linux-musl x86_64-unknown-linux-musl"
rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --component clippy,rustfmt \
  --no-self-update
# shellcheck disable=SC2086
rustup target add $targets

cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked

# The linker of macOS does not make Linux files, the one that comes with Rust does.
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
export CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld
# shellcheck disable=SC2046
cargo build --release --locked -p dzyga $(printf -- '--target %s ' $targets)

# Without it `tar` on macOS adds `._` files to the archives.
export COPYFILE_DISABLE=1
rm -rf "$dist"
mkdir -p "$dist"
for target in $targets; do
  release/archive.sh "$version" "$target"
  cp target/dist/* "$dist"
done
release/formula.sh "$version" "$dist" >/dev/null

# Start what this computer can start.
check() {
  name=$1
  shift
  answer=$("$@" --version) || fail "$name does not start"
  [ "$answer" = "dzyga $version" ] || fail "$name answers \`$answer\`"
  echo "$name: $answer"
}

check aarch64-apple-darwin target/aarch64-apple-darwin/release/dzyga
if arch -x86_64 /usr/bin/true 2>/dev/null; then
  check x86_64-apple-darwin arch -x86_64 target/x86_64-apple-darwin/release/dzyga
else
  echo "x86_64-apple-darwin: not started, there is no Rosetta"
fi
if docker info >/dev/null 2>&1; then
  for cpu in aarch64:arm64 x86_64:amd64; do
    target=${cpu%:*}-unknown-linux-musl
    docker build -q --platform "linux/${cpu#*:}" -t "dzyga-release-${cpu#*:}" -f - \
      "target/$target/release" >/dev/null <<'DOCKER'
FROM scratch
COPY dzyga /dzyga
ENTRYPOINT ["/dzyga"]
DOCKER
    check "$target" docker run --rm --network none --platform "linux/${cpu#*:}" \
      "dzyga-release-${cpu#*:}"
    docker image rm "dzyga-release-${cpu#*:}" >/dev/null
  done
else
  echo "Linux archives: not started, Docker is not running"
fi

if [ -n "$publish" ]; then
  gh release create "v$version" "$dist"/* -R "$repo" --verify-tag --title "Dzyga $version" \
    --generate-notes
else
  echo "The archives are in $dist, nothing is published"
fi

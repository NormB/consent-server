#!/usr/bin/env bash
# SPDX-License-Identifier: MIT OR Apache-2.0
# SPDX-FileCopyrightText: The consent-server contributors
# Runs here what GitHub runs for a pull request, with the same versions of the tools,
# so that GitHub does not have to. It checks the commit that is checked out
# against origin/main, and takes the parts that the change can break.
#
#   scripts/before-pr.sh           exits 0 when all passed, or 1 with what failed
#   scripts/before-pr.sh --push    then pushes the branch to origin, and leaves the
#                                  record "before-pr" on the commit
#
# On a pull request of the owner GitHub reads that record (scripts/proven_tree.py) and
# checks only the sign-offs and the text of the pull request. Without the record that
# pull request fails. For everybody else GitHub runs all of it, with or without one.
# scripts/test_before_pr.py fails when a workflow gets a step that is not here.
#
# The Rust checks run on a second machine too, one with x86_64, if you name it once:
#
#   git config before-pr.x86-64 USER@HOST
#
# It needs git, rustup and a C compiler with cmake, and ssh has to reach it without a
# question. The record is then "before-pr-x86_64", and a release needs no run of CI on
# GitHub. The work stays there in ~/before-pr/, for the next time.
#
# Not here: CodeQL, and links to other sites. GitHub does them on main. The image, the
# Debian packages and their unit are tried on GitHub, which has machines to throw away.
#
# It gets the pinned tools itself, but not osv-scanner and, on aarch64,
# cargo-mutants and cargo-fuzz (scripts/tools.sh has them for x86_64 alone). A change
# to the recorder needs Docker, and so do the programs of a release (scripts/programs.py),
# with dpkg-deb beside it.
set -euo pipefail
cd "$(dirname "$0")/.."

case "$#:${1:-}" in
  0:) push=no ;;
  1:--push) push=yes ;;
  *) echo "usage: scripts/before-pr.sh [--push]" >&2; exit 2 ;;
esac
branch="$(git symbolic-ref --quiet --short HEAD || true)"
if [ "$push" = yes ] && { [ -z "$branch" ] || [ "$branch" = main ]; }; then
  echo "before-pr: --push needs a branch, and not main" >&2
  exit 2
fi
[ -z "$(git status --porcelain)" ] || { echo "before-pr: commit your changes first: it checks a commit" >&2; exit 2; }
git fetch --quiet origin main
if ! git merge-base --is-ancestor origin/main HEAD; then
  echo "before-pr: origin/main has commits that this branch lacks: rebase first" >&2
  exit 2
fi
changed="$(git diff --name-only origin/main HEAD)"
[ -n "$changed" ] || { echo "before-pr: no change against origin/main" >&2; exit 2; }

commit="$(git rev-parse HEAD)"

# The versions that GitHub uses. They are fetched again when their list changes.
tools="$PWD/target/tools"
if ! cmp -s scripts/tools.sh "$tools/list"; then
  scripts/tools.sh "$tools" actionlint cargo-deny cargo-nextest gitleaks lychee typos zizmor zola
  cp scripts/tools.sh "$tools/list"
fi
export PATH="$tools:$PATH"

failed=()
part() { # name, then the command; all parts run, so that one round shows all
  local name="$1" start="$SECONDS" result=ok
  shift
  echo "== $name"
  "$@" || { result=FAILED; failed+=("$name"); }
  echo "== $name: $result, $((SECONDS - start)) s"
}
touches() { grep -qE "$1" <<<"$changed"; }
commands_of_the_docs() {
  cargo build --workspace --locked && scripts/check-docs.sh
}
on_x86_64() {
  local place
  place="before-pr/$(basename "$(git config remote.origin.url)" .git)"
  # shellcheck disable=SC2029  # the path is meant to be put in here
  ssh -o BatchMode=yes "$x86_64" "[ \$(uname -m) = x86_64 ] && git init --quiet $place" &&
    git push --quiet --no-verify --force "$x86_64:$place" "$commit:refs/before-pr/commit" &&
    ssh -o BatchMode=yes "$x86_64" "cd $place && exec flock .git/before-pr.lock bash -l" <<'EOF'
set -euo pipefail
git checkout --quiet --force --detach refs/before-pr/commit
git clean --quiet -ffdx --exclude=/target
if ! cmp -s scripts/tools.sh target/tools/list; then
  scripts/tools.sh target/tools cargo-deny cargo-nextest
  cp scripts/tools.sh target/tools/list
fi
export PATH="$PWD/target/tools:$PATH"
rustup toolchain install
# The tests write each change of a database through to the disk. In memory they do
# not wait for a slow one.
TMPDIR="$(mktemp -d -p /dev/shm before-pr.XXXXXX)"
export TMPDIR
trap 'rm -rf "$TMPDIR"' EXIT
rm -rf target/tmp # cargo's place for the same
ln -s "$TMPDIR" target/tmp
nice scripts/check-rust.sh
EOF
}
programs() {
  python3 -I scripts/programs.py build consent-server &&
    python3 -I scripts/programs.py build consent-client &&
    scripts/try-programs.sh archives
}
fuzz() {
  local target targets
  targets="$(scripts/fuzz.sh list)"
  for target in $targets; do
    scripts/fuzz.sh run "$target" 30 || return 1
  done
}
website() {
  python3 -I scripts/website.py build website/public && python3 -I scripts/website.py published
}

x86_64="$(git config before-pr.x86-64 || true)"
if [ -n "$x86_64" ]; then
  part "rust on x86_64" on_x86_64
else
  echo "before-pr: no machine with x86_64 is named: GitHub checks that at night, and before a release"
fi
part "repository" scripts/check-repo.sh
part "commit messages" python3 -I scripts/scan_forbidden.py commits origin/main..HEAD
part "known vulnerabilities" osv-scanner scan source --recursive ./
part "rust" scripts/check-rust.sh
part "mutants" scripts/mutants.sh origin/main
part "commands of the docs" commands_of_the_docs
part "website" website
if touches '^crates/consent-client/|^crates/consent-server/src/|^Cargo\.|^scripts/check-rtpengine\.sh$|^\.github/workflows/recorder\.yml$'; then
  part "rtpengine" scripts/check-rtpengine.sh
fi
if touches '^(crates|packaging)/|^Cargo\.(toml|lock)$|^rust-toolchain\.toml$|^scripts/(programs\.py|(publish-image|try-programs)\.sh)$|^website/static/try\.sh$|^\.github/workflows/programs\.yml$'; then
  part "programs" programs
fi
if touches '^(fuzz|\.clusterfuzzlite)/|^crates/consent-(client|server)/src/|^\.github/workflows/fuzz\.yml$'; then
  part "fuzz" fuzz
fi
if touches '^website/data/standards\.toml$|^scripts/standards\.py$|^\.github/workflows/standards\.yml$'; then
  part "standards" python3 -I scripts/standards.py remote
fi

if [ "${#failed[@]}" -gt 0 ]; then
  printf 'before-pr: FAILED: %s\n' "${failed[@]}" >&2
  exit 1
fi
if [ "$(git rev-parse HEAD)" != "$commit" ] || [ -n "$(git status --porcelain)" ]; then
  echo "before-pr: FAILED: the tree changed while it was checked" >&2
  exit 1
fi
echo "before-pr: ok: $commit, $SECONDS s"
if [ "$push" = yes ]; then
  git push --force-with-lease --set-upstream origin "$commit:refs/heads/$branch"
  record() { # name, where
    gh api --silent "repos/{owner}/{repo}/statuses/$commit" -f state=success -f context="$1" -f description="Passed on $2"
  }
  # This one first: GitHub waits for the other.
  [ -z "$x86_64" ] || record before-pr-x86_64 "Linux x86_64"
  record before-pr "$(uname -sm)"
  echo "before-pr: pushed $branch and left the record"
fi

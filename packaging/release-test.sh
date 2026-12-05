#!/usr/bin/env bash
# Checks packaging/release-name.sh (the names it gives a release, a nightly and a test build, and
# the tags it refuses) and packaging/nightly-notes.sh (a nightly's notes, in a throwaway
# repository).
# Run it from anywhere in a checkout: bash packaging/release-test.sh
set -uo pipefail
HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
v="$(sed -n 's/^procraft\.version=//p' "$HERE/../android/gradle.properties" | tr -d '\r' | head -n 1)"
out="$(mktemp)"
repo="$(mktemp -d)"
trap 'rm -rf "$out" "$repo"' EXIT
failed=0

# names <ref type> <ref name>: runs the script, its names in $out
names() {
  : >"$out"
  GITHUB_REF_TYPE="$1" GITHUB_REF_NAME="$2" "$BASH" "$HERE/release-name.sh" "$out" >/dev/null
}
# expect <what> <key=value>...: the last run's names are exactly these lines
expect() {
  local what="$1"
  shift
  diff <(printf '%s\n' "$@") "$out" >/dev/null || { echo "FAIL $what: $(tr '\n' ' ' <"$out")"; failed=1; }
}
good() {
  local what="$1" type="$2" name="$3"
  shift 3
  if names "$type" "$name"; then expect "$what" "$@"; else echo "FAIL $what: refused"; failed=1; fi
}
bad() {
  local tag="$1"
  if names tag "$tag"; then
    echo "FAIL tag '$tag': taken ($(tr '\n' ' ' <"$out"))"
    failed=1
  elif [ -s "$out" ]; then
    echo "FAIL tag '$tag': refused but wrote names"
    failed=1
  fi
}

# a release, as before: the tag names gradle.properties' version
good "release v$v" tag "v$v" "version=$v" "title=v$v" "prerelease=false"
# a run by hand: a test build at gradle.properties' version
good "test build" branch main "version=$v" "title=v$v" "prerelease=false"
good "test build of a branch" branch some-branch "version=$v" "title=v$v" "prerelease=false"
for t in "v$v-nightly.20261205.1" "v$v-nightly.20261205.2" "v$v-nightly.20261205.12" "v$v-nightly.20261231.3" \
  "v$v-nightly.20270101.1" "v$v-nightly.20261130.1"; do
  good "nightly $t" tag "$t" "version=${t#v}" "title=ProCraft $t (nightly)" "prerelease=true"
done
# tags that are neither the version nor a nightly of it
for t in "$v" "v$v.1" "v${v}x" "v$v-test.20261205.1" "v$v-Nightly.20261205.1" "v$v-nightly" \
  "v$v-nightly." "v$v-nightly.20261205" "v$v-nightly.20261205." "v$v-nightly.2026125.1" \
  "v$v-nightly.202612051.1" "v$v-nightly.20261305.1" "v$v-nightly.20261200.1" "v$v-nightly.20261232.1" \
  "v$v-nightly.20261205.0" "v$v-nightly.20261205.01" "v$v-nightly.20261205.1.2" "v$v-nightly.20261205.1-x" \
  "v$v-nightly.20261205.x" "v$v-nightly-20261205.1" "v$v-nightly.20261205.1 " "v$v-nightly.20261205.1-nightly.20261205.1" \
  "v9.9.9" "v9.9.9-nightly.20261205.1" "vv$v" "nightly" ""; do
  bad "$t"
done

# nightly-notes.sh, in a repository of its own: a release, a merged branch, two nightlies
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 GITHUB_REPOSITORY=owner/repo
export GIT_AUTHOR_NAME=t GIT_AUTHOR_EMAIL=t@t GIT_COMMITTER_NAME=t GIT_COMMITTER_EMAIL=t@t
unset GITHUB_SERVER_URL
U=https://github.com/owner/repo
git -C "$repo" init -q -b main
# each commit a second after the one before
n=0
d() {
  n=$((n + 1))
  export GIT_AUTHOR_DATE="@$((1765000000 + n)) +0000" GIT_COMMITTER_DATE="@$((1765000000 + n)) +0000"
}
c() { d && git -C "$repo" commit -q --allow-empty -m "$1"; }
c "feat: the first"
git -C "$repo" tag v1.0.0
c "fix: one (#3)"
git -C "$repo" switch -q -c side
c "fix: on a branch"
git -C "$repo" switch -q main
d && git -C "$repo" merge -q --no-ff -m "merge: the branch" side
git -C "$repo" tag v1.0.0-nightly.20261205.1
c "perf: two"
git -C "$repo" tag -a -m two v1.0.0-nightly.20261206.1
c "fix: three"
git -C "$repo" tag v1.0.1
c "fix: four"
git -C "$repo" tag v1.0.1-nightly.20261207.1
notes() { (cd "$repo" && "$BASH" "$HERE/nightly-notes.sh" "$@") >"$out" || { echo "FAIL notes $*: exit $?"; failed=1; }; }
# about <commit>: the lines every nightly's notes open with, what a nightly is and its commit
about() {
  local full
  full="$(git -C "$repo" rev-parse "$1^{commit}")"
  printf '%s\n' "These are in-development builds between releases, to test fixes and features that might be implemented for major releases; feedback is welcome. Source: [${full:0:7}]($U/commit/$full)" "" "Nightly builds are (not stable)."
}
# expect_notes <what> <the previous tag> <this tag> [<the commit, else this tag>]: the opening
# lines, then the line linking the two tags
expect_notes() {
  local want
  want="$(about "${4:-$3}")"$'\n\n'"A full list of changes from the previous release ($2) is available through the [Git commit log between the releases]($U/compare/$2...$3)."
  diff <(printf '%s\n' "$want") "$out" >/dev/null || { echo "FAIL notes $1:"; diff <(printf '%s\n' "$want") "$out"; failed=1; }
}
notes v1.0.0-nightly.20261205.1
expect_notes "after a release" v1.0.0 v1.0.0-nightly.20261205.1
notes v1.0.0-nightly.20261206.1
expect_notes "after a nightly" v1.0.0-nightly.20261205.1 v1.0.0-nightly.20261206.1
notes v1.0.0-nightly.20261206.2 main~3
expect_notes "on the same commit as the one before" v1.0.0-nightly.20261205.1 v1.0.0-nightly.20261206.2 main~3
notes v1.0.1-nightly.20261207.1
expect_notes "after a release that followed nightlies" v1.0.1 v1.0.1-nightly.20261207.1
notes v1.0.1-nightly.20261207.2 main
expect_notes "not yet tagged, after a nightly" v1.0.1-nightly.20261207.1 v1.0.1-nightly.20261207.2 main
notes v1.0.0
diff <(about v1.0.0) "$out" >/dev/null || { echo "FAIL notes with no release before: $(cat "$out")"; failed=1; }
GITHUB_SERVER_URL=https://example.com notes v1.0.0-nightly.20261205.1
grep -qF "(https://example.com/owner/repo/compare/v1.0.0...v1.0.0-nightly.20261205.1)." "$out" ||
  { echo "FAIL notes on another server: $(cat "$out")"; failed=1; }

if [ "$failed" = 0 ]; then echo "release-name.sh: all names right, every bad tag refused; nightly-notes.sh: notes right"; fi
exit "$failed"

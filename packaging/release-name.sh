#!/usr/bin/env bash
# The version the Release workflow (.github/workflows/release.yml) builds at and the names it gives
# the release, appended to the file named (the job's $GITHUB_OUTPUT) as key=value lines:
#
#   version=     the version the builds carry and their files are named by (procraft-<version>-...):
#                <version> for a release or a test build, <version>-nightly.<date>.<n> for a nightly
#                (the Android version name, and what the desktop and iPad apps' About and logs show)
#   title=       the GitHub release's title: the tag for a release, "ProCraft <tag> (nightly)"
#   prerelease=  true for a nightly (a pre-release, never the latest), else false
#
# <version> is procraft.version in android/gradle.properties, the one place the version comes
# from. A release is a pushed tag v<version>, which must name the version gradle.properties has. A
# nightly is a pushed tag v<version>-nightly.<YYYYMMDD>.<n>: the same version, the day it was built
# and that day's build number (1, 2, ...); gradle.properties stays as it is. Any other tag refuses,
# so nothing goes out under a number the app doesn't show. A run by hand (a test build) builds at
# <version>.
#
# Usage: packaging/release-name.sh <file>   (GITHUB_REF_TYPE and GITHUB_REF_NAME as a run has them)
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="${1:?usage: release-name.sh <file to append the names to>}"
fail() {
  echo "::error::$1"
  exit 1
}

listed="$(sed -n 's/^procraft\.version=//p' "$ROOT/android/gradle.properties" | tr -d '\r' | head -n 1)"
SEMVER='^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$'
printf '%s' "$listed" | grep -Eq "$SEMVER" ||
  fail "gradle.properties says procraft.version=$listed, not a version like 1.2.3 or 1.2.3-beta"
# what a nightly's tag adds to v<version>: the day (YYYYMMDD) and that day's build number
NIGHTLY='^-nightly\.[0-9]{4}(0[1-9]|1[0-2])(0[1-9]|[12][0-9]|3[01])\.[1-9][0-9]*$'

version="$listed" title="v$listed" prerelease=false
if [ "${GITHUB_REF_TYPE:-}" = tag ]; then
  tag="${GITHUB_REF_NAME:-}"
  rest="${tag#v"$listed"}"
  if [ "$rest" = "$tag" ]; then
    fail "the tag is $tag but gradle.properties says procraft.version=$listed: set it (and procraft.versionCode) before tagging"
  elif [ -n "$rest" ]; then
    printf '%s' "$rest" | grep -Eq "$NIGHTLY" ||
      fail "the tag is $tag but gradle.properties says procraft.version=$listed: a release is tagged v$listed, a nightly v$listed-nightly.<YYYYMMDD>.<n> (v$listed-nightly.20261205.1)"
    version="$listed$rest" title="ProCraft $tag (nightly)" prerelease=true
  else
    title="$tag"
  fi
fi
{
  echo "version=$version"
  echo "title=$title"
  echo "prerelease=$prerelease"
} >>"$OUT"

#!/usr/bin/env bash
# A nightly's release notes, which the Release workflow (.github/workflows/release.yml) writes
# itself, with nothing added by hand: a line saying what a nightly is and the commit it was built
# from, a line saying it is not stable, then a line linking to the commits since the release before
# it (the newest earlier tag, a nightly or a full release; left out when there is none).
#
# Usage: packaging/nightly-notes.sh <tag> [<commit>]   (prints the notes; the commit is the tag's
# when left out; GITHUB_SERVER_URL and GITHUB_REPOSITORY name the repository, as a workflow run
# has them. Needs the history and the tags: in CI checkout's fetch-depth 0.)
set -euo pipefail
tag="${1:?usage: nightly-notes.sh <tag> [<commit>]}"
commit="${2:-$tag}"
url="${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:?set GITHUB_REPOSITORY to owner/repo}"

# the nearest release tag the commit's history holds, other than this one
previous="$(git describe --tags --abbrev=0 --match 'v[0-9]*' --exclude "$tag" "$commit" 2>/dev/null || true)"
full="$(git rev-parse "$commit^{commit}")"
echo "These are in-development builds between releases, to test fixes and features that might be implemented for major releases; feedback is welcome. Source: [${full:0:7}]($url/commit/$full)"
echo
echo "Nightly builds are (not stable)."
if [ -n "$previous" ]; then
  echo
  echo "A full list of changes from the previous release ($previous) is available through the [Git commit log between the releases]($url/compare/$previous...$tag)."
fi

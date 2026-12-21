#!/bin/sh
# Submit a published release to winget (microsoft/winget-pkgs) from this machine.
#
#   pnpm winget:submit           # the version in src-tauri/tauri.conf.json
#   pnpm winget:submit 1.4.3
#
# Needs `komac` (brew install komac) and `gh` logged in with an account that can push to
# the fork cyberneura/winget-pkgs. See docs/winget.md.
set -eu

cd "$(dirname "$0")/.."
PACKAGE_ID=Cyberneura.Astragal
FORK_OWNER=cyberneura
REPO=cyberneura/astragal
VERSION="${1:-$(node -p "require('./src-tauri/tauri.conf.json').version")}"
VERSION="${VERSION#v}"

command -v komac >/dev/null || { echo "komac is not installed (brew install komac)." >&2; exit 1; }

# cyberneura rejects classic PATs, so use gh's login token (an OAuth App token) rather than a
# CI secret. It expires in a few hours and gh refreshes it, so it cannot be stored in CI
GITHUB_TOKEN="$(gh auth token)"
[ -n "$GITHUB_TOKEN" ] || { echo "gh is not logged in (gh auth login)." >&2; exit 1; }
export GITHUB_TOKEN
export KOMAC_FORK_OWNER="$FORK_OWNER"

url=$(gh api "repos/${REPO}/releases/tags/v${VERSION}" \
  --jq '.assets[] | select(.name | test("_x64-setup\\.exe$")) | .browser_download_url')
[ -n "$url" ] || { echo "Release v${VERSION} has no *_x64-setup.exe asset (or is not published)." >&2; exit 1; }

# 200 means it exists, 404 means it does not. Anything else (rate limit, outage) cannot be
# decided, so stop
exists() {
  status=$(gh api "repos/microsoft/winget-pkgs/contents/$1" --silent --include 2>/dev/null \
    | head -n 1 | awk '{print $2}' || true)
  case "$status" in
    200) return 0 ;;
    404) return 1 ;;
    *) echo "Could not check $1 in microsoft/winget-pkgs (HTTP ${status:-none})." >&2; exit 1 ;;
  esac
}
path="manifests/c/$(echo "$PACKAGE_ID" | tr . /)"
exists "$path" || { echo "${PACKAGE_ID} is not in microsoft/winget-pkgs. The first version is submitted by hand (docs/winget.md)." >&2; exit 1; }
if exists "$path/${VERSION}"; then
  echo "${PACKAGE_ID} ${VERSION} is already in microsoft/winget-pkgs."
  exit 0
fi
open=$(gh pr list --repo microsoft/winget-pkgs --state open \
  --search "\"${PACKAGE_ID} version ${VERSION}\" in:title" --json url --jq '.[0].url // ""')
if [ -n "$open" ]; then
  echo "A pull request for ${PACKAGE_ID} ${VERSION} is already open: ${open}"
  exit 0
fi

echo "Submitting ${PACKAGE_ID} ${VERSION} (${url})"
komac sync-fork
komac update "$PACKAGE_ID" \
  --version "$VERSION" \
  --urls "$url" \
  --release-notes-url "https://github.com/${REPO}/releases/tag/v${VERSION}" \
  --submit

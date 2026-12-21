#!/usr/bin/env bash
# Picks the next version, lands it on main, and watches the Release workflow that it starts.
# Called from `pnpm release [patch|minor|major]` (patch if omitted).
#
# Steps:
#   1. Verify that the working tree is clean and HEAD == origin/main
#   2. Compute the next version from tauri.conf.json's version according to the bump type
#   3. Rewrite the version in tauri.conf.json / package.json, then commit & push
#   4. Find the run that push started and watch it
#
# What starts the release is the push, not this script (the workflow's on: push).
# Even if this script fails the build still runs, and pushing the same version again does
# nothing because the workflow sees it as "already released".
#
# The version is incremented every time because rerunning the workflow with the same version
# as a published one makes tauri-action fail on a draft state mismatch.
# Automating the numbering structurally removes "forgot to bump and it failed" accidents.
#
# Requires the gh CLI (authenticated).
set -euo pipefail

cd "$(dirname "$0")/.."

BUMP="${1:-patch}"
case "${BUMP}" in
  patch | minor | major) ;;
  *)
    echo "Usage: pnpm release [patch|minor|major]  (default: patch)" >&2
    exit 1
    ;;
esac

# Check that gh exists and is authenticated before rewriting anything. The release itself starts
# from the push, so the build runs even without gh, but then this script ends without being able
# to watch. Saying so up front and stopping beats "ending without knowing whether it started".
if ! command -v gh >/dev/null 2>&1; then
  echo "Error: gh CLI not found. Install it and run 'gh auth login'." >&2
  exit 1
fi
if ! gh auth status >/dev/null 2>&1; then
  echo "Error: gh is not authenticated. Run 'gh auth login'." >&2
  exit 1
fi

# Numbering is done only from a clean main. This keeps uncommitted local changes from slipping in
# and prevents building while out of sync with origin/main (the build runs on origin/main's content).
if [ "$(git branch --show-current)" != "main" ]; then
  echo "Error: not on the 'main' branch. Switch to main first." >&2
  exit 1
fi
if [ -n "$(git status --porcelain)" ]; then
  echo "Error: working tree is not clean. Commit or stash your changes first." >&2
  exit 1
fi
# Give the refspec explicitly so origin/main is surely updated. The leading + is a forced update like
# clone's default refspec, so the fetch itself succeeds even after a force push; a mismatch is
# caught by the comparison below.
git fetch origin +main:refs/remotes/origin/main
if [ "$(git rev-parse HEAD)" != "$(git rev-parse origin/main)" ]; then
  echo "Error: local HEAD does not match origin/main. Push (or pull) first." >&2
  exit 1
fi

# Read the current version and compute the next one according to the bump type. Only a strict X.Y.Z
# is accepted (Number.isNaN(undefined) is false, so rejecting invalid values such as "1.2" or
# "1.2.3.4" requires validating the whole string with a regular expression).
CURRENT=$(node -p "require('./src-tauri/tauri.conf.json').version")
VERSION=$(node -e '
  const cur = process.argv[1];
  const bump = process.argv[2];
  if (!/^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$/.test(cur)) {
    console.error("Error: current version is not X.Y.Z: " + cur);
    process.exit(1);
  }
  const [maj, min, pat] = cur.split(".").map(Number);
  const next = bump === "major" ? [maj + 1, 0, 0]
    : bump === "minor" ? [maj, min + 1, 0]
    : [maj, min, pat + 1];
  process.stdout.write(next.join("."));
' "${CURRENT}" "${BUMP}")

echo "Bumping version: ${CURRENT} -> ${VERSION} (${BUMP})"

# Update the version in tauri.conf.json / package.json. Both files are read first, and written only
# after confirming the replacement succeeds (avoiding a half-done state where only one is updated).
# The JSON is parsed to find the top-level version value, and exactly that value is replaced
# (without reformatting the whole file, and without hitting a version key elsewhere by mistake).
node -e '
  const fs = require("fs");
  const version = process.argv[1];
  const files = ["src-tauri/tauri.conf.json", "package.json"];
  const edits = files.map((file) => {
    const text = fs.readFileSync(file, "utf8");
    const old = JSON.parse(text).version;
    if (typeof old !== "string") {
      throw new Error("no top-level string version in " + file);
    }
    const esc = old.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
    const needle = new RegExp("(\"version\"\\s*:\\s*\")" + esc + "(\")");
    const out = text.replace(needle, "$1" + version + "$2");
    if (out === text) throw new Error("version not replaced in " + file);
    return { file, out };
  });
  for (const e of edits) fs.writeFileSync(e.file, e.out);
' "${VERSION}"

git add src-tauri/tauri.conf.json package.json
git commit -m "chore: release v${VERSION}"
if ! git push origin HEAD:main; then
  echo "Error: push failed. The local release commit remains." >&2
  echo "  Undo it:  git reset --hard origin/main" >&2
  echo "  Or retry: git push origin HEAD:main" >&2
  exit 1
fi

echo "Waiting for the release build of v${VERSION} ..."

# A run started by a push shows up in the API after a short delay, so poll for it.
# Look for "the run whose head is the bump commit just pushed", not "the latest run":
# even if another push comes in while waiting, someone else's run is not watched.
# The version is incremented every time, so only this one run has this SHA.
RELEASE_SHA=$(git rev-parse HEAD)

# Without `|| true`, a transient GitHub API error lets set -e kill the whole retry loop
# (X=$(failing-cmd) exits immediately under set -e). This loop waits while "the run has not
# appeared yet", so a failure is treated as an empty string.
# 60 times x 2 seconds = 2 minutes at most. The run list API can lag, and a shorter wait misjudges.
RUN_ID=""
for _ in $(seq 1 60); do
  sleep 2
  RUN_ID=$(gh run list --workflow=release.yml --branch main --limit 20 \
    --json databaseId,headSha \
    --jq "[.[] | select(.headSha == \"${RELEASE_SHA}\")] | .[0].databaseId // \"\"" \
    2>/dev/null || true)
  if [ -n "${RUN_ID}" ]; then
    break
  fi
done
if [ -z "${RUN_ID}" ]; then
  # It just was not found; the run itself is most likely running (it only cannot be watched).
  echo "Error: could not find the workflow run within 2 minutes." >&2
  echo "  The build may still be running. Check it with:" >&2
  echo "    gh run list --workflow=release.yml" >&2
  exit 1
fi
echo "Watching run ${RUN_ID} ..."
gh run watch "${RUN_ID}" --exit-status

echo "Done: https://github.com/cyberneura/astragal/releases/tag/v${VERSION}"

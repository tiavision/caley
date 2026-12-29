#!/usr/bin/env bash
# Puts a bundle on Google Play's internal test, or, called without one, only checks that it could:
#
#   PLAY_TOKEN=<access token> play-internal.sh [caley-app-<version>.aab]
#
# The internal test is the only track this names, and it is not to be made a parameter: anything further is the
# owner's to do in the Play Console. All changes are made in an "edit", which counts for nothing until it is committed.
set -euo pipefail

bundle="${1:-}"
app=dev.tiaforge.caley
host="${PLAY_HOST:-https://androidpublisher.googleapis.com}" # (another one in play-internal.test.sh)
edits="androidpublisher/v3/applications/$app/edits"
answer="$(mktemp)"
edit=""

fail() { echo "::error::$1"; exit 1; }

# call <method> <path> [curl arguments]: the answer is in $answer; false when Google refused
call() {
  local method="$1" path="$2" status
  shift 2
  : > "$answer"
  status="$(curl -sS --max-time 600 -o "$answer" -w '%{http_code}' -X "$method" -H "Authorization: Bearer $PLAY_TOKEN" "$@" "$host/$path")" || status=000
  [[ "$status" == 2* ]]
}

why() { jq -r '.error.message // empty' "$answer" 2>/dev/null | tr '\n' ' ' | grep . || echo "no answer that says why"; }

drop() {
  if [ -n "$edit" ]; then
    curl -sS --max-time 60 -o /dev/null -X DELETE -H "Authorization: Bearer $PLAY_TOKEN" "$host/$edits/$edit" || true
    edit=""
  fi
}
trap 'drop; rm -f "$answer"' EXIT

open_edit() {
  call POST "$edits" -H 'Content-Type: application/json' -d '{}' || fail "Google Play does not let this workflow in (docs/phone-app.md, \"New versions by themselves\"): $(why)"
  edit="$(jq -er .id "$answer")"
}

# an app whose setup in the Play Console is not finished may get only drafts from here
only_drafts() { [[ "$(why)" == *"draft app"* ]]; }

if [ -z "$bundle" ]; then
  open_edit
  call GET "$edits/$edit/tracks/internal" || fail "the internal test cannot be read: $(why)"
  track="$(cat "$answer")"
  codes="$(jq -r '[.releases[]?.versionCodes[]?] | join(", ")' <<< "$track")"
  # the internal test as it is, written back and never committed: says whether this may write there
  if [ -n "$codes" ]; then
    if ! { call PUT "$edits/$edit/tracks/internal" -H 'Content-Type: application/json' -d "$track" && call POST "$edits/$edit:validate" -d ''; }; then
      if only_drafts; then
        echo "::warning::The access works, but Google takes only drafts while the app's setup in the Play Console is not finished: each release then waits there for its rollout."
        exit 0
      fi
      fail "the internal test cannot be changed: $(why)"
    fi
  fi
  echo "::notice::The access to Google Play works. Nothing was changed. In the internal test: version code ${codes:-none}"
  exit 0
fi

[ -f "$bundle" ] || fail "there is no bundle $bundle"

# put <status>: the bundle on the internal test, in an edit of its own
put() {
  local code
  open_edit
  call POST "upload/$edits/$edit/bundles?uploadType=media" -H 'Content-Type: application/octet-stream' --data-binary "@$bundle" || return 1
  code="$(jq -er .versionCode "$answer")" || return 1
  call PUT "$edits/$edit/tracks/internal" -H 'Content-Type: application/json' \
    -d "{\"track\":\"internal\",\"releases\":[{\"versionCodes\":[\"$code\"],\"status\":\"$1\"}]}" || return 1
  # by default a commit would withdraw what Google is reviewing just then
  call POST "$edits/$edit:commit?changesInReviewBehavior=ERROR_IF_IN_REVIEW" -d '' || return 1
  edit=""
  echo "$code" > "$answer"
}

if put completed; then
  echo "::notice::Version code $(cat "$answer") is in Google Play's internal test"
elif only_drafts; then
  drop
  put draft || fail "Google Play did not take the bundle: $(why)"
  echo "::warning::Version code $(cat "$answer") waits as a draft in Google Play's internal test: roll it out in the Play Console. Google takes only drafts from here while the app's setup there is not finished."
else
  fail "Google Play did not take the bundle: $(why)"
fi

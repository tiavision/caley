#!/usr/bin/env bash
# play-internal.sh against a stand-in for Google Play: what it sends in each case, and that it leaves nothing half done
set -euo pipefail
cd "$(dirname "$0")"
dir="$(mktemp -d)"
trap 'kill $server 2>/dev/null; rm -rf "$dir"' EXIT
printf 'bundle' > "$dir/a.aab"
cat > "$dir/play.py" <<'P'
import http.server, json, os, sys
d = sys.argv[1]
class H(http.server.BaseHTTPRequestHandler):
    def log_message(self, *a): pass
    def do(self):
        body = self.rfile.read(int(self.headers.get('Content-Length') or 0)).decode()
        case = open(d + '/case').read()
        path = self.path.replace('androidpublisher/v3/applications/dev.tiaforge.caley/', '')
        with open(d + '/log', 'a') as f: f.write(f'{self.command} {path} {body}\n')
        def say(status, value):
            b = json.dumps(value).encode()
            self.send_response(status); self.send_header('Content-Length', str(len(b))); self.end_headers(); self.wfile.write(b)
        no = lambda status, m: say(status, {'error': {'message': m}})
        draft = 'Only releases with status draft may be created on draft app.'
        if self.headers.get('Authorization') != 'Bearer t': return no(401, 'who?')
        if path == '/edits': return no(403, 'The caller does not have permission') if case == 'refused' else say(200, {'id': 'E'})
        if '/bundles' in path: return no(403, 'Version code 7 has already been used.') if case == 'used' else say(200, {'versionCode': 7})
        if self.command == 'GET': return say(200, {'track': 'internal', 'releases': [{'versionCodes': ['6'], 'status': 'completed'}]})
        if self.command == 'PUT': open(d + '/status', 'w').write(json.loads(body)['releases'][0]['status'])
        if (':commit' in path or ':validate' in path) and case == 'draft' and open(d + '/status').read() != 'draft': return no(400, draft)
        if ':commit' in path and case == 'review': return no(400, 'Changes are in review')
        say(200, {})
    do_GET = do_POST = do_PUT = do_DELETE = do
s = http.server.ThreadingHTTPServer(('127.0.0.1', 0), H)
open(d + '/port', 'w').write(str(s.server_port))
s.serve_forever()
P
python3 -I "$dir/play.py" "$dir" &
server=$!
for _ in $(seq 50); do [ -s "$dir/port" ] && break; sleep 0.1; done
export PLAY_TOKEN=t PLAY_HOST="http://127.0.0.1:$(cat "$dir/port")" NO_PROXY=127.0.0.1 no_proxy=127.0.0.1

# try <case> <exit code> <words it says> [bundle]
try() {
  local code=0
  printf %s "$1" > "$dir/case"; : > "$dir/log"
  ./play-internal.sh "${@:4}" > "$dir/out" 2>&1 || code=$?
  if [ "$code" != "$2" ] || ! grep -q "$3" "$dir/out"; then echo "$1: exit $code"; cat "$dir/out" "$dir/log"; exit 1; fi
}
logged() { grep -qF -- "$1" "$dir/log" || { echo "not sent: $1"; cat "$dir/log"; exit 1; }; }
never() { if grep -qF -- "$1" "$dir/log"; then echo "sent: $1"; cat "$dir/log"; exit 1; fi; }

try fine 0 '::notice::Version code 7' "$dir/a.aab"
logged 'POST /upload/edits/E/bundles?uploadType=media bundle'
logged 'PUT /edits/E/tracks/internal {"track":"internal","releases":[{"versionCodes":["7"],"status":"completed"}]}'
logged 'POST /edits/E:commit?changesInReviewBehavior=ERROR_IF_IN_REVIEW'
never DELETE
try draft 0 '::warning::Version code 7 waits as a draft' "$dir/a.aab"
logged DELETE
logged '"status":"draft"'
for case in used review; do try $case 1 '::error::Google Play did not take the bundle' "$dir/a.aab"; logged DELETE; done
try refused 1 '::error::Google Play does not let this workflow in' "$dir/a.aab"
try fine 1 '::error::there is no bundle' "$dir/none.aab"
# only a check
try fine 0 'version code 6'; logged :validate; logged DELETE; never :commit; never bundles
try draft 0 '::warning::The access works'; logged DELETE; never :commit
try refused 1 '::error::Google Play does not let this workflow in'
echo "all as it should be"

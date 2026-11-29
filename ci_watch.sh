#!/bin/bash
# Монитор последнего CI-прогона: ждёт завершения, качает логи при ошибке.
# Использование: ci_watch.sh [sha]
set -e
cd "$(dirname "$0")"
SHA="${1:-$(git rev-parse HEAD)}"

CRED=$(printf "protocol=https\nhost=github.com\n\n" | git credential fill)
TOKEN=$(echo "$CRED" | grep '^password=' | cut -d= -f2-)
printf "Authorization: Bearer %s" "$TOKEN" > /tmp/ghh.txt
trap 'rm -f /tmp/ghh.txt' EXIT

for i in $(seq 1 90); do
  sleep 30
  RES=$(curl -s -H @/tmp/ghh.txt "https://api.github.com/repos/Lolicks/openkeeper-rs/actions/runs?head_sha=$SHA" | python -c "
import json, sys
d = json.load(sys.stdin)
runs = d.get('workflow_runs', [])
if runs:
    r = runs[0]
    print(r['id'], r['status'], r['conclusion'] or '-')
else:
    print('- none -')
")
  echo "[$i] sha=${SHA:0:7} -> $RES"
  case "$RES" in *completed*) break;; esac
done

RUN_ID=$(echo "$RES" | cut -d' ' -f1)
if echo "$RES" | grep -q "success"; then
  echo "=== CI УСПЕХ ==="
  exit 0
fi
if echo "$RES" | grep -q "failure"; then
  echo "=== CI ПРОВАЛ, забираю логи ==="
  curl -s -H @/tmp/ghh.txt "https://api.github.com/repos/Lolicks/openkeeper-rs/actions/runs/$RUN_ID/jobs" > /tmp/jobs.json
  for JID in $(python -c "
import json
d = json.load(open('/tmp/jobs.json'))
for j in d['jobs']:
    if j['conclusion'] == 'failure':
        print(j['id'])
"); do
    curl -s -L -H @/tmp/ghh.txt "https://api.github.com/repos/Lolicks/openkeeper-rs/actions/jobs/$JID/logs" > "/tmp/ci_fail_$JID.txt"
    echo "--- ошибки job $JID ---"
    grep -E "error\[|^error:|error:" "/tmp/ci_fail_$JID.txt" | grep -v "0 errors" | sed 's/\x1b\[[0-9;]*m//g' | head -30
  done
fi

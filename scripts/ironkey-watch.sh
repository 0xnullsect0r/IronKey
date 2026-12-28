#!/usr/bin/env bash
# ironkey-watch.sh - daily watcher (systemd user timer on AriPC) for IronKey's one open item:
# the real-hardware test (GitHub issue #11). Also flags a red CI on main or a stale stick copy
# (stick version read from the P515 watcher). Writes .work/watch/STATUS.md; notify-send on changes.
set -uo pipefail
R=0xnullsect0r/IronKey; ISSUE=11
W=$(cd "$(dirname "$0")/.." && pwd)/.work/watch; mkdir -p "$W"
ST=$(gh issue view $ISSUE -R $R --json state,comments -q '.state + " " + (.comments|length|tostring)' 2>/dev/null || echo "? ?")
CI=$(gh run list -R $R -w CI -b main -L 1 --json conclusion -q '.[0].conclusion' 2>/dev/null || echo ?)
REL=$(gh api repos/$R/releases/latest -q .tag_name 2>/dev/null | sed 's/^v//' || echo ?)
STICK=$(grep -oE 'IronKey latest: [^ ]+ \(stick [^)]+\)' /home/aric/Projects/usb-stick/watch/STATUS.md 2>/dev/null | grep -oE 'stick [0-9.]+' | cut -d' ' -f2)
NEW="hardware-issue: $ST | CI main: $CI | release: $REL | stick: ${STICK:-?}"
OLD=$(sed -n 2p "$W/STATUS.md" 2>/dev/null)
printf '# IronKey watch %s\n%s\n' "$(date -Is)" "$NEW" > "$W/STATUS.md"
cat "$W/STATUS.md" >> "$W/watch.log"
if [ "$NEW" != "$OLD" ]; then
  case "$ST" in CLOSED*) notify-send "IronKey" "Real-hardware test issue #$ISSUE closed: read it and update HANDOFF" 2>/dev/null || true;; esac
  [ "$CI" = failure ] && notify-send -u critical "IronKey" "CI on main failed" 2>/dev/null || true
  [ -n "${STICK:-}" ] && [ "$STICK" != "$REL" ] && notify-send "IronKey" "Stick has $STICK, latest is $REL" 2>/dev/null || true
fi
exit 0

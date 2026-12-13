#!/usr/bin/env bash
# Synthetic lock check without locking the screen: starts `tt-cli lockwatch`, emits every signal the
# Linux monitor listens to with gdbus (system bus: login1; session bus: ScreenSaver), and prints the
# send-to-print latency per event. Proves bus -> zbus -> parser -> callback. A real GNOME/KDE lock
# is only proven by locking a real session.
#
# usage: fake-lock.sh <path/to/tt-cli> [rounds]
set -euo pipefail
cli=${1:?usage: fake-lock.sh <path/to/tt-cli> [rounds]}
rounds=${2:-10}
out=$(mktemp)
sent=$(mktemp)
trap 'kill "$pid" 2>/dev/null || true; [ -n "${KEEP:-}" ] && cp "$out" "$KEEP.out" && cp "$sent" "$KEEP.sent"; rm -f "$out" "$sent"' EXIT

"$cli" lockwatch >"$out" &
pid=$!
until grep -q '^watching' "$out"; do sleep 0.05; done
grep '^hooked' "$out"

s=/org/freedesktop/login1/session/_1
m=/org/freedesktop/login1
emit() { # label bus path signal args...
  local label=$1 bus=$2 path=$3 sig=$4
  shift 4
  echo "${EPOCHREALTIME/./} $label" >>"$sent"
  gdbus emit "--$bus" --object-path "$path" --signal "$sig" "$@" >/dev/null
  sleep 0.1
}
for _ in $(seq "$rounds"); do
  emit Locked   system  $s org.freedesktop.login1.Session.Lock
  emit Unlocked system  $s org.freedesktop.login1.Session.Unlock
  emit Locked   system  $s org.freedesktop.DBus.Properties.PropertiesChanged \
    "'org.freedesktop.login1.Session'" "{'LockedHint': <true>}" "@as []"
  emit Unlocked system  $s org.freedesktop.DBus.Properties.PropertiesChanged \
    "'org.freedesktop.login1.Session'" "{'LockedHint': <false>}" "@as []"
  emit Sleep    system  $m org.freedesktop.login1.Manager.PrepareForSleep true
  emit Wake     system  $m org.freedesktop.login1.Manager.PrepareForSleep false
  emit Locked   session /org/freedesktop/ScreenSaver org.freedesktop.ScreenSaver.ActiveChanged true
  emit Unlocked session /org/freedesktop/ScreenSaver org.freedesktop.ScreenSaver.ActiveChanged false
  emit Locked   session /org/gnome/ScreenSaver org.gnome.ScreenSaver.ActiveChanged true
  emit Unlocked session /org/gnome/ScreenSaver org.gnome.ScreenSaver.ActiveChanged false
done
sleep 0.3

# Pair the i-th send with the i-th printed event; every send must produce exactly one event.
grep -E '^[0-9:.]+Z ' "$out" | paste -d' ' "$sent" - | awk '
  { want=$2; got=$4; src=$5; sub("source=","",src); t=$6; sub("at_unix_us=","",t)
    ms=(t-$1)/1000; n++; if (want!=got) bad++; lat[n]=ms; if (ms>mx) { mx=ms; mxi=n }
    if (n<=10) printf "%-8s %-31s %7.2f ms\n", got, src, ms }
  END {
    asort(lat)
    printf "events=%d mismatched=%d sent=%d\n", n, bad+0, NR
    printf "latency ms: min %.2f median %.2f p90 %.2f max %.2f\n", lat[1], lat[int((n+1)/2)], lat[int(n*0.9)], lat[n]
    printf "max at event #%d\n", mxi
  }'
echo "sends=$(wc -l <"$sent") printed=$(grep -cE '^[0-9:.]+Z ' "$out")"

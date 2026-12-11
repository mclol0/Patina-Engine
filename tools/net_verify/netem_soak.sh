#!/usr/bin/env bash
# Two-host network soak over a shaped virtual link.
#
# Creates two network namespaces joined by one veth pair (10.99.0.1 <-> 10.99.0.2), runs
# patina-net-server in `patina-a` and the net_soak bots in `patina-b`, and cycles netem
# profiles on the two veth ends. Nothing else is touched: the veth pair is created inside the
# namespaces, so it never exists in the host namespace, and no route, firewall rule, sysctl,
# existing interface or existing qdisc is changed. It needs sudo for modprobe, `ip netns` and
# `tc` on the veth ends only; the server and the bots run as the invoking user.
#
# The host's links, addresses, routes and qdiscs are recorded before setup, after setup,
# every few minutes during the soak and after teardown. Any difference stops the soak and
# tears down the namespaces. So does DBZFE or Clipper no longer running.
#
# Usage: tools/net_verify/netem_soak.sh OUT_DIR TOTAL_SECS PROFILE_SECS QUIC_BOTS WS_BOTS
# Needs: target/debug/patina-net-server (--features quic) and target/debug/examples/net_soak.
set -euo pipefail

OUT=${1:?output directory}
TOTAL_SECS=${2:?total seconds}
PROFILE_SECS=${3:?seconds per profile}
QUIC_BOTS=${4:?QUIC bots}
WS_BOTS=${5:?WebSocket bots}

REPO=$(cd "$(dirname "$0")/../.." && pwd)
# Copied into OUT_DIR at start, so a rebuild or build-junk cleanup during a long soak cannot
# change or delete what is running.
SERVER_BIN=$OUT/bin/patina-net-server
SOAK_BIN=$OUT/bin/net_soak
NS_A=patina-a
NS_B=patina-b
ME=$(id -un)

mkdir -p "$OUT"
LOG=$OUT/driver.log
log() { echo "$(date -u +%FT%TZ) $*" | tee -a "$LOG"; }

# Profiles: name, then netem arguments for each direction (empty = no netem qdisc).
# `outage` drops everything for 15 s (past QUIC's 10 s idle timeout), then runs clean. All bots
# share the one link, so `rate` limits them together, not each player.
PROFILES=(
  "clean|"
  "broadband|delay 20ms 5ms distribution normal loss 0.1%"
  "wifi|delay 40ms 20ms distribution normal loss 1% duplicate 0.5% reorder 2% 50%"
  "mobile|delay 80ms 30ms distribution normal loss 3% reorder 5% 50% rate 4mbit"
  "bad|delay 150ms 50ms distribution normal loss 8% duplicate 1% corrupt 0.1% reorder 5% 50%"
  "outage|"
)

# SOAK_PROFILES="clean outage" runs only the named profiles, in the order above.
if [[ -n ${SOAK_PROFILES:-} ]]; then
  kept=()
  for entry in "${PROFILES[@]}"; do
    [[ " $SOAK_PROFILES " == *" ${entry%%|*} "* ]] && kept+=("$entry")
  done
  PROFILES=("${kept[@]}")
fi

host_state() {
  {
    echo "## links"; ip -br link
    echo "## addresses"; ip -br addr
    echo "## routes"; ip route; ip -6 route
    echo "## rules"; ip rule
    echo "## qdiscs"; tc qdisc show
    echo "## namespaces"; ip netns list
  } 2>&1
}

services() {
  {
    echo "dbzfe: $(pgrep -f 'dbzfe-server' | tr '\n' ' ')"
    echo "clipper: $(pgrep -f 'clipper serve' | tr '\n' ' ')"
  }
}

services_running() {
  pgrep -f 'dbzfe-server' >/dev/null && pgrep -f 'clipper serve' >/dev/null
}

SERVER_PID=
SOAK_PID=
CREATED=0
# The server and bots are started through root sudo, so `kill -0` cannot see them; /proc can.
alive() { [[ -n ${1:-} && -e /proc/$1 ]]; }

teardown() {
  set +e
  [[ -n $SOAK_PID ]] && pkill -TERM -u "$ME" -f "^$SOAK_BIN " 2>/dev/null
  if [[ -n $SERVER_PID ]]; then
    # SIGTERM makes the server export its replay before exiting.
    pkill -TERM -u "$ME" -f "^$SERVER_BIN " 2>/dev/null
    for _ in $(seq 1 50); do pgrep -u "$ME" -f "^$SERVER_BIN " >/dev/null || break; sleep 0.2; done
    pkill -KILL -u "$ME" -f "^$SERVER_BIN " 2>/dev/null
  fi
  if [[ $CREATED == 1 ]]; then
    # Deleting a namespace deletes the veth end inside it, and with it the pair.
    sudo -n ip netns del "$NS_B" 2>>"$LOG"
    sudo -n ip netns del "$NS_A" 2>>"$LOG"
    CREATED=0
  fi
  host_state > "$OUT/host_after_teardown.txt"
  services >> "$OUT/services.txt"
  if diff -u "$OUT/host_before.txt" "$OUT/host_after_teardown.txt" > "$OUT/host_diff_teardown.txt"; then
    log "teardown: host state identical to before"
  else
    log "teardown: HOST STATE DIFFERS from before, see host_diff_teardown.txt"
  fi
}
trap teardown EXIT
trap 'log "interrupted"; exit 130' INT TERM

# ---- Preconditions -------------------------------------------------------------------------
mkdir -p "$OUT/bin"
cp "$REPO/target/debug/patina-net-server" "$SERVER_BIN" 2>/dev/null \
  && cp "$REPO/target/debug/examples/net_soak" "$SOAK_BIN" 2>/dev/null \
  || { log "build patina-net-server and net_soak (--features quic) first"; exit 1; }
log "commit $(git -C "$REPO" rev-parse --short HEAD)$(git -C "$REPO" diff --quiet || echo '+changes')"
sudo -n true || { log "sudo needs a password; not continuing"; exit 1; }
host_state > "$OUT/host_before.txt"
services > "$OUT/services.txt"
services_running || { log "DBZFE or Clipper is not running before setup; not continuing"; exit 1; }
if ip netns list | grep -qE "^($NS_A|$NS_B)( |$)"; then
  log "namespace $NS_A or $NS_B already exists; not continuing"; exit 1
fi
if ip -br addr | grep -q '10\.99\.0\.'; then
  log "10.99.0.0/24 is already in use on the host; not continuing"; exit 1
fi
log "preconditions ok: $(services | tr '\n' ';')"

# ---- Setup ---------------------------------------------------------------------------------
sudo -n modprobe sch_netem
sudo -n modprobe veth
sudo -n ip netns add "$NS_A"
CREATED=1
sudo -n ip netns add "$NS_B"
sudo -n ip -n "$NS_A" link add pa0 type veth peer name pb0 netns "$NS_B"
sudo -n ip -n "$NS_A" addr add 10.99.0.1/24 dev pa0
sudo -n ip -n "$NS_B" addr add 10.99.0.2/24 dev pb0
for ns in "$NS_A" "$NS_B"; do sudo -n ip -n "$ns" link set lo up; done
sudo -n ip -n "$NS_A" link set pa0 up
sudo -n ip -n "$NS_B" link set pb0 up

# The host namespace must look exactly as before, apart from the two new namespaces.
host_state | grep -vE "^($NS_A|$NS_B)( |$)" > "$OUT/host_after_setup.txt"
if ! diff -u "$OUT/host_before.txt" "$OUT/host_after_setup.txt" > "$OUT/host_diff_setup.txt"; then
  log "setup changed the host namespace (see host_diff_setup.txt); stopping"; exit 1
fi
sudo -n ip netns exec "$NS_B" ping -c 3 -W 1 10.99.0.1 >> "$LOG" 2>&1 || { log "veth link not up"; exit 1; }
log "setup ok: $NS_A pa0 10.99.0.1 <-> $NS_B pb0 10.99.0.2; host namespace unchanged"

apply_profile() {
  local name=$1 args=$2
  for pair in "$NS_A pa0" "$NS_B pb0"; do
    set -- $pair
    sudo -n tc -n "$1" qdisc del dev "$2" root 2>/dev/null || true
    if [[ -n $args ]]; then
      # shellcheck disable=SC2086 # netem arguments are words on purpose
      sudo -n tc -n "$1" qdisc add dev "$2" root netem limit 10000 $args
    fi
  done
  echo "$name" > "$OUT/profile"
  log "profile $name: ${args:-no netem}"
}

# ---- Run -----------------------------------------------------------------------------------
apply_profile clean ""
sudo -n ip netns exec "$NS_A" sudo -n -u "$ME" -- "$SERVER_BIN" \
  --bind 10.99.0.1:4433 \
  --ws-fallback-bind 10.99.0.1:4434 --allow-non-loopback-ws-fallback \
  --metrics-bind 10.99.0.1:9100 --allow-non-loopback-metrics \
  --preset fps --dev-loopback-cert \
  --export-replay "$OUT/replay.json" \
  > "$OUT/server.out" 2> "$OUT/server.err" &
SERVER_PID=$!
for _ in $(seq 1 50); do [[ -s $OUT/server.out ]] && break; sleep 0.2; done
head -1 "$OUT/server.out" > "$OUT/ready.json"
[[ -s $OUT/ready.json ]] || { log "server did not report ready"; exit 1; }
log "server ready: $(cut -c1-200 "$OUT/ready.json")"

sudo -n ip netns exec "$NS_B" sudo -n -u "$ME" -- "$SOAK_BIN" \
  --ready-file "$OUT/ready.json" --server-addr 10.99.0.1:4433 \
  --ws-url ws://10.99.0.1:4434/ \
  --metrics-addr 10.99.0.1:9100 --profile-file "$OUT/profile" \
  --bots "$QUIC_BOTS" --ws-bots "$WS_BOTS" \
  --duration-secs "$TOTAL_SECS" --report-every-secs 60 \
  > "$OUT/soak.jsonl" 2> "$OUT/soak.err" &
SOAK_PID=$!
log "soak started: $QUIC_BOTS QUIC + $WS_BOTS WebSocket bots for $TOTAL_SECS s, $PROFILE_SECS s per profile"

START=$(date +%s)
LAST_CHECK=$START
i=0
while alive "$SOAK_PID"; do
  entry=${PROFILES[$((i % ${#PROFILES[@]}))]}
  name=${entry%%|*}
  args=${entry#*|}
  if [[ $name == outage ]]; then
    apply_profile outage "loss 100%"
    sleep 15
    apply_profile outage-recovery ""
    remaining=$((PROFILE_SECS - 15))
  else
    apply_profile "$name" "$args"
    remaining=$PROFILE_SECS
  fi
  until (( remaining <= 0 )) || ! alive "$SOAK_PID"; do
    sleep 5
    remaining=$((remaining - 5))
    now=$(date +%s)
    if (( now - LAST_CHECK >= 300 )); then
      LAST_CHECK=$now
      host_state | grep -vE "^($NS_A|$NS_B)( |$)" > "$OUT/host_during.txt"
      if ! diff -q "$OUT/host_before.txt" "$OUT/host_during.txt" >/dev/null; then
        diff -u "$OUT/host_before.txt" "$OUT/host_during.txt" > "$OUT/host_diff_during.txt"
        log "host namespace changed during the soak (see host_diff_during.txt); stopping"
        exit 1
      fi
      if ! services_running; then
        services >> "$OUT/services.txt"
        log "DBZFE or Clipper stopped running during the soak; stopping"
        exit 1
      fi
      if ! alive "$SERVER_PID"; then
        log "server exited during the soak; stopping"
        exit 1
      fi
    fi
  done
  i=$((i + 1))
done
wait "$SOAK_PID" && log "soak finished" || log "soak exited with $?"
SOAK_PID=

# Stop the server (it exports the replay on SIGTERM) and check the replay.
apply_profile clean ""
pkill -TERM -u "$ME" -f "^$SERVER_BIN " || true
for _ in $(seq 1 100); do pgrep -u "$ME" -f "^$SERVER_BIN " >/dev/null || break; sleep 0.2; done
SERVER_PID=
if [[ -s $OUT/replay.json ]]; then
  "$SOAK_BIN" --verify-replay "$OUT/replay.json" > "$OUT/replay_verification.json" \
    && log "replay verified" || log "REPLAY DID NOT VERIFY"
else
  log "no replay exported"
fi
log "elapsed $(( $(date +%s) - START )) s"

#!/usr/bin/env bash
# Builds and runs `printhub serve` natively against the fake printer, in the background.
# State and logs live in data/local and survive restarts. Usage: start-local.sh
set -u

cd "$(dirname "$0")" || exit 1
PORT=${PORT:-8080}
B=http://127.0.0.1:$PORT
D=data/local
mkdir -p "$D"

./stop-local.sh >/dev/null
cargo build -q -p printhub -p fakeprinter || exit 1

# The fake printer picks new random ports each start, so serve is always restarted with it.
# Every started print heats, advances and finishes in this many seconds; 0 leaves it at 0%.
export FAKE_PRINT_SECONDS=${FAKE_PRINT_SECONDS:-120}
nohup ./target/debug/fakeprinter >"$D/printer.env" 2>"$D/printer.log" &
echo $! >"$D/printer.pid"
for _ in {1..50}; do grep -q PRINTER_CAMERA_PORT "$D/printer.env" && break; sleep 0.1; done
set -a; . "$D/printer.env"; set +a

DATA_DIR=$D/data LISTEN_ADDR=127.0.0.1:$PORT ADMIN_USERNAME=admin ADMIN_PASSWORD=printhub-local-1 \
  TZ=Europe/Berlin nohup ./target/debug/printhub serve >"$D/serve.log" 2>&1 &
echo $! >"$D/serve.pid"

if [ "$(curl -s --retry-connrefused --retry 20 --retry-delay 1 $B/healthz)" != ok ]; then
  echo "printhub did not come up; $D/serve.log:"
  tail -20 "$D/serve.log"
  ./stop-local.sh >/dev/null
  exit 1
fi
echo "printhub running at $B (admin / printhub-local-1); logs in $D"

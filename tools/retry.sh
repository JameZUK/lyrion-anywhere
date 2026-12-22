#!/usr/bin/env bash
# Run a command that fetches something from the network, and again if it fails.
#
#   tools/retry.sh <tries> <seconds between> <command> [args...]
#
# Only for downloads. Never for a build or a test: running those again until they pass would
# hide a real fault. The exit code is the last try's.
set -uo pipefail

tries=${1:-}
wait=${2:-}
if [ $# -lt 3 ] || ! [[ $tries =~ ^[1-9][0-9]?$ ]] || ! [[ $wait =~ ^[0-9]{1,3}$ ]]; then
	sed -n '4p' "$0" >&2
	exit 2
fi
shift 2

for ((n = 1; ; n++)); do
	"$@" && exit 0
	code=$?
	if [ "$n" -ge "$tries" ]; then
		echo "retry.sh: failed $n times, giving up (exit $code)" >&2
		exit "$code"
	fi
	echo "retry.sh: try $n of $tries failed (exit $code), again in $wait s" >&2
	sleep "$wait"
done

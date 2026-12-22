#!/usr/bin/env bash
# Tests for tools/retry.sh. Run by CI's docs job.
set -uo pipefail
cd "$(dirname "$0")"
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fails=0
check() { # <what> <expected> <got>
	if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAILED: $1: expected '$2', got '$3'"; fails=1; fi
}
# A command that fails until its <n>th run, counting its runs in a file.
cat > "$tmp/flaky" <<'SH'
#!/usr/bin/env bash
echo x >> "$1"
[ "$(wc -l < "$1")" -ge "$2" ] || exit 7
[ "$#" -lt 3 ] || printf '%s' "$3" > "$1.arg"
SH
chmod +x "$tmp/flaky"
runs() { wc -l < "$1" | tr -d ' '; }

./retry.sh 3 0 "$tmp/flaky" "$tmp/a" 1 2>/dev/null
check "a success is not run again" "0 1" "$? $(runs "$tmp/a")"
./retry.sh 3 0 "$tmp/flaky" "$tmp/b" 3 2>/dev/null
check "a failed download is tried again" "0 3" "$? $(runs "$tmp/b")"
./retry.sh 3 0 "$tmp/flaky" "$tmp/c" 9 2>/dev/null
check "it gives up, with the command's own exit code" "7 3" "$? $(runs "$tmp/c")"
./retry.sh 2 0 "$tmp/flaky" "$tmp/d" 1 'two words; $(no) *' 2>/dev/null
check "arguments are passed on as they are" 'two words; $(no) *' "$(cat "$tmp/d.arg")"
for bad in "" "0 0 true" "x 0 true" "3 -1 true" "3 0" "100 0 true"; do
	# shellcheck disable=SC2086
	./retry.sh $bad 2>/dev/null
	check "refused: '$bad'" 2 $?
done
exit "$fails"

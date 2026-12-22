#!/usr/bin/env bash
# Tests for tools/ci-gradle-fetch.sh, with a stand-in for gradlew. Run by CI's docs job.
set -uo pipefail
script=$(cd "$(dirname "$0")" && pwd)/ci-gradle-fetch.sh
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fails=0
check() { # <what> <expected> <got>
	if [ "$2" = "$3" ]; then echo "ok: $1"; else echo "FAILED: $1: expected '$2', got '$3'"; fails=1; fi
}
mkdir "$tmp/project" "$tmp/home"
cat > "$tmp/project/gradlew" <<'SH'
#!/usr/bin/env bash
echo "$*" >> "$RUNS"
case " $* " in *" --info "*) echo "noise"; echo "Failed to get resource: GET. [HTTP 429: https://repo.example/x.pom)]" ;; esac
[ "$(wc -l < "$RUNS")" -ge "$PASS_AT" ]
SH
chmod +x "$tmp/project/gradlew"
run() { # <pass at run n>
	: > "$tmp/runs"
	(cd "$tmp/project" && RUNS="$tmp/runs" PASS_AT=$1 FETCH_TRIES=3 FETCH_WAIT=0 GRADLE_USER_HOME="$tmp/home" "$script") > "$tmp/out" 2>&1
}
run 1
check "it fetches once when that works" "0 1" "$? $(wc -l < "$tmp/runs" | tr -d ' ')"
f="$tmp/home/init.d/maven-central-mirror.gradle"
check "the mirror is in Gradle's own home" 1 "$(grep -c "url = 'https://maven-central.storage-download.googleapis.com/maven2/'" "$f")"
check "for plugins and for libraries" 2 "$(grep -cE 'mirror\(settings\.(pluginManagement|dependencyResolutionManagement)\.repositories\)' "$f")"
check "nothing is written into the project" "gradlew" "$(ls "$tmp/project")"
run 2
check "a failed fetch is tried again" "0 2" "$? $(wc -l < "$tmp/runs" | tr -d ' ')"
run 99
check "it gives up" 1 $?
check "and shows what was really answered" 1 "$(grep -c 'HTTP 429' "$tmp/out")"
exit "$fails"

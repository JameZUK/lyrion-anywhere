#!/usr/bin/env bash
# Test tools/release/manifest-names.awk, which verify-android.sh uses to compare a release's
# manifest with the previous one's. Needs only awk and diff: the dumps below are in the shape
# aapt2 prints. Checks that a string added before a label's string (every later id moves) is
# not a difference, that a label pointed at another string is, that an id the table does not
# hold stays visible, that framework ids are untouched, and that an empty resource table
# cannot make two different manifests look alike.
set -euo pipefail
cd "$(dirname "$0")/../.."
awkf=tools/release/manifest-names.awk
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
PASS=0 FAIL=0
ok()   { PASS=$((PASS + 1)); echo "ok   - $1"; }
fail() { FAIL=$((FAIL + 1)); echo "FAIL - $1"; }
named() { awk -f "$awkf" "$1" "$2"; }

# The previous release: three strings, a drawable; the manifest names two of them.
cat >"$work/res-old.txt" <<'EOF'
Binary APK
Package name=org.example.app id=7f
  type drawable id=08 entryCount=1
    resource 0x7f080001 drawable/ic_launcher
      () (file) res/x.xml type=XML
  type string id=0f entryCount=3
    resource 0x7f0f0001 string/app_name
      () "Example"
    resource 0x7f0f0002 string/tile_label
      () "Play"
    resource 0x7f0f0003 string/widget_name
      () "Now playing"
EOF
cat >"$work/man-old.txt" <<'EOF'
N: android=http://schemas.android.com/apk/res/android (line=2)
  E: manifest (line=2)
    A: http://schemas.android.com/apk/res/android:versionCode(0x0101021b)=44
    E: application (line=30)
      A: http://schemas.android.com/apk/res/android:label(0x01010001)=@0x7f0f0001
      A: http://schemas.android.com/apk/res/android:icon(0x01010002)=@0x7f080001
      A: http://schemas.android.com/apk/res/android:theme(0x01010000)=@0x01030237
      E: service (line=40)
        A: http://schemas.android.com/apk/res/android:label(0x01010001)=@0x7f0f0002
      E: receiver (line=50)
        A: http://schemas.android.com/apk/res/android:label(0x01010001)=@0x7f0f0003
        A: http://schemas.android.com/apk/res/android:description(0x01010020)=@0x7f0f0003 and @0x7f0f0002
EOF
# The next release adds string/classical_works, which sorts before tile_label: the two
# strings after it move up by one. The manifest is the same but for those numbers.
sed -e 's|resource 0x7f0f0003 string/widget_name|resource 0x7f0f0004 string/widget_name|' \
	-e 's|resource 0x7f0f0002 string/tile_label|resource 0x7f0f0002 string/classical_works\n      () "Works"\n    resource 0x7f0f0003 string/tile_label|' \
	"$work/res-old.txt" >"$work/res-new.txt"
sed -e 's|@0x7f0f0003|@0x7f0f0004|g' -e 's|@0x7f0f0002|@0x7f0f0003|g' "$work/man-old.txt" >"$work/man-new.txt"

named "$work/res-old.txt" "$work/man-old.txt" >"$work/named-old.txt"
named "$work/res-new.txt" "$work/man-new.txt" >"$work/named-new.txt"

if diff -q "$work/man-old.txt" "$work/man-new.txt" >/dev/null; then fail "the fixture's raw dumps should differ by number"; else ok "the raw dumps differ (the numbers moved)"; fi
if diff "$work/named-old.txt" "$work/named-new.txt" >/dev/null; then ok "renumbered strings are not a difference"; else fail "renumbered strings showed as a difference"; fi
if grep -q '=@string/tile_label$' "$work/named-new.txt" && grep -q '=@string/app_name$' "$work/named-new.txt" && grep -q '=@drawable/ic_launcher$' "$work/named-new.txt"; then
	ok "references are written by name"
else
	fail "references were not written by name: $(cat "$work/named-new.txt")"
fi
if grep -q '=@string/widget_name and @string/tile_label$' "$work/named-new.txt"; then ok "every reference on a line is named"; else fail "only the first reference on a line was named"; fi
if grep -q '(0x01010001)=@string/' "$work/named-new.txt" && grep -q '=@0x01030237$' "$work/named-new.txt" && grep -q '(0x0101021b)=44$' "$work/named-new.txt"; then
	ok "framework ids and plain values are untouched"
else
	fail "a framework id or a plain value was changed"
fi
[ "$(wc -l <"$work/named-new.txt")" = "$(wc -l <"$work/man-new.txt")" ] && ok "no line is dropped or added" || fail "the line count changed"

# A label pointed at another string (same numbers in the table) is a difference.
sed -e '0,/label(0x01010001)=@0x7f0f0003/s||label(0x01010001)=@0x7f0f0004|' "$work/man-new.txt" >"$work/man-retargeted.txt"
named "$work/res-new.txt" "$work/man-retargeted.txt" >"$work/named-retargeted.txt"
if diff "$work/named-new.txt" "$work/named-retargeted.txt" >/dev/null; then fail "a label pointed at another string went unseen"; else ok "a label pointed at another string is a difference"; fi

# A reference the table does not hold stays as its number, and so stays a difference.
sed -e 's|icon(0x01010002)=@0x7f080001|icon(0x01010002)=@0x7f080099|' "$work/man-new.txt" >"$work/man-unknown.txt"
named "$work/res-new.txt" "$work/man-unknown.txt" >"$work/named-unknown.txt"
if grep -q '=@0x7f080099$' "$work/named-unknown.txt" && ! diff "$work/named-new.txt" "$work/named-unknown.txt" >/dev/null; then
	ok "an unknown reference keeps its number and shows as a difference"
else
	fail "an unknown reference was hidden"
fi

# An empty resource table (a failed dump) must not print nothing: the manifest comes out as
# it went in, so different manifests still differ.
: >"$work/res-empty.txt"
named "$work/res-empty.txt" "$work/man-old.txt" >"$work/named-empty-old.txt"
named "$work/res-empty.txt" "$work/man-new.txt" >"$work/named-empty-new.txt"
if diff -q "$work/named-empty-old.txt" "$work/man-old.txt" >/dev/null && ! diff -q "$work/named-empty-old.txt" "$work/named-empty-new.txt" >/dev/null; then
	ok "an empty resource table leaves the manifest as it was"
else
	fail "an empty resource table changed or emptied the manifest"
fi

echo "$PASS passed, $FAIL failed"
[ "$FAIL" = 0 ]

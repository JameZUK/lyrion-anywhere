# A manifest dump with the app's own resource references written by name.
#
#   awk -f tools/release/manifest-names.awk <resources dump> <manifest dump>
#
# <resources dump> is `aapt2 dump resources <apk>`, <manifest dump> is
# `aapt2 dump xmltree --file AndroidManifest.xml <apk>` of the same APK. Each `@0x7f……`
# in the manifest (a reference to one of the app's resources, such as a label's string)
# becomes `@string/name`. The numbers are handed out in order, so adding one string
# renumbers every later one: that is not a change to the manifest, while a label that
# points at another string is. A number the table does not hold stays a number, so it
# still shows as a difference. Framework ids (0x01……) are left alone: they never move.
FILENAME == ARGV[1] {
	if ($1 == "resource" && $2 ~ /^0x7f[0-9a-f]+$/ && $3 != "") name[$2] = $3
	next
}
{
	rest = $0
	out = ""
	while (match(rest, /@0x7f[0-9a-f]+/)) {
		id = substr(rest, RSTART + 1, RLENGTH - 1)
		out = out substr(rest, 1, RSTART - 1) "@" ((id in name) ? name[id] : id)
		rest = substr(rest, RSTART + RLENGTH)
	}
	print out rest
}

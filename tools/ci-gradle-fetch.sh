#!/usr/bin/env bash
# CI only: fetch Gradle and its plugins before an Android build. Run in apps/android.
#
# Maven Central limits requests by address, and GitHub's machines share theirs: now and then
# one is refused (HTTP 429) for minutes, and Gradle reports the plugin it wanted as "not
# found". Trying again from the same machine does not help, so CI asks Google's public mirror
# of Maven Central first (the same files; anything it lacks still comes from Maven Central).
# Every file is checked against gradle/verification-metadata.xml wherever it came from. The
# mirror is set up here, in the machine's own Gradle home, and not in the project: builds
# elsewhere (yours, F-Droid's) are as they were.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)

init="${GRADLE_USER_HOME:-$HOME/.gradle}/init.d"
mkdir -p "$init" || exit 1
cat > "$init/maven-central-mirror.gradle" <<'GRADLE' || exit 1
// Written by tools/ci-gradle-fetch.sh. Declared before the project's own repositories.
beforeSettings { settings ->
    def mirror = { repositories ->
        repositories.maven {
            name = 'MavenCentralMirror'
            url = 'https://maven-central.storage-download.googleapis.com/maven2/'
            // Google's own repository has these.
            content {
                excludeGroupByRegex 'androidx\\..*'
                excludeGroupByRegex 'com\\.android(\\..*)?'
            }
        }
    }
    mirror(settings.pluginManagement.repositories)
    mirror(settings.dependencyResolutionManagement.repositories)
}
GRADLE

"$here/retry.sh" "${FETCH_TRIES:-3}" "${FETCH_WAIT:-20}" ./gradlew --no-configuration-cache -q help && exit 0

# Gradle says "not found" whatever happened: show what the repositories really answered.
echo "ci-gradle-fetch.sh: what the repositories refused:" >&2
./gradlew --no-configuration-cache --info help 2>&1 | grep -E 'Failed to get resource|Could not (GET|HEAD)|verification failed' | sort -u | head -n 10 >&2
exit 1

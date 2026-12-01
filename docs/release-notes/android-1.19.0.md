# Lyrion Anywhere for Android 1.19.0

Installs over 1.18.1 (same signing key). Signing certificate SHA-256: `86:74:DA:2B:CE:50:26:22:F0:A0:2E:7A:22:50:96:DF:FB:D0:A9:45:17:82:66:25:C9:6C:DD:AF:37:90:D2:85`.

Needs plugin [0.7.3](https://github.com/JameZUK/lyrion-anywhere/releases/tag/v0.7.3) or later to play on the phone, as 1.17.0 did; the player protocol is unchanged. **Browsing works needs plugin [0.9.0](https://github.com/JameZUK/lyrion-anywhere/releases/tag/v0.9.0)**, which goes out alongside; with an older plugin the *Works* entry is simply not shown, and the rest of what is below still works.

## Classical works ([#56](https://github.com/JameZUK/lyrion-anywhere/issues/56))

For libraries where **Lyrion Music Server 9** keeps works (files tagged with `WORK`; by default LMS reads it for tracks in its "classical genres"). A library with no works looks exactly as it did.

- **Works in the Library** (with plugin 0.9.0): every work under its composer, with search. A composer's page lists their works.
- **A work's page lists its recordings:** who performs it, the album and year, and which performance where one album holds the work twice. Tap one to open its album at that work; Play, Play next and Add to queue act on just that recording.
- **Albums are grouped by work:** the movements sit under their work's heading (or under a grouping that is not a work), and each heading plays, queues or adds just that work.
- **Now playing shows the work**, the movement as the title, the composer, and who plays it (soloist or artist, orchestra, conductor). The queue shows the work on its tracks' rows.

Not in this version: works in search results, LMS's user-defined roles, grouping in downloaded albums, and Android Auto's lists.

## Also

- Build tools and libraries brought up to date (Gradle, the Android Gradle plugin, CameraX, kotlinx-serialization).

The full list is in the [changelog](https://github.com/JameZUK/lyrion-anywhere/blob/main/CHANGELOG.md).

# Lyrion Anywhere for Android 1.19.1

Installs over 1.19.0 (same signing key). Signing certificate SHA-256: `86:74:DA:2B:CE:50:26:22:F0:A0:2E:7A:22:50:96:DF:FB:D0:A9:45:17:82:66:25:C9:6C:DD:AF:37:90:D2:85`.

Needs plugin [0.7.3](https://github.com/JameZUK/lyrion-anywhere/releases/tag/v0.7.3) or later to play on the phone, as before; the player protocol is unchanged. Plugin [0.9.1](https://github.com/JameZUK/lyrion-anywhere/releases/tag/v0.9.1) goes out alongside with a security fix of its own.

## What changed

- **Playback controls, and playback with the screen off** ([#81](https://github.com/JameZUK/lyrion-anywhere/issues/81), [#82](https://github.com/JameZUK/lyrion-anywhere/issues/82)). On some phones there were no controls on the lock screen or in the notification shade, and the music stopped soon after the screen went off. The app did not always hand its media session to Android, so Android did not know that it was playing and froze it like any other app in the background. It now does so every time.
- **Android Auto showing only "Downloads" with "No items"** ([#75](https://github.com/JameZUK/lyrion-anywhere/issues/75)). A car that connected while the phone was changing from Wi-Fi to mobile data was given the menu for being offline, and was never told when the server was back. It is now, and the first menu waits a few seconds for a server that is only away for a moment.
- Updated libraries (Kotlin 2.5, UniFFI 0.33 and others).

The first two are proven by automated tests, not yet on every kind of phone or car. If either still happens to you, please say so on the issue, with your phone's model and Android version.

The full list is in the [changelog](https://github.com/JameZUK/lyrion-anywhere/blob/main/CHANGELOG.md).

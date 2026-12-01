# Lyrion Anywhere for Android 1.18.1

Installs over 1.18.0 (same signing key). Signing certificate SHA-256: `86:74:DA:2B:CE:50:26:22:F0:A0:2E:7A:22:50:96:DF:FB:D0:A9:45:17:82:66:25:C9:6C:DD:AF:37:90:D2:85`.

Needs plugin [0.7.3](https://github.com/JameZUK/lyrion-anywhere/releases/tag/v0.7.3) or later to play on the phone, as 1.17.0 did; the player protocol is unchanged and no plugin update is needed for this release.

## What changed

- **Android Auto works** ([#51](https://github.com/JameZUK/lyrion-anywhere/issues/51)). Android Auto listed the app and then showed a spinner that never ended, in every version so far. A car connects in two steps: it binds to the app, and only then says who it is. The app checked who was calling at the first step, when nobody can know yet, and so turned every car away; *Settings › About › Car connections* showed `android.media.session.MediaController · refused`. The check is now made at the second step, where it belongs.
- **Who may connect is unchanged:** Android Auto and the Google assistants only when signed with their release certificates, the system's own media apps, and this app. Anything else that binds is refused when it connects and reaches nothing.

## If the app is missing from Android Auto altogether

That is a different matter: Android Auto hides apps that were not installed from Google Play until *Unknown sources* is on in its developer settings. See [Getting the Android app](https://github.com/JameZUK/lyrion-anywhere/blob/main/docs/PLATFORMS.md#getting-the-android-app).

The full list is in the [changelog](https://github.com/JameZUK/lyrion-anywhere/blob/main/CHANGELOG.md).

# Lyrion Anywhere for Android 1.19.2

Installs over 1.19.1 (same signing key). Signing certificate SHA-256: `86:74:DA:2B:CE:50:26:22:F0:A0:2E:7A:22:50:96:DF:FB:D0:A9:45:17:82:66:25:C9:6C:DD:AF:37:90:D2:85`.

Needs plugin [0.7.3](https://github.com/JameZUK/lyrion-anywhere/releases/tag/v0.7.3) or later to play on the phone, as before; the player protocol is unchanged, and there is no new plugin to install with it.

## What changed

- **A Bluetooth headset's button that pauses but does not start the music again** ([#81](https://github.com/JameZUK/lyrion-anywhere/issues/81)). Such a headset decides for itself whether to send "play" or "pause", by whether it thinks music is playing, and the app gave it two reasons to think so after a pause: it kept its audio output open and played silence, and it reported each pause as "paused, playing, paused". The output is now closed half a second after the sound stops, and a pause is reported once. The same goes for playing downloads.
- **Less work for the phone while paused**, for the same reason: with the output closed, its audio hardware and the Bluetooth link can rest.
- **Silence after an audio device could not be opened.** If no output was available when playback resumed, or one was unplugged with no other ready, the music stayed silent until a skip. It is now tried again every two seconds and carries on where it was.

Resuming may take a moment longer over Bluetooth, because the link starts up again. In a group of synced players, the phone may miss the first moment after a pause; it then plays in step.

This is proven by automated tests, not yet with the headset it was reported for. If the button still does not resume, please say so on the issue, with the headset's model and your Android version.

The full list is in the [changelog](https://github.com/JameZUK/lyrion-anywhere/blob/main/CHANGELOG.md).

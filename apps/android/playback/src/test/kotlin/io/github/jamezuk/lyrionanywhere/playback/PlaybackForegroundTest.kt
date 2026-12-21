package io.github.jamezuk.lyrionanywhere.playback

import android.app.ForegroundServiceStartNotAllowedException
import android.app.Notification
import android.content.Context
import android.os.Looper
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.test.core.app.ApplicationProvider
import io.github.jamezuk.lyrionanywhere.core.LocalPlayback
import io.github.jamezuk.lyrionanywhere.core.PlaybackMode
import io.github.jamezuk.lyrionanywhere.data.LocalPlayerState
import io.github.jamezuk.lyrionanywhere.data.offline.OfflinePlayerState
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ServiceController
import org.robolectric.annotation.Config
import java.time.Duration

/** The app with this phone playing, and whether it is on screen. */
class PlayingHost : ReadyHost(running()) {
    override val appForeground = MutableStateFlow(true)
}

/** The app with this phone's player on and its queue paused. */
class PausedHost : ReadyHost(running(LocalPlayback.PAUSED)) {
    init {
        players.status = lmsStatus(PlaybackMode.PAUSED)
    }
}

/** The app playing downloads, "Play on this phone" off. */
class DownloadsHost : ReadyHost(LocalPlayerState()) {
    override val offlinePlayer = RecordingOffline()
}

/**
 * While this phone plays, the service is in the foreground with the media notification: that
 * is what puts the controls on the lock screen and in the shade, and what keeps Android from
 * freezing the app when the screen goes off.
 *
 * Media3 does both, but only for a session the service has been given (`addSession`), which
 * it does by itself only when a controller binds. The app starts the service and binds
 * nothing, so up to 1.19.0 there was no notification and no foreground unless something else
 * on the phone happened to bind: playback stopped with the screen off (#81, #82).
 *
 * Nothing here binds: the service is started as the app starts it.
 */
@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = PlayingHost::class)
class PlaybackForegroundTest {
    private val context: Context get() = ApplicationProvider.getApplicationContext()
    private val services = mutableListOf<ServiceController<PlaybackService>>()

    @After
    fun tearDown() {
        services.forEach { runCatching { it.destroy() } }
        idle()
    }

    /** Long enough for LMS's status to be read (requests are gathered for a moment first). */
    private fun idle(time: Duration = Duration.ofSeconds(2)) = shadowOf(Looper.getMainLooper()).idleFor(time)

    private fun start(refused: Boolean = false): PlaybackService {
        val intent = PlaybackService.startIntent(context)
        val c = Robolectric.buildService(PlaybackService::class.java, intent)
        services += c
        if (refused) refuse(c.get(), true)
        c.create()
        c.get().onStartCommand(intent, 0, 1)
        idle()
        return c.get()
    }

    /** Android refuses the foreground to an app in the background (from Android 12). */
    private fun refuse(s: PlaybackService, on: Boolean) = shadowOf(s).setThrowInStartForeground(
        if (on) ForegroundServiceStartNotAllowedException("test: in the background") else null,
    )

    /** The notification the service is in the foreground with, or null. */
    private fun foreground(s: PlaybackService): Notification? = shadowOf(s).run {
        lastForegroundNotification.takeIf { lastForegroundNotificationId != 0 && !isForegroundStopped }
    }

    private fun assertMediaNotification(s: PlaybackService) {
        val n = foreground(s)
        assertNotNull("in the foreground", n)
        assertTrue("with the media controls", n!!.extras.containsKey(Notification.EXTRA_MEDIA_SESSION))
    }

    @Test
    fun playingPutsTheMediaControlsUpAndHoldsTheForeground() {
        val s = start()
        assertEquals("Media3 has the session", 1, s.sessions.size)
        assertMediaNotification(s)
        assertFalse(shadowOf(s).isStoppedBySelf)
    }

    @Test
    @Config(application = DownloadsHost::class)
    fun soDoDownloads() {
        assertMediaNotification(start())
    }

    @Test
    @Config(application = PausedHost::class)
    fun aPausedQueueHoldsNoForegroundUntilItPlays() {
        val s = start()
        assertEquals(null, foreground(s))
        val host = context.applicationContext as PausedHost
        host.players.status = lmsStatus(PlaybackMode.PLAYING)
        host.localPlayer.state.value = running()
        idle()
        assertMediaNotification(s)
    }

    @Test
    fun pausingKeepsTheControlsToResumeWith() {
        val s = start()
        assertMediaNotification(s)
        val host = context.applicationContext as PlayingHost
        host.players.status = lmsStatus(PlaybackMode.PAUSED)
        host.localPlayer.state.value = running(LocalPlayback.PAUSED)
        idle(Duration.ofSeconds(30))
        assertMediaNotification(s)
        assertFalse(shadowOf(s).isStoppedBySelf)
    }

    @Test
    fun switchedOffItStops() {
        val s = start()
        (context.applicationContext as PlayingHost).localPlayer.state.value = LocalPlayerState()
        idle()
        assertTrue(shadowOf(s).isStoppedBySelf)
    }

    @Test
    @Config(application = DownloadsHost::class)
    fun downloadsThatEndStopIt() {
        val s = start()
        (context.applicationContext as DownloadsHost).offlinePlayer.flow.value = OfflinePlayerState()
        idle()
        assertTrue(shadowOf(s).isStoppedBySelf)
    }

    @Test
    fun aForegroundRefusedInTheBackgroundIsTakenWhenTheAppOpens() {
        val host = context.applicationContext as PlayingHost
        host.appForeground.value = false
        val s = start(refused = true)
        assertEquals("refused, and nothing broke", null, foreground(s))
        // Opened: Android allows it now, though nothing about what plays has changed.
        refuse(s, false)
        host.appForeground.value = true
        idle()
        assertMediaNotification(s)
    }
}

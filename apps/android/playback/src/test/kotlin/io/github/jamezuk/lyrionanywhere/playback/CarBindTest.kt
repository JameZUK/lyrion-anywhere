package io.github.jamezuk.lyrionanywhere.playback

import android.app.Application
import android.content.ComponentName
import android.content.Context
import android.content.ContextWrapper
import android.content.Intent
import android.media.browse.MediaBrowser
import android.os.Bundle
import android.os.Looper
import android.os.Process
import android.service.media.MediaBrowserService
import android.support.v4.media.MediaBrowserCompat
import androidx.annotation.OptIn
import androidx.media3.common.util.UnstableApi
import androidx.media3.session.MediaLibraryService
import androidx.media3.session.MediaSession
import androidx.test.core.app.ApplicationProvider
import io.github.jamezuk.lyrionanywhere.core.LocalPlayback
import io.github.jamezuk.lyrionanywhere.playback.auto.CarConnectionLog
import io.github.jamezuk.lyrionanywhere.playback.auto.CarOutcome
import io.github.jamezuk.lyrionanywhere.playback.auto.FakeAutoSource
import io.github.jamezuk.lyrionanywhere.playback.auto.FakeCodec
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.Robolectric
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.android.controller.ServiceController
import org.robolectric.annotation.Config
import org.robolectric.shadows.ShadowBinder

/** A started app with a library for the car, noting who the media session decided on (Settings › About). */
class CarHost : ReadyHost(running(LocalPlayback.PAUSED)) {
    override val carConnections = CarConnectionLog()
    override val autoSource = FakeAutoSource()

    // The Rust grammar needs the native library; its stand-in hands out opaque ids.
    override val autoCodec = FakeCodec()
}

/**
 * How a car reaches the library. Android Auto, Android Automotive's media centre and the
 * assistants are platform media browsers: they bind to the exported service, and only then
 * connect and say who they are.
 *
 * Up to 1.18.0 no car got past the bind (#51: Android Auto listed the app and showed a
 * spinner for ever; Settings › About said "android.media.session.MediaController · refused").
 * When a browser binds, Media3 asks the service for its session with a stand-in caller of
 * that name and no uid, and the service put the stand-in to the caller policy, which
 * refuses it as it must. The unit tests called the policy and the session's callback
 * directly, so none of them went through a bind.
 *
 * These go through the service as Android does: `onBind`, then a real platform
 * `MediaBrowser` connecting to the binder it returned.
 */
@OptIn(UnstableApi::class)
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35], application = CarHost::class)
class CarBindTest {
    private val app: Application get() = ApplicationProvider.getApplicationContext()
    private val log: CarConnectionLog get() = (app as CarHost).carConnections

    /** Whom the session decided on, the app itself aside (Media3 connects a controller of the
     *  app's own for the notification as soon as a session is handed out). */
    private val others get() = log.entries.value.filter { it.packageName != app.packageName }
    private val services = mutableListOf<ServiceController<PlaybackService>>()
    private val disconnect = mutableListOf<() -> Unit>()

    @After
    fun tearDown() {
        disconnect.forEach { runCatching { it() } }
        idle()
        services.forEach { runCatching { it.destroy() } }
        ShadowBinder.reset()
        idle()
    }

    private fun idle() = shadowOf(Looper.getMainLooper()).idle()

    /** The service as Android makes it for a bind: created, never started. */
    private fun created(): PlaybackService =
        Robolectric.buildService(PlaybackService::class.java).create().also { services += it }.get()

    private val browse = Intent(MediaBrowserService.SERVICE_INTERFACE)

    /** Media3's stand-in for a browser that is binding (what `onBind` hands to `onGetSession`). */
    private fun standIn(uid: Int = -1) = MediaSession.ControllerInfo.createTestOnlyControllerInfo(
        MediaSession.ControllerInfo.LEGACY_CONTROLLER_PACKAGE_NAME, -1, uid, 0, 0, false, Bundle.EMPTY, false,
    )

    /** Android is about to bind a browser of [packageName], calling from [uid], to [service]. */
    private fun arriving(service: PlaybackService, packageName: String, uid: Int): ComponentName {
        val component = ComponentName(app, PlaybackService::class.java)
        shadowOf(app).setComponentNameAndServiceForBindService(component, checkNotNull(service.onBind(browse)))
        // Android itself checks that the package belongs to the calling uid.
        shadowOf(app.packageManager).setPackagesForUid(uid, packageName)
        ShadowBinder.setCallingUid(uid)
        return component
    }

    private fun calling(name: String) = object : ContextWrapper(app) {
        override fun getPackageName() = name
    }

    /** The last browser [connect] made. */
    private lateinit var browser: MediaBrowser

    /**
     * A platform media browser of [packageName] calling from [uid] binds and connects.
     * Returns "connected" or "refused", or null if nothing was answered.
     */
    private fun connect(service: PlaybackService, packageName: String, uid: Int): String? {
        val component = arriving(service, packageName, uid)
        var answer: String? = null
        browser = MediaBrowser(
            calling(packageName),
            component,
            object : MediaBrowser.ConnectionCallback() {
                override fun onConnected() {
                    answer = "connected"
                }

                override fun onConnectionFailed() {
                    answer = "refused"
                }
            },
            null,
        )
        disconnect += browser::disconnect
        browser.connect()
        idle()
        return answer
    }

    @Test
    fun aCarsMediaBrowserCanBind() {
        assertNotNull("a platform media browser gets the session's browser binder", created().onBind(browse))
        assertTrue("the stand-in is nobody: no caller is noted for it", others.isEmpty())
    }

    @Test
    fun aMedia3ControllerCanBindToo() {
        // It says who it is when it connects, and is checked then.
        assertNotNull(created().onBind(Intent(MediaLibraryService.SERVICE_INTERFACE)))
    }

    @Test
    @Config(application = SafeModeHost::class)
    fun inSafeModeNoBrowserBinds() {
        assertNull(created().onBind(browse))
    }

    @Test
    fun theStandInIsAcceptedOnlyWhileABrowserBinds() {
        val s = created()
        // Asked for outside a bind (as Media3 once did for a media button), it is refused…
        assertNull(s.onGetSession(standIn()))
        // …and a bind leaves nothing open behind it.
        assertNotNull(s.onBind(browse))
        assertNull(s.onGetSession(standIn()))
        // A bind for anything else lets no stand-in in.
        s.onBind(Intent("com.example.other"))
        assertNull(s.onGetSession(standIn()))
    }

    @Test
    fun theStandInsNameFromARealCallerIsRefused() {
        // An app can claim any package name; it cannot be without a uid.
        assertNull(created().onGetSession(standIn(uid = 10_077)))
        val noted = others.single()
        assertEquals(MediaSession.ControllerInfo.LEGACY_CONTROLLER_PACKAGE_NAME, noted.packageName)
        assertEquals(CarOutcome.REFUSED, noted.outcome)
    }

    @Test
    fun aCarsBrowserConnectsAndBrowsesTheLibrary() {
        // Android Automotive's media centre: a system app. (Android Auto's own certificate
        // cannot be made up here; the policy's tests cover it.)
        assertEquals("connected", connect(created(), packageName = "com.example.car.media", uid = Process.SYSTEM_UID))
        assertEquals("the caller itself was put to the policy", listOf("com.example.car.media"), others.map { it.packageName })
        assertEquals(CarOutcome.ALLOWED, others.single().outcome)

        var tabs: List<MediaBrowser.MediaItem>? = null
        browser.subscribe(
            browser.root,
            object : MediaBrowser.SubscriptionCallback() {
                override fun onChildrenLoaded(parentId: String, children: MutableList<MediaBrowser.MediaItem>) {
                    tabs = children
                }
            },
        )
        idle()
        assertEquals("Home, Library and Downloads", 3, tabs?.size)
        assertTrue(tabs!!.all { it.isBrowsable && !it.mediaId.isNullOrEmpty() })
    }

    /**
     * A car whose browser is `MediaBrowserCompat` (as Android's own media centre for cars)
     * connects and asks for the tabs. Returns each answer it gets, by how many there were.
     */
    private fun tabsOfACompatBrowser(): List<Int> {
        val component = arriving(created(), "com.example.car.media", Process.SYSTEM_UID)
        val answers = mutableListOf<Int>()
        lateinit var compat: MediaBrowserCompat
        compat = MediaBrowserCompat(
            calling("com.example.car.media"),
            component,
            object : MediaBrowserCompat.ConnectionCallback() {
                override fun onConnected() = compat.subscribe(
                    compat.root,
                    object : MediaBrowserCompat.SubscriptionCallback() {
                        override fun onChildrenLoaded(parentId: String, children: MutableList<MediaBrowserCompat.MediaItem>) {
                            answers += children.size
                        }
                    },
                )
            },
            null,
        )
        disconnect += compat::disconnect
        compat.connect()
        idle()
        return answers
    }

    @Test
    fun aCarThatConnectedWhileTheServerWasAwayGetsItsTabsWhenItIsBack() {
        // #75: the phone goes from Wi-Fi to mobile data as the car connects.
        val source = (app as CarHost).autoSource
        source.isOnline = false
        val tabs = tabsOfACompatBrowser()
        assertEquals("Downloads only", listOf(1), tabs)
        source.isOnline = true
        idle()
        assertEquals("then Home, Library and Downloads, with nothing done in the car", listOf(1, 3), tabs)
    }

    @Test
    fun aShortLossOfTheServerLeavesTheCarsTabsAlone() {
        val source = (app as CarHost).autoSource
        val tabs = tabsOfACompatBrowser()
        source.isOnline = false
        idle()
        source.isOnline = true
        idle()
        assertEquals(listOf(3), tabs)
    }

    @Test
    fun aStrangerThatBindsIsRefusedWhenItConnects() {
        assertEquals("refused", connect(created(), packageName = "com.example.stranger", uid = 10_077))
        assertEquals(listOf("com.example.stranger"), others.map { it.packageName })
        assertEquals(CarOutcome.REFUSED, others.single().outcome)
        assertTrue("and it reached nothing", (app as CarHost).autoSource.library.calls.isEmpty())
    }

    @Test
    fun anImpostorOfAndroidAutoIsRefusedWhenItConnects() {
        // The right package name, not Android Auto's certificate.
        assertEquals("refused", connect(created(), packageName = "com.google.android.projection.gearhead", uid = 10_078))
        assertEquals(CarOutcome.REFUSED_CERTIFICATE, others.single().outcome)
    }
}

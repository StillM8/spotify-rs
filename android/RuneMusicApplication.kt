package com.stillm8.runemusic.preview

import android.app.Activity
import android.app.Application
import android.content.Intent
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class RuneMusicApplication : Application(), Application.ActivityLifecycleCallbacks {
    internal val main = Handler(Looper.getMainLooper())
    internal var playback: RunePlaybackService? = null // main looper only
    private var pending: Start? = null
    private var visibleActivities = 0

    internal class Start(val owner: Long) {
        val done = CountDownLatch(1)
        @Volatile var accepted = false
    }

    override fun onCreate() {
        super.onCreate()
        System.loadLibrary("spotify_rune")
        check(installAudioContext(this)) { "Cannot initialize Android audio context" }
        registerActivityLifecycleCallbacks(this)
    }

    // Called on Rune's audio worker, not on the Android UI looper.
    @Suppress("unused")
    fun startPlayback(owner: Long): Boolean {
        val start = Start(owner)
        main.post {
            val running = playback
            if (running?.owner == owner) {
                start.accepted = running.preparePlay()
                start.done.countDown()
            } else if (visibleActivities == 0) {
                start.done.countDown()
            } else {
                pending?.done?.countDown()
                pending = start
                try {
                    startForegroundService(Intent(this, RunePlaybackService::class.java).putExtra("owner", owner))
                } catch (_: RuntimeException) {
                    pending = null
                    start.done.countDown()
                }
            }
        }
        val accepted = try {
            start.done.await(3500, TimeUnit.MILLISECONDS) && start.accepted
        } catch (_: InterruptedException) {
            Thread.currentThread().interrupt()
            false
        }
        if (!accepted) main.post {
            if (pending === start) pending = null
            if (playback?.owner == owner) playback?.finishPlayback()
        }
        return accepted
    }

    internal fun takeStart(owner: Long): Start? {
        val start = pending?.takeIf { it.owner == owner }
        if (start != null) pending = null
        return start
    }

    @Suppress("unused")
    fun syncPlayback(owner: Long, state: Int, title: String, position: Long, duration: Long, seekable: Boolean, speed: Float) {
        main.post { playback?.takeIf { it.owner == owner }?.sync(state, title, position, duration, seekable, speed) }
    }

    internal external fun playbackCommand(owner: Long, action: Int, position: Long)
    private external fun installAudioContext(application: Application): Boolean
    private external fun setPlaybackVisible(visible: Boolean)

    override fun onActivityStarted(activity: Activity) {
        visibleActivities++
        setPlaybackVisible(true)
    }
    override fun onActivityStopped(activity: Activity) {
        visibleActivities = (visibleActivities - 1).coerceAtLeast(0)
        setPlaybackVisible(visibleActivities > 0)
    }
    override fun onActivityCreated(activity: Activity, savedInstanceState: Bundle?) {}
    override fun onActivityResumed(activity: Activity) {}
    override fun onActivityPaused(activity: Activity) {}
    override fun onActivitySaveInstanceState(activity: Activity, outState: Bundle) {}
    override fun onActivityDestroyed(activity: Activity) {}
}

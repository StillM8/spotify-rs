package com.stillm8.runemusic.preview

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioFocusRequest
import android.media.AudioManager
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.os.Build
import android.os.IBinder
import android.os.PowerManager
import android.os.SystemClock

/** Android owns the playback lifetime and system controls; the Rust worker still owns the audio. */
class RunePlaybackService : Service() {
    private val app get() = application as RuneMusicApplication
    private lateinit var manager: NotificationManager
    private lateinit var audio: AudioManager
    private lateinit var media: MediaSession
    private lateinit var focus: AudioFocusRequest
    private lateinit var wake: PowerManager.WakeLock
    private lateinit var openApp: PendingIntent
    private var unregisterNoisy = false
    private var focused = false
    internal var owner = 0L
        private set
    private var title = "Sillypee"
    private var duration = 0L
    private var state = PlaybackState.STATE_BUFFERING
    private var playing = false
    private var lastNotification: Pair<String, Int>? = null
    private val expire = Runnable { finishPlayback() }

    private val noisy = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) command(PAUSE)
        }
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        app.playback = this
        manager = getSystemService(NotificationManager::class.java)
        audio = getSystemService(AudioManager::class.java)
        manager.createNotificationChannel(NotificationChannel(CHANNEL, "Sillypee playback", NotificationManager.IMPORTANCE_LOW))
        val launch = packageManager.getLaunchIntentForPackage(packageName)!!
        launch.addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP)
        openApp = PendingIntent.getActivity(this, 0, launch, PendingIntent.FLAG_IMMUTABLE)
        media = MediaSession(this, "Sillypee playback").apply {
            setSessionActivity(openApp)
            setCallback(object : MediaSession.Callback() {
                override fun onPlay() { command(PLAY) }
                override fun onPause() { command(PAUSE) }
                override fun onStop() { command(STOP) }
                override fun onSeekTo(pos: Long) { command(SEEK, pos.coerceAtLeast(0)) }
            }, app.main)
        }
        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
            .build()
        focus = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(attrs)
            .setWillPauseWhenDucked(true)
            .setOnAudioFocusChangeListener({ change ->
                if (change < 0 && focused) command(PAUSE)
            }, app.main)
            .build()
        wake = getSystemService(PowerManager::class.java)
            .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "$packageName:audio")
        wake.setReferenceCounted(false)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        val action = intent?.action
        val requested = intent?.getLongExtra("owner", 0L) ?: 0L
        if (action != null) {
            if (owner != 0L && owner == requested) when (action) {
                ACTION_PLAY -> command(PLAY)
                ACTION_PAUSE -> command(PAUSE)
                ACTION_STOP -> command(STOP)
            }
            if (owner == 0L) stopSelf(startId)
            return START_NOT_STICKY
        }
        val request = app.takeStart(requested)
        if (request == null) {
            if (owner == 0L) stopSelf(startId)
            return START_NOT_STICKY
        }
        if (owner != 0L && owner != requested) {
            command(STOP)
            releaseAudio()
        }
        owner = requested
        playing = false
        lastNotification = null
        title = "Sillypee"
        duration = 0L
        syncState(PlaybackState.STATE_BUFFERING, 0, false)
        media.isActive = true
        try {
            val n = notification()
            if (Build.VERSION.SDK_INT >= 29) {
                startForeground(NOTIFICATION, n, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
            } else {
                startForeground(NOTIFICATION, n)
            }
            request.accepted = preparePlay()
            if (!request.accepted) finishPlayback()
        } catch (_: RuntimeException) {
            finishPlayback()
        } finally {
            request.done.countDown()
        }
        return START_NOT_STICKY
    }

    internal fun preparePlay(): Boolean {
        if (!takeFocus()) return false
        // A resume arriving near the end of the pause grace must not race expiry.
        if (!playing) {
            app.main.removeCallbacks(expire)
            app.main.postDelayed(expire, STARTUP_TIMEOUT_MS)
        }
        return true
    }

    private fun takeFocus(): Boolean {
        if (focused) return true
        focused = audio.requestAudioFocus(focus) == AudioManager.AUDIOFOCUS_REQUEST_GRANTED
        if (focused && !unregisterNoisy) {
            val filter = IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY)
            if (Build.VERSION.SDK_INT >= 33) registerReceiver(noisy, filter, Context.RECEIVER_NOT_EXPORTED)
            else @Suppress("UnspecifiedRegisterReceiverFlag") registerReceiver(noisy, filter)
            unregisterNoisy = true
        }
        return focused
    }

    private fun releaseAudio() {
        if (wake.isHeld) wake.release()
        if (focused) {
            focused = false
            audio.abandonAudioFocusRequest(focus)
        }
        if (unregisterNoisy) {
            unregisterNoisy = false
            unregisterReceiver(noisy)
        }
    }

    internal fun sync(value: Int, track: String, position: Long, length: Long, seekable: Boolean, speed: Float) {
        val was = state
        if (value == 0) {
            finishPlayback()
            return
        }
        playing = value == 1
        if (playing && !focused) {
            command(PAUSE)
            return
        }
        if (playing) {
            app.main.removeCallbacks(expire)
            if (!wake.isHeld) wake.acquire()
        } else if (was != PlaybackState.STATE_PAUSED) {
            app.main.removeCallbacks(expire)
            releaseAudio()
            // Keep lock-screen resume briefly, with no audio callbacks or CPU wake lock.
            app.main.postDelayed(expire, PAUSE_GRACE_MS)
        }
        val updateMetadata = title != track || duration != length || lastNotification == null
        title = track.ifBlank { "Sillypee" }
        duration = length
        if (updateMetadata) {
            val data = MediaMetadata.Builder().putString(MediaMetadata.METADATA_KEY_TITLE, title)
            if (duration >= 0) data.putLong(MediaMetadata.METADATA_KEY_DURATION, duration)
            media.setMetadata(data.build())
        }
        syncState(if (playing) PlaybackState.STATE_PLAYING else PlaybackState.STATE_PAUSED, position, seekable, speed)
        val presentation = title to state
        if (presentation != lastNotification) {
            manager.notify(NOTIFICATION, notification())
            lastNotification = presentation
        }
    }

    private fun syncState(newState: Int, position: Long, seekable: Boolean, speed: Float = 1f) {
        state = newState
        var actions = PlaybackState.ACTION_PLAY or PlaybackState.ACTION_PAUSE or
            PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP
        if (seekable) actions = actions or PlaybackState.ACTION_SEEK_TO
        val effectiveSpeed = speed.takeIf { it in 0.75f..2f } ?: 1f
        media.setPlaybackState(PlaybackState.Builder().setActions(actions)
            .setState(newState, position, if (newState == PlaybackState.STATE_PLAYING) effectiveSpeed else 0f,
                SystemClock.elapsedRealtime()).build())
    }

    private fun notification(): Notification {
        val stop = notificationAction(ACTION_STOP, 2, "Stop", android.R.drawable.ic_menu_close_clear_cancel)
        val button = if (playing) notificationAction(ACTION_PAUSE, 1, "Pause", android.R.drawable.ic_media_pause)
            else notificationAction(ACTION_PLAY, 3, "Play", android.R.drawable.ic_media_play)
        return Notification.Builder(this, CHANNEL).setContentTitle(title).setContentText("Sillypee")
            .setSmallIcon(android.R.drawable.ic_media_play).setContentIntent(openApp)
            .setOngoing(playing || state == PlaybackState.STATE_BUFFERING).setOnlyAlertOnce(true)
            .setVisibility(Notification.VISIBILITY_PRIVATE).setCategory(Notification.CATEGORY_TRANSPORT)
            .setDeleteIntent(stop.actionIntent)
            .addAction(button).addAction(stop)
            .setStyle(Notification.MediaStyle().setMediaSession(media.sessionToken).setShowActionsInCompactView(0, 1))
            .build()
    }

    private fun notificationAction(action: String, id: Int, label: String, icon: Int): Notification.Action {
        val intent = Intent(this, RunePlaybackService::class.java).setAction(action).putExtra("owner", owner)
            .setData(android.net.Uri.parse("rune-playback://session/$owner/$id"))
        val target = PendingIntent.getService(this, id, intent, PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT)
        return Notification.Action.Builder(android.graphics.drawable.Icon.createWithResource(this, icon), label, target).build()
    }

    private fun command(action: Int, value: Long = 0) {
        if (owner != 0L) app.playbackCommand(owner, action, value)
    }

    internal fun finishPlayback() {
        if (owner != 0L) command(PAUSE)
        owner = 0L
        playing = false
        app.main.removeCallbacks(expire)
        releaseAudio()
        media.isActive = false
        stopForeground(STOP_FOREGROUND_REMOVE)
        stopSelf()
    }

    override fun onTaskRemoved(rootIntent: Intent?) {
        command(STOP)
        finishPlayback()
    }

    override fun onDestroy() {
        // A pending intent cannot resurrect playback or start decoding a previous file.
        command(PAUSE)
        app.main.removeCallbacks(expire)
        if (app.playback === this) app.playback = null
        releaseAudio()
        media.release()
        super.onDestroy()
    }

    private companion object {
        const val CHANNEL = "rune.playback"
        const val NOTIFICATION = 63
        const val STARTUP_TIMEOUT_MS = 10_000L
        const val PAUSE_GRACE_MS = 30_000L
        const val PLAY = 1
        const val PAUSE = 2
        const val STOP = 3
        const val SEEK = 4
        const val ACTION_PLAY = "com.stillm8.runemusic.PLAY"
        const val ACTION_PAUSE = "com.stillm8.runemusic.PAUSE"
        const val ACTION_STOP = "com.stillm8.runemusic.STOP"
    }
}

package com.stillm8.runemusic.preview

import android.app.Application

class RuneMusicApplication : Application() {
    override fun onCreate() {
        super.onCreate()
        System.loadLibrary("spotify_rune")
        check(installAudioContext(this)) { "Cannot initialize Android audio context" }
    }

    private external fun installAudioContext(application: Application): Boolean
}

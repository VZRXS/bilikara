// SPDX-License-Identifier: Apache-2.0
// Copyright 2026 bilikara contributors (https://github.com/VZRXS/bilikara)
// Copied, translated or ported code keeps this notice and NOTICE.

package com.bilikara.app

import android.app.*
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.MediaMetadata
import android.media.session.MediaSession
import android.media.session.PlaybackState
import android.net.Uri
import android.os.Build
import android.os.IBinder
import android.os.PowerManager

/** WebView owns the single audio stream and its Chromium audio focus request.
 * Taking focus again here could interrupt the element we are keeping alive. */
class RemoteEarPlaybackService : Service() {
  companion object {
    private const val CHANNEL = "remote_ear_monitor"
    private const val NOTIFICATION = 42
    private const val STOP = "com.bilikara.app.STOP_EAR_MONITOR"
    private var owner: RemoteEarPlayback? = null
    private var service: RemoteEarPlaybackService? = null

    // Page messages, service lifecycle and MediaSession callbacks all run on main.
    internal fun update(context: Context, page: RemoteEarPlayback) {
      val ticket = page.ticket
      if (ticket == null) {
        if (owner === page) {
          owner = null
          service?.finishPlayback()
        }
      } else if (owner === page) {
        service?.updateState(page)
      } else {
        owner?.let { it.stop(it.ticket) }
        owner = page
        val intent = Intent(context, RemoteEarPlaybackService::class.java)
        // A refused keep-alive only gives up background listening; the page
        // keeps playing in the foreground (a user stop is the only off switch).
        try {
          if (Build.VERSION.SDK_INT >= 26) context.startForegroundService(intent) else context.startService(intent)
        } catch (_: IllegalStateException) {
          page.lost(ticket)
        } catch (_: SecurityException) {
          page.lost(ticket)
        }
      }
    }
  }

  private var session: MediaSession? = null
  private var wake: PowerManager.WakeLock? = null
  private val wakePolicy = RemoteEarWake(hold = { timeout ->
    val lock = wake ?: getSystemService(PowerManager::class.java)
      .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "bilikara:remote-ear-monitor")
      .apply { setReferenceCounted(false) }.also { wake = it }
    // Reacquiring a non-reference-counted lock replaces its timeout.
    if (timeout == null) lock.acquire() else lock.acquire(timeout)
  }, release = { wake?.let { if (it.isHeld) it.release() } })
  private var serving: String? = null

  override fun onBind(intent: Intent?): IBinder? = null

  override fun onCreate() {
    super.onCreate()
    if (Build.VERSION.SDK_INT >= 26) {
      getSystemService(NotificationManager::class.java).createNotificationChannel(
        NotificationChannel(CHANNEL, getString(R.string.ear_playback), NotificationManager.IMPORTANCE_LOW))
    }
  }

  override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
    val page = owner
    val ticket = page?.ticket
    if (intent?.action == STOP) {
      page?.stop(intent.data?.lastPathSegment)
      if (owner == null) stopSelfResult(startId)
      return START_NOT_STICKY
    }
    service = this
    // Even a start cancelled before delivery must satisfy Android's FGS deadline.
    if (ticket != null && serving != ticket) {
      releaseResources()
      serving = ticket
      session = MediaSession(this, "RemoteEarMonitor").apply {
        setCallback(object : MediaSession.Callback() {
          override fun onPlay() = page.mediaKey(ticket, true)
          override fun onPause() = page.mediaKey(ticket, false)
          override fun onStop() = page.mediaKey(ticket, false)
          override fun onCustomAction(action: String, extras: android.os.Bundle?) {
            if (action == STOP) page.stop(ticket)
          }
        })
        setMetadata(MediaMetadata.Builder().putString(MediaMetadata.METADATA_KEY_TITLE,
          getString(R.string.ear_playback)).build())
        isActive = true
      }
    }
    val note = notification(ticket)
    try {
      if (Build.VERSION.SDK_INT >= 29) startForeground(NOTIFICATION, note, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK)
      else startForeground(NOTIFICATION, note)
      if (ticket == null) finishPlayback()
      else updateState(page)
    } catch (_: IllegalStateException) {
      page?.lost(ticket)
      finishPlayback()
    } catch (_: SecurityException) {
      page?.lost(ticket)
      finishPlayback()
    }
    return START_NOT_STICKY
  }

  private fun updateState(page: RemoteEarPlayback) {
    if (serving != page.ticket) return
    val state = when {
      page.playing -> PlaybackState.STATE_PLAYING
      page.paused -> PlaybackState.STATE_PAUSED
      else -> PlaybackState.STATE_BUFFERING
    }
    wakePolicy.update(page)
    val toggle = if (page.paused) PlaybackState.ACTION_PLAY else PlaybackState.ACTION_PAUSE
    session?.setPlaybackState(PlaybackState.Builder().setActions(toggle or PlaybackState.ACTION_PLAY_PAUSE or PlaybackState.ACTION_STOP)
      .addCustomAction(STOP, getString(R.string.ear_stop), R.drawable.ic_stop)
      .setState(state, PlaybackState.PLAYBACK_POSITION_UNKNOWN, if (page.playing) 1f else 0f).build())
  }

  @Suppress("DEPRECATION")
  private fun notification(ticket: String?): Notification {
    val builder = if (Build.VERSION.SDK_INT >= 26) Notification.Builder(this, CHANNEL) else Notification.Builder(this)
    val open = PendingIntent.getActivity(this, 0, Intent(this, LaunchRouterActivity::class.java), PendingIntent.FLAG_IMMUTABLE)
    builder.setSmallIcon(android.R.drawable.ic_media_play).setContentTitle(getString(R.string.ear_playback))
      .setCategory(Notification.CATEGORY_TRANSPORT).setContentIntent(open)
      .setOnlyAlertOnce(true).setOngoing(true).setVisibility(Notification.VISIBILITY_PUBLIC)
    if (ticket != null) {
      val stop = PendingIntent.getService(this, 0, Intent(this, RemoteEarPlaybackService::class.java)
        .setAction(STOP).setData(Uri.parse("bilikara-ear:/stop/$ticket")), PendingIntent.FLAG_IMMUTABLE)
      builder.addAction(R.drawable.ic_stop, getString(R.string.ear_stop), stop)
        .setStyle(Notification.MediaStyle().setMediaSession(session!!.sessionToken).setShowActionsInCompactView(0))
    }
    return builder.build()
  }

  private fun releaseResources() {
    serving = null
    wakePolicy.clear()
    wake = null
    session?.release()
    session = null
  }

  private fun finishPlayback() {
    releaseResources()
    stopForeground(STOP_FOREGROUND_REMOVE)
    stopSelf()
  }

  override fun onTaskRemoved(rootIntent: Intent?) {
    owner?.let { it.stop(it.ticket) }
    super.onTaskRemoved(rootIntent)
  }

  override fun onDestroy() {
    if (service === this) {
      service = null
      // Ended by the system, not by the user.
      owner?.lost(serving)
    }
    releaseResources()
    super.onDestroy()
  }
}

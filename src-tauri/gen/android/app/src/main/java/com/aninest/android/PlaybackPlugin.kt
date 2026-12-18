package com.aninest.android

import android.app.Activity
import android.graphics.Color
import android.os.Handler
import android.os.Looper
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.core.view.WindowCompat
import androidx.media3.common.*
import androidx.media3.datasource.DefaultHttpDataSource
import androidx.media3.exoplayer.DefaultLoadControl
import androidx.media3.exoplayer.DefaultRenderersFactory
import androidx.media3.exoplayer.ExoPlayer
import androidx.media3.exoplayer.source.DefaultMediaSourceFactory
import androidx.media3.ui.PlayerView
import androidx.activity.result.ActivityResult
import androidx.core.content.FileProvider
import app.tauri.annotation.ActivityCallback
import app.tauri.annotation.Command
import app.tauri.annotation.TauriPlugin
import app.tauri.plugin.Invoke
import app.tauri.plugin.Plugin
import org.json.JSONArray
import org.json.JSONObject

/** Native video plane. React owns controls, episode selection, leases and history. */
@TauriPlugin
class PlaybackPlugin(private val host: Activity) : Plugin(host) {
    private val main = Handler(Looper.getMainLooper())
    private lateinit var web: WebView
    private var view: PlayerView? = null
    private var player: ExoPlayer? = null
    private var session = ""
    private var error = 0
    private var seekId = 0
    private data class VideoRect(val x: Int, val y: Int, val w: Int, val h: Int, val rotate: Boolean)
    private var videoRect: VideoRect? = null
    private var restoreBars: (() -> Unit)? = null

    // Paint the area outside the fullscreen WebView, including transparent system bars.
    private fun fullscreen(enabled: Boolean) {
        if (!enabled) {
            restoreBars?.invoke()
            restoreBars = null
            positionVideo()
            return
        }
        if (restoreBars != null) return
        val parent = web.parent as ViewGroup
        val background = parent.background
        val bars = WindowCompat.getInsetsController(host.window, web)
        val status = bars.isAppearanceLightStatusBars
        val navigation = bars.isAppearanceLightNavigationBars
        restoreBars = {
            (host as MainActivity).setPlaybackFullscreen(false)
            parent.background = background
            bars.isAppearanceLightStatusBars = status
            bars.isAppearanceLightNavigationBars = navigation
        }
        (host as MainActivity).setPlaybackFullscreen(true)
        parent.background = android.graphics.drawable.ColorDrawable(Color.BLACK)
        bars.isAppearanceLightStatusBars = false
        bars.isAppearanceLightNavigationBars = false
        positionVideo()
    }

    override fun load(webView: WebView) {
        web = webView
        web.addOnLayoutChangeListener { _, l, t, r, b, oldL, oldT, oldR, oldB ->
            if (l != oldL || t != oldT || r != oldR || b != oldB) positionVideo()
        }
        web.setBackgroundColor(Color.TRANSPARENT)
    }

    private fun send(state: JSONObject) {
        state.put("id", session)
        web.evaluateJavascript("window.dispatchEvent(new CustomEvent('ani-media',{detail:$state}))", null)
    }

    private val pulse = object : Runnable {
        override fun run() {
            val p = player ?: return
            send(JSONObject().put("seekId", seekId).put("time", p.currentPosition).put("duration", p.duration)
                .put("buffer", p.bufferedPosition).put("state", p.playbackState)
                .put("paused", !p.playWhenReady).put("error", error))
            view?.keepScreenOn = p.playWhenReady && p.playbackState != Player.STATE_ENDED && error == 0
            if (error == 0) main.postDelayed(this, if (p.isPlaying) 300 else 700)
        }
    }

    private fun release() {
        main.removeCallbacks(pulse)
        view?.let { it.player = null; (it.parent as? ViewGroup)?.removeView(it) }
        player?.release()
        player = null
        view = null
        videoRect = null
        session = ""
    }

    private fun position(a: JSONObject) {
        videoRect = VideoRect(a.getInt("x"), a.getInt("y"), a.getInt("w"), a.getInt("h"), a.optBoolean("rotate"))
        positionVideo()
    }

    private fun positionVideo() {
        val v = view ?: return
        val rect = videoRect ?: return
        val rotate = rect.rotate
        // The fullscreen stage fills the WebView. CSS viewport rounding can add
        // 1–2 physical pixels, so use the measured native bounds after layout.
        val full = restoreBars != null
        val w = if (full) web.width else rect.w
        val h = if (full) web.height else rect.h
        v.layoutParams = FrameLayout.LayoutParams(if (rotate) h else w, if (rotate) w else h)
        v.pivotX = 0f
        v.pivotY = 0f
        v.rotation = if (rotate) 90f else 0f
        v.x = web.x + (if (full) 0 else rect.x) + (if (rotate) w else 0)
        v.y = web.y + (if (full) 0 else rect.y)
    }

    private fun open(a: JSONObject) {
        release()
        session = a.getString("id")
        error = 0
        seekId = 0
        val http = DefaultHttpDataSource.Factory().setReadTimeoutMs(75000).setConnectTimeoutMs(10000)
        val renderers = DefaultRenderersFactory(host).setEnableDecoderFallback(true)
            // Wait for the first video frame instead of letting audio run while video joins.
            .setAllowedVideoJoiningTimeMs(0)
            .setExtensionRendererMode(DefaultRenderersFactory.EXTENSION_RENDERER_MODE_ON)
        val loadControl = DefaultLoadControl.Builder().setBufferDurationsMs(
            DefaultLoadControl.DEFAULT_MIN_BUFFER_MS, DefaultLoadControl.DEFAULT_MAX_BUFFER_MS,
            1500, 2500
        ).build()
        val p = ExoPlayer.Builder(host, renderers)
            .setLoadControl(loadControl)
            .setMediaSourceFactory(DefaultMediaSourceFactory(http)).build()
        player = p
        web.setBackgroundColor(Color.TRANSPARENT)
        val parent = web.parent as ViewGroup
        val v = host.layoutInflater.inflate(R.layout.playback_surface, parent, false) as PlayerView
        v.setBackgroundColor(Color.BLACK)
        v.player = p
        view = v
        parent.addView(v, parent.indexOfChild(web))
        position(a)
        p.addListener(object : Player.Listener {
            override fun onPlayerError(e: PlaybackException) {
                error = if (e.errorCode in 2000..2999) 2 else 3
                main.removeCallbacks(pulse)
                main.post(pulse)
            }
            override fun onTracksChanged(tracks: Tracks) {
                val list = JSONArray()
                for ((g, group) in tracks.groups.withIndex()) {
                    if (group.type != C.TRACK_TYPE_TEXT && group.type != C.TRACK_TYPE_AUDIO) continue
                    for (i in 0 until group.length) {
                        val f = group.getTrackFormat(i)
                        if (!group.isTrackSupported(i)) continue
                        list.put(JSONObject().put("id", "$g:$i").put("audio", group.type == C.TRACK_TYPE_AUDIO)
                            .put("label", f.label ?: f.language ?: f.sampleMimeType ?: "#$g")
                            .put("selected", group.isTrackSelected(i)))
                    }
                }
                send(JSONObject().put("tracks", list))
            }
        })
        val url = a.getString("url")
        val subtitles = a.getJSONArray("subs")
        val item = MediaItem.Builder().setUri(url).setSubtitleConfigurations((0 until subtitles.length()).map {
            val sub = subtitles.getJSONObject(it)
            val uri = android.net.Uri.parse(url).buildUpon().clearQuery().path(
                android.net.Uri.parse(url).path!!.substringBeforeLast('/') + "/subtitles/" + sub.getString("id")).build()
            MediaItem.SubtitleConfiguration.Builder(uri)
                .setLabel(sub.getString("label"))
                .setMimeType(if (sub.optString("format") == "ass") MimeTypes.TEXT_SSA else MimeTypes.TEXT_VTT).build()
        }).build()
        p.setAudioAttributes(
            AudioAttributes.Builder()
                .setUsage(C.USAGE_MEDIA)
                .setContentType(C.AUDIO_CONTENT_TYPE_MOVIE)
                .build(),
            true
        )
        p.setHandleAudioBecomingNoisy(true)
        p.setMediaItem(item)
        p.playWhenReady = a.optBoolean("auto")
        p.prepare()
        main.post(pulse)
    }

    private fun select(p: ExoPlayer, id: String, audio: Boolean) {
        val type = if (audio) C.TRACK_TYPE_AUDIO else C.TRACK_TYPE_TEXT
        val b = p.trackSelectionParameters.buildUpon().clearOverridesOfType(type)
        val g = id.substringBefore(':').toIntOrNull()?.let { p.currentTracks.groups.getOrNull(it) }
        if (g != null && g.type == type) {
            b.setOverrideForType(TrackSelectionOverride(g.mediaTrackGroup, id.substringAfter(':').toInt()))
        }
        p.trackSelectionParameters = b.setTrackTypeDisabled(type, g == null && !audio).build()
    }

    @Command
    fun openLink(call: Invoke) {
        try {
            val uri = android.net.Uri.parse(call.getArgs().getString("url"))
            require(uri.scheme == "https" && uri.host in listOf("github.com", "bgm.tv"))
            host.startActivity(android.content.Intent(android.content.Intent.ACTION_VIEW, uri))
            call.resolve()
        } catch (e: Exception) {
            call.reject(e.message)
        }
    }

    private var pendingApk: java.io.File? = null

    /** Hand a verified APK from the private update cache to the system installer. */
    @Command
    fun installApk(call: Invoke) {
        try {
            val file = java.io.File(call.getArgs().getString("path")).canonicalFile
            val dir = java.io.File(host.cacheDir, "updates").canonicalFile
            require(file.parentFile == dir && file.name.endsWith(".apk") && file.isFile) { "更新包不存在，请重新下载" }
            if (!host.packageManager.canRequestPackageInstalls()) {
                pendingApk = file
                val settings = android.content.Intent(
                    android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES,
                    android.net.Uri.parse("package:" + host.packageName)
                )
                startActivityForResult(call, settings, "installPermission")
                return
            }
            launchInstaller(file)
            call.resolve()
        } catch (e: Exception) {
            call.reject(e.message)
        }
    }

    @ActivityCallback
    fun installPermission(call: Invoke, result: ActivityResult) {
        val file = pendingApk
        pendingApk = null
        try {
            if (file == null || !host.packageManager.canRequestPackageInstalls()) {
                call.reject("需要允许 AniNest 安装未知应用才能更新")
                return
            }
            launchInstaller(file)
            call.resolve()
        } catch (e: Exception) {
            call.reject(e.message)
        }
    }

    private fun launchInstaller(file: java.io.File) {
        val uri = FileProvider.getUriForFile(host, host.packageName + ".fileprovider", file)
        host.startActivity(
            android.content.Intent(android.content.Intent.ACTION_VIEW)
                .setDataAndType(uri, "application/vnd.android.package-archive")
                .addFlags(android.content.Intent.FLAG_GRANT_READ_URI_PERMISSION)
        )
    }

    @Command
    fun control(call: Invoke) {
        val a = call.getArgs()
        host.runOnUiThread {
            try {
                val action = a.getString("action")
                if (action == "network") {
                    val activity = host as MainActivity
                    if (a.has("key")) activity.setPermission(a.getString("key"), a.getBoolean("value"))
                    val state = app.tauri.plugin.JSObject()
                    state.put("metered", activity.metered())
                    state.put("allowed", activity.allowed())
                    state.put("data", activity.dataEnabled())
                    state.put("probe", activity.probing())
                    call.resolve(state)
                    return@runOnUiThread
                }
                if (action == "fullscreen") fullscreen(a.getBoolean("value"))
                else if (action == "open") open(a)
                else if (session == a.optString("id")) {
                    val p = player
                    when (action) {
                        "close" -> release()
                        "rect" -> position(a)
                        "play" -> p?.let {
                            if (it.playbackState == Player.STATE_ENDED) it.seekTo(0)
                            it.play()
                        }
                        "pause" -> p?.pause()
                        "seek" -> p?.let {
                            seekId = a.getInt("seekId")
                            it.seekTo(a.getLong("value"))
                            main.removeCallbacks(pulse)
                            main.post(pulse)
                        }
                        "rate" -> p?.setPlaybackSpeed(a.getDouble("value").toFloat())
                        "volume" -> p?.volume = a.getDouble("value").toFloat()
                        "track" -> if (p != null) select(p, a.getString("value"), a.optBoolean("audio"))
                    }
                }
                call.resolve()
            } catch (e: Exception) {
                if (a.optString("action") == "open") release()
                call.reject(e.message)
            }
        }
    }

    override fun onPause() { player?.pause() }
    override fun onStop() { fullscreen(false); release() }
    override fun onDestroy(activity: androidx.appcompat.app.AppCompatActivity) { fullscreen(false); release() }
}

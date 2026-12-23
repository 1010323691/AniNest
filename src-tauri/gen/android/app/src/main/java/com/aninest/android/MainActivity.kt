package com.aninest.android

import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Bundle
import android.webkit.WebView
import androidx.activity.OnBackPressedCallback
import androidx.activity.enableEdgeToEdge
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

class MainActivity : TauriActivity() {
    private external fun setActive(foreground: Boolean, online: Boolean, active: Boolean)
    private val connectivity by lazy { getSystemService(ConnectivityManager::class.java) }
    private val prefs by lazy { getSharedPreferences("online", MODE_PRIVATE) }
    private var foreground = false
    private var web: WebView? = null
    private var playbackFullscreen = false
    private var previous = false
    private var confirmed = false
    private val networks = object : ConnectivityManager.NetworkCallback() {
        override fun onCapabilitiesChanged(network: Network, caps: NetworkCapabilities) = refresh()
        override fun onLost(network: Network) = refresh()
        private fun refresh() { runOnUiThread { updateNetwork() } }
    }

    fun metered() = connectivity.isActiveNetworkMetered
    fun dataEnabled() = prefs.getBoolean("data", false)
    fun allowed() = confirmed || prefs.getBoolean("data", false)
    fun probing() = prefs.getBoolean("probe", false)
    fun setPermission(key: String, value: Boolean) {
        if (key == "confirm") confirmed = value
        else if (key == "data" || key == "probe") {
            if (key == "data") confirmed = false
            prefs.edit().putBoolean(key, value).apply()
        }
        updateNetwork()
    }
    private fun updateNetwork() {
        val limited = metered()
        if (!limited) confirmed = false
        val online = foreground && connectivity.activeNetwork != null
        val active = online && (!limited || allowed())
        setActive(foreground, online, active)
        if (limited != previous || !active) {
            web?.evaluateJavascript("window.dispatchEvent(new CustomEvent('ani-network',{detail:{metered:$limited,active:$active}}))", null)
        }
        previous = limited
    }
    override fun onStart() {
        super.onStart()
        foreground = true
        connectivity.registerDefaultNetworkCallback(networks)
        updateNetwork()
    }
    override fun onStop() {
        foreground = false
        confirmed = false
        connectivity.unregisterNetworkCallback(networks)
        setActive(false, false, false)
        web?.evaluateJavascript("window.dispatchEvent(new CustomEvent('ani-network',{detail:{metered:${metered()},active:false}}))", null)
        super.onStop()
    }
    private var imeInset = 0
    fun setPlaybackFullscreen(enabled: Boolean) {
        if (playbackFullscreen == enabled) return
        playbackFullscreen = enabled
        web?.let { ViewCompat.requestApplyInsets(it) }
    }

    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        web = webView
        ViewCompat.setOnApplyWindowInsetsListener(webView) { v, insets ->
            val safe = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
            // Keep the controls and Media3 on the same centered viewport, even when
            // portrait playback rotates 90° and the status bar becomes the left edge.
            val bars = if (playbackFullscreen) {
                val x = maxOf(safe.left, safe.right)
                val y = maxOf(safe.top, safe.bottom)
                androidx.core.graphics.Insets.of(x, y, x, y)
            } else safe
            // The keyboard overlays the WebView instead of resizing it, so the native video
            // rect stays put. Tell the page how much of the bottom it covers (CSS px).
            val ime = maxOf(0, insets.getInsets(WindowInsetsCompat.Type.ime()).bottom - bars.bottom)
            val imeCss = Math.round(ime / v.resources.displayMetrics.density)
            if (imeCss != imeInset) {
                imeInset = imeCss
                webView.evaluateJavascript("window.__aniIme=$imeCss;window.dispatchEvent(new CustomEvent('ani-ime',{detail:$imeCss}))", null)
            }
            val params = v.layoutParams as? android.view.ViewGroup.MarginLayoutParams
            if (params != null && (params.topMargin != bars.top || params.bottomMargin != bars.bottom ||
                    params.leftMargin != bars.left || params.rightMargin != bars.right)) {
                params.setMargins(bars.left, bars.top, bars.right, bars.bottom)
                v.layoutParams = params
            }
            WindowInsetsCompat.CONSUMED
        }
        ViewCompat.requestApplyInsets(webView)
        onBackPressedDispatcher.addCallback(this, object: OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                if (webView.canGoBack()) webView.goBack() else moveTaskToBack(true)
            }
        })
    }
    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        System.loadLibrary("aninest_lib")
        super.onCreate(savedInstanceState)
    }
}

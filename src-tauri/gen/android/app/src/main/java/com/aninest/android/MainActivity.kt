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
    private external fun setActive(foreground: Boolean, active: Boolean)
    private val connectivity by lazy { getSystemService(ConnectivityManager::class.java) }
    private val prefs by lazy { getSharedPreferences("online", MODE_PRIVATE) }
    private var foreground = false
    private var web: WebView? = null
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
        val active = foreground && connectivity.activeNetwork != null && (!limited || allowed())
        setActive(foreground, active)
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
        setActive(false, false)
        web?.evaluateJavascript("window.dispatchEvent(new CustomEvent('ani-network',{detail:{metered:${metered()},active:false}}))", null)
        super.onStop()
    }
    override fun onWebViewCreate(webView: WebView) {
        super.onWebViewCreate(webView)
        web = webView
        ViewCompat.setOnApplyWindowInsetsListener(webView) { v, insets ->
            val bars = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout())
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

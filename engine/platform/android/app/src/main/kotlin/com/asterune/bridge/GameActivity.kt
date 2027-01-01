package com.asterune.bridge

import android.app.NativeActivity
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.os.Bundle
import android.os.Process
import android.system.Os
import android.view.ViewGroup
import android.view.WindowManager
import android.view.inputmethod.InputMethodManager
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import java.io.File

class GameActivity : NativeActivity() {
    private lateinit var keyboard: GameKeyboard

    override fun onCreate(savedInstanceState: Bundle?) {
        val config = File(filesDir, "config").apply { mkdirs() }
        Os.setenv("HOME", filesDir.absolutePath, true)
        Os.setenv("XDG_CONFIG_HOME", config.absolutePath, true)
        Os.setenv("TMPDIR", cacheDir.absolutePath, true)
        val files = if (BuildConfig.FLAVOR == "player") unpackGame() else getExternalFilesDir(null) ?: filesDir
        Os.setenv("ASTERUNE_ANDROID_FILES", files.absolutePath, true)
        intent.getStringExtra(EXTRA_LAUNCH)?.let { Os.setenv("ASTERUNE_ANDROID_LAUNCH", it, true) }
        Os.setenv("RUST_MIN_STACK", (16 shl 20).toString(), false)
        System.loadLibrary(LIBRARY)
        requestedOrientation = when (intent.getStringExtra(EXTRA_ORIENTATION)) {
            "portrait" -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_PORTRAIT
            "sensor" -> ActivityInfo.SCREEN_ORIENTATION_FULL_USER
            else -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
        }

        WindowCompat.setDecorFitsSystemWindows(window, false)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        super.onCreate(savedInstanceState)
        keyboard = GameKeyboard(this, ::nativeCompose, ::nativeCommit, ::nativeKey)
        addContentView(keyboard, ViewGroup.LayoutParams(1, 1))
        ViewCompat.setOnApplyWindowInsetsListener(window.decorView) { view, insets ->
            nativeKeyboardHeight(insets.getInsets(WindowInsetsCompat.Type.ime()).bottom)
            ViewCompat.onApplyWindowInsets(view, insets)
        }
        hideSystemBars()
    }

    @Suppress("unused")
    fun setKeyboardShown(shown: Boolean) = runOnUiThread {
        val input = getSystemService(InputMethodManager::class.java)
        if (shown) {
            keyboard.requestFocus()
            input.restartInput(keyboard)
            input.showSoftInput(keyboard, 0)
        } else {
            input.hideSoftInputFromWindow(keyboard.windowToken, 0)
            keyboard.clearFocus()
        }
    }

    private external fun nativeKeyboardHeight(pixels: Int)
    private external fun nativeCompose(text: String)
    private external fun nativeCommit(text: String)
    private external fun nativeKey(code: Int)

    private fun unpackGame(): File {
        val target = File(filesDir, "game")
        val stamp = File(target, ".installed")
        val installed = packageManager.getPackageInfo(packageName, 0).lastUpdateTime.toString()
        if (stamp.isFile && stamp.readText() == installed) return target
        target.deleteRecursively()
        fun copy(path: String, into: File) {
            val children = assets.list(path).orEmpty()
            if (children.isEmpty()) {
                into.parentFile?.mkdirs()
                assets.open(path).use { input -> into.outputStream().use { input.copyTo(it) } }
            } else {
                into.mkdirs()
                children.forEach { copy("$path/$it", File(into, it)) }
            }
        }
        copy("game", target)
        stamp.writeText(installed)
        return target
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) hideSystemBars()
    }

    private fun hideSystemBars() {
        WindowInsetsControllerCompat(window, window.decorView).apply {
            systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
            hide(WindowInsetsCompat.Type.systemBars())
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        if (isFinishing) Process.killProcess(Process.myPid())
    }

    companion object {
        private const val LIBRARY = "asterune_game"
        const val EXTRA_LAUNCH = "com.asterune.bridge.LAUNCH"
        const val EXTRA_ORIENTATION = "com.asterune.bridge.ORIENTATION"

        fun intent(context: Context, launchFile: File?, orientation: String?): Intent =
            Intent(context, GameActivity::class.java).apply {
                launchFile?.let { putExtra(EXTRA_LAUNCH, it.absolutePath) }
                orientation?.let { putExtra(EXTRA_ORIENTATION, it) }
            }
    }
}

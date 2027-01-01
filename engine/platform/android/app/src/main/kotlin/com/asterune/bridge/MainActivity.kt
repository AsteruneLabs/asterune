package com.asterune.bridge

import android.app.ActivityManager
import android.content.Intent
import android.os.Bundle
import android.os.Process
import androidx.activity.ComponentActivity
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.activity.viewModels
import androidx.compose.runtime.getValue
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import com.asterune.bridge.ui.BridgeHome
import com.asterune.bridge.ui.BridgeTheme
import com.asterune.bridge.ui.HomeActions
import java.io.File

class MainActivity : ComponentActivity() {
    private val model: BridgeModel by viewModels()

    private var playing: String? = null

    private var pending: BridgeAction.Launch? = null

    private val game = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        playing?.let { model.runEnded(it, null) }
        playing = null
        pending?.let { next ->
            pending = null
            lifecycleScope.launch {
                awaitGameGone()
                play(next)
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        playing = savedInstanceState?.getString(STATE_PLAYING)
        setContent {
            val ui by model.ui.collectAsStateWithLifecycle()
            BridgeTheme {
                BridgeHome(
                    ui,
                    HomeActions(
                        connect = { studio -> model.connect(studio.address, studio.via) },
                        connectTo = { address -> model.connect(address) },
                        disconnect = model::disconnect,
                        forget = model::forget,
                        pair = model::pair,
                        cancelPairing = model::cancelPairing,
                    ),
                )
            }
        }
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.CREATED) {
                model.actions.collect { action ->
                    when (action) {
                        is BridgeAction.Launch -> play(action)
                        is BridgeAction.Stop -> stopGame(action.run)
                    }
                }
            }
        }
        handle(intent)
    }

    override fun onSaveInstanceState(outState: Bundle) {
        super.onSaveInstanceState(outState)
        outState.putString(STATE_PLAYING, playing)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        handle(intent)
    }

    override fun onStart() {
        super.onStart()
        model.listenOnNetwork(this, true)
    }

    override fun onStop() {
        model.listenOnNetwork(this, false)
        super.onStop()
    }

    private fun handle(intent: Intent) {
        val studio = intent.getStringExtra(EXTRA_STUDIO)
        if (studio != null) {
            model.connect(studio, "usb", intent.getStringExtra(EXTRA_PAIR_CODE))
            intent.removeExtra(EXTRA_STUDIO)
        }
        if (intent.getBooleanExtra(EXTRA_PLAY_FILES, false)) {
            intent.removeExtra(EXTRA_PLAY_FILES)
            startActivity(GameActivity.intent(this, null, null))
        }
    }

    private fun play(launch: BridgeAction.Launch) {
        val last = playing
        if (last != null) {
            pending = launch
            stopGame(last)
            return
        }
        playing = launch.run
        game.launch(GameActivity.intent(this, File(launch.launchFile), launch.orientation))
    }

    private fun gameAlive(): Boolean {
        val name = "$packageName:game"
        return getSystemService(ActivityManager::class.java).runningAppProcesses
            ?.any { it.processName == name } == true
    }

    private suspend fun awaitGameGone() {
        repeat(60) {
            if (!gameAlive()) return
            delay(50)
        }
    }

    private fun stopGame(run: String) {
        if (playing != run) return
        lifecycleScope.launch {
            delay(STOP_GRACE_MS)
            if (playing != run) return@launch
            val game = "$packageName:game"
            getSystemService(ActivityManager::class.java).runningAppProcesses
                ?.filter { it.processName == game }
                ?.forEach { Process.killProcess(it.pid) }
        }
    }

    companion object {
        const val EXTRA_PLAY_FILES = "play_files"
        const val EXTRA_STUDIO = "studio"
        const val EXTRA_PAIR_CODE = "pair_code"
        private const val STOP_GRACE_MS = 2_500L
        private const val STATE_PLAYING = "playing"
    }
}

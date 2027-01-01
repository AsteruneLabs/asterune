package com.asterune.bridge

import android.app.Application
import android.content.Context
import android.net.wifi.WifiManager
import android.os.BatteryManager
import android.os.PowerManager
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.json.JSONArray
import org.json.JSONObject

data class StudioEntry(
    val id: String?,
    val name: String,
    val project: String,
    val address: String,
    val via: String,
    val paired: Boolean,
    val lastSeen: Long = 0,
)

data class RunState(
    val run: String,
    val name: String,
    val state: String,
    val progress: Float?,
    val detail: String?,
)

data class BridgeUi(
    val connection: String = "idle",
    val studio: StudioEntry? = null,
    val message: String? = null,
    val found: List<StudioEntry> = emptyList(),
    val paired: List<StudioEntry> = emptyList(),
    val run: RunState? = null,
    val recent: List<RunState> = emptyList(),
    val nativeReady: Boolean = true,
)

sealed interface BridgeAction {
    data class Launch(val run: String, val launchFile: String, val orientation: String) : BridgeAction
    data class Stop(val run: String) : BridgeAction
}

class BridgeModel(application: Application) : AndroidViewModel(application) {
    private val _ui = MutableStateFlow(BridgeUi())
    val ui: StateFlow<BridgeUi> = _ui.asStateFlow()
    private val _actions = MutableSharedFlow<BridgeAction>(extraBufferCapacity = 8)
    val actions: SharedFlow<BridgeAction> = _actions.asSharedFlow()

    private var multicast: WifiManager.MulticastLock? = null

    init {
        val context = application.applicationContext
        val started = runCatching {
            BridgeNative.start(context.filesDir.absolutePath, DeviceIdentity.json(context).toString())
        }.getOrDefault(false)
        _ui.update { it.copy(nativeReady = started) }
        if (started) {
            viewModelScope.launch(Dispatchers.IO) { pumpEvents() }
            viewModelScope.launch(Dispatchers.IO) { sendDeviceStats(context) }
            // The connection survives screen recreation.
            command(JSONObject().put("command", "refresh"))
        }
    }


    private fun command(json: JSONObject) {
        viewModelScope.launch(Dispatchers.IO) { BridgeNative.command(json.toString()) }
    }

    fun connect(address: String, via: String = "manual", code: String? = null) =
        command(JSONObject().put("command", "connect").put("address", address).put("via", via).apply {
            if (code != null) put("code", code)
        })

    fun pair(code: String) = command(JSONObject().put("command", "pair").put("code", code))
    fun cancelPairing() = command(JSONObject().put("command", "cancelPairing"))
    fun disconnect() = command(JSONObject().put("command", "disconnect"))
    fun forget(studio: String) = command(JSONObject().put("command", "forget").put("studio", studio))

    fun runEnded(run: String, reason: String?) {
        command(JSONObject().put("command", "runEnded").put("run", run).apply {
            if (reason != null) put("reason", reason)
        })
    }

    fun listenOnNetwork(context: Context, on: Boolean) {
        if (on && multicast == null) {
            multicast = context.getSystemService(WifiManager::class.java)
                ?.createMulticastLock("asterune-bridge")
                ?.apply { setReferenceCounted(false); acquire() }
        } else if (!on) {
            multicast?.release()
            multicast = null
        }
    }

    override fun onCleared() {
        multicast?.release()
        super.onCleared()
    }


    private suspend fun pumpEvents() {
        while (viewModelScope.isActive) {
            val json = BridgeNative.nextEvent(250) ?: continue
            runCatching { handle(JSONObject(json)) }
        }
    }

    private fun handle(event: JSONObject) {
        when (event.optString("event")) {
            "status" -> _ui.update {
                it.copy(
                    connection = event.optString("state", "idle"),
                    studio = event.optJSONObject("studio")?.let(::studioOf),
                    message = event.optString("message").takeIf(String::isNotEmpty),
                )
            }
            "studios" -> _ui.update { current ->
                current.copy(
                    found = event.optJSONArray("found").objects().map { found ->
                        val beacon = found.optJSONObject("beacon")
                        StudioEntry(
                            id = beacon?.optString("studioId"),
                            name = beacon?.optString("studioName")?.takeIf(String::isNotEmpty)
                                ?: labelFor(found.optString("via")),
                            project = beacon?.optString("project").orEmpty(),
                            address = found.optString("address"),
                            via = found.optString("via"),
                            paired = found.optBoolean("paired"),
                        )
                    },
                    paired = event.optJSONArray("paired").objects().map { studio ->
                        StudioEntry(
                            id = studio.optString("id"),
                            name = studio.optString("name"),
                            project = studio.optString("project"),
                            address = studio.optString("address"),
                            via = studio.optString("via"),
                            paired = true,
                            lastSeen = studio.optLong("lastSeen"),
                        )
                    },
                )
            }
            "run" -> {
                val run = RunState(
                    run = event.optString("run"),
                    name = event.optString("name"),
                    state = event.optString("state"),
                    progress = if (event.has("progress")) event.optDouble("progress").toFloat() else null,
                    detail = event.optString("detail").takeIf(String::isNotEmpty),
                )
                _ui.update { current ->
                    val named = if (run.name.isEmpty()) run.copy(name = current.run?.name.orEmpty()) else run
                    val over = named.state == "ended" || named.state == "failed"
                    current.copy(
                        run = if (over && current.run?.run == named.run) null else if (over) current.run else named,
                        recent = if (over) (listOf(named) + current.recent.filter { it.run != named.run }).take(5) else current.recent,
                    )
                }
            }
            "launch" -> {
                val action = BridgeAction.Launch(
                    event.optString("run"),
                    event.optString("launch"),
                    event.optString("orientation"),
                )
                _ui.update { it.copy(run = it.run?.copy(state = "running", progress = null, detail = null)) }
                _actions.tryEmit(action)
            }
            "stop" -> _actions.tryEmit(BridgeAction.Stop(event.optString("run")))
            "error" -> _ui.update { it.copy(message = event.optString("message")) }
        }
    }

    private fun studioOf(json: JSONObject) = StudioEntry(
        id = json.optString("id"),
        name = json.optString("name"),
        project = json.optString("project"),
        address = json.optString("address"),
        via = json.optString("via"),
        paired = true,
    )

    private fun labelFor(via: String) = when (via) {
        "usb" -> "Studio over USB"
        "emulator" -> "Studio on this computer"
        else -> "Studio"
    }

    private suspend fun sendDeviceStats(context: Context) {
        val battery = context.getSystemService(BatteryManager::class.java)
        val power = context.getSystemService(PowerManager::class.java)
        while (viewModelScope.isActive) {
            if (_ui.value.connection == "connected") {
                val stats = JSONObject()
                    .put("battery", battery?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY) ?: 0)
                    .put("charging", battery?.isCharging ?: false)
                    .put("thermal", thermalName(power?.currentThermalStatus ?: 0))
                BridgeNative.command(JSONObject().put("command", "stats").put("stats", stats).toString())
            }
            delay(5_000)
        }
    }

    private fun thermalName(status: Int) = when (status) {
        PowerManager.THERMAL_STATUS_NONE -> "none"
        PowerManager.THERMAL_STATUS_LIGHT -> "light"
        PowerManager.THERMAL_STATUS_MODERATE -> "moderate"
        PowerManager.THERMAL_STATUS_SEVERE -> "severe"
        PowerManager.THERMAL_STATUS_CRITICAL -> "critical"
        PowerManager.THERMAL_STATUS_EMERGENCY -> "emergency"
        PowerManager.THERMAL_STATUS_SHUTDOWN -> "shutdown"
        else -> "none"
    }
}

private fun JSONArray?.objects(): List<JSONObject> =
    if (this == null) emptyList() else (0 until length()).mapNotNull { optJSONObject(it) }

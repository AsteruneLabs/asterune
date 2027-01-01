package com.asterune.bridge

import android.app.ActivityManager
import android.content.Context
import android.os.Build
import android.provider.Settings
import android.view.WindowManager
import org.json.JSONObject
import java.util.UUID

object DeviceIdentity {
    private const val PREFS = "bridge"
    private const val KEY_ID = "deviceId"

    fun id(context: Context): String {
        val prefs = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return prefs.getString(KEY_ID, null) ?: UUID.randomUUID().toString().also {
            prefs.edit().putString(KEY_ID, it).apply()
        }
    }

    fun name(context: Context): String =
        Settings.Global.getString(context.contentResolver, Settings.Global.DEVICE_NAME)
            ?.takeIf { it.isNotBlank() }
            ?: prettyModel()

    fun prettyModel(): String {
        val model = Build.MODEL.orEmpty()
        val maker = Build.MANUFACTURER.orEmpty().replaceFirstChar { it.uppercase() }
        return if (model.startsWith(maker, ignoreCase = true)) model else "$maker $model".trim()
    }

    val isEmulator: Boolean
        get() = Build.HARDWARE.contains("ranchu") || Build.HARDWARE.contains("goldfish") ||
            Build.FINGERPRINT.contains("generic") || Build.PRODUCT.contains("sdk")

    fun json(context: Context): JSONObject {
        val bounds = context.getSystemService(WindowManager::class.java).maximumWindowMetrics.bounds
        val memory = ActivityManager.MemoryInfo().also {
            context.getSystemService(ActivityManager::class.java).getMemoryInfo(it)
        }
        return JSONObject()
            .put("id", id(context))
            .put("name", name(context))
            .put("manufacturer", Build.MANUFACTURER)
            .put("model", Build.MODEL)
            .put("platform", "android")
            .put("os", "Android ${Build.VERSION.RELEASE}")
            .put("apiLevel", Build.VERSION.SDK_INT)
            .put("abi", Build.SUPPORTED_ABIS.firstOrNull() ?: "")
            .put("appVersion", BuildConfig.VERSION_NAME)
            .put("engineVersion", BuildConfig.VERSION_NAME)
            .put("screenWidth", maxOf(bounds.width(), bounds.height()))
            .put("screenHeight", minOf(bounds.width(), bounds.height()))
            .put("density", context.resources.displayMetrics.density.toDouble())
            .put("memoryMb", memory.totalMem / (1024 * 1024))
            .put("emulator", isEmulator)
    }
}

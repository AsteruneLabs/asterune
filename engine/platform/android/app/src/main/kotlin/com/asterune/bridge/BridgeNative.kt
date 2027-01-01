package com.asterune.bridge

object BridgeNative {
    init {
        System.loadLibrary("asterune_bridge")
    }

    external fun start(filesDir: String, deviceJson: String): Boolean
    external fun command(json: String): Boolean
    external fun nextEvent(timeoutMs: Int): String?
    external fun stop()
}

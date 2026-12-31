package com.tinyhlds

/**
 * A tinyhlds server running in this process, over the C ABI in include/tinyhlds.h.
 *
 * The log callback runs on the server's threads, not the caller's. Do not call [command]
 * or [stop] from inside it: [stop] waits for those threads.
 */
class TinyHlds private constructor(private var ctx: Long) : AutoCloseable {

    /**
     * Sends a console command line, as if typed on the dedicated server's console
     * (e.g. "sv_gravity 400", "status"). Its output arrives through the log callback.
     * "quit" stops the server; [stop] must still be called. Returns [OK] once queued,
     * [ERR_STOPPED] if the server has ended or [stop] was called, or another code from
     * the C ABI.
     */
    @Synchronized
    fun command(cmd: String): Int {
        if (ctx == 0L) return ERR_STOPPED
        return Jni.command(ctx, cmd.encodeToByteArray())
    }

    /** Stops the server and waits for its threads. Calling it again does nothing. */
    @Synchronized
    fun stop() {
        if (ctx == 0L) return
        Jni.stop(ctx)
        ctx = 0L
    }

    override fun close() = stop()

    companion object {
        const val OK = 0
        const val NOT_SUPPORTED = 1
        const val ERR_NULL = -1
        const val ERR_INTERNAL = -2
        const val ERR_STOPPED = -3

        const val LOG_INFO = 0
        const val LOG_ERROR = 1

        init {
            System.loadLibrary("tinyhlds_ffi")
            System.loadLibrary("tinyhlds_jni")
        }

        /**
         * Starts a server from the config JSON documented in include/tinyhlds.h, e.g.
         * `{"game": "/data/.../cstrike", "map": "de_dust2", "port": 27015}`. The game
         * folder is one the app supplies. [log] gets each line with [LOG_INFO] or
         * [LOG_ERROR] until [stop]. Throws [IllegalArgumentException] with the error
         * text if the server cannot start.
         */
        @JvmStatic
        fun start(configJson: String, log: (Int, String) -> Unit): TinyHlds {
            var lastError: String? = null
            val bridge = LogBridge { level, msg ->
                if (level == LOG_ERROR) lastError = msg
                log(level, msg)
            }
            val ctx = Jni.start(configJson.encodeToByteArray(), bridge)
            if (ctx == 0L) throw IllegalArgumentException(lastError ?: "tinyhlds_start failed")
            return TinyHlds(ctx)
        }

        /** The library version. */
        @JvmStatic
        fun version(): String = Jni.version()
    }
}

/** Receives the log lines from the shim. Its [onLog] is called from C by name. */
internal class LogBridge(private val f: (Int, String) -> Unit) {
    fun onLog(level: Int, msg: ByteArray) {
        f(level, msg.decodeToString())
    }
}

/** The native methods of src/main/cpp/tinyhlds_jni.c. */
internal object Jni {
    external fun start(config: ByteArray, sink: LogBridge): Long
    external fun command(handle: Long, cmd: ByteArray): Int
    external fun stop(handle: Long)
    external fun version(): String
}

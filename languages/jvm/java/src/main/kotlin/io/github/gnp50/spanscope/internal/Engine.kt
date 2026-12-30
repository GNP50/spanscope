package io.github.gnp50.spanscope.internal

import com.sun.jna.Native
import io.github.gnp50.spanscope.ffi.Config
import io.github.gnp50.spanscope.ffi.OutputFormat
import io.github.gnp50.spanscope.ffi.Parallelism
import io.github.gnp50.spanscope.ffi.Runtime
import io.github.gnp50.spanscope.ffi.calibrate as libraryCalibrate
import io.github.gnp50.spanscope.ffi.contractVersion as libraryContractVersion
import io.github.gnp50.spanscope.ffi.flush as libraryFlush
import io.github.gnp50.spanscope.ffi.intern as libraryIntern
import io.github.gnp50.spanscope.ffi.lose as libraryLose
import io.github.gnp50.spanscope.ffi.report as libraryReport
import io.github.gnp50.spanscope.ffi.site as librarySite
import io.github.gnp50.spanscope.ffi.start as libraryStart
import io.github.gnp50.spanscope.ffi.submitAt as librarySubmitAt
import io.github.gnp50.spanscope.ffi.trackClose as libraryTrackClose
import io.github.gnp50.spanscope.ffi.trackOpen as libraryTrackOpen
import io.github.gnp50.spanscope.ffi.uniffiEnsureInitialized
import java.io.File
import java.nio.ByteBuffer

/** The generated functions, with types that Java can use. */
internal object Engine {
    @JvmStatic
    fun load() {
        // JNA finds the library for this system in the jar, but knows no musl.
        val folder = File("/lib").list { _, name -> name.startsWith("ld-musl-") }
        val name = "uniffi.component.spanscope_ffi.libraryOverride"
        if (!folder.isNullOrEmpty() && System.getProperty(name) == null) {
            val machine = if (System.getProperty("os.arch") == "aarch64") "aarch64" else "x86-64"
            System.setProperty(
                name,
                Native.extractFromResourcePath(
                    "/linux-$machine-musl/libspanscope_ffi.so",
                    Engine::class.java.classLoader,
                ).path,
            )
        }
        uniffiEnsureInitialized()
    }

    @JvmStatic fun contractVersion(): Int = libraryContractVersion().toInt()

    @JvmStatic
    fun start(settings: Map<String, Any>, origin: Long, version: String) {
        libraryStart(
            Config(
                originNs = origin.toULong(),
                output = settings["output"] as String?,
                format = (settings["format"] as String?)?.let(OutputFormat::valueOf),
                sampleRate = settings["sampleRate"] as Double?,
                maxRoots = (settings["maxRoots"] as Int?)?.toUInt(),
                subtractOverhead = settings["subtractOverhead"] as Boolean?,
                overwrite = settings["overwrite"] as Boolean?,
                program = settings["program"] as String?,
                version = settings["version"] as String?,
                gitSha = settings["gitSha"] as String?,
            ),
            Runtime(
                language = "java",
                version = System.getProperty("java.version"),
                `package` = "spanscope-java",
                packageVersion = version,
                parallelism = Parallelism.THREADS,
            ),
        )
    }

    @JvmStatic
    fun site(name: String, file: String, line: Int, tags: List<String>): Int =
        librarySite(name, file, line.coerceAtLeast(0).toUInt(), tags).toInt()

    @JvmStatic fun intern(text: String): Int = libraryIntern(text).toInt()

    @JvmStatic fun openTrack(name: String?): Int = libraryTrackOpen(name).toInt()

    @JvmStatic fun closeTrack(track: Int) = libraryTrackClose(track.toUInt())

    @JvmStatic
    fun address(block: ByteBuffer): Long =
        com.sun.jna.Pointer.nativeValue(Native.getDirectBufferPointer(block))

    @JvmStatic
    fun submit(track: Int, address: Long, length: Int) =
        librarySubmitAt(track.toUInt(), address.toULong(), length.toULong())

    @JvmStatic fun lose(events: Int) = libraryLose(events.toULong())

    @JvmStatic
    fun calibrate(inner: Long, outer: Long) =
        libraryCalibrate(inner.toULong(), outer.toULong(), inner.toULong(), outer.toULong())

    @JvmStatic
    fun flush(current: Int, now: Long): String =
        libraryFlush(if (current < 0) null else current.toUInt(), now.toULong())

    /** Exit code, standard output, standard error. */
    @JvmStatic
    fun report(arguments: List<String>): Array<Any> =
        libraryReport(arguments).let { arrayOf(if (it.success) 0 else 1, it.output, it.errors) }
}

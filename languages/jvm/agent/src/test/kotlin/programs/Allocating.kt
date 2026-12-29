package programs

import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.kotlin.awaitAll
import io.github.gnp50.spanscope.kotlin.coroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext

/** Coroutines allocate known amounts, and move between threads in between. */
@Volatile
private var sink: Any? = null

@Trace(root = true)
suspend fun moving() = coroutineScope {
    val all = List(50) { async(Dispatchers.Default) { hop() } }
    awaitAll(*all.toTypedArray())
}

@Trace
suspend fun hop() {
    sink = ByteArray(100_000)
    delay(5)
    sink = ByteArray(200_000)
    withContext(Dispatchers.IO) {
        fill()
        delay(5)
        sink = ByteArray(300_000)
    }
    sink = ByteArray(400_000)
}

@Trace
fun fill() {
    sink = ByteArray(1 shl 20)
}

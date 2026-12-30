package threads

import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.kotlin.awaitAll
import io.github.gnp50.spanscope.kotlin.coroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async

@Trace(root = true)
suspend fun main() = coroutineScope {
    val pages = List(3) { async(Dispatchers.Default) { download(it) } }
    println(awaitAll(*pages.toTypedArray()))
}

@Trace
fun download(page: Int): Int {
    Thread.sleep(5)
    return page
}

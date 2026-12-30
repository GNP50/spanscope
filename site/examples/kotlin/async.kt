package async

import io.github.gnp50.spanscope.Trace
import io.github.gnp50.spanscope.kotlin.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

// This coroutineScope tells spanscope that the call waits for both.
@Trace(root = true)
suspend fun main() {
    coroutineScope {
        launch { download(1) }
        launch { download(2) }
    }
}

// Its active time leaves out the time it waits.
@Trace
suspend fun download(page: Int): Int {
    delay(10)
    return page
}

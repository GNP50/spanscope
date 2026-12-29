import Foundation
import Spanscope

@Traced
func download(_ page: Int) {
    Thread.sleep(forTimeInterval: 0.005)
}

@Traced(root: true)
func run() {
    let group = DispatchGroup()
    let handoffs = (0..<3).map { page in
        // Threads and queues do not know who asked for their work: a handoff does.
        let handoff = Spanscope.propagate()
        DispatchQueue.global().async(group: group) {
            handoff.run { download(page) }
        }
        return handoff
    }
    group.wait()
    handoffs.forEach { $0.join() }  // the caller has waited
}

run()

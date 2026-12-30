import Spanscope

@Tracked(id: "number")
final class Cart {
    let number = 7
    let prices = [10, 20]
    var total = 0
}

@Traced(track: ["cart"])
func addUp(_ cart: Cart) {
    cart.total = cart.prices.reduce(0, +)
}

@Traced(track: ["cart"])
func check(_ cart: Cart) {
    precondition(cart.total > 0, "an empty cart")
}

@Traced(root: true)
func run() {
    let cart = Cart()
    addUp(cart)
    addUp(cart)  // changes nothing
    check(cart)
}

run()

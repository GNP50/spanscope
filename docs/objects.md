# Track objects

With the `object-tracking` feature, a function can record what it does to specific instances:

```rust
use spanscope::{trace, InstanceId, Tracked};

#[derive(Tracked)]
struct Cart {
    #[tracked(id)] id: InstanceId, // or a domain key such as `u64` or `String`
    items: Vec<Item>,              // `Item` derives `Tracked` too
    total: u64,
    #[tracked(skip)] scratch: Vec<u8>,
}

impl Cart {
    #[trace(track(self))]
    fn reprice(&mut self, sku: u64, price: u64) { /* ... */ }
}
```

At compile time the macro adds a counter before every statement that reads, writes, borrows, or calls a method on a path of a tracked argument (`self.total`, `self.items[*].price`), with its source line. At run time it hashes each tracked argument as a tree, field by field, on entry and exit. The profile's `objects` section then reports, for each instance and function, how many calls it received, how many of them changed it, which paths changed, and its most recent versions; nested instances with their own `#[tracked(id)]` are attributed separately. `InstanceId` is ignored by equality and hashing, and a clone gets a new ID that records its origin. Without the feature, the derive generates nothing and `InstanceId` is zero-sized.

Limits: tracked arguments must be references, and the function must not return borrowed data. Counters only see accesses written in the tracked function itself; changes made through aliases, called functions, or interior mutability are still detected by the hash comparison but are not attributed to a line. Instances without an ID field are keyed by address and marked approximate. Collections longer than 1024 elements are compared as a whole. A value behind a shared `Rc` or `Arc` is hashed once per call and its fields are named below the first path that reaches it. Values nested more than 64 levels deep, or after the first 4,194,304 of one argument, are not compared. `SPANSCOPE_MAX_OBJECTS` (default 10,000) and `SPANSCOPE_OBJECT_HISTORY` (default 64) bound memory. Hashing costs time proportional to the argument's size on every call, and tracking does not follow span sampling. Run `cargo run -p spanscope --features object-tracking --example object_tracking` for a complete example.

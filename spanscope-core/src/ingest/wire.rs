//! Numbers of the event format. `scripts/generate_wire.py` copies them to every
//! language, so they are written nowhere else. The format is described in
//! `site/src/content/docs/project/events.md`.

/// Changes whenever an old package could misread the engine or the reverse.
pub const CONTRACT_VERSION: u32 = 1;

/// Bytes of one record. A payload is padded with zeros to a multiple of it.
pub const RECORD_SIZE: usize = 32;

/// What happened.
pub mod kind {
    /// A call starts. `site` is where, `value` the calling span.
    pub const START: u8 = 1;
    /// The call ends, returned or cancelled.
    pub const END: u8 = 2;
    /// An asynchronous call stops running.
    pub const SUSPEND: u8 = 3;
    /// An asynchronous call runs, again or for the first time.
    pub const RESUME: u8 = 4;
    /// `value` is the size of the input of the call.
    pub const SIZE: u8 = 5;
    /// `site` names a metric of the open runs, `value` holds the bits of an `f64`.
    pub const METRIC: u8 = 6;
    /// `site` names an attribute of the open runs, the payload is its text.
    pub const ATTRIBUTE: u8 = 7;
    /// The payload is the outcome of the open runs.
    pub const OUTCOME: u8 = 8;
    /// Work is about to be started elsewhere. `call` names it, `value` is the calling span.
    pub const SPAWN: u8 = 9;
    /// The work of spawn `value` runs here. `call` names this attachment.
    pub const ATTACH: u8 = 10;
    /// The attachment stops running; with `LAST` it ended.
    pub const DETACH: u8 = 11;
    /// Span `value` has waited for all work of spawn `call`.
    pub const JOIN: u8 = 12;
    /// No more work will be attached to spawn `call`.
    pub const RELEASE: u8 = 13;
    /// The payload holds the arguments of the call; without one they are unobservable.
    pub const PROBE_ARGUMENTS: u8 = 14;
    /// The payload holds the result of the call.
    pub const PROBE_RESULT: u8 = 15;
    /// The payload is the text of the arguments.
    pub const PROBE_TEXT: u8 = 16;
    /// The payload is one datum, `site` its name; with `EXIT` as the call left it.
    pub const FLOW: u8 = 17;
    /// The payload is one tracked argument; with `EXIT` as the call left it.
    pub const TRACK: u8 = 18;
    /// `site` names a cache, `call` what happened to it, `value` how often.
    pub const MEMO: u8 = 19;
    /// `value` is the processor time of the process at that moment.
    pub const PROCESSOR: u8 = 20;
    /// The profiler itself worked for `value` nanoseconds inside the span `call`.
    pub const OVERHEAD: u8 = 21;
    /// The records that follow belong to stream `call`; with `LAST` it ended.
    pub const STREAM: u8 = 22;
    /// The thread allocated `value` bytes of memory that belong to the innermost running call.
    /// With `DETACHED` the language cannot count the bytes of that call. `at` is not read.
    pub const ALLOCATED: u8 = 23;
    /// Single reads and writes of fields of a tracked argument. `site` names the path, `value`
    /// is how often, and `at` is not a time: see `access`.
    pub const ACCESS: u8 = 24;
}

/// Properties of a record, one bit each.
pub mod flag {
    /// The call is a run of its own.
    pub const ROOT: u8 = 1;
    /// The call never returned normally.
    pub const CANCELLED: u8 = 2;
    /// `value` bytes follow the record.
    pub const PAYLOAD: u8 = 4;
    /// The call can be suspended.
    pub const ASYNC: u8 = 8;
    /// The language does not show when the asynchronous call runs.
    pub const DETACHED: u8 = 16;
    /// Nothing follows for the attachment or stream.
    pub const LAST: u8 = 32;
    /// Recorded after the call, not before it.
    pub const EXIT: u8 = 64;
    /// More data of the same moment follows.
    pub const MORE: u8 = 128;
}

/// How a field was reached, in the bits 48 to 55 of `at` of an `ACCESS` record. The bits 0 to 31
/// hold the line, and 32 to 47 the position of the argument among the `TRACK` records of the call.
pub mod access {
    /// Read.
    pub const READ: u64 = 0;
    /// Assigned.
    pub const WRITE: u64 = 1;
    /// Receiver of a method call.
    pub const CALL: u64 = 2;
}

/// What a `MEMO` record counts.
pub mod memo {
    /// Answered from the cache.
    pub const HIT: u64 = 0;
    /// Not in the cache.
    pub const MISS: u64 = 1;
    /// Stored in the cache.
    pub const INSERT: u64 = 2;
    /// Dropped from a full cache.
    pub const EVICTION: u64 = 3;
    /// Called with the cache switched off.
    pub const BYPASS: u64 = 4;
    /// Computed again with another result.
    pub const VERIFY_FAILURE: u64 = 5;
    /// Entries held now.
    pub const ENTRIES: u64 = 6;
    /// Bytes held now.
    pub const BYTES: u64 = 7;
}

/// First byte of an encoded value.
pub mod tag {
    /// No value.
    pub const NULL: u8 = 0;
    /// False.
    pub const FALSE: u8 = 1;
    /// True.
    pub const TRUE: u8 = 2;
    /// Length, then two's complement, least significant byte first.
    pub const INTEGER: u8 = 3;
    /// Bits of an `f64`.
    pub const FLOAT: u8 = 4;
    /// Length, then UTF-8.
    pub const TEXT: u8 = 5;
    /// Length, then bytes.
    pub const BYTES: u8 = 6;
    /// Count, then values, in order.
    pub const LIST: u8 = 7;
    /// Like a list, for a fixed number of values.
    pub const TUPLE: u8 = 8;
    /// Count, then values ordered by their encoding.
    pub const SET: u8 = 9;
    /// Count, then keys and values, ordered by the encoding of the key.
    pub const MAP: u8 = 10;
    /// Type name, identity, count, then names and values of the fields.
    pub const OBJECT: u8 = 11;
    /// Name of the element type, then length and bytes of the elements.
    pub const BUFFER: u8 = 12;
    /// Eight bytes: where something is in memory.
    pub const ADDRESS: u8 = 13;
    /// Something that cannot be read without changing it.
    pub const UNOBSERVABLE: u8 = 14;
}

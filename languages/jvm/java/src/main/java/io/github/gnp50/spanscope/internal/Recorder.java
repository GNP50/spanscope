package io.github.gnp50.spanscope.internal;

import static io.github.gnp50.spanscope.internal.Wire.*;

import java.nio.ByteBuffer;
import java.nio.ByteOrder;
import java.util.ArrayDeque;

/**
 * A block of events and the track that they go to. The methods need its lock.
 *
 * <p>A platform thread has one of its own. Virtual threads can be millions, so they share a few:
 * the events of one go through the same recorder while it has open calls, and each group of
 * events says which sequence it belongs to.
 */
final class Recorder {
    static final int BLOCK_SIZE = 64 << 10;
    /** Of the number of a call, the upper bits name the recorder. */
    private static final int ID_SHIFT = 40;

    private static final ArrayDeque<ByteBuffer> SPARE = new ArrayDeque<>();
    private static long recorders;

    private final String name;
    private ByteBuffer block;
    private int at;
    /** The sequence that the last event belongs to, 0 at the start of a block. */
    private long current;
    private long lastId;
    private int track = -1;
    /** How many blocks were handed over. */
    long generation;
    /** Keeps the block instead of handing it over, to measure what tracing costs. */
    final boolean isApart;

    Recorder(String name, boolean isApart) {
        this.name = name;
        this.isApart = isApart;
        synchronized (SPARE) {
            lastId = ++recorders << ID_SHIFT;
            block = SPARE.poll();
        }
        if (block == null) {
            block = allocate(BLOCK_SIZE);
        }
    }

    private static ByteBuffer allocate(int size) {
        return ByteBuffer.allocateDirect(size).order(ByteOrder.LITTLE_ENDIAN);
    }

    long newId() {
        return ++lastId;
    }

    int track() {
        return track;
    }

    void submit() {
        int length = at;
        at = 0;
        current = 0;
        generation++;
        if (isApart || length == 0) {
            return;
        }
        try {
            if (track < 0) {
                track = Engine.openTrack(name);
            }
            Engine.submit(track, Engine.address(block), length);
        } catch (Exception error) {
            Engine.lose(length / RECORD_SIZE);
        }
    }

    /** Makes sure that everything up to `generation` is known to the engine. */
    void deliver(long generation) {
        synchronized (this) {
            if (this.generation == generation) {
                submit();
            }
        }
    }

    void close() {
        submit();
        if (track >= 0) {
            try {
                Engine.closeTrack(track);
            } catch (Exception error) {
                // It is closed.
            }
        }
        synchronized (SPARE) {
            if (block != null && SPARE.size() < 64) {
                SPARE.add(block);
            }
        }
        block = null;
    }

    void put(long stream, int head, int site, long call, long value, long time) {
        // Room for the record that names the sequence as well.
        if (at + 2 * RECORD_SIZE > block.capacity()) {
            makeRoom(stream);
        }
        if (current != stream) {
            write(KIND_STREAM, 0, stream, 0, time);
            current = stream;
        }
        write(head, site, call, value, time);
    }

    private void write(int head, int site, long call, long value, long time) {
        ByteBuffer to = block;
        int at = this.at;
        to.putLong(at, head | (long) site << 32);
        to.putLong(at + 8, call);
        to.putLong(at + 16, value);
        to.putLong(at + 24, time);
        this.at = at + RECORD_SIZE;
    }

    private void makeRoom(long stream) {
        long start = Clock.now();
        submit();
        long end = Clock.now();
        Local local = Local.existing();
        // Handing over is no work of the function that filled the block.
        if (end > start && local != null && local.top != null && local.recorder == this) {
            put(stream, KIND_OVERHEAD, 0, local.top.id, end - start, end);
        }
    }

    void putPayload(long stream, int head, int site, long call, byte[] content, int length) {
        int size = 2 * RECORD_SIZE + (length + RECORD_SIZE - 1) / RECORD_SIZE * RECORD_SIZE;
        if (at + size > block.capacity()) {
            makeRoom(stream);
        }
        ByteBuffer usual = block;
        if (at + size > usual.capacity()) {
            submit();
            block = allocate(size);
        }
        put(stream, head | FLAG_PAYLOAD << 8, site, call, length, Clock.now());
        block.put(at, content, 0, length);
        at += length;
        while (at % RECORD_SIZE != 0) {
            block.put(at++, (byte) 0);
        }
        if (block != usual) {
            submit();
            block = usual;
        }
    }

    /** Time that calls take in the kept block, from start to end. */
    long inside() {
        long sum = 0;
        long started = 0;
        for (int record = 0; record < at; record += RECORD_SIZE) {
            long time = block.getLong(record + 24);
            switch (block.get(record)) {
                case KIND_START -> started = time;
                case KIND_END -> sum += time - started;
                default -> { }
            }
        }
        return sum;
    }

    void forget() {
        at = 0;
        current = 0;
    }
}

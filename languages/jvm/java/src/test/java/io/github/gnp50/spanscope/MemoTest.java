package io.github.gnp50.spanscope;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertSame;
import static org.junit.jupiter.api.Assertions.assertThrows;

import java.io.IOException;
import java.util.List;
import java.util.concurrent.Executors;
import java.util.stream.IntStream;
import org.junit.jupiter.api.Test;

/** Runs with SPANSCOPE_ENABLED=0: a cache works without a profile. */
class MemoTest {
    private int calls;

    private int next() {
        return ++calls;
    }

    @Test
    void comparesTheKeyByItsContent() {
        Memo<Integer> memo = Memo.named("numbers").maxEntries(2).build();
        assertEquals(1, memo.get(this::next, List.of("a"), 0.0));
        assertEquals(1, memo.get(this::next, List.of("a"), 0.0));
        assertEquals(2, memo.get(this::next, List.of("a"), -0.0));
        // It is full, and stores no more.
        assertEquals(3, memo.get(this::next, "b"));
        assertEquals(4, memo.get(this::next, "b"));
        assertEquals(new Memo.Stats(1, 4, 2, 0, 0, 0, 2, 0), memo.stats());
        assertEquals(2, memo.clear());
        assertEquals(0, memo.stats().entries());
    }

    @Test
    void startsAgainWhenItIsFull() {
        Memo<String> memo = Memo.named("texts").maxBytes(200).clearWhenFull().build();
        for (int number = 0; number < 10; number++) {
            memo.get(() -> "x".repeat(50), number);
        }
        Memo.Stats stats = memo.stats();
        assertEquals(10, stats.inserts());
        assertEquals(true, stats.evictions() > 0 && stats.bytes() <= 200);
    }

    @Test
    void storesNoExceptionAndNoNull() {
        Memo<String> memo = Memo.named("nothing").build();
        assertThrows(IOException.class, () -> memo.get(() -> {
            throw new IOException("broken");
        }, 1));
        assertNull(memo.get(() -> null, 1));
        assertEquals("found", memo.get(() -> "found", 1));
        Memo<String> keeping = Memo.named("null").keepNull().build();
        assertNull(keeping.get(() -> null, 1));
        assertNull(keeping.get(() -> "found", 1));
    }

    @Test
    void refusesWhatItCannotCompare() {
        Memo<Integer> memo = Memo.named("refusing").build();
        var error = assertThrows(IllegalArgumentException.class, () -> memo.get(this::next, new Thread()));
        assertEquals(true, error.getMessage().startsWith("refusing: a part of the key"), error.getMessage());
    }

    @Test
    void noticesAnotherResult() {
        Memo<Integer> memo = Memo.named("verified").verify().build();
        memo.get(this::next, 1);
        assertThrows(Memo.VerifyError.class, () -> memo.get(this::next, 1));
        assertEquals(1, memo.stats().verifyFailures());
    }

    @Test
    void givesEverybodyTheSameObject() throws Exception {
        Memo<Object> memo = Memo.named("shared").build();
        var pool = Executors.newFixedThreadPool(8);
        var all = pool.invokeAll(IntStream.range(0, 200)
                .mapToObj(at -> (java.util.concurrent.Callable<Object>) () -> memo.get(Object::new, 1)).toList());
        for (var one : all) {
            assertSame(all.get(0).get(), one.get());
        }
        pool.shutdown();
    }

    @Test
    void doesNothingWhenSwitchedOff() throws Exception {
        assertSame(Span.NONE, Spanscope.root("run"));
        try (Span span = Spanscope.span("block").size(1).arguments(1).flow(Access.reads("a", 1)).track(this)) {
            assertEquals(3, span.result(3));
        }
        assertEquals(4, Spanscope.<Integer>trace("work", () -> 4));
        assertNull(Spanscope.flush());
        Spanscope.metric("a", 1);
        Spanscope.settings().output("nowhere").start();
        Spanscope.propagate().join();
    }
}

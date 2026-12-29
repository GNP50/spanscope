package io.github.gnp50.spanscope.agent;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import com.google.gson.JsonElement;
import com.google.gson.JsonObject;
import com.google.gson.JsonParser;
import java.io.File;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Map;
import java.util.TreeMap;
import java.util.concurrent.TimeUnit;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.condition.EnabledForJreRange;
import org.junit.jupiter.api.condition.JRE;
import org.junit.jupiter.api.io.TempDir;

class AgentTest {
    private static final String AGENT = System.getProperty("spanscope.agent");
    private static final String JAVA = System.getProperty("java.home") + File.separator + "bin" + File.separator + "java";

    @TempDir Path folder;

    private record Outcome(int code, String output, JsonObject profile) {
        /** Calls by chain, as in "run > load". */
        Map<String, Integer> counts() {
            Map<String, Integer> counts = new TreeMap<>();
            for (JsonElement chain : profile.getAsJsonArray("chains")) {
                List<String> names = new ArrayList<>();
                for (JsonElement span : chain.getAsJsonObject().getAsJsonArray("path")) {
                    names.add(profile.getAsJsonArray("spans").get(span.getAsInt()).getAsJsonObject()
                            .get("name").getAsString());
                }
                counts.put(String.join(" > ", names), chain.getAsJsonObject().get("count").getAsInt());
            }
            return counts;
        }

        JsonObject chain(String name) {
            int at = 0;
            for (JsonElement chain : profile.getAsJsonArray("chains")) {
                int last = chain.getAsJsonObject().getAsJsonArray("path").asList().stream()
                        .reduce((one, other) -> other).orElseThrow().getAsInt();
                if (profile.getAsJsonArray("spans").get(last).getAsJsonObject().get("name").getAsString().equals(name)) {
                    return chain.getAsJsonObject();
                }
                at++;
            }
            throw new AssertionError("no " + name + " in " + at + " chains");
        }

        JsonObject root() {
            return profile.getAsJsonArray("roots").get(0).getAsJsonObject();
        }

        String evidence() {
            return root().getAsJsonObject("execution").get("status").getAsString();
        }
    }

    private Outcome start(Map<String, String> environment, String... command) throws Exception {
        Path file = folder.resolve("profile.json");
        ProcessBuilder builder = new ProcessBuilder(command).redirectErrorStream(true).directory(folder.toFile());
        builder.environment().keySet().removeIf(name -> name.startsWith("SPANSCOPE_") || name.contains("JAVA_"));
        builder.environment().put("SPANSCOPE_OUTPUT", file.toString());
        builder.environment().putAll(environment);
        Process process = builder.start();
        String output = new String(process.getInputStream().readAllBytes());
        assertTrue(process.waitFor(60, TimeUnit.SECONDS));
        JsonObject profile = Files.exists(file) ? JsonParser.parseString(Files.readString(file)).getAsJsonObject() : null;
        if (profile != null) {
            assertEquals(0, profile.getAsJsonObject("meta").getAsJsonObject("capture").get("dropped_records").getAsInt());
        }
        return new Outcome(process.exitValue(), output, profile);
    }

    private Outcome play(String type, String program, String options, String... environment) throws Exception {
        String path = System.getProperty("java.class.path");
        Map<String, String> variables = new TreeMap<>();
        for (int at = 0; at < environment.length; at += 2) {
            variables.put(environment[at], environment[at + 1]);
        }
        // Otherwise Java 24 and later warn about the library.
        List<String> command = new ArrayList<>(List.of(JAVA, "-javaagent:" + AGENT + options));
        if (Runtime.version().feature() >= 22) {
            command.add("--enable-native-access=ALL-UNNAMED");
        }
        command.addAll(List.of("-cp", path, "programs." + type, program));
        return start(variables, command.toArray(String[]::new));
    }

    @Test
    void connectsPoolsAndFutures() throws Exception {
        Outcome outcome = play("Programs", "pool", "");
        assertEquals(Map.of("Programs.pool", 1, "Programs.pool > Programs.work", 22), outcome.counts(), outcome.output);
        assertEquals("complete", outcome.evidence());
    }

    @Test
    @EnabledForJreRange(min = JRE.JAVA_21)
    void connectsManyVirtualThreads() throws Exception {
        Outcome outcome = play("Programs", "virtual", "");
        assertEquals(20_000, outcome.counts().get("Programs.virtual > Programs.work"), outcome.output);
    }

    @Test
    void readsWhatTheMarkNames() throws Exception {
        Outcome outcome = play("Programs", "options", "", "SPANSCOPE_FAKE_CLOCK", "1");
        assertEquals("", outcome.output);
        assertEquals(1, outcome.counts().get("Programs.Shop.new"));
        assertEquals(1, outcome.counts().get("block > Programs.Shop.load"));
        assertEquals("done", outcome.root().get("outcome").getAsString());
        assertEquals("test", outcome.root().getAsJsonObject("attributes").get("kind").getAsString());
        String text = outcome.profile.toString();
        assertTrue(text.contains("this.rows"), text);
    }

    @Test
    void saysWhichNameIsWrong() throws Exception {
        assertEquals("@Trace on Programs.wrong: no parameter \"rowz\", there are only [rows]\n",
                play("Programs", "mistake", "").output.replace("\r", ""));
    }

    @Test
    void writesTheProfileWhenTheProgramExits() throws Exception {
        Outcome outcome = play("Programs", "exits", "");
        assertEquals(3, outcome.code);
        assertEquals(1, outcome.counts().get("Programs.exits > Programs.work"));
    }

    @Test
    void doesNothingWhenSwitchedOff() throws Exception {
        Outcome outcome = play("Programs", "exits", "", "SPANSCOPE_ENABLED", "0");
        assertEquals("", outcome.output);
        assertEquals(null, outcome.profile);
    }

    @Test
    void measuresAProgramWithoutMarks() throws Exception {
        List<String> command = new ArrayList<>(List.of(JAVA, "-jar", AGENT, "run", "-o", "profile.json",
                "-include", "programs.Programs*", "-Xmx200m", "-cp",
                System.getProperty("java.class.path"), "programs.Programs", "automatic"));
        Outcome outcome = start(Map.of(), command.toArray(String[]::new));
        assertEquals("", outcome.output);
        Map<String, Integer> counts = outcome.counts();
        String above = "Programs.main > Programs.automatic";
        assertEquals(1, counts.get("Programs.main"), counts.toString());
        assertEquals(1, counts.get(above + " > Programs.plain"), counts.toString());
        long inside = counts.keySet().stream()
                .filter(chain -> chain.startsWith(above + " > Programs.lambda$") && chain.endsWith("Programs.plain")).count();
        assertEquals(2, inside, counts.toString());
        assertFalse(counts.toString().contains("constant"), counts.toString());

        Outcome report = start(Map.of(), JAVA, "-jar", AGENT, "report", "profile.json", "--output", "report", "--no-open");
        assertEquals(0, report.code, report.output);
        assertTrue(Files.exists(folder.resolve("report/index.html")));
        assertEquals(1, start(Map.of(), JAVA, "-jar", AGENT, "report", "missing.json").code);
        assertEquals(2, start(Map.of(), JAVA, "-jar", AGENT, "nothing").code);
        assertTrue(Arrays.asList(folder.toFile().list()).contains("profile.json"));
    }

    /** Starts a program as "run" does, and checks that its main, and nothing else, is a run. */
    private void isOneRun(String type, String chain, String... options) throws Exception {
        List<String> command = new ArrayList<>(List.of(JAVA, "-jar", AGENT, "run", "-o", "profile.json",
                "-include", "programs.*"));
        command.addAll(List.of(options));
        command.addAll(List.of("-cp", System.getProperty("java.class.path"), "programs." + type));
        Outcome outcome = start(Map.of(), command.toArray(String[]::new));
        assertEquals("", outcome.output);
        assertEquals(1, outcome.counts().get(chain), outcome.counts().toString());
        assertEquals(1, outcome.profile.getAsJsonArray("roots").size(), outcome.profile.toString());
    }

    @Test
    void makesAKotlinMainARun() throws Exception {
        isOneRun("PlainMainKt", "main > Programs.plain");
        isOneRun("ArgumentsMainKt", "main > Programs.plain");
        isOneRun("SuspendMainKt", "main > Programs.plain");
    }

    @Test
    @EnabledForJreRange(min = JRE.JAVA_21)
    void makesAMainWithoutArgumentsARun() throws Exception {
        isOneRun("StaticMain", "StaticMain.main > StaticMain.Other.main > Programs.plain", "--enable-preview");
        isOneRun("InstanceMain", "InstanceBase.main > InstanceMain.Other.main > Programs.plain",
                "--enable-preview");
    }

    @Test
    void followsCoroutines() throws Exception {
        Outcome outcome = play("CoroutinesKt", "dispatchers", "");
        assertEquals("", outcome.output);
        Map<String, Integer> counts = outcome.counts();
        assertEquals(1, counts.get("dispatchers"), counts.toString());
        assertEquals(100, counts.get("dispatchers > load"), counts.toString());
        assertEquals(100, counts.get("dispatchers > load > parse"), counts.toString());
        assertEquals("complete", outcome.evidence());
        JsonObject load = outcome.chain("load");
        // It waits 20 ms each time.
        assertTrue(load.get("total_ns").getAsLong() > 2_000_000_000L, load.toString());
        assertTrue(load.get("active_ns").getAsLong() < 1_000_000_000L, load.toString());
    }

    @Test
    void keepsTheBehaviorOfSuspendFunctions() throws Exception {
        Outcome outcome = play("CoroutinesKt", "kinds", "");
        assertEquals("tail 5, recursion 10, caught broken, long 9000000000 2.5, member 7, null\n@Trace on sized: "
                + "size, memoProbe, and track need a function that returns without stopping; "
                + "use them on the normal functions it calls\n",
                outcome.output.replace("\r", ""));
        Map<String, Integer> counts = outcome.counts();
        assertEquals(1, counts.get("kinds > tail"), counts.toString());
        assertEquals(1, counts.get("kinds > recursion > recursion > recursion"), counts.toString());
        assertEquals(1, outcome.chain("fails").get("cancelled").getAsInt());
        assertEquals("complete", outcome.evidence());
    }

    @Test
    void measuresFlowsAndBlocks() throws Exception {
        Outcome outcome = play("CoroutinesKt", "flows", "", "SPANSCOPE_FAKE_CLOCK", "1");
        assertEquals("", outcome.output);
        assertEquals(300, outcome.chain("numbers").get("self_ns").getAsInt());
        assertEquals(3_005, outcome.chain("flows").get("self_ns").getAsInt());
        assertEquals(3, outcome.counts().get("flows > use"), outcome.counts().toString());
    }

    @Test
    void measuresCoroutinesWithoutMarks() throws Exception {
        Outcome outcome = play("CoroutinesKt", "unmarked", "=include=programs.CoroutinesKt*");
        assertEquals("", outcome.output);
        assertTrue(outcome.counts().containsKey("main > unmarked > waits"), outcome.counts().toString());
    }

    private static long bytesPerCall(Outcome outcome, String name) {
        JsonObject chain = outcome.chain(name);
        assertFalse(chain.has("alloc_unknown"), chain.toString());
        return chain.get("alloc_bytes").getAsLong() / chain.get("count").getAsLong();
    }

    @Test
    void countsWhatCallsAllocateWithoutItsOwn() throws Exception {
        Outcome outcome = play("Allocating", "platform", "");
        assertEquals("", outcome.output);
        JsonObject capture = outcome.profile.getAsJsonObject("meta").getAsJsonObject("capture");
        assertTrue(capture.get("alloc_bytes_tracked").getAsBoolean());
        // Only bytes are counted: nothing may look like a measure of frees or peaks.
        assertFalse(capture.has("heap_tracked"), capture.toString());
        assertFalse(outcome.chain("Allocating.large").has("memory"));
        // An array takes 16 bytes more than its length.
        assertEquals((1 << 20) + 16, bytesPerCall(outcome, "Allocating.large"));
        assertEquals(2 * 1016, bytesPerCall(outcome, "Allocating.parent"));
        assertEquals(5016, bytesPerCall(outcome, "Allocating.child"));
        assertEquals(0, bytesPerCall(outcome, "Allocating.nothing"));
        // The arguments are read, compared and written by spanscope.
        assertEquals(0, bytesPerCall(outcome, "Allocating.probed"));
        assertEquals(0, bytesPerCall(outcome, "Allocating.tracked"));
        // The array, and the one that Java makes to hand over the argument.
        long block = bytesPerCall(outcome, "block");
        assertTrue(block >= 10_016 && block < 10_100, "block " + block);
    }

    @Test
    @EnabledForJreRange(min = JRE.JAVA_21)
    void leavesOutWhatVirtualThreadsAllocate() throws Exception {
        Outcome outcome = play("Allocating", "virtual", "");
        assertEquals("", outcome.output);
        JsonObject large = outcome.chain("Allocating.large");
        assertTrue(large.get("alloc_unknown").getAsBoolean(), large.toString());
        assertEquals(0, large.get("alloc_bytes").getAsLong());
        // What runs on a platform thread is counted as ever.
        assertEquals(2 * 1016, bytesPerCall(outcome, "Allocating.parent"));
    }

    @Test
    void countsWhatCoroutinesAllocateOnEveryThread() throws Exception {
        Outcome outcome = play("CoroutinesKt", "moving", "");
        assertEquals("", outcome.output);
        assertEquals((1 << 20) + 16, bytesPerCall(outcome, "fill"));
        // Four arrays of 1 MB together, and what the coroutine itself needs. A pause of the
        // machine can lose one of them, when a block ends before its caller has waited for it.
        long hop = bytesPerCall(outcome, "hop");
        assertTrue(hop > 980_000 && hop < 1_100_000, "hop " + hop);
    }
}

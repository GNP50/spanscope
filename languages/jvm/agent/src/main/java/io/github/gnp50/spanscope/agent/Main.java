package io.github.gnp50.spanscope.agent;

import io.github.gnp50.spanscope.Spanscope;
import io.github.gnp50.spanscope.internal.Engine;
import java.io.File;
import java.io.IOException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;

/** The command {@code java -jar spanscope-agent.jar}. */
public final class Main {
    private Main() {}

    private static final String USAGE = """
            usage: java -jar spanscope-agent.jar run [options] [options of java] CLASS|-jar FILE [arguments]
                   java -jar spanscope-agent.jar report PROFILE [options]

            run     Measures the methods of a program without a change to it.
            report  Makes a report from a profile. See "report --help".

            Options of run, before those of java:
              -o FILE           the profile, spanscope.json if left out
              -include PATTERN  measure these classes instead of those of the program: com.example.*
              -exclude PATTERN  leave out these classes; both can be repeated
            """;

    /** Runs the command. */
    public static void main(String[] arguments) throws Exception {
        String command = arguments.length == 0 ? "help" : arguments[0].replaceFirst("^-+", "");
        List<String> rest = arguments.length == 0 ? List.of() : List.of(arguments).subList(1, arguments.length);
        switch (command) {
            case "run" -> System.exit(run(rest));
            case "report" -> System.exit(report(rest));
            case "version", "V" -> System.out.println("spanscope " + Spanscope.VERSION);
            case "help", "h" -> System.out.print(USAGE);
            default -> {
                System.err.print(USAGE);
                System.exit(2);
            }
        }
    }

    private static int report(List<String> arguments) {
        Engine.load();
        Object[] outcome = Engine.report(arguments);
        System.out.print(outcome[1]);
        System.err.print(outcome[2]);
        return (int) outcome[0];
    }

    private static int run(List<String> arguments) throws IOException, InterruptedException {
        StringBuilder options = new StringBuilder("auto");
        String output = null;
        int at = 0;
        for (; at + 1 < arguments.size(); at += 2) {
            String value = arguments.get(at + 1);
            switch (arguments.get(at)) {
                case "-o" -> output = value;
                case "-include" -> options.append(";include=").append(value);
                case "-exclude" -> options.append(";exclude=").append(value);
                default -> {
                    return start(options.toString(), output, arguments.subList(at, arguments.size()));
                }
            }
        }
        if (at == arguments.size()) {
            System.err.print(USAGE);
            return 2;
        }
        return start(options.toString(), output, arguments.subList(at, arguments.size()));
    }

    private static int start(String options, String output, List<String> program)
            throws IOException, InterruptedException {
        String agent;
        try {
            agent = Path.of(Main.class.getProtectionDomain().getCodeSource().getLocation().toURI()).toString();
        } catch (java.net.URISyntaxException error) {
            throw new IOException(error);
        }
        List<String> command = new ArrayList<>();
        command.add(System.getProperty("java.home") + File.separator + "bin" + File.separator + "java");
        command.add("-javaagent:" + agent + "=" + options);
        if (Runtime.version().feature() >= 22) {
            command.add("--enable-native-access=ALL-UNNAMED");
        }
        command.addAll(program);
        ProcessBuilder builder = new ProcessBuilder(command).inheritIO();
        if (output != null) {
            builder.environment().put("SPANSCOPE_OUTPUT", output);
        }
        Process process = builder.start();
        // An interrupt reaches the program as well, which then writes its profile.
        Runtime.getRuntime().addShutdownHook(new Thread(() -> {
            process.destroy();
            try {
                process.waitFor();
            } catch (InterruptedException error) {
                Thread.currentThread().interrupt();
            }
        }));
        return process.waitFor();
    }
}

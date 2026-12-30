package io.github.gnp50.spanscope.servlet;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertTrue;

import io.github.gnp50.spanscope.Span;
import io.github.gnp50.spanscope.Spanscope;
import jakarta.servlet.DispatcherType;
import jakarta.servlet.http.HttpServlet;
import jakarta.servlet.http.HttpServletRequest;
import jakarta.servlet.http.HttpServletResponse;
import java.io.IOException;
import java.net.URI;
import java.net.http.HttpClient;
import java.net.http.HttpRequest;
import java.net.http.HttpResponse.BodyHandlers;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.EnumSet;
import org.eclipse.jetty.ee10.servlet.ServletContextHandler;
import org.eclipse.jetty.ee10.servlet.ServletHolder;
import org.eclipse.jetty.server.Server;
import org.eclipse.jetty.server.ServerConnector;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

class SpanscopeFilterTest {
    @SuppressWarnings("serial")
    static final class Orders extends HttpServlet {
        @Override
        protected void doGet(HttpServletRequest request, HttpServletResponse response) throws IOException {
            try (Span span = Spanscope.span("load")) {
                if (request.getRequestURI().endsWith("broken")) {
                    throw new IllegalStateException("expected");
                }
                response.setStatus(request.getRequestURI().endsWith("8") ? 404 : 200);
                response.getWriter().print("fine");
            }
        }
    }

    @Test
    void eachRequestIsARun(@TempDir Path folder) throws Exception {
        Path file = folder.resolve("profile.json");
        Spanscope.settings().output(file.toString()).autoFlush(false).start();
        Server server = new Server(0);
        ServletContextHandler context = new ServletContextHandler();
        context.addFilter(new SpanscopeFilter(request -> request.getRequestURI().replaceAll("\\d+", "{id}")),
                "/*", EnumSet.of(DispatcherType.REQUEST, DispatcherType.ERROR));
        context.addServlet(new ServletHolder(new Orders()), "/*");
        server.setHandler(context);
        server.start();
        int port = ((ServerConnector) server.getConnectors()[0]).getLocalPort();
        HttpClient client = HttpClient.newHttpClient();
        for (String path : new String[] {"/orders/7", "/orders/8", "/broken"}) {
            client.send(HttpRequest.newBuilder(URI.create("http://127.0.0.1:" + port + path)).build(),
                    BodyHandlers.ofString());
        }
        server.stop();
        Spanscope.flush();
        String profile = Files.readString(file).replaceAll("\\s", "");
        assertEquals(3, profile.split("\"completion\"", -1).length - 1);
        assertEquals(2, profile.split("\"path\":\"/orders/\\{id}\"", -1).length - 1, profile);
        for (String outcome : new String[] {"200", "404", "500"}) {
            assertTrue(profile.contains("\"outcome\":\"" + outcome + "\""), outcome);
        }
    }
}

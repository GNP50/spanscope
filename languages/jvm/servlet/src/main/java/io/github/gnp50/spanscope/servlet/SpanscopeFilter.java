package io.github.gnp50.spanscope.servlet;

import io.github.gnp50.spanscope.Span;
import io.github.gnp50.spanscope.Spanscope;
import jakarta.servlet.Filter;
import jakarta.servlet.FilterChain;
import jakarta.servlet.ServletException;
import jakarta.servlet.ServletRequest;
import jakarta.servlet.ServletResponse;
import jakarta.servlet.http.HttpServletRequest;
import jakarta.servlet.http.HttpServletResponse;
import java.io.IOException;
import java.util.function.Function;

/**
 * Makes each request a run, with method and path as attributes and the status as outcome. In
 * Spring Boot, declare it as a bean:
 *
 * <pre>{@code
 * @Bean SpanscopeFilter spanscopeFilter() { return new SpanscopeFilter(); }
 * }</pre>
 *
 * The path is the pattern that matched, such as {@code /orders/{id}}, where Spring knows it.
 * A request that is answered later, by another thread, ends for spanscope when its first
 * thread is done with it.
 */
public final class SpanscopeFilter implements Filter {
    private static final String PATTERN = "org.springframework.web.servlet.HandlerMapping.bestMatchingPattern";

    private final Function<HttpServletRequest, String> path;

    /** Uses the pattern of Spring, or else the path of the address. */
    public SpanscopeFilter() {
        this(SpanscopeFilter::pathOf);
    }

    /** Uses what `path` returns after the request was answered, so that similar ones are compared. */
    public SpanscopeFilter(Function<HttpServletRequest, String> path) {
        this.path = path;
    }

    private static String pathOf(HttpServletRequest request) {
        Object pattern = request.getAttribute(PATTERN);
        return pattern != null ? pattern.toString() : request.getRequestURI();
    }

    @Override
    public void doFilter(ServletRequest request, ServletResponse response, FilterChain chain)
            throws IOException, ServletException {
        if (!(request instanceof HttpServletRequest http) || !(response instanceof HttpServletResponse answer)
                || request.getAttribute(SpanscopeFilter.class.getName()) != null) {
            chain.doFilter(request, response);
            return;
        }
        request.setAttribute(SpanscopeFilter.class.getName(), true);
        Span span = Spanscope.root("request");
        boolean hasFailed = true;
        try {
            chain.doFilter(request, response);
            hasFailed = false;
        } catch (Throwable error) {
            span.fail(error);
            throw error;
        } finally {
            span.attribute("method", http.getMethod());
            span.attribute("path", path.apply(http));
            span.outcome(hasFailed ? "500" : String.valueOf(answer.getStatus()));
            span.close();
        }
    }
}

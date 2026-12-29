using System.Globalization;
using System.Threading.Tasks;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Http;
using Microsoft.AspNetCore.Routing;

namespace GNP50.Spanscope;

/// <summary>Makes each request a run.</summary>
public static class SpanscopeMiddleware
{
    /// <summary>
    /// Measures the requests that the rest of the pipeline answers: <c>app.UseSpanscope()</c>.
    /// A run is called "request". It has the attributes "method" and "path" and the status as
    /// outcome. The path is the route pattern that matched, so that similar requests are
    /// compared, or else the path of the address.
    /// </summary>
    public static IApplicationBuilder UseSpanscope(this IApplicationBuilder app) =>
        app.Use(static next => context => Measure(next, context));

    private static async Task Measure(RequestDelegate next, HttpContext context)
    {
        using AsyncBlock run = Spanscope.AsyncSpan("request", root: true);
        bool isFailed = true;
        try
        {
            await next(context);
            isFailed = false;
        }
        finally
        {
            Spanscope.Attribute("method", context.Request.Method);
            Spanscope.Attribute("path", (context.GetEndpoint() as RouteEndpoint)?.RoutePattern.RawText
                ?? context.Request.Path.Value ?? "");
            Spanscope.Outcome(isFailed ? "500" : context.Response.StatusCode.ToString(CultureInfo.InvariantCulture));
            if (isFailed)
            {
                run.Fail();
            }
        }
    }
}

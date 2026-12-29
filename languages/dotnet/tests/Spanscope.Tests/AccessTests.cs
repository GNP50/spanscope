using System;
using System.Collections.Generic;
using System.Linq;
using GNP50.Spanscope;
using Xunit;

namespace Tests;

public class AccessTests
{
    public AccessTests() => Profile.Start();

    private sealed class Item
    {
        [Identity] public int id = 1;
        public int price = 3;
    }

    private struct Position
    {
        public int X;
    }

    private sealed class Order
    {
        [Identity] public int id = 7;
        public int total;
        public long big;
        public string? name;
        public Order? next;
        public Item item = new();
        public Position position;
        public int[] counts = [1, 2];
        public int[,] grid = new int[2, 2];
        public List<Item> items = [new()];
        public int Amount { get; set; }
        public int Doubled => total * 2;
        public void Touch() { }
    }

    private static int _sink;

    private static void Keep(ref int value) => value++;

    [Trace(Name = "compound", Track = ["order"])]
    private static void Compound(Order order)
    {
        order.total += 2;
        order.total++;
        order.big += 1;
        order.counts[0] += 4;
        order.grid[1, 0]++;
        order.item.price += order.total;
        order.Amount += 1;
        order.position.X = 2;
        order.items[0] = new Item();
        Keep(ref order.total);
    }

    [Trace(Name = "paths", Track = ["order"])]
    private static void Paths(Order order)
    {
        _sink = order.item.price;
        _sink = order.counts.Length + order.counts[1];
        order.items[0].price = 5;
        _sink = order.position.X + order.Amount;
        for (int at = 0; at < 3; at++)
        {
            _sink += order.total;
        }
        foreach (int one in order.counts)
        {
            _sink += one;
        }
    }

    [Trace(Name = "branches", Track = ["order"])]
    private static void Branches(Order order, bool first)
    {
        _sink = first ? order.total : 0;
        _sink = order.next?.total ?? 0;
        _sink = (order.name ?? "none").Length;
    }

    [Trace(Name = "calls", Track = ["order"])]
    private static void Calls(Order order)
    {
        order.Touch();
        _sink = order.Doubled;
        _sink = order.items.Count;
        _sink = order.items.Count(one => one.price > order.total);
        _sink = string.Concat(order).Length;
    }

    [Trace(Name = "nested", Track = ["order.item"])]
    private static void Nested(Order order) => order.item.price = order.total;

    [Trace(Name = "reassigned", Track = ["order"])]
    private static void Reassigned(Order order)
    {
        order = new Order();
        order.total = 1;
    }

    [Fact]
    public void CountsSingleAccessesToFields()
    {
        var order = new Order { next = new Order() };
        Compound(order);
        Paths(order);
        Branches(order, true);
        Calls(order);
        Nested(order);
        Reassigned(order);
        var profile = Profile.Read();
        var names = profile.GetProperty("spans").EnumerateArray()
            .ToDictionary(span => span.GetProperty("id").GetInt32(), span => span.GetProperty("name").GetString()!);
        string[] mine = ["compound", "paths", "branches", "calls", "nested", "reassigned"];
        var found = profile.GetProperty("objects").GetProperty("sites").EnumerateArray()
            .Select(site => (Function: names[site.GetProperty("span").GetInt32()], Site: site))
            .Where(one => mine.Contains(one.Function))
            .Select(one => $"{one.Function} {one.Site.GetProperty("path")} {one.Site.GetProperty("access")} "
                + $"x{one.Site.GetProperty("count")}")
            .Order(StringComparer.Ordinal);
        Assert.Equal(
            [
                "branches name read x1", "branches next.total read x1", "branches total read x1",
                "calls  call x1", "calls  call x1", "calls  call x1",
                "calls items call x1", "calls items call x1", "compound Amount write x1",
                "compound big write x1", "compound counts[*] write x1", "compound grid[*] write x1",
                "compound item.price write x1", "compound items[*] write x1", "compound position.X write x1",
                "compound total read x1", "compound total write x1", "compound total write x1",
                "compound total write x1", "nested price write x1", "paths Amount read x1",
                "paths counts read x1", "paths counts read x1", "paths counts[*] read x1",
                "paths item.price read x1", "paths items[*].price write x1", "paths position.X read x1",
                "paths total read x3",
            ],
            found);
        Assert.Equal(0, Profile.Dropped());
    }
}

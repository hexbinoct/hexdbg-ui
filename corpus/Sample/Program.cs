// hexdbg-ui's live-test debuggee. Tests find the lines they break on by the `// bp:NAME`
// marker at the end of the line (crates/dap-client/tests/live.rs, `line_of`), so a line
// may move; a marker must not be renamed without its tests.
//
// Kept small and deterministic: no input, no timing, no NuGet, the same output each run.

using System;
using System.Collections.Generic;

namespace Sample;

public class Point
{
    public int X;
    public int Y;
    public string Label = "origin";

    public Point(int x, int y)
    {
        X = x;
        Y = y;
    }
}

public struct Size
{
    public int Width;
    public int Height;

    public Size(int width, int height)
    {
        Width = width;
        Height = height;
    }
}

public static class Program
{
    public static int Main(string[] args)
    {
        int count = 3;
        long big = 1234567890123L;
        double ratio = 2.5;
        string name = "hexdbg";
        bool flag = true;
        int[] numbers = { 10, 20, 30 };
        var list = new List<int> { 1, 2, 3, 4 };
        var point = new Point(7, 9);
        var size = new Size(640, 480);
        int? maybe = 42;
        int? nothing = null;

        int total = 0;
        for (int i = 0; i < count; i++)
        {
            total += numbers[i]; // bp:loop
        }

        int depth = Outer(total); // bp:call
        Console.WriteLine($"{name} {big} {ratio} {flag} {list.Count} {point.X} {size.Width} {maybe} {nothing} {depth}");
        return 0; // bp:end
    }

    static int Outer(int value)
    {
        int doubled = value * 2; // bp:outer
        return Inner(doubled) + 1;
    }

    static int Inner(int value)
    {
        int result = value + 100; // bp:inner
        return result;
    }
}

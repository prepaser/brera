#r "System.Data"
using System;
using System.Data;

static void Print(DataTable table, string expression)
{
    try
    {
        Console.WriteLine($"{expression}\t{table.Select(expression).Length}");
    }
    catch (Exception error)
    {
        Console.WriteLine($"{expression}\t{error.GetType().Name}");
    }
}

static DataTable Table(params long[] values)
{
    var table = new DataTable();
    table.Columns.Add("id", typeof(long));
    table.Columns.Add("value", typeof(long));
    for (var index = 0; index < values.Length; index++)
    {
        table.Rows.Add(index + 1L, values[index]);
    }
    return table;
}

foreach (var (values, expression) in new (long[], string)[]
{
    (new[] { 3L }, "value / 0 > 0"),
    (new[] { 3L }, "value / 0 = 1"),
    (new[] { 3L }, "value / 0 < 0"),
    (new[] { 3L }, "0 / 0 < 0"),
    (new[] { 3L }, "0 / 0 = 0 / 0"),
    (new[] { 3L }, "-value / 0 < 0"),
    (new[] { 3L }, "value % 0 = 2"),
    (new[] { long.MaxValue, long.MaxValue }, "AVG(value) = 9223372036854775807"),
    (new[] { long.MaxValue, long.MaxValue }, "SUM(value) = 1"),
    (new[] { long.MinValue, long.MinValue }, "AVG(value) = -9223372036854775808"),
})
{
    Print(Table(values), expression);
}

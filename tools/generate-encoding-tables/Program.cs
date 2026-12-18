using System.Text;

if (args is not [var output])
{
    Console.Error.WriteLine("usage: dotnet run --project tools/generate-encoding-tables -- PATH");
    return 2;
}

Encoding.RegisterProvider(CodePagesEncodingProvider.Instance);
var codePages = new[] { 932, 949, 936, 950 };
var table = new byte[codePages.Length * (1 << 13)];
for (var page = 0; page < codePages.Length; page++)
{
    var encoding = Encoding.GetEncoding(codePages[page]);
    for (var unit = 0; unit <= ushort.MaxValue; unit++)
    {
        var width = encoding.GetByteCount(new string((char)unit, 1));
        if (width is not (1 or 2))
        {
            throw new InvalidOperationException($"CP{codePages[page]} U+{unit:X4} has {width} bytes");
        }
        if (width == 2)
        {
            table[page * (1 << 13) + (unit >> 3)] |= (byte)(1 << (unit & 7));
        }
    }
}

var path = Path.GetFullPath(output);
Directory.CreateDirectory(Path.GetDirectoryName(path)!);
File.WriteAllBytes(path, table);
return 0;

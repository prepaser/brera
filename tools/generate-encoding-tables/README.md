# Legacy byte lengths

The runtime and constant evaluator share the BMP byte-length table for Windows CP932, CP949, CP936, and CP950, including .NET's default best-fit mappings. Each code page occupies 8 KiB; a set bit denotes a two-byte UTF-16 unit. Other units occupy one byte, including individual surrogate fallbacks.

Regenerate with the .NET 10 SDK:

```sh
dotnet run --project tools/generate-encoding-tables -- crates/brera-core/src/encoding_tables.bin
```

Normal builds use the checked-in table and do not require .NET.

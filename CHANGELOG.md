# Changelog

## [0.4.0] — 2026-12-17

### Fixed

- Formula text is no longer joined to the cell's value (`C2+D2+E21119.43` is
  now `1119.43`). Formula cells holding `TRUE` came out as `FALSE`.
- Sheets with an absolute relationship target (`/xl/worksheets/sheet1.xml`, as
  openpyxl writes) no longer fail with `MissingPart`.
- Number formats that only contain date letters in colors, quotes or escapes
  (`0.00;[Red]-0.00`, `0 "days"`) no longer turn numbers into dates.
- Dates before March 1900, including cells with only a time, are no longer one
  day early.
- Literal CRLF in cell text is read as LF, as XML requires.
- Excel's `_xHHHH_` character escapes are decoded.
- Phonetic hints and XML indentation are no longer part of the cell text.
- XML entities in sheet names are unescaped.
- Blank cells without a reference keep their column.

- Cells with only a formula, or with an empty value, no longer become `FALSE`,
  `#ERROR:` or an extra field.

### Changed

The CSV output now matches `qsv excel` byte for byte (checked with qsv 21.1.0,
see `tests/qsv_parity.rs`). This changes existing output:

- Dates are written as `2026-01-22` or `2026-01-22 08:00:00` (milliseconds only
  when there are any) instead of `2026-01-22T08:00:00.000Z`. Excel dates have no
  time zone, so the `Z` was wrong.
- Elapsed time (`[h]:mm`) is written as a duration: `PT129600S`.
- Dates in the first row, the header, are written as their serial number.
- Numbers use the shortest text for the same value: `280.03` instead of
  `280.02999999999997`.
- Booleans are `true` and `false`, errors are `#N/A` instead of `#ERROR:#N/A`.
- Blank rows and columns around the data are left out, and all rows have the same
  number of fields. This reads the start of each sheet twice, or all of it if its
  `<dimension>` is missing or larger than the data.
- Sheets without values give an empty file.

Deliberate differences from qsv: whole numbers with more digits than an f64 can
hold keep all digits, and an unknown error value or shared-string index does not
fail the sheet.

- `StyleInfo` has a new public field, `is_duration`.

## [0.3.0]

### Added

- `StreamingSharedStrings` - a `Read + Seek` shared-string resolver. Strings
  are decoded once and spilled to a store (a temporary `SpillFile` by
  default, or any `Read + Write + Seek`); only a 4-byte offset per string
  stays in memory, and lookups seek + read on demand with an adaptive
  read-ahead window. On a 200 MB string table, peak RSS drops from ~219 MB to
  ~8 MB (see [BENCHMARKS.md](BENCHMARKS.md)).
- `SharedStringsMode` and `Options::shared_strings` - choose `InMemory`
  (default, unchanged behaviour) or `Streaming`.
- `Workbook::for_each_shared_string` - streams every shared string in index
  order, with limits applied; the building block for custom resolvers.
- `SpillFile` - self-deleting temporary file used as the default store.
- `xcsv export --low-memory` - CLI switch for streaming mode.
- `examples/disk_resolver.rs` - a fully disk-backed custom resolver.
- `gen_xlsx --random-refs` and `bench_convert --stream` for benchmarking.

### Changed

- `Options` has a new public field (`shared_strings`). Code that builds
  `Options` with `..Options::default()` is unaffected; exhaustive struct
  literals must add the field.

### Fixed

- `xcsv export --delimiter` was parsed but ignored; it is now applied.
- Self-closing `<si/>` shared-string entries are now counted, so they no
  longer shift the indexes of every following string.
- The shared-string size limit is now enforced while an entry is being
  accumulated, not only once it is complete.

## [0.2.1] — 2026-12-03

Docs-only refresh: neutralized README (removed the calamine comparison),
replaced em-dashes with regular dashes across the README, CHANGELOG,
BENCHMARKS, crate docs, and examples. No code changes.

[0.2.1]: https://github.com/mikkurogue/libxcsv/releases/tag/v0.2.1

## [0.2.0] — 2026-12-03

**Storage-agnostic streaming engine.** libxcsv now accepts any `Read + Seek`
input and writes to any `Write` output - no filesystem assumption, no async
runtime, no cloud SDKs. The crate is renamed to `libxcsv` on crates.io; the
installed binary is still `xcsv`.

### Breaking changes

The free-function API is replaced by a `Workbook`-centric API. `parse_styles`,
`parse_workbook`, `parse_workbook_rels`, `read_shared_strings`, and
`export_sheet_xml_to_csv` are gone.

| libxcsv 0.1.x | libxcsv 0.2.0 |
|---|---|
| `parse_workbook_rels(reader)` + `parse_workbook(reader, &rels)` + manual ZIP plumbing | `Workbook::open(reader)?` |
| `read_shared_strings(reader)` + `parse_styles(reader)` (loaded up front) | Loaded lazily inside `Workbook` on first export |
| `export_sheet_xml_to_csv(reader, &strings, &styles, is_1904, path, b',')` | `workbook.export_sheet_to_path(index, path)?` |
| Manual per-sheet loop over `SheetInfo` | `export_xlsx_to_path(input, out_dir, delimiter)?` |
| `anyhow::Result` everywhere | `libxcsv::Result` with typed `Error` (matchable variants) |
| `Vec<String>` shared strings, always materialized | `SharedStringResolver` trait; `InMemorySharedStrings` by default, custom resolvers via `Workbook::with_shared_strings` |

### Added

- `Workbook::open(reader)` / `open_with(reader, options)` - open from any
  `R: Read + Seek` (file, `Cursor<Vec<u8>>`, custom seekable reader over
  remote storage).
- `Workbook::export_sheet(index, writer)` - incremental CSV serialization to
  any `W: Write`; the CSV output is never materialized in memory, and a
  blocking writer provides natural backpressure.
- `SharedStringResolver` trait + `InMemorySharedStrings` default
  implementation. Out-of-range string indexes resolve to an empty string
  (lenient, matching 0.1.x output).
- `Options` - delimiter, per-stage buffer sizes (256 KiB default), and
  `Limits`: decompressed part size, cell size, shared-string size, row/column
  bounds, XML nesting depth, and sheet count. Every limit fails explicitly
  with `Error::LimitExceeded`; data is never silently truncated.
- Typed `Error` enum (`Xml`, `Zip`, `Io`, `Csv`, `MissingPart`,
  `UnknownSheet`, `LimitExceeded`).
- `examples/channel_writer.rs` - runnable sync→async bridge: bounded
  `tokio::sync::mpsc` channel, backpressure, cancellation, and failure
  propagation in both directions. `tokio` is a dev-dependency only; the
  library itself has no runtime dependency.
- `examples/gen_xlsx.rs` + `examples/bench_convert.rs` and
  [BENCHMARKS.md](BENCHMARKS.md): converting a 200,000-row worksheet into a
  30 MB CSV peaks at ~1.2 MB RSS; the shared-string table is the dominant
  memory cost and is now swappable.

### Changed

- `sharedStrings.xml` and `styles.xml` load lazily on first export and are
  cached - listing sheets never pays for them.
- ZIP entry reads, XML parsing, and CSV writing each use a configurable
  256 KiB buffer (previously 8 KiB defaults).
- README rewritten library-first; CLI documentation demoted to a section.

### CLI (unchanged surface)

`xcsv list` and `xcsv export -o DIR [--delimiter "," | ";"]` behave exactly as
in 0.1.x, now powered by the same `Workbook` API the library exposes.

[0.2.0]: https://github.com/mikkurogue/libxcsv/releases/tag/v0.2.0

# Architecture

## Counting and grouping

The text counter on simonenko.su uses the ordinary OpenAI `o200k_base` encoding. The page sends its text to a local Worker. The module needs only the text and an optional preview length. The site handles file decoding, PDF and image estimates, and presentation.

`tokenmeter-core` is a pure Rust library. Its public functions return `Result`. Each call accepts at most 1,048,576 UTF-8 bytes. The vocabulary lives in the binary. At build time, `build.rs` verifies the SHA-256 of OpenAI's table, then stores each entry as its length followed by its bytes in rank order. The first call initializes a shared immutable `CoreBPE`. Native threads reuse the initialization result; each Wasm instance has its own table. Callers can warm it with `prepare`.

`encode` uses the fallible tokenizer with an empty set of allowed special tokens. A literal marker such as `<|endoftext|>` is ordinary text. A matcher failure returns `Error::Tokenization`. All three operations use the same encoding path. `split` first counts the **whole string**, then walks the tokens and the original grapheme boundaries together. A group closes wherever both boundaries coincide. Its end is an exclusive byte offset in the input. A limit of zero retains the count and returns an empty preview. Empty input produces zero tokens and `truncated: false`.

## C ABI and ownership

The generated header is in `crates/tokenmeter-ffi/include/tokenmeter.h`. This crate owns the raw pointers used by both binary clients. Callers can borrow their own UTF-8 input for the duration of a call. The JS facade copies its bytes into linear memory via `tokenmeter_alloc`. The allocator returns memory aligned for the ABI descriptor, and `tokenmeter_dealloc` takes the original length.

| Function | Output |
| --- | --- |
| `tokenmeter_prepare()` | Status of initializing the table |
| `tokenmeter_count(input, len, out_count)` | Status as the return value, an exact count or zero on error in the aligned output |
| `tokenmeter_split(input, len, limit, out)` | Initialized descriptor with status, exact count, truncation flag and owned pairs of exclusive end and token count |
| `tokenmeter_split_free(out)` | Releases the pairs and clears their ownership in the descriptor |
| `tokenmeter_version()`, `tokenmeter_encoding()` | Borrowed NUL-terminated strings |

On wasm32 the descriptor occupies 20 bytes. The crate checks the size, alignment and all five field offsets at compile time. Oversized inputs are rejected before reading their bytes. Native computation catches an unexpected unwind at the C boundary. The JS adapter treats a Wasm trap as fatal. It reads results through a view created after the call, because linear memory can grow during it.

## WebAssembly and Swift

The npm package ships two runtime files. The site fetches the JS and compiles the Wasm, then calls the named async `load(compiledModule)` from a Blob Worker. The facade verifies the binary version before preparing the table. The returned instance exposes `version`, synchronous `count(text)` and `split(text, limit = 200)`. A limit must be an integer from zero to 4,294,967,295 inclusive. Each group is `{text, tokens}`. Slicing the original UTF-8 with BOM handling disabled preserves every U+FEFF, including at a group boundary.

Failures throw an `Error` with a stable `code`. The same instance can process another input after `invalid_argument`, `invalid_utf8`, `input_too_large` or `tokenization`. A mismatched pair produces `version`. An `internal` failure retires the instance before any further call into its exports. The site can handle the next request by calling `load` again with its cached module. The interrupted input is never retried automatically.

SwiftPM targets macOS 27. The XCFramework contains a universal static library for arm64 and x86_64, with its generated header under `Headers/TokenMeterFFI/`, so its module map does not collide with another XCFramework in the same app. The Swift wrapper checks the linked binary's version before preparation or computation and maps statuses to `TokenMeterError`. A local framework can be used for development. The release manifest pins the URL and SwiftPM checksum of the ZIP.

## Conformance and cost

The 2,700 texts in `testdata/o200k.tsv` pin ordinary token IDs from tiktoken. The corpus generator and its version are recorded in `testdata/o200k.sha256`. Rust tests verify every ID, count and grapheme boundary. Both packaged adapters verify counts, prefixes and exact reconstruction. Separate tests exercise BOM, long combining clusters, argument bounds, status mapping, allocation ownership and recovery. Miri covers the native ABI using small output descriptors. Normal native tests also exercise the full dictionary.

Local Apple Silicon measurements used Node 26.13.1, the installed site's 0.1.0 assets and the candidate 0.2.0 assets. Five alternating fresh processes per version compiled the bytes, instantiated the module and timed the first raw `prepare`. For warm calls, each process discarded one iteration and took the median of nine on the same 10,000 UTF-16 units of Russian prose, English and Rust code (3,144 tokens). Times below are medians across processes. Transfer sizes use separate gzip-9 streams as on the site.

| Measurement | 0.1.0 | 0.2.0 |
| --- | ---: | ---: |
| Wasm bytes | 2,899,643 | 2,904,949 |
| Wasm gzip bytes | 1,521,389 | 1,524,832 |
| JS + Wasm gzip bytes | 1,522,798 | 1,526,253 |
| Compile / instantiate, ms | 2.68 / 0.31 | 2.82 / 0.38 |
| Prepare, ms | 99.94 | 118.39 |
| Wasm linear memory before / after prepare, MiB | 2.94 / 27.56 | 2.94 / 27.56 |
| Warm count / split (200 groups), ms | 0.63 / 1.22 | 0.62 / 0.91 |

On a separate warm run with emoji and combining marks (8,069 tokens), count/split took 1.20/1.38 ms in 0.1.0 and 1.45/2.37 ms in 0.2.0. Text with repeated literal special markers produced the same 3,751 tokens, with 0.61/0.76 ms and 0.63/0.66 ms respectively. The fallible path includes a scan for literal markers. Dictionary setup dominates cold use; the site can fetch and compile on intent and defer preparation until text needs counting. The existing compact table stays within the site's 3 MiB compressed transfer budget. Desktop wall-clock samples include scheduler noise. The 4 GiB Android acceptance budgets use incremental browser RSS (128 MiB for text, 192 MiB for PDF) and require a separate device measurement.

## Distribution

The workspace builds the Rust crate, `@meritt/tokenmeter-wasm` and a Swift binary ZIP. All three distributions carry the project license.

`cargo xtask dist` builds and checks the archives for one source revision. It installs the npm tarball, extracts the Swift ZIP, tests both clients and runs a separate SwiftPM application. Archive creation fixes timestamps in UTC, permissions and member order. Release compilation remaps workspace, target and dependency paths. `cargo xtask pin` records the real ZIP's SHA-256 in the same change as the version. CI uses the xcode-27 runner and Xcode 27.2 as pinned in `.xcode-version`. Both packaging and release verification check the selected Xcode version. The annotated tag takes the verified archives from the successful main push at that commit. GitHub Packages gets the verified release tarball. The owner publishes npmjs and crates.io manually. See [release instructions](../AGENTS.md#release).

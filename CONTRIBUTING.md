# Contributing

Keep PRs small. Tell me what changed, why and how you tested it. If you
skipped a check, say which one and why.

Leave build output, signed app bundles, local caches, personal config and
credentials out of the PR. Report vulnerabilities [privately](SECURITY.md).

Changes to `main` need my approval, even when CI passes.

## Before opening a PR

```sh
cargo fmt --all --check
cargo test --workspace --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
```

## Performance and host checks

```sh
cargo bench -p typeclaw-core
cargo bench -p typeclaw-ffi
typeclaw eval
typeclaw eval --generated 500
```

Use [release verification](docs/release-verification.md) for the FFI header,
fuzz targets and native builds. Run the [physical keyboard checks](docs/layouts.md)
for changes to typing behavior.

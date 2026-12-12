# Contributing to Delphin

Bug reports, feature ideas and pull requests are welcome.

## Reporting bugs

Open a [GitHub issue](https://github.com/nvmdav1d/Delphin/issues) with:

- Your macOS version, Mac model and Delphin version or commit
- Steps to reproduce, what you expected and what happened
- The coding agent involved (`agy`, Claude Code, Codex, Gemini CLI, OpenCode), if any
- Relevant parts of `~/.config/delphin/config.toml`, with any secrets removed

For a larger feature or architectural change, open an issue to discuss it before writing code.

## Development setup

You need macOS 13+ on Apple Silicon, a stable Rust toolchain with Clippy, and the Xcode Command Line Tools.

```sh
git clone https://github.com/nvmdav1d/Delphin.git
cd Delphin
cargo run -p delphin
```

To try the first-launch setup wizard without touching your own configuration:

```sh
sh ./scripts/dev-first-start.sh
```

To build the app bundle:

```sh
cargo build --release
sh ./scripts/bundle-macos.sh
open target/release/Delphin.app
```

The crate layout is described in the [README](README.md#workspace-layout).

## Before opening a pull request

CI runs these checks, so run them locally first:

```sh
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build --release --workspace
```

- Branch from `main` and keep each pull request focused on one change.
- Add or update tests for behaviour changes.
- Format the code you touch with `rustfmt`, and leave unrelated code as it is.
- Update the README when you change features, shortcuts or configuration.
- Use [Conventional Commits](https://www.conventionalcommits.org/) messages, such as `fix(agents): handle empty hook payload`.
- For UI changes, include a screenshot or short recording.
- Keep rendering damage-driven: avoid polling or timers that raise idle CPU usage, and keep slow work off the UI thread.

## License

Delphin is dual-licensed under the [MIT License](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at the user's option.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Delphin by you, as defined in the Apache-2.0 license, shall be dual-licensed as above, without any additional terms or conditions.

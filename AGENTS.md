# Repository Guidelines

## Project Structure

- `native/src/`: the Rust app. Screens (`chat.rs`, `courses.rs`, `settings.rs`…), the SQLite
  store (`store/`), the AI providers (`ai/`), OCR (`ocr.rs`, `structure.rs`, `pdf.rs`) and signed
  updates (`update.rs`, `newer.rs`).
- `native/tests/`: scenario tests that open the window offscreen; shared helpers and test data
  preparation live in `native/tests/common/`.
- `native/installer/`: `construire.ps1` (installer), `cle.ps1` (signing key), `publier.ps1`
  (signed release sheet), `quicknote.nsi`.
- `server/`: the PP-StructureV3 Python script and its pinned requirements and models. The app
  looks for `server/ocr_structure.py` beside the program to find its own files.

Keep out of Git: `native/target/`, `native/installer/sortie/`, `native/runtime/` (PDFium),
`native/installer/nsis/`, databases, `.env` files and any key.

## Commands

```powershell
cd native
cargo run --release -- --demo
cargo test --release
cargo clippy --release --all-targets
powershell -ExecutionPolicy Bypass -File installer\construire.ps1
```

After installer changes, install the built setup (with `-Essai` to stay apart from a real
installation), open it and uninstall it.

## Style

Rust 2024, formatted by `cargo fmt` (`native/rustfmt.toml`). Prefer explicit, domain-specific
names. Interface text is French and addresses the student with « tu ». Do not mix unrelated
refactors with a behavioural fix.

## Tests

Every fix covers the reported regression, the failure path and the nominal path. Tests never
reach a remote service or personal data: AIs are played by the test on 127.0.0.1, and profiles
are made by the test in a temporary folder. Visual changes come with a capture
(`CAPTURES=<folder>`).

## Commits and Pull Requests

Concise imperative commits, for example `Fix streamed chat recovery`. Pull requests describe the
problem, the root cause, the compatibility impact and the commands actually run, and mention any
schema, dependency or installer size change.

## Security

Never commit API keys, the update signing key, local profiles, documents, prompts or user paths.
Treat imported files, provider responses, search evidence and backup archives as untrusted input.
Updates are installed only when their ECDSA signature matches the public key built into the app.

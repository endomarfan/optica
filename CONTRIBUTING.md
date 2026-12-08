# Contributing

Thanks for improving Optica. Changes land through pull requests only; do not commit directly to `main`.

See [SECURITY.md](SECURITY.md) for private vulnerability reporting.

## Workflow

1. Create a topic branch using the change type:
   - `feat/...` for features,
   - `fix/...` for bug fixes,
   - `docs/...` for documentation-only changes.
2. Keep the pull request focused on one topic.
3. Use [Conventional Commits](https://www.conventionalcommits.org/) such as `feat:`, `fix:`, `docs:`, or `chore:`; use imperative mood and lowercase after the colon.
4. Update both `README.md` and `README.ru.md` when behavior, commands, limits, or options change.
5. Open a pull request and fill in the template.
6. Merge with squash after CI is green.

Do not add AI attribution to commits or pull requests: no generated-with trailers, no AI co-author, and no AI author or committer identity.

## Required checks

Run these exact checks before opening or updating a pull request:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --exclude optica-benchmark -- -D warnings
cargo test --workspace --exclude optica-benchmark
cargo build --release -p optica-cli --no-default-features
```

CI must be green before merge.

## Style notes

- Follow the existing Rust style and keep diffs focused.
- Do not edit tests only to make incorrect behavior pass.
- Do not hand-edit `Cargo.lock`; regenerate it with Cargo.
- Do not rewrite history, force-push `main`, or delete branches without explicit approval.

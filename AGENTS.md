# AGENTS.md

## Git and PR policy

- `main` is protected. After the initial bootstrap commit, never commit directly to `main`.
- Every change goes through a pull request from a topic branch.
- Do not add AI attribution to commits or pull requests: no `Generated with ...`, no `Co-Authored-By` for an AI, and no AI as author or committer. Use the repository owner's identity.
- Do not rewrite history, force-push `main`, or delete branches without explicit approval.
- Commit messages use Conventional Commits (`feat:`, `fix:`, `docs:`, `chore:`, ...), imperative mood, lowercase after the colon.

## Quality gates

Run before opening or updating a PR:

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --exclude optica-benchmark -- -D warnings
cargo test --workspace --exclude optica-benchmark
cargo build --release -p optica-cli --no-default-features
```

CI must be green before merge.

## Project rules

- The version starts at `0.1.0`.
- `README.md` is English; `README.ru.md` is the Russian translation. Keep both in sync.
- The license is MIT, in the single `LICENSE` file; `Cargo.toml` must match it.
- Do not add nightly/beta/stable release trains until there is a real need. CI runs on every PR and on every push to `main`.

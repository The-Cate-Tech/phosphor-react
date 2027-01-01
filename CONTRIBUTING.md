# Contributing

Bug reports and ideas: open an [issue](https://github.com/The-Cate-Tech/phosphor-react/issues). Say what you did, what happened, and on which system. Security problems go through [SECURITY.md](SECURITY.md).

## Changes

Run this before you send something:

```
cargo fmt --all --check
cargo clippy --all-targets -- -D warnings
cargo test
```

- What you send comes in under this project's licence, GPL-3.0-or-later.
- Sign off each commit (`git commit -s`). It means that you agree to the [Developer Certificate of Origin](https://developercertificate.org/): you wrote the change, or have the right to submit it.
- Correct every document that your change makes untrue, in the same commit.
- Say what you tested, and on which system.
- If AI wrote a significant part, say so with `Assisted-by: MODEL (COMPANY)`. See [AI-POLICY.md](AI-POLICY.md).

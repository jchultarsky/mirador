# Summary

<!-- What does this change, and why? If it fixes an issue, say "Fixes #123". -->

## What changed

<!-- The substance of the change. Focus on the reasoning behind decisions that
     are not obvious from reading the diff. -->

## How it was tested

<!-- Which tests you added, and anything you verified by hand — especially for
     rendering changes, which are not unit tested. -->

## Checklist

- [ ] `cargo fmt --all -- --check` passes
- [ ] `cargo clippy --locked --all-targets -- -D warnings` passes
- [ ] `cargo test --locked --all-targets` passes
- [ ] `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps --document-private-items` passes
- [ ] New behaviour has tests, or there is a note below explaining why not
- [ ] `CHANGELOG.md` updated under `Unreleased` for any user-visible change
- [ ] Documentation updated: README, and `assets/default_config.toml` for any
      new config option

## Notes for the reviewer

<!-- Anything you are unsure about, alternatives you rejected, or areas where
     you would like a closer look. -->

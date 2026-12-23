## Summary

<!-- Briefly describe what this PR changes and why. -->

## Related Issue

<!-- e.g., Closes #123 -->

## Checklist

- [ ] `scripts/oss-check.sh` passes (no hardcoded home paths, token-shaped strings, or PEM private keys)
- [ ] `scripts/preflight.sh` passes for changed areas
- [ ] Python unit/invariant tests pass (`python3 scripts/run_unit_tests.py` or `--changed`) *(if applicable)*
- [ ] Web checks & build pass (`cd web && npm run check` / `npm run build`) *(if applicable)*
- [ ] Desktop tests & clippy pass (`cd desktop && cargo test --workspace && cargo clippy --workspace --all-targets -- -D warnings`) *(if applicable)*
- [ ] `docs/guide.md` updated *(required if changing stages, CLI, web/desktop navigation, chat defaults, or user-facing behavior)*

## Testing

<!-- List the commands you ran and key output (or screenshots for UI changes). -->

## Risk & Revert

- **Risk**: <!-- e.g., low (docs only) / affects X, Y -->
- **How to revert**: revert this PR

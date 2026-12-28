# Development

Keep this app local. Preserve user source paths. Do not upload skills, instructions, or app data.

Use the Rust standard library and the crates already in the workspace unless a dependency solves a concrete problem. Use the stable toolchain pinned in `rust-toolchain.toml`. Do not add code comments unless requested. Use clear English for documentation and interface text. Preserve the language of user files.

Read `PRODUCT.md` for product intent. Read the architecture and verification sections in `README.md` before changing boundaries. `API.md` defines the public contract.

Keep startup and composition in `crates/skill-visualizer` and `sv_adapters::store`. The application owns maintenance workflows and receives ports. The `sv-domain` and `sv-app` crates must not use `std::fs`, `std::net`, `std::process`, `std::env` or the adapters. Keep filesystem and HTTP effects in `crates/sv-adapters` and `crates/skill-visualizer`. Keep browser lifecycle in `crates/sv-web` and pure text rendering in `crates/sv-view`.

Preserve version checks, history, serialized writes, physical path validation, read-only source policies, rollback and the local request boundary. Review all operations that follow a symlink or move a skill. Discovery has no fixed depth cutoff. Do not impose a total entry limit. Preserve cycle checks and skip dependency and generated folders. Read only recognized candidate files.

Run `cargo xtask test` after changes. `npm test` is an alias for it. Tests must use temporary homes and app data. HTTP tests use temporary loopback ports. Never mutate real skills or instructions during verification. Use in-memory ports to test application policies and temporary filesystem fixtures to test adapter safety. Report unverified behavior explicitly.

# Development

Keep this app local. Preserve user source paths. Do not upload skills, instructions, or app data.

Use native Node.js modules unless a dependency solves a concrete problem. Keep HTTP concerns in `server.js`, filesystem operations in `lib/`, and interface code in `public/`.

Do not add code comments unless requested. Use clear English for documentation and interface text. Preserve the original language of user skill and instruction files.

Run `npm test` after changes. Use temporary home directories for tests. Never mutate the developer's actual skill or instruction files during verification.

Keep version checks, backups, path validation, read-only source policies, and the local request boundary intact. Review all operations that follow a symlink or move a skill.

Read `PRODUCT.md` for product context. The primary flow is personal skill maintenance. Project skills and instruction management are separate surfaces.

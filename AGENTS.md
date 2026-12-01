# Development

Keep this app local. Preserve user source paths. Do not upload skills, instructions, or app data.

Use native Node.js modules unless a dependency solves a concrete problem. Use Node.js 22 or later. Do not add code comments unless requested. Use clear English for documentation and interface text. Preserve the language of user files.

Read `PRODUCT.md` for product intent. Read the architecture and verification sections in `README.md` before changing boundaries. `API.md` defines the public contract.

Keep startup and composition in `server.js` and `lib/store.js`. The application owns maintenance workflows and receives ports. Domain and application modules must not import Node.js modules or adapters. Keep filesystem and HTTP effects in `lib/adapters/`. Keep browser lifecycle in `public/app.js` and pure text rendering in `public/render-content.js`.

Preserve version checks, history, serialized writes, physical path validation, read-only source policies, rollback and the local request boundary. Review all operations that follow a symlink or move a skill. Discovery has no fixed depth cutoff. Do not impose a total entry limit. Preserve cycle checks and skip dependency and generated folders. Read only recognized candidate files.

Run `npm test` after changes. Tests must use temporary homes and app data. HTTP tests use temporary loopback ports. Never mutate real skills or instructions during verification. Use in-memory ports to test application policies and temporary filesystem fixtures to test adapter safety. Report unverified behavior explicitly.

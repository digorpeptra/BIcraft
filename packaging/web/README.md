# Hosting BIcraft for the web

BIcraft's browser app is the same egui UI as the desktop app, compiled to WebAssembly
(`apps/bicraft-web`, [docs/dev/interface.md](../../docs/dev/interface.md#one-interface-two-shells)). Unlike the other Crafting Apps, it is
not shipped as a static site: it reads reports through the viewer API of a BIcraft server, so
the bundle is embedded in the `bicraft-cli` binary and served by it.

| To | Use |
|---|---|
| Look at one file in a local browser | `bicraft-cli view FILE` (loopback only; `--ui egui` for the egui app) |
| Host workspaces for several people | `bicraft-cli serve --root DIR` ([docs/server/README.md](../../docs/server/README.md)) |
| Run it in a container or on Kubernetes | the image and Helm chart under `deploy/` ([docs/server/kubernetes.md](../../docs/server/kubernetes.md)) |

Every release binary embeds the bundle (`cargo xtask webui`, then `cargo xtask dist`;
[docs/dev/releasing.md](../../docs/dev/releasing.md)); `bicraft-cli build-info` says whether a binary has it.

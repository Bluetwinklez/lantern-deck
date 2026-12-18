# Upcoming release

- `lantern-deck-cli mcp` now confines reads and writes to its working directory by default.
  Scripts that use paths outside that directory need explicit `--automation-read-root` and/or
  `--automation-write-root` flags, or `--unconfined` (alias `--unrestricted`) to restore unrestricted
  file access. Desktop connections using `--connect` also require the opt-out. See [MCP file access](mcp.md#confining-file-access).

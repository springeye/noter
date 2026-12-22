# GLOSSARY

| Term | Definition |
|------|------|
| noter | Project name: a notes + Todo app built on Rune |
| M1 / M2 | Milestone boundaries; see docs/design.md |
| snapshot comparison | Sync protocol: the client uploads a file-tree snapshot; the server returns diffs based on hash metadata |
| base snapshot | The file-tree state at the last sync; one of the three diff parameters |
| Conflict action | Sync engine conflict handling: keep both versions as .conflict.md, never lose data |
| .trash/ | Soft-delete recycle directory, purged after 30 days |
| BYOK | Bring your own API key to connect to an AI provider |
| ACP | Agent Client Protocol, the integration protocol for external AI agents |
| storage backend | StorageBackend trait: three implementations — disk / in-memory / IndexedDB |
| official sync API | noter's in-house Server API, not WebDAV/S3 |

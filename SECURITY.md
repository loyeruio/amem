# Security and privacy

Amem Personal starts on loopback. Its SQLite index, saved memories, and Markdown Wiki live in the configured local data directory. Session files remain in their original Harness directories. The repository and release packages contain code and configuration examples.

- A local MCP client can read context from Amem. Review the permissions and model settings of any client you connect.
- Model features are opt-in. Extraction, embeddings, and reranking can send relevant text to the endpoint you configure. If you enable the decision model, deep searches (including searches in the Observatory) can also send your query and short memory or conversation excerpts to its endpoint. Redaction cannot guarantee removal of all sensitive details. Review a provider's data policy before enabling remote processing.
- Pairing with a Hub can send eligible records off the device. Keep the daemon token, machine key, model credentials, and the database out of commits and diagnostic attachments.

## Report a vulnerability

Use the repository’s **Security → Report a vulnerability** form to open a private GitHub advisory. If the form is unavailable, open an issue asking for a private contact and omit the vulnerability details.

Include the Amem version, OS, affected command or component, and a minimal reproduction using synthetic data. Remove tokens, private URLs, raw transcripts, and database contents. Please allow time for a fix before publishing the details.

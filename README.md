# obsidian-second-brain-bot

The Telegram bot captures voice memos in a local Obsidian vault. Codex reviews the saved thoughts in chat and applies each proposed topic edit after you approve it.

```mermaid
sequenceDiagram
    actor You
    participant Bot as Telegram bot
    participant Listener as Local listener
    participant Model as Local transcription model (hex)
    participant Vault as Local Obsidian vault

    You->>Bot: Send voice memo
    Listener->>Bot: Long-poll for new messages
    Bot-->>Listener: Return voice message update
    Listener->>Bot: Download memo audio
    Listener->>Model: Transcribe audio
    Model-->>Listener: Return transcript
    Listener->>Vault: Save Markdown note in thoughts_dir
```

## Requirements

Both workflows use your existing Obsidian vault. Copy `config.example.toml` to `config.toml` in this repository, set `vault_path` to your vault's absolute path, and set `thoughts_dir` to a folder path relative to the vault.

- **Thought review** uses Codex and a `Topics/` folder in the vault.
- **Telegram capture** needs a stable Rust toolchain with Cargo and Rust 2024 edition support, `hex` on `PATH` with a local transcription model selected, and write access to the thoughts folder. You also need network access to the Telegram Bot API, a bot token from BotFather, and your numeric Telegram user ID.
- **Grok metadata** needs a signed-in Grok CLI (`grok`) and GNU Coreutils `timeout` on `PATH`, plus network access to xAI. Capture can use the local fallback without Grok metadata.

## Review thoughts

1. Start Codex from this repository and ask it to review thoughts in your configured vault. You can name a batch or have Codex review the configured `thoughts_dir`.
2. Approve individual proposals by ID in the same conversation, for example “Apply proposal 1.”

If you change a proposed topic or source before approving, Codex refreshes the proposal for your approval. Reviewing the same thoughts again skips contributions already reflected in the topic notes.

## Capture Telegram voice memos

1. Verify local transcription with `hex transcribe /path/to/memo.ogg`.
2. Set `[telegram].allowed_user_id` in `config.toml` to your numeric Telegram user ID. Add `TELEGRAM_BOT_TOKEN=...` to the Git-ignored `.env` in this repository using the token from BotFather. An environment variable of the same name takes precedence.
3. Run `cargo run` from this repository. Send the bot a voice memo in a private chat. It replies with the saved note filename, or tells you to resend if capture failed.

The bot creates `thoughts_dir` inside the configured vault as needed. Run one polling instance per bot token. Start a Codex review manually after captures arrive.

The bot passes each new Markdown draft to the Grok CLI in a temporary folder. Grok reads the draft and saves updated front matter with a title and one-sentence description, using a name like `2026-12-06_water-the-tomatoes.md`. Grok sends the transcript to xAI when it reads the draft. The bot verifies the date and Telegram message identity, then appends the original transcript before saving to the vault.

If Grok fails or produces an invalid file, the bot saves the original transcript with a local filename like `2026-12-06 Telegram voice memo 42-7.md` using the memo's Telegram send date in UTC. The front matter contains `date` and `description`, where the description uses the first 160 characters of the transcript with whitespace collapsed.

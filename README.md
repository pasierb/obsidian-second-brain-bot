# Obsidian second brain

The Telegram bot captures voice memos in a local Obsidian vault. Codex reviews the saved thoughts in chat and applies each proposed topic edit after you approve it.

## Review thoughts

1. Create a disposable vault in Obsidian with `Thoughts/` and `Topics/` folders. Run `git init` in the vault and commit a few sample thoughts and any existing topics as a baseline.
2. Copy `config.example.toml` to `config.toml` and set `vault_path` to the vault's absolute path. The manual workflow uses `vault_path` and `thoughts_dir`.
3. Start Codex from this repository and ask it to review your sample thoughts. Approve individual proposals by ID in the same conversation, for example “Apply proposal 1.”

If you change a proposed topic or source before approving, Codex refreshes the proposal for your approval. Reviewing the same thoughts again skips contributions already reflected in the topic notes.

## Capture Telegram voice memos

1. Install Hex and select a local transcription model. Verify it with `hex transcribe /path/to/memo.ogg`.
2. Set `[telegram].allowed_user_id` in `config.toml` to your numeric Telegram user ID. Add `TELEGRAM_BOT_TOKEN=...` to the Git-ignored `.env` in this repository using the token from BotFather. An environment variable of the same name takes precedence.
3. Run `cargo run` from this repository. Send the bot a voice memo in a private chat. It replies with the saved note filename, or tells you to resend if capture failed.

The bot creates `thoughts_dir` inside the configured vault as needed. A new note uses the memo's Telegram send date in UTC in its title and stable filename, for example `2026-12-06 Telegram voice memo 42-7.md`. The front matter contains `date` and `description`. The description uses the first 160 characters of the transcript with whitespace collapsed. The note body preserves the raw transcript. Run one polling instance per bot token. Start a Codex review manually after captures arrive.

Set `grok_metadata = true` at the top level of `config.toml` to pass each new Markdown draft to the signed-in Grok CLI in a temporary folder. Grok reads the draft and saves updated front matter with a title and one-sentence description, using a name like `2026-12-06_water-the-tomatoes.md`. Grok sends the transcript to xAI when it reads the draft. The bot verifies the date and Telegram message identity, then appends the original transcript before saving to the vault. If Grok fails or produces an invalid file, the bot saves the transcript with the local filename and description.

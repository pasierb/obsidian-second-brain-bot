# Obsidian second brain design

Capture voice memos in Telegram, transcribe them locally with Hex, and save each transcript as a thought in Obsidian. After a configurable quiet period, Codex reviews the new thoughts together and proposes independent edits to topic notes. Each topic edit requires approval before it is written.

## Repository and vault

This repository holds the Rust bot, the Codex workflow, and local configuration. The Obsidian vault can live anywhere on the machine and has its own local Git history for reviewing and undoing topic edits. Run Codex from this repository so it picks up the workflow rules in `AGENTS.md`. The review procedure can move into `.agents/skills/review-thoughts/SKILL.md` once it has been tested interactively.

The proposed `config.toml` is Git-ignored. A tracked `config.example.toml` documents the settings without personal values.

```toml
vault_path = "/home/pasmichal/Documents/My Obsidian Vault"
thoughts_dir = "Thoughts"
reviews_dir = "reviews"

[telegram]
allowed_user_id = 123456789

[review]
quiet_period_seconds = 120
```

`vault_path` is absolute. `thoughts_dir` is relative to the vault. Topic notes live in `Topics/` in the vault. `reviews_dir` is relative to this repository and keeps any review files outside the Obsidian graph. The Telegram bot token comes from the environment. Use a disposable vault for the first trial and keep Delta Labs material in an approved work environment.

## Telegram capture and transcription

Use one Rust process and one Cargo package. The process runs locally and uses Telegram long polling. The first version needs no web server or database.

1. Accept voice memos from the configured Telegram user and download each one to a temporary file.
2. Run `hex transcribe <file>`. The installed Hex CLI supports Ogg/Opus, prints the transcript, and can transcribe with the desktop app closed.
3. Save one Markdown thought per memo with a recognizable title and the transcript as captured. Use the Telegram message identity to prevent a retried delivery from creating a duplicate. Manually written thoughts can use the same folder.
4. Confirm the save in Telegram. If capture fails, report the failure there so the memo can be retried.

## Quiet period and topic grouping

Each accepted memo resets a single quiet-period timer. Transcription starts on arrival. The batch closes after the configured period with no new memo, and review starts once the batch's transcription attempts finish. Review the saved notes and surface any failed captures. Memos accepted after the batch closes go into the next batch.

The batch defines which captures Codex reads together. Codex then groups their contributions by subject and searches existing topics before proposing new ones. A Telegram reply to an earlier memo can help identify a follow-up. If the relationship is unclear and changes the proposed edit, surface that uncertainty in the review.

For example, a memo about AI workflow logs at 10:00, a memo about delegating decisions at 10:01, and a follow-up about workflow logs at 10:02 form one batch around 10:04 with the default delay. The first and third memos can support one workflow-logging proposal. The second can support a delegation proposal. If the third memo also raises a distinct audit question, it can support another proposal that links back to the same capture.

## Review and approval

Show each proposal's target topic, source thoughts, reason for the change, and proposed edit. A topic keeps a short account of current thinking and records meaningful changes of view with links to both the earlier and later thoughts. Distinguish the user's words from Codex's inferences. A passing mention can remain in `Thoughts/`.

Apply only the approved proposals. If a target changed after the proposal was shown, refresh that proposal for approval. Preserve unrelated edits and raw captures, verify that the source wikilinks resolve to the intended notes, and show the resulting Git diff or a summary with paths. Skip contributions already represented in the topic on repeat review. Reconsider an edited source when its substance changes.

## First implementation and checks

1. Configure a disposable vault and try the manual propose-and-approve workflow with a few representative thoughts. Check source links in Obsidian, partial approval, a changed view, and a repeat review.
2. Test Hex with a real Telegram voice memo. Build the Rust capture path and verify that a retry produces one note and that a failed transcription is visible to the user.
3. Add the quiet-period timer and connect completed batches to the review workflow. Send interleaved memos and verify that one batch yields independently approvable topic proposals. Check that approving one leaves the other pending and limits the vault diff to the approved edit.

## Open decisions

- Decide where automated proposals and approvals appear. The original review workflow uses Codex chat. Telegram is the capture channel and may also become the review channel.
- Decide whether `reviews_dir` holds resumable pending proposals, completed reviews, or both. Review files stay outside the vault.

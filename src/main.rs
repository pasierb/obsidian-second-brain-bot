mod grok;
mod telegram;

use std::env;
use std::fs;
use std::io::{BufRead, BufReader, ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use chrono::DateTime;
use serde::Deserialize;
use telegram::{Telegram, Update};
use tempfile::NamedTempFile;

#[derive(Deserialize)]
struct Config {
    vault_path: PathBuf,
    thoughts_dir: PathBuf,
    #[serde(default)]
    grok_metadata: bool,
    telegram: TelegramConfig,
}

#[derive(Deserialize)]
struct TelegramConfig {
    allowed_user_id: i64,
}

impl Config {
    fn prepare_thoughts_dir(&self) -> Result<PathBuf> {
        ensure!(self.vault_path.is_absolute(), "vault_path must be absolute");
        ensure!(
            self.thoughts_dir
                .components()
                .all(|part| matches!(part, Component::Normal(_)))
                && self.thoughts_dir.components().next().is_some(),
            "thoughts_dir must be a relative directory inside the vault"
        );
        let vault = self.vault_path.canonicalize().context("open vault_path")?;
        ensure!(vault.is_dir(), "vault_path must be a directory");

        let mut directory = vault.clone();
        for part in &self.thoughts_dir {
            directory.push(part);
            match fs::create_dir(&directory) {
                Ok(()) => {}
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => return Err(error).context("create thoughts directory"),
            }
            directory = directory
                .canonicalize()
                .context("open thoughts directory")?;
            ensure!(
                directory.is_dir() && directory != vault && directory.starts_with(&vault),
                "thoughts_dir must resolve to a directory inside the vault"
            );
        }
        Ok(directory)
    }
}

fn main() -> Result<()> {
    let config: Config =
        toml::from_str(&fs::read_to_string("config.toml").context("read config.toml")?)
            .context("parse config.toml")?;
    let token = match env::var("TELEGRAM_BOT_TOKEN") {
        Ok(token) => token,
        Err(env::VarError::NotPresent) => token_from_dotenv(Path::new(".env"))?,
        Err(env::VarError::NotUnicode(_)) => anyhow::bail!("TELEGRAM_BOT_TOKEN is not UTF-8"),
    };
    ensure!(
        token.split_once(':').is_some_and(|(id, secret)| {
            !id.is_empty()
                && id.bytes().all(|byte| byte.is_ascii_digit())
                && !secret.is_empty()
                && secret
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte))
        }),
        "invalid TELEGRAM_BOT_TOKEN format"
    );
    ensure!(
        config.telegram.allowed_user_id > 0,
        "allowed_user_id must be positive"
    );
    let directory = config.prepare_thoughts_dir()?;
    let telegram = Telegram::new("https://api.telegram.org", token)?;
    poll(&telegram, &directory, &config)
}

fn token_from_dotenv(path: &Path) -> Result<String> {
    let entries = dotenvy::from_path_iter(path)
        .context("open .env or set TELEGRAM_BOT_TOKEN in the environment")?;
    for entry in entries {
        // A dotenv parse error can include the original line, including any secret.
        let (key, value) = entry.map_err(|_| anyhow::anyhow!("could not parse .env"))?;
        if key == "TELEGRAM_BOT_TOKEN" {
            return Ok(value);
        }
    }
    anyhow::bail!("set TELEGRAM_BOT_TOKEN in .env or in the environment")
}

fn poll(telegram: &Telegram, directory: &Path, config: &Config) -> ! {
    let mut offset = 0;
    loop {
        let updates = match telegram.updates(offset) {
            Ok(updates) => updates,
            Err(error) => {
                eprintln!("Polling failed: {error:#}");
                thread::sleep(Duration::from_secs(5));
                continue;
            }
        };

        // shortcut: process updates in order, switch to concurrent capture when quiet-period batches are added.
        for update in updates {
            let next_offset = update.update_id + 1;
            if let Err(error) = handle_update(telegram, directory, config, update) {
                eprintln!("Notification failed: {error:#}");
                let status = error
                    .downcast_ref::<reqwest::Error>()
                    .and_then(reqwest::Error::status);
                // A blocked bot or invalid chat cannot deliver a reply on retry.
                if !status.is_some_and(|status| matches!(status.as_u16(), 400 | 403)) {
                    thread::sleep(Duration::from_secs(5));
                    break;
                }
            }
            offset = next_offset;
        }
    }
}

fn handle_update(
    telegram: &Telegram,
    directory: &Path,
    config: &Config,
    update: Update,
) -> Result<()> {
    let Some(message) = update.message else {
        return Ok(());
    };
    if message.chat.kind != "private"
        || message
            .from
            .is_none_or(|user| user.id != config.telegram.allowed_user_id)
    {
        return Ok(());
    }
    let Some(voice) = message.voice else {
        return Ok(());
    };

    let chat_id = message.chat.id;
    let message_id = message.message_id;
    let text = match save_thought(
        directory,
        chat_id,
        message_id,
        message.date,
        || {
            let audio = telegram.download(&voice)?;
            transcribe(audio.path())
        },
        |transcript, date, source| {
            if !config.grok_metadata {
                return None;
            }
            match grok::edit_note(transcript, date, source) {
                Ok(note) => Some(note),
                Err(error) => {
                    eprintln!("Grok metadata unavailable for message {message_id}: {error:#}");
                    None
                }
            }
        },
    ) {
        Ok(filename) => format!("Saved to Obsidian: {filename}"),
        Err(error) => {
            eprintln!("Capture failed for message {message_id}: {error:#}");
            "I couldn’t save this voice memo. Please resend it to try again.".to_owned()
        }
    };
    telegram.notify(chat_id, message_id, text)
}

fn transcribe(audio: &Path) -> Result<String> {
    let output = Command::new("hex")
        .arg("transcribe")
        .arg(audio)
        .env_remove("TELEGRAM_BOT_TOKEN")
        .output()
        .context("run hex transcribe")?;
    ensure!(
        output.status.success(),
        "hex transcribe failed ({})",
        output.status
    );
    String::from_utf8(output.stdout).context("Hex transcript is not UTF-8")
}

fn save_thought(
    directory: &Path,
    chat_id: i64,
    message_id: i64,
    sent_at: i64,
    transcript: impl FnOnce() -> Result<String>,
    edit_note: impl FnOnce(&str, &str, &str) -> Option<grok::EditedNote>,
) -> Result<String> {
    let source = format!("{chat_id}-{message_id}");
    let legacy_filename = format!("Telegram voice memo {source}.md");
    if thought_exists(&directory.join(&legacy_filename))? {
        return Ok(legacy_filename);
    }

    let date = DateTime::from_timestamp(sent_at, 0)
        .context("Telegram message date is out of range")?
        .date_naive()
        .to_string();
    let mut filename = format!("{date} {legacy_filename}");
    if thought_exists(&directory.join(&filename))? {
        return Ok(filename);
    }
    let date_prefix = format!("{date}_");
    if let Some(existing) = find_enriched_thought(directory, &date_prefix, &source)? {
        return Ok(existing);
    }

    let transcript = transcript()?;
    ensure!(
        !transcript.trim().is_empty(),
        "Hex returned an empty transcript"
    );
    let edited_note = edit_note(&transcript, &date, &source);
    let mut draft = NamedTempFile::new_in(directory).context("create temporary thought")?;
    let stem = if let Some(note) = edited_note {
        filename = format!("{}.md", note.stem);
        draft.write_all(note.markdown.as_bytes())?;
        Some(note.stem)
    } else {
        // A JSON string also works as a quoted YAML scalar.
        let description = serde_json::to_string(&transcript_description(&transcript))?;
        write!(
            draft,
            "---\ndate: {date}\ndescription: {description}\n---\n\n# {date} Telegram voice memo {message_id}\n\n{transcript}"
        )?;
        None
    };
    draft
        .as_file()
        .sync_all()
        .context("sync captured thought")?;
    let mut suffix = 2;
    loop {
        let path = directory.join(&filename);
        match draft.persist_noclobber(&path) {
            Ok(_) => return Ok(filename),
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
                if let Some(stem) = &stem {
                    filename = format!("{stem}-{suffix}.md");
                    suffix += 1;
                    draft = error.file;
                } else if thought_exists(&path)? {
                    return Ok(filename);
                } else {
                    return Err(error.error).context("save captured thought");
                }
            }
            Err(error) => return Err(error.error).context("save captured thought"),
        }
    }
}

fn find_enriched_thought(
    directory: &Path,
    date_prefix: &str,
    source: &str,
) -> Result<Option<String>> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let Ok(filename) = entry.file_name().into_string() else {
            continue;
        };
        if !filename.starts_with(date_prefix)
            || !filename.ends_with(".md")
            || !entry.file_type()?.is_file()
        {
            continue;
        }
        // shortcut: inspect date-prefixed names and a small header, add an index if arbitrary renames need to deduplicate.
        let mut lines = BufReader::new(fs::File::open(entry.path())?.take(8192)).split(b'\n');
        if !lines
            .next()
            .transpose()?
            .as_deref()
            .is_some_and(|line| line.trim_ascii_end() == b"---")
        {
            continue;
        }
        for line in lines {
            let line = line?;
            let Ok(line) = std::str::from_utf8(&line) else {
                continue;
            };
            let line = line.trim_end();
            if line == "---" {
                break;
            }
            if line
                .strip_prefix("telegram_message:")
                .is_some_and(|value| value.trim().trim_matches(['\'', '"']) == source)
            {
                return Ok(Some(filename));
            }
        }
    }
    Ok(None)
}

fn transcript_description(transcript: &str) -> String {
    let excerpt = transcript.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut characters = excerpt.chars().filter(|character| !character.is_control());
    let mut description: String = characters.by_ref().take(160).collect();
    if characters.next().is_some() {
        description.push('…');
    }
    description
}

fn thought_exists(path: &Path) -> Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            ensure!(
                metadata.is_file(),
                "existing thought path is not a regular file"
            );
            Ok(true)
        }
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error).context("check thought path"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dotenv_reads_quoted_token_and_hides_malformed_input() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join(".env");
        fs::write(
            &path,
            "UNRELATED=value\nTELEGRAM_BOT_TOKEN='123:test-token'\n",
        )?;
        assert_eq!(token_from_dotenv(&path)?, "123:test-token");
        fs::write(&path, "TELEGRAM_BOT_TOKEN='123:test-token\n")?;
        assert_eq!(
            format!("{:#}", token_from_dotenv(&path).unwrap_err()),
            "could not parse .env"
        );
        Ok(())
    }

    #[test]
    fn failed_capture_can_retry_and_saved_capture_is_idempotent() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let filename = "2026-01-01 Telegram voice memo 42-7.md";
        let sent_at = 1_767_225_600;
        let path = directory.path().join(filename);
        assert!(
            save_thought(
                directory.path(),
                42,
                7,
                sent_at,
                || anyhow::bail!("Hex failed"),
                |_, _, _| None
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(directory.path())?.count(), 0);
        let transcript = "  Remember: \"the raw words\".\n\n  Second paragraph.\n";
        assert_eq!(
            save_thought(
                directory.path(),
                42,
                7,
                sent_at,
                || Ok(transcript.to_owned()),
                |_, _, _| None
            )?,
            filename
        );
        assert_eq!(
            save_thought(
                directory.path(),
                42,
                7,
                sent_at,
                || panic!("duplicate sent to Hex"),
                |_, _, _| None
            )?,
            filename
        );
        assert_eq!(
            fs::read_to_string(path)?,
            format!(
                "---\ndate: 2026-01-01\ndescription: \"Remember: \\\"the raw words\\\". Second paragraph.\"\n---\n\n# 2026-01-01 Telegram voice memo 7\n\n{transcript}"
            )
        );
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn legacy_capture_is_reused_and_description_is_bounded() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let filename = "Telegram voice memo 42-7.md";
        let path = directory.path().join(filename);
        fs::write(&path, "Old transcript")?;
        assert_eq!(
            save_thought(
                directory.path(),
                42,
                7,
                1_767_225_600,
                || panic!("legacy duplicate sent to Hex"),
                |_, _, _| None
            )?,
            filename
        );
        assert_eq!(fs::read_dir(directory.path())?.count(), 1);
        assert_eq!(fs::read_to_string(path)?, "Old transcript");
        assert_eq!(
            transcript_description(&"é".repeat(161)),
            format!("{}…", "é".repeat(160))
        );
        Ok(())
    }

    #[test]
    fn enriched_notes_keep_the_transcript_and_reuse_their_names_on_retry() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let sent_at = 1_767_225_600;
        let transcript = "  Keep these words exactly.\n\n";
        let edit_note = |transcript: &str, date: &str, source: &str| {
            Some(grok::EditedNote {
                stem: format!("{date}_water-the-tomatoes"),
                markdown: format!(
                    "---\ndate: {date}\ntelegram_message: {source}\ntitle: \"Water the tomatoes!\"\ndescription: \"A reminder to water the tomatoes.\"\n---\n\n# {date} Water the tomatoes!\n\n{transcript}"
                ),
            })
        };
        let first = save_thought(
            directory.path(),
            42,
            7,
            sent_at,
            || Ok(transcript.to_owned()),
            edit_note,
        )?;
        let second = save_thought(
            directory.path(),
            42,
            8,
            sent_at,
            || Ok(transcript.to_owned()),
            edit_note,
        )?;
        assert_eq!(first, "2026-01-01_water-the-tomatoes.md");
        assert_eq!(second, "2026-01-01_water-the-tomatoes-2.md");
        let saved = fs::read_to_string(directory.path().join(&first))?;
        assert!(saved.contains("date: 2026-01-01\ntelegram_message: 42-7\ntitle: \"Water the tomatoes!\"\ndescription: \"A reminder to water the tomatoes.\""));
        assert!(saved.ends_with(&format!("\n\n{transcript}")));
        assert_eq!(
            save_thought(
                directory.path(),
                42,
                8,
                sent_at,
                || panic!("duplicate sent to Hex"),
                |_, _, _| panic!("duplicate sent to Grok")
            )?,
            second
        );
        assert_eq!(fs::read_dir(directory.path())?.count(), 2);
        Ok(())
    }
}

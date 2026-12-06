use std::io::{self, Read};
use std::time::Duration;

use anyhow::{Context, Result, ensure};
use reqwest::blocking::{Client, Response};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tempfile::NamedTempFile;

const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;

pub struct Telegram {
    client: Client,
    base: String,
    token: String,
}

#[derive(Deserialize)]
pub struct Update {
    pub update_id: i64,
    pub message: Option<Message>,
}

#[derive(Deserialize)]
pub struct Message {
    pub message_id: i64,
    pub date: i64,
    pub chat: Chat,
    pub from: Option<User>,
    pub voice: Option<Voice>,
}

#[derive(Deserialize)]
pub struct Chat {
    pub id: i64,
    #[serde(rename = "type")]
    pub kind: String,
}

#[derive(Deserialize)]
pub struct User {
    pub id: i64,
}

#[derive(Deserialize)]
pub struct Voice {
    file_id: String,
}

#[derive(Deserialize)]
struct ApiResult<T> {
    ok: bool,
    result: Option<T>,
}

#[derive(Deserialize)]
struct RemoteFile {
    file_path: Option<String>,
}

impl Telegram {
    pub fn new(base: &str, token: String) -> Result<Self> {
        let client = Client::builder()
            .connect_timeout(Duration::from_secs(10))
            .timeout(Duration::from_secs(60))
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self {
            client,
            base: base.to_owned(),
            token,
        })
    }

    pub fn updates(&self, offset: i64) -> Result<Vec<Update>> {
        self.call(
            "getUpdates",
            json!({"offset": offset, "timeout": 25, "allowed_updates": ["message"]}),
        )
    }

    pub fn download(&self, voice: &Voice) -> Result<NamedTempFile> {
        let file: RemoteFile = self.call("getFile", json!({"file_id": voice.file_id}))?;
        let path = file
            .file_path
            .context("Telegram did not return a file path")?;
        ensure!(
            path.split('/').all(|part| {
                !matches!(part, "" | "." | "..")
                    && part
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
            }),
            "Telegram returned an invalid file path"
        );

        let url = format!("{}/file/bot{}/{}", self.base, self.token, path);
        let response =
            checked(self.client.get(url).send()).context("download Telegram voice memo")?;
        let mut audio = tempfile::Builder::new().suffix(".ogg").tempfile()?;
        let bytes =
            io::copy(&mut response.take(MAX_FILE_BYTES + 1), &mut audio).map_err(|error| {
                anyhow::anyhow!("copy Telegram audio to temporary file ({:?})", error.kind())
            })?;
        ensure!(bytes <= MAX_FILE_BYTES, "Telegram voice memo exceeds 20 MB");
        Ok(audio)
    }

    pub fn notify(&self, chat_id: i64, message_id: i64, text: String) -> Result<()> {
        self.call::<Value>(
            "sendMessage",
            json!({
                "chat_id": chat_id,
                "text": text,
                "reply_parameters": {"message_id": message_id, "allow_sending_without_reply": true},
            }),
        )?;
        Ok(())
    }

    fn call<T: DeserializeOwned>(&self, method: &str, body: Value) -> Result<T> {
        let url = format!("{}/bot{}/{}", self.base, self.token, method);
        let response = checked(self.client.post(url).json(&body).send())
            .with_context(|| format!("Telegram {method}"))?;
        let response: ApiResult<T> = response
            .json()
            .map_err(reqwest::Error::without_url)
            .with_context(|| format!("decode Telegram {method} response"))?;
        ensure!(response.ok, "Telegram rejected {method}");
        response.result.context("Telegram response has no result")
    }
}

fn checked(response: reqwest::Result<Response>) -> reqwest::Result<Response> {
    // Telegram embeds the bot token in every request URL.
    response
        .and_then(Response::error_for_status)
        .map_err(reqwest::Error::without_url)
}

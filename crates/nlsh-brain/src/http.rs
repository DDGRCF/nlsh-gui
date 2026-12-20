use crate::{InferenceBackend, SummaryOutcome};
use anyhow::{ensure, Context, Result};
use nlsh_core::{
    system_prompt_full, EnvSnapshot, ModelIntent, panel_grammar, SUMMARIZE_SYSTEM_PROMPT,
};
use nlsh_policy::ToolEntry;
use reqwest::blocking::Client;
use serde_json::json;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

pub(crate) struct HttpEngine {
    url: String,
    client: Option<Client>,
    env: String,
    max_tokens: usize,
}

impl HttpEngine {
    pub fn new(port: u16, max_tokens: usize) -> Self {
        Self {
            url: format!("http://127.0.0.1:{port}/v1/chat/completions"),
            client: None,
            env: String::new(),
            max_tokens,
        }
    }

    fn chat(&mut self, system: &str, prompt: &str, intent: bool) -> Result<String> {
        // Chat API 自行套用模板。只移除本项目追加的固定结尾。
        let user = prompt
            .strip_suffix("<|im_end|>\n<|im_start|>assistant\n")
            .context("推理输入缺少模板结尾")?;
        let mut body = json!({
            "model": "default", "temperature": 0, "stream": false,
            "max_tokens": if intent { self.max_tokens } else { 32 },
            "chat_template_kwargs": {"enable_thinking": false},
            "messages": [{"role":"system","content":system},{"role":"user","content":user}]
        });
        if intent {
            body["grammar"] = json!(panel_grammar());
        }
        // 在 BrainHandle 的工作线程创建阻塞客户端，避免嵌套 Tokio runtime。
        if self.client.is_none() {
            self.client = Some(
                Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .connect_timeout(Duration::from_secs(1))
                    .build()?,
            );
        }
        let response = self
            .client
            .as_ref()
            .unwrap()
            .post(&self.url)
            .timeout(Duration::from_millis(if intent { 5000 } else { 1000 }))
            .json(&body)
            .send()
            .with_context(|| format!("本地推理请求失败，请检查 {}", self.url))?
            .error_for_status()?;
        ensure!(response.status().is_success(), "推理服务拒绝请求");
        let reply: serde_json::Value = serde_json::from_reader(response.take(65536))?;
        let choice = &reply["choices"][0];
        ensure!(choice["finish_reason"] == "stop", "推理未正常完成");
        let text = choice["message"]["content"]
            .as_str()
            .context("推理响应缺少正文")?;
        Ok(text.trim().to_owned())
    }
}

impl InferenceBackend for HttpEngine {
    fn update_env_prefix(&mut self, prefix: &str, _: &EnvSnapshot) -> Result<()> {
        self.env = prefix.to_owned();
        Ok(())
    }

    fn infer_intent(&mut self, turn: &str, _: &[ToolEntry], _: &str) -> Result<ModelIntent> {
        let prompt = format!("{}{turn}", self.env);
        let text = self.chat(&system_prompt_full(), &prompt, true)?;
        let intent: ModelIntent =
            serde_json::from_str(&text).context("模型未返回单个 JSON 动作")?;
        intent.validate()?;
        Ok(intent)
    }

    fn summarize_pane(&mut self, prompt: &str, pending: &AtomicBool) -> Result<SummaryOutcome> {
        if pending.load(Ordering::Acquire) {
            return Ok(SummaryOutcome::Preempted);
        }
        let text = self.chat(SUMMARIZE_SYSTEM_PROMPT, prompt, false)?;
        if pending.load(Ordering::Acquire) {
            return Ok(SummaryOutcome::Preempted);
        }
        Ok(SummaryOutcome::Ready(text))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::build_turn_input;
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    #[test]
    fn chat_roundtrip_preserves_context_and_checks_actions() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut engine = HttpEngine::new(listener.local_addr().unwrap().port(), 128);
        let server = std::thread::spawn(move || {
            for (reason, content) in [
                ("stop", r#"{"act":"EXEC","pane":"cur","cmd":"ls"}"#),
                ("length", r#"{"act":"IGNORE"}"#),
                ("stop", r#"{"act":"EXEC","pane":"bad","cmd":"ls"}"#),
                ("stop", r#"说明 {"act":"IGNORE"}"#),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut lines = reader.by_ref().lines();
                assert_eq!(
                    lines.next().unwrap().unwrap(),
                    "POST /v1/chat/completions HTTP/1.1"
                );
                let mut len = 0;
                for line in lines {
                    let line = line.unwrap().to_lowercase();
                    if line.is_empty() {
                        break;
                    }
                    if let Some(n) = line.strip_prefix("content-length: ") {
                        len = n.parse().unwrap();
                    }
                }
                let payload: serde_json::Value = serde_json::from_reader(reader.take(len)).unwrap();
                assert_eq!(payload["grammar"], panel_grammar());
                assert_eq!(
                    payload["messages"][1]["content"],
                    "PWD:/tmp\nTOOLS: none\nIN:列目录\n /no_think"
                );
                let reply =
                    json!({"choices":[{"finish_reason":reason,"message":{"content":content}}]})
                        .to_string();
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{}",
                    reply.len(),
                    reply
                )
                .unwrap();
            }
        });
        engine
            .update_env_prefix("PWD:/tmp\n", &EnvSnapshot::default())
            .unwrap();
        let turn = build_turn_input(&[], "列目录", None);
        let mut infer = || engine.infer_intent(&turn, &[], "列目录");
        assert!(matches!(infer().unwrap(), ModelIntent::Exec { cmd, .. } if cmd == "ls"));
        for _ in 0..3 {
            assert!(infer().is_err());
        }
        server.join().unwrap();
    }
}

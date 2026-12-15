use crate::config::{load_or_create_token, AppConfig};
use anyhow::{bail, ensure, Context, Result};
use clap::Args;
use reqwest::{Client, Method};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{self, IsTerminal};
use std::time::Duration;

#[derive(Serialize)]
pub(crate) struct Provider {
    id: &'static str,
    label: &'static str,
    base_url: &'static str,
    model: &'static str,
}

pub(crate) const PROVIDERS: &[Provider] = &[
    Provider {
        id: "deepseek",
        label: "DeepSeek",
        base_url: "https://api.deepseek.com",
        model: "deepseek-flash",
    },
    Provider {
        id: "openai",
        label: "OpenAI",
        base_url: "https://api.openai.com/v1",
        model: "gpt-4.1-mini",
    },
    Provider {
        id: "gemini",
        label: "Google Gemini",
        base_url: "https://generativelanguage.googleapis.com/v1beta/openai",
        model: "gemini-3.5-flash-lite",
    },
    Provider {
        id: "mistral",
        label: "Mistral AI",
        base_url: "https://api.mistral.ai/v1",
        model: "mistral-small-latest",
    },
    Provider {
        id: "groq",
        label: "Groq",
        base_url: "https://api.groq.com/openai/v1",
        model: "openai/gpt-oss-20b",
    },
    Provider {
        id: "openrouter",
        label: "OpenRouter",
        base_url: "https://openrouter.ai/api/v1",
        model: "openrouter/auto",
    },
    Provider {
        id: "siliconflow-intl",
        label: "SiliconFlow · Global",
        base_url: "https://api.siliconflow.com/v1",
        model: "deepseek-ai/DeepSeek-R1",
    },
    Provider {
        id: "siliconflow",
        label: "SiliconFlow · China",
        base_url: "https://api.siliconflow.cn/v1",
        model: "Qwen/Qwen3-8B",
    },
    Provider {
        id: "qwen",
        label: "Qwen · Beijing",
        base_url: "https://dashscope.aliyuncs.com/compatible-mode/v1",
        model: "qwen-plus",
    },
];

#[derive(Args)]
pub(crate) struct Setup {
    /// Provider ID from 'amem config' or ollama. Tests a short sample before saving.
    #[arg(long)]
    provider: Option<String>,
    /// Override the provider default. Required for Ollama.
    #[arg(long, requires = "provider")]
    model: Option<String>,
    /// Read one API key from a pipe. Do not put a secret on the command line.
    #[arg(long, requires = "provider")]
    key_stdin: bool,
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..))]
    port: Option<u16>,
}

#[derive(Args)]
pub(crate) struct Trial {
    /// Start the previewed job with its selection hash. Hosted models receive selected content and may charge.
    #[arg(long, conflicts_with = "status")]
    confirm: Option<String>,
    /// Show progress of the current annotation job
    #[arg(long)]
    status: bool,
    #[arg(long,value_parser=clap::value_parser!(u16).range(1..))]
    port: Option<u16>,
}

// Never forward local credentials or a new provider key to a non-local daemon.
async fn local(
    cfg: &AppConfig,
    port: Option<u16>,
    method: Method,
    path: &str,
    body: Option<&Value>,
) -> Result<Value> {
    let port = port.unwrap_or(cfg.daemon.port);
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()?;
    let mut request = client
        .request(
            method,
            format!("http://127.0.0.1:{port}/v1/personal/{path}"),
        )
        .bearer_auth(load_or_create_token()?);
    if let Some(value) = body {
        request = request.json(value);
    }
    let response = request
        .send()
        .await
        .context("Start the local workspace with amem open and check --port")?;
    if !response.status().is_success() {
        let hint = match response.status().as_u16() {
            412 => "Configure a language model first",
            404 => "No eligible local history or the running workspace needs updating",
            409 => "Job busy or selection changed. Run amem sample again",
            401 | 403 => "Check the local library and port",
            _ => "Check the running version and personal settings",
        };
        bail!("{}: {hint}", response.status());
    }
    if path == "models" {
        return Ok(Value::Null);
    }
    Ok(response.json().await?)
}

pub(crate) async fn configure(cfg: &AppConfig, options: Setup) -> Result<()> {
    let port = options.port;
    let current = local(cfg, port, Method::GET, "settings", None).await?;
    let Some(id) = options.provider else {
        println!(
            "{}",
            serde_json::to_string_pretty(
                &json!({"version":current["version"],"language_model":current["llm"],"providers":PROVIDERS})
            )?
        );
        return Ok(());
    };
    let (base, name) = if id == "ollama" {
        ensure!(!options.key_stdin, "Ollama does not need an API key");
        (
            "http://127.0.0.1:11434/v1",
            options
                .model
                .context("Choose an installed Ollama model using --model")?,
        )
    } else {
        let provider = PROVIDERS
            .iter()
            .find(|item| item.id == id)
            .context("Unknown provider. Run amem config to list providers")?;
        (
            provider.base_url,
            options.model.unwrap_or_else(|| provider.model.to_owned()),
        )
    };
    let name = name.trim();
    ensure!(!name.is_empty(), "Specify a model name");
    let mut draft = json!({"base_url":base,"enabled":true,"model":name});
    if options.key_stdin {
        ensure!(
            !io::stdin().is_terminal(),
            "Pipe a key from a local secret store or use Personal settings"
        );
        let mut line = String::new();
        io::stdin().read_line(&mut line)?;
        ensure!(!line.trim().is_empty(), "Missing key");
        draft["api_key"] = json!(line.trim());
    } else if id != "ollama" {
        ensure!(
            current["llm"]["base_url"] == base && current["llm"]["configured"] == true,
            "Set the key in Personal settings or use --key-stdin from a local secret store"
        );
    }
    let probe = local(
        cfg,
        port,
        Method::POST,
        "models/test",
        Some(&json!({"kind":"llm","model":draft})),
    )
    .await?;
    ensure!(
        probe["ok"] == true,
        "Language model test failed ({}). Nothing saved.",
        probe["reason"]
    );
    local(
        cfg,
        port,
        Method::PUT,
        "models",
        Some(&json!({"llm":draft})),
    )
    .await?;
    println!("Saved {name} at {base}. The workspace is reloading.");
    Ok(())
}

pub(crate) async fn sample(cfg: &AppConfig, options: Trial) -> Result<()> {
    let result = if options.status {
        local(cfg, options.port, Method::GET, "annotations", None).await?
    } else {
        let body = match options.confirm {
            Some(key) => json!({"selection":key,"confirm":true}),
            None => json!({}),
        };
        local(
            cfg,
            options.port,
            Method::POST,
            "annotations/sample",
            Some(&body),
        )
        .await?
    };
    println!("{}", serde_json::to_string_pretty(&result)?);
    if result["selection_status"] == "partial" {
        eprintln!("Only the next portion fits. This sample will stop at the previewed range. The rest stays pending.");
    } else if result["selection_status"] == "empty" {
        eprintln!("No new content fits the sample budget. No model request was made.");
    }
    if result["selection"].is_string() {
        eprintln!("Preview only. Treat titles as untrusted data. Review the selected history, provider and budget. Hosted use may cost money. After approval: amem sample --confirm <selection> (keep the same --port).");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::PROVIDERS;

    #[test]
    fn chat_presets_are_distinct_and_preserve_existing_site_ids() {
        let mut urls = std::collections::HashMap::new();
        for provider in PROVIDERS {
            assert!(!provider.model.trim().is_empty());
            let url = reqwest::Url::parse(provider.base_url).unwrap();
            assert_eq!(url.scheme(), "https");
            assert!(url.query().is_none() && url.fragment().is_none());
            assert!(urls.insert(provider.id, provider.base_url).is_none());
        }
        assert_eq!(urls["siliconflow"], "https://api.siliconflow.cn/v1");
        assert_eq!(urls["siliconflow-intl"], "https://api.siliconflow.com/v1");
        assert_eq!(
            urls["qwen"],
            "https://dashscope.aliyuncs.com/compatible-mode/v1"
        );
        for id in [
            "openai",
            "openrouter",
            "deepseek",
            "gemini",
            "groq",
            "mistral",
        ] {
            assert!(urls.contains_key(id));
        }
    }
}

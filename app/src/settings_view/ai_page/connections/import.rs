//! Project only static, user-reviewed model metadata into new BYOK connections.
use std::collections::{HashMap, HashSet};
use std::fs::OpenOptions;
use std::io::Read;
use std::path::Path;

use serde_json::Value;
use url::Url;

use crate::settings::{CustomApiType, CustomProviderConfig};

const MAX_BYTES: u64 = 1024 * 1024;
const MAX_MODELS: usize = 256;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Pi,
    Omp,
    OpenCode,
}

impl Source {
    fn label(self) -> &'static str {
        match self {
            Self::Pi => "Pi",
            Self::Omp => "Oh My Pi",
            Self::OpenCode => "OpenCode",
        }
    }

    fn prefix(self) -> &'static str {
        match self {
            Self::Pi => "pi",
            Self::Omp => "omp",
            Self::OpenCode => "opencode",
        }
    }
}

pub(super) struct Candidate {
    pub source: &'static str,
    pub config: CustomProviderConfig,
    pub selected: HashSet<usize>,
}

#[derive(Default)]
pub(super) struct Preview {
    pub candidates: Vec<Candidate>,
    pub notices: Vec<String>,
    skipped: usize,
    count: usize,
}

fn read(home: &Path, relative: &str) -> Result<Option<Vec<u8>>, &'static str> {
    let mut path = home.to_owned();
    for component in relative.split('/') {
        path.push(component);
        match path.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => return Err("Cannot inspect the settings file."),
            Ok(meta) if meta.is_symlink() => return Err("Skipped a symbolic link."),
            Ok(_) => {}
        }
    }
    let invalid = "Expected a regular file up to 1 MiB.";
    let meta = path.metadata().map_err(|_| invalid)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(invalid);
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .map_err(|_| "Cannot open the settings file.")?;
    if !file.metadata().map_err(|_| invalid)?.is_file() {
        return Err(invalid);
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| invalid)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid);
    }
    Ok(Some(bytes))
}

fn endpoint(raw: &str) -> Option<String> {
    if raw.len() > 512
        || !raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b":/._-[]".contains(&b))
    {
        return None;
    }
    let url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https")
        || !url.has_host()
        || !raw.contains("://")
        || url
            .path()
            .split('/')
            .any(|part| part.len() > 64 || part.starts_with("sk-"))
    {
        return None;
    }
    let base = url.as_str().trim_end_matches('/');
    if ["/chat/completions", "/responses", "/messages"]
        .iter()
        .any(|suffix| base.ends_with(suffix))
    {
        return None;
    }
    Some(base.to_owned())
}

fn protocol(api: &str) -> Option<CustomApiType> {
    match api {
        "openai-completions" | "@ai-sdk/openai-compatible" => Some(CustomApiType::OpenAiCompatible),
        "openai-responses" | "@ai-sdk/openai" => Some(CustomApiType::OpenAiResponses),
        "anthropic-messages" | "@ai-sdk/anthropic" => Some(CustomApiType::AnthropicMessages),
        _ => None,
    }
}

impl Preview {
    fn parse(&mut self, source: Source, data: &[u8]) -> Result<(), &'static str> {
        let doc: Value = match source {
            Source::Omp => serde_yaml::from_slice(data).map_err(|_| "Cannot parse YAML.")?,
            _ => serde_json::from_slice(data).map_err(|_| "Cannot parse JSON.")?,
        };
        let open_code = source == Source::OpenCode;
        let providers = doc[if open_code { "provider" } else { "providers" }]
            .as_object()
            .ok_or("No provider map.")?;
        let before = self.count;
        for (name, entry) in providers {
            let raw = if open_code {
                &entry["options"]["baseURL"]
            } else {
                &entry["baseUrl"]
            };
            let Some(url) = raw.as_str().and_then(endpoint) else {
                self.skipped += 1;
                continue;
            };
            if name.is_empty()
                || name.len() > 64
                || !name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
            {
                self.skipped += 1;
                continue;
            }
            if open_code && let Some(models) = entry["models"].as_object() {
                for (id, model) in models {
                    let api = model.pointer("/provider/npm").unwrap_or(&entry["npm"]);
                    let id = model.get("id").map_or(Some(id.as_str()), Value::as_str);
                    self.add(source, name, &url, api, id);
                }
            } else if !open_code && let Some(models) = entry["models"].as_array() {
                for model in models {
                    let api = model.get("api").unwrap_or(&entry["api"]);
                    self.add(source, name, &url, api, model["id"].as_str());
                }
            } else {
                self.skipped += 1;
            }
        }
        if self.count == before {
            return Err("No compatible explicit models.");
        }
        Ok(())
    }

    fn add(&mut self, source: Source, name: &str, url: &str, api: &Value, id: Option<&str>) {
        let (Some(api_type), Some(id)) = (api.as_str().and_then(protocol), id) else {
            self.skipped += 1;
            return;
        };
        if self.count >= MAX_MODELS
            || id.is_empty()
            || id.len() > 192
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-/:@+".contains(&b))
        {
            self.skipped += 1;
            return;
        }
        // The Pi clients append /v1/messages. Warp appends only /messages.
        let url = if api_type == CustomApiType::AnthropicMessages
            && source != Source::OpenCode
            && !url.ends_with("/v1")
        {
            format!("{url}/v1")
        } else {
            url.to_owned()
        };
        let name = format!("{}-{name}", source.prefix());
        let index = self
            .candidates
            .iter()
            .position(|c| {
                c.config.name == name && c.config.base_url == url && c.config.api_type == api_type
            })
            .unwrap_or_else(|| {
                self.candidates.push(Candidate {
                    source: source.label(),
                    config: CustomProviderConfig {
                        name,
                        api_type,
                        base_url: url,
                        ..Default::default()
                    },
                    selected: HashSet::new(),
                });
                self.candidates.len() - 1
            });
        let models = &mut self.candidates[index].config.models;
        if !models.iter().any(|m| m == id) {
            models.push(id.to_owned());
            self.count += 1;
        }
    }

    pub fn scan() -> Self {
        let mut preview = Self::default();
        let Some(home) = dirs::home_dir() else {
            preview
                .notices
                .push("Cannot find the home directory.".into());
            return preview;
        };
        for (source, paths) in [
            (Source::Pi, &[".pi/agent/models.json"][..]),
            (
                Source::Omp,
                &[".omp/agent/models.yml", ".omp/agent/models.yaml"][..],
            ),
            (Source::OpenCode, &[".config/opencode/opencode.json"][..]),
        ] {
            let mut result = Err("No settings file.");
            for path in paths {
                result = match read(&home, path) {
                    Ok(None) => continue,
                    Ok(Some(data)) => preview.parse(source, &data),
                    Err(message) => Err(message),
                };
                break;
            }
            if let Err(message) = result {
                preview
                    .notices
                    .push(format!("{} — {message}", source.label()));
            }
        }
        if preview.skipped > 0 {
            preview.notices.push(format!(
                "Skipped {} unsupported entries or entries beyond the {MAX_MODELS}-model limit.",
                preview.skipped
            ));
        }
        preview
    }

    // Allocate names before review. Recheck them at commit without silently changing the preview.
    pub fn prepare(&mut self, live: &[CustomProviderConfig], keys: &HashMap<String, String>) {
        let mut names: HashSet<_> = live
            .iter()
            .map(|p| p.name.clone())
            .chain(keys.keys().cloned())
            .collect();
        let mut seen = HashSet::new();
        let mut duplicates = 0;
        for candidate in &mut self.candidates {
            let config = &mut candidate.config;
            config.models.retain(|model| {
                let fresh = !live.iter().any(|p| {
                    p.api_type == config.api_type
                        && p.base_url.trim_end_matches('/') == config.base_url
                        && p.models.contains(model)
                }) && seen.insert((
                    config.base_url.clone(),
                    config.api_type.display_name(),
                    model.clone(),
                ));
                if !fresh {
                    duplicates += 1;
                }
                fresh
            });
            let base = &config.name;
            if !names.insert(base.clone()) {
                config.name = (2..)
                    .map(|i| format!("{base}-{i}"))
                    .find(|name| names.insert(name.clone()))
                    .unwrap();
            }
        }
        self.candidates.retain(|c| !c.config.models.is_empty());
        if duplicates > 0 {
            self.notices
                .push(format!("Skipped {duplicates} duplicate models."));
        }
    }

    pub fn selection(
        &self,
        live: &[CustomProviderConfig],
        keys: &HashMap<String, String>,
    ) -> Result<Vec<CustomProviderConfig>, &'static str> {
        let mut result = live.to_vec();
        for candidate in &self.candidates {
            let mut config = candidate.config.clone();
            config.models = config
                .models
                .into_iter()
                .enumerate()
                .filter_map(|(i, id)| candidate.selected.contains(&i).then_some(id))
                .collect();
            if config.models.is_empty() {
                continue;
            }
            if keys.contains_key(&config.name)
                || result.iter().any(|p| {
                    p.name == config.name
                        || (p.api_type == config.api_type
                            && p.base_url.trim_end_matches('/') == config.base_url
                            && p.models.iter().any(|id| config.models.contains(id)))
                })
            {
                return Err("A provider or key changed. Scan again to review the new list.");
            }
            result.push(config);
        }
        if result.len() == live.len() {
            return Err("Select at least one model.");
        }
        Ok(result)
    }
}

#[cfg(test)]
#[path = "import_tests.rs"]
mod tests;

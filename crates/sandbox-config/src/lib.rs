//! `sandbox.toml` schema. Secrets are only ever *references* (`env:NAME`,
//! `keychain:service`), so a config is safe to commit and share.
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// Prebuilt template (see `templates/`): its image and defaults are merged under this file.
    pub template: Option<String>,
    pub name: String,
    /// OCI image run inside the micro-VM.
    pub image: String,
    pub cpus: Option<u32>,
    /// e.g. "4G"
    pub memory: Option<String>,
    /// Command to run; empty means the image default.
    #[serde(default)]
    pub command: Vec<String>,
    /// Working directory in the guest (default: first repo's path, else /work).
    pub workdir: Option<String>,
    /// Non-secret environment for the guest.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub repos: Vec<Repo>,
    #[serde(default)]
    pub network: Network,
    #[serde(default)]
    pub credentials: Vec<Credential>,
    /// Guest directories whose contents survive across runs, stored under
    /// `<data>/<name>/state/` (see README, "Where files live"). A mount hides what the image has at that path.
    #[serde(default)]
    pub persist: Vec<String>,
    /// `HOST:GUEST` ports, published on 127.0.0.1 only.
    #[serde(default)]
    pub publish: Vec<String>,
}

pub struct Template {
    pub name: &'static str,
    /// Build context files (always includes `Dockerfile`).
    pub files: &'static [(&'static str, &'static str)],
}

macro_rules! template {
    ($n:literal) => {
        Template {
            name: $n,
            files: &[
                ("Dockerfile", include_str!(concat!("../../../templates/", $n, "/Dockerfile"))),
                ("entrypoint.sh", include_str!(concat!("../../../templates/", $n, "/entrypoint.sh"))),
                ("template.toml", include_str!(concat!("../../../templates/", $n, "/template.toml"))),
            ],
        }
    };
}

pub const TEMPLATES: &[Template] = &[template!("claude"), template!("pi"), template!("omp"), template!("paseo"), template!("openclaw"), template!("hermes"), template!("paperclip")];

impl Template {
    pub fn get(name: &str) -> Option<&'static Template> {
        TEMPLATES.iter().find(|k| k.name == name)
    }
    pub fn defaults(&self) -> &'static str {
        self.files.iter().find(|f| f.0 == "template.toml").map_or("", |f| f.1)
    }
    pub fn image(&self) -> String {
        format!("sandbox-template-{}:latest", self.name)
    }
}

/// Tables merge (user wins); lists concatenate except `command`, which the user replaces.
fn merge(base: &mut toml::Table, over: toml::Table) {
    for (k, v) in over {
        match (base.get_mut(&k), v) {
            (Some(toml::Value::Table(b)), toml::Value::Table(o)) => merge(b, o),
            (Some(toml::Value::Array(b)), toml::Value::Array(o)) if k != "command" => b.extend(o),
            (_, v) => {
                base.insert(k, v);
            }
        }
    }
}

/// Cloned on the host (host git credentials never enter the VM), then mounted.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Repo {
    pub url: String,
    #[serde(rename = "ref")]
    pub git_ref: Option<String>,
    /// Directory name under /work (default: repo name).
    pub path: Option<String>,
}

impl Repo {
    pub fn dir_name(&self) -> String {
        self.path.clone().unwrap_or_else(|| {
            let last = self.url.trim_end_matches('/').rsplit(['/', ':']).next().unwrap_or("repo");
            last.trim_end_matches(".git").to_string()
        })
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    /// Host patterns: `example.com`, `*.example.com` (subdomains only), `host:port`.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Block rules; they override `allow`.
    #[serde(default)]
    pub block: Vec<BlockRule>,
    /// Use this existing `container network` instead of a fresh per-sandbox `--internal` one (weakens egress isolation).
    pub attach: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BlockRule {
    pub host: String,
    pub method: Option<String>,
    pub path_prefix: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credential {
    /// Host pattern the secret may be sent to (must also be in `allow`).
    pub host: String,
    pub header: String,
    /// Prepended to the secret, e.g. "Bearer ".
    #[serde(default)]
    pub prefix: String,
    /// `env:NAME` or `keychain:service`, resolved on the host.
    pub source: String,
    /// Guest env var set to a dummy value so SDKs start.
    pub placeholder_env: Option<String>,
    /// Skip (no placeholder, no injection) when the host has no such secret.
    #[serde(default)]
    pub optional: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("reading config: {0}")]
    Io(#[from] std::io::Error),
    #[error("parsing config: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("invalid config: {0}")]
    Invalid(String),
}

pub const PLACEHOLDER: &str = "sandbox-placeholder";

impl Config {
    pub fn load(path: &Path) -> Result<Self, Error> {
        Self::parse(&std::fs::read_to_string(path)?)
    }

    pub fn parse(s: &str) -> Result<Self, Error> {
        let mut user: toml::Table = toml::from_str(s)?;
        if let Some(toml::Value::String(k)) = user.get("template").cloned() {
            let template = Template::get(&k).ok_or_else(|| Error::Invalid(format!("unknown template {k:?}")))?;
            let mut base: toml::Table = toml::from_str(template.defaults())?;
            base.insert("name".into(), k.into());
            base.insert("image".into(), template.image().into());
            merge(&mut base, user);
            user = base;
        }
        let c: Config = toml::Value::Table(user).try_into()?;
        c.validate()?;
        Ok(c)
    }

    fn validate(&self) -> Result<(), Error> {
        let bad = |m: String| Err(Error::Invalid(m));
        if self.name.is_empty() || !self.name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return bad(format!("name {:?} must be [A-Za-z0-9_-]+", self.name));
        }
        for c in &self.credentials {
            let ok = c.source.strip_prefix("env:").or_else(|| c.source.strip_prefix("keychain:"));
            if ok.is_none_or(str::is_empty) {
                return bad(format!(
                    "credential for {}: source must be `env:NAME` or `keychain:service` (inline secrets are not allowed)",
                    c.host
                ));
            }
            if !self.network.allow.iter().any(|p| p.eq_ignore_ascii_case(&c.host)) {
                return bad(format!("credential host {} must be listed verbatim in network.allow", c.host));
            }
        }
        for p in &self.persist {
            if !p.starts_with('/') || p.contains("..") {
                return bad(format!("persist path {p:?} must be absolute"));
            }
        }
        for p in &self.publish {
            if !p.split(':').all(|x| !x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())) || p.split(':').count() != 2 {
                return bad(format!("publish {p:?} must be HOST:GUEST ports"));
            }
        }
        for r in &self.repos {
            let userinfo = r.url.split_once("://").and_then(|(_, rest)| rest.split('/').next()?.split_once('@')).map(|(u, _)| u);
            if userinfo.is_some_and(|u| u.contains(':')) {
                return bad(format!("repo url {} embeds credentials", r.url));
            }
            let d = r.dir_name();
            if d.is_empty() || d.contains("..") || d.contains('/') {
                return bad(format!("repo path {d:?} is invalid"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Which credentials a sandbox may use is the user's choice, so no template may ship any (or allow a provider).
    #[test]
    fn templates_ship_no_credentials_or_provider_hosts() {
        for k in TEMPLATES {
            let c = Config::parse(&format!("template='{}'", k.name)).unwrap_or_else(|e| panic!("{}: {e}", k.name));
            assert!(c.credentials.is_empty(), "{} ships credentials", k.name);
            assert!(c.network.allow.iter().all(|h| !h.contains("anthropic") && !h.contains("openrouter")), "{} allows a provider", k.name);
            assert!(c.env.keys().all(|e| !e.starts_with("ANTHROPIC") && !e.starts_with("CLAUDE") && !e.starts_with("OPENROUTER")), "{}", k.name);
            assert!(!c.persist.is_empty(), "{} has no persisted state", k.name);
        }
    }

    #[test]
    fn user_config_overrides_template() {
        let c = Config::parse("template='pi'\nname='mine'\ncommand=['x']\n[network]\nallow=['example.com']").unwrap();
        assert_eq!(c.name, "mine");
        assert_eq!(c.command, ["x"]);
        assert!(c.network.allow == ["example.com"]);
    }

    const BASE: &str = "name='a'\nimage='alpine'\n";

    #[test]
    fn parses_full_config() {
        let c = Config::parse(&format!(
            "{BASE}
[network]
allow=['api.x.com']
[[credentials]]
host='api.x.com'
header='x-api-key'
source='env:KEY'
[[repos]]
url='https://github.com/o/r.git'"
        ))
        .unwrap();
        assert_eq!(c.repos[0].dir_name(), "r");
    }

    #[test]
    fn rejects_inline_secret() {
        let e = Config::parse(&format!(
            "{BASE}[network]\nallow=['a.com']\n[[credentials]]\nhost='a.com'\nheader='h'\nsource='sk-live-123'"
        ));
        assert!(e.is_err());
    }

    #[test]
    fn rejects_credential_host_not_allowed() {
        let e = Config::parse(&format!("{BASE}[[credentials]]\nhost='a.com'\nheader='h'\nsource='env:K'"));
        assert!(e.is_err());
    }

    #[test]
    fn rejects_token_in_repo_url() {
        let e = Config::parse(&format!("{BASE}[[repos]]\nurl='https://user:tok@github.com/o/r.git'"));
        assert!(e.is_err());
    }

    #[test]
    fn rejects_unknown_fields_and_bad_name() {
        assert!(Config::parse(&format!("{BASE}bogus=1")).is_err());
        assert!(Config::parse("name='a b'\nimage='x'").is_err());
    }
}

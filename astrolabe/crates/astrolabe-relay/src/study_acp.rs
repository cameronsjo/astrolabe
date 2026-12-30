//! Policy-filtered ACP `mcpServers` injection and deterministic 4-block Study prompt compiler.
//!
//! Reads an optional operator-owned `<state dir>/acp-study.json` (max 64 KiB, regular file,
//! owned by the relay's `euid`, not group/other-writable). A missing file (or one that omits
//! `builtin_connectors`) enables the default built-in connectors (`folio`, `panes`, `desk`) with
//! no external servers or preamble; `"builtin_connectors": []` opts out. Any ownership, mode, size,
//! JSON, or schema error fails closed to all connectors disabled (`Some(vec![])`) and returns a
//! reason for the relay log.

use crate::start_policy::{check_private_executable, read_private_file_strict};
use astrolabe_protocol::StudyProfile;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, Ipv6Addr};
use std::path::{Path, PathBuf};

/// File name inside the relay's private state directory.
pub const POLICY_FILE_NAME: &str = "acp-study.json";
/// Maximum policy file size in bytes.
pub const MAX_POLICY_BYTES: usize = 64 * 1024;
/// Maximum voice core block size in bytes.
pub const MAX_VOICE_CORE_BYTES: usize = 32 * 1024;
/// Maximum room charter size in bytes.
pub const MAX_CHARTER_BYTES: usize = 16 * 1024;
/// Maximum bounded memory index size in bytes.
pub const MAX_MEMORY_INDEX_BYTES: usize = 8 * 1024;
/// Maximum bounded memory index line count.
pub const MAX_MEMORY_INDEX_LINES: usize = 120;
/// Maximum model-family calibration shim size in bytes.
pub const MAX_MODEL_SHIM_BYTES: usize = 512;

const MAX_SERVER_NAME_LEN: usize = 64;
const MAX_SPACE_NAME_LEN: usize = 128;

/// Loader, shell, and interpreter-startup environment variables refused on stdio MCP server
/// definitions. Any key starting with `LD_` or `DYLD_` is also refused case-insensitively.
pub const FORBIDDEN_ENV_KEYS: &[&str] = &[
    "LD_PRELOAD",
    "LD_LIBRARY_PATH",
    "LD_AUDIT",
    "LD_DEBUG",
    "DYLD_INSERT_LIBRARIES",
    "DYLD_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
    "DYLD_FALLBACK_LIBRARY_PATH",
    "DYLD_FALLBACK_FRAMEWORK_PATH",
    "DYLD_VERSIONED_LIBRARY_PATH",
    "DYLD_VERSIONED_FRAMEWORK_PATH",
    "DYLD_IMAGE_SUFFIX",
    "BASH_ENV",
    "ENV",
    "ZDOTDIR",
    "PATH",
    "SHELLOPTS",
    "BASHOPTS",
    "IFS",
    "NODE_OPTIONS",
    "NODE_PATH",
    "PYTHONSTARTUP",
    "PYTHONPATH",
    "PYTHONHOME",
    "PERL5OPT",
    "PERL5LIB",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "JDK_JAVA_OPTIONS",
    "OPENSSL_CONF",
];

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpTransport {
    #[default]
    Stdio,
    Http,
    Sse,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum McpTier {
    #[default]
    Standard,
    Privileged,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct McpServerSpec {
    pub name: String,
    #[serde(default)]
    pub transport: McpTransport,
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub tier: McpTier,
    #[serde(default)]
    pub allowed_spaces: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyPromptConfig {
    #[serde(default)]
    pub voice_core: Option<String>,
    #[serde(default)]
    pub voice_core_file: Option<PathBuf>,
    #[serde(default)]
    pub default_charter: Option<String>,
    #[serde(default)]
    pub rooms: BTreeMap<String, String>,
    #[serde(default)]
    pub memory_index: Option<String>,
    #[serde(default)]
    pub memory_index_file: Option<PathBuf>,
    #[serde(default)]
    pub model_shims: BTreeMap<String, String>,
}

/// Built-in Study MCP roles served by `astrolabe-ctl mcp --role <role>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BuiltinStudyConnector {
    Folio,
    Panes,
    Desk,
}

impl BuiltinStudyConnector {
    pub fn role_arg(self) -> &'static str {
        match self {
            Self::Folio => "folio",
            Self::Panes => "panes",
            Self::Desk => "desk",
        }
    }

    pub fn server_name(self) -> &'static str {
        match self {
            Self::Folio => "study-folio",
            Self::Panes => "study-panes",
            Self::Desk => "study-desk",
        }
    }
}

/// Built-in Study MCP connectors enabled when `acp-study.json` is absent or omits
/// `builtin_connectors`. Pass `"builtin_connectors": []` to opt out explicitly.
pub const DEFAULT_BUILTIN_CONNECTORS: &[BuiltinStudyConnector] = &[
    BuiltinStudyConnector::Folio,
    BuiltinStudyConnector::Panes,
    BuiltinStudyConnector::Desk,
];

fn deserialize_non_null_builtins<'de, D>(
    deserializer: D,
) -> Result<Option<Vec<BuiltinStudyConnector>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Vec::<BuiltinStudyConnector>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyAcpPolicy {
    /// Optional explicit built-in connector list. `None` (file missing or field omitted)
    /// enables [`DEFAULT_BUILTIN_CONNECTORS`]; `Some(vec![])` opts out. Explicit JSON `null`
    /// is rejected so a malformed or tampered opt-out file fails closed.
    #[serde(default, deserialize_with = "deserialize_non_null_builtins")]
    pub builtin_connectors: Option<Vec<BuiltinStudyConnector>>,
    #[serde(default)]
    pub mcp_servers: Vec<McpServerSpec>,
    #[serde(default)]
    pub prompt: StudyPromptConfig,
}

impl StudyAcpPolicy {
    /// Returns the effective built-in Study connectors for this policy.
    pub fn effective_builtin_connectors(&self) -> &[BuiltinStudyConnector] {
        match &self.builtin_connectors {
            Some(explicit) => explicit.as_slice(),
            None => DEFAULT_BUILTIN_CONNECTORS,
        }
    }

    /// Fail-closed policy returned whenever `acp-study.json` exists but is rejected.
    /// Explicitly sets `builtin_connectors` to empty so a broken opt-out file never
    /// enables built-in tools.
    pub fn refused_closed() -> Self {
        Self {
            builtin_connectors: Some(Vec::new()),
            mcp_servers: Vec::new(),
            prompt: StudyPromptConfig::default(),
        }
    }
}

fn is_valid_server_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_SERVER_NAME_LEN
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_space_name(space: &str) -> bool {
    !space.is_empty()
        && space.len() <= MAX_SPACE_NAME_LEN
        && !space.chars().any(|c| c.is_control())
}

fn check_env_map(server: &str, env: &BTreeMap<String, String>) -> Result<(), String> {
    for (key, value) in env {
        let valid_key = !key.is_empty()
            && key
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic() || b == b'_')
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !valid_key {
            return Err(format!("server {server:?}: invalid env key {key:?}"));
        }
        let upper = key.to_ascii_uppercase();
        if upper.starts_with("LD_")
            || upper.starts_with("DYLD_")
            || FORBIDDEN_ENV_KEYS.iter().any(|banned| *banned == upper)
        {
            return Err(format!("server {server:?}: forbidden env key {key:?}"));
        }
        if value.contains('\0') {
            return Err(format!(
                "server {server:?}: env value for {key:?} contains NUL"
            ));
        }
    }
    Ok(())
}

fn check_headers(server: &str, headers: &BTreeMap<String, String>) -> Result<(), String> {
    for (key, value) in headers {
        let valid_key = !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b));
        if !valid_key {
            return Err(format!("server {server:?}: invalid header name {key:?}"));
        }
        if value.chars().any(|c| c.is_control() && c != '\t') {
            return Err(format!(
                "server {server:?}: header {key:?} contains control characters"
            ));
        }
    }
    Ok(())
}

fn is_loopback_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") {
        return true;
    }
    let bare = host
        .strip_prefix('[')
        .and_then(|h| h.strip_suffix(']'))
        .unwrap_or(host);
    bare.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn is_valid_port(port: &str) -> bool {
    !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) && port.parse::<u16>().is_ok()
}

fn check_http_url(server: &str, raw: &str) -> Result<String, String> {
    if raw.is_empty() || raw.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return Err(format!(
            "server {server:?}: URL is empty or contains whitespace/control characters"
        ));
    }
    if raw.contains('\\') {
        return Err(format!(
            "server {server:?}: URL must not contain backslashes"
        ));
    }
    let (scheme, rest) = if let Some(r) = raw.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = raw.strip_prefix("http://") {
        ("http", r)
    } else {
        return Err(format!(
            "server {server:?}: URL must use https:// or loopback http://"
        ));
    };
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return Err(format!("server {server:?}: URL is missing a host"));
    }
    if authority.contains('@') {
        return Err(format!(
            "server {server:?}: URL must not embed credentials"
        ));
    }
    let host = if authority.starts_with('[') {
        let Some(end) = authority.find(']') else {
            return Err(format!("server {server:?}: malformed IPv6 host in URL"));
        };
        let inner = &authority[1..end];
        if inner.parse::<Ipv6Addr>().is_err() {
            return Err(format!("server {server:?}: invalid IPv6 host in URL"));
        }
        let after = &authority[end + 1..];
        if !after.is_empty() && after.strip_prefix(':').is_none_or(|p| !is_valid_port(p)) {
            return Err(format!("server {server:?}: invalid port in URL"));
        }
        &authority[..=end]
    } else if let Some((h, port)) = authority.rsplit_once(':') {
        if h.contains(':') {
            return Err(format!("server {server:?}: malformed host in URL"));
        }
        if !is_valid_port(port) {
            return Err(format!("server {server:?}: invalid port in URL"));
        }
        h
    } else {
        authority
    };
    if host.is_empty() {
        return Err(format!("server {server:?}: URL is missing a host"));
    }
    if scheme == "http" && !is_loopback_host(host) {
        return Err(format!(
            "server {server:?}: plaintext http:// is allowed only on loopback hosts"
        ));
    }
    Ok(host.to_owned())
}

fn check_memory_bounds(text: &str, label: &str) -> Result<(), String> {
    if text.len() > MAX_MEMORY_INDEX_BYTES {
        return Err(format!(
            "{label} is {} bytes, over the {MAX_MEMORY_INDEX_BYTES}-byte limit",
            text.len()
        ));
    }
    let lines = text.lines().count();
    if lines > MAX_MEMORY_INDEX_LINES {
        return Err(format!(
            "{label} has {lines} lines, over the {MAX_MEMORY_INDEX_LINES}-line limit"
        ));
    }
    Ok(())
}

fn validate_server(spec: &McpServerSpec, euid: u32, profile: StudyProfile) -> Result<(), String> {
    if !is_valid_server_name(&spec.name) {
        return Err(format!(
            "invalid MCP server name {:?} (must be 1..={MAX_SERVER_NAME_LEN} ASCII letters, digits, _ or -)",
            spec.name
        ));
    }
    if let Some(spaces) = &spec.allowed_spaces {
        for s in spaces {
            if !is_valid_space_name(s) {
                return Err(format!(
                    "server {:?}: invalid space name {s:?}",
                    spec.name
                ));
            }
        }
    }
    if profile == StudyProfile::Work && spec.tier == McpTier::Privileged {
        return Err(format!(
            "server {:?}: privileged tier is refused under work profile",
            spec.name
        ));
    }
    if spec.tier == McpTier::Privileged
        && spec
            .allowed_spaces
            .as_ref()
            .is_none_or(|spaces| spaces.is_empty())
    {
        return Err(format!(
            "server {:?}: privileged tier requires a non-empty allowed_spaces list",
            spec.name
        ));
    }
    match spec.transport {
        McpTransport::Stdio => {
            if spec.url.is_some() || !spec.headers.is_empty() {
                return Err(format!(
                    "server {:?}: stdio transport must not set url or headers",
                    spec.name
                ));
            }
            let cmd = spec
                .command
                .as_deref()
                .filter(|c| !c.is_empty())
                .ok_or_else(|| format!("server {:?}: stdio transport requires command", spec.name))?;
            if cmd == "." || cmd == ".." {
                return Err(format!(
                    "server {:?}: command must not be {cmd:?}",
                    spec.name
                ));
            }
            if cmd.chars().any(|c| c.is_control()) {
                return Err(format!(
                    "server {:?}: command contains control characters",
                    spec.name
                ));
            }
            // Note: ACP v1 describes `McpServerStdio.command` as an absolute path; bare
            // executable names are accepted here for compatibility with PATH-resolving agents.
            if cmd.contains('/') || cmd.contains('\\') {
                check_private_executable(Path::new(cmd), euid)
                    .map_err(|e| format!("server {:?}: {e}", spec.name))?;
            }
            if spec.args.iter().any(|a| a.contains('\0')) {
                return Err(format!("server {:?}: arg contains NUL", spec.name));
            }
            check_env_map(&spec.name, &spec.env)?;
        }
        McpTransport::Http | McpTransport::Sse => {
            if spec.command.is_some() || !spec.args.is_empty() || !spec.env.is_empty() {
                return Err(format!(
                    "server {:?}: {:?} transport must not set command, args, or env",
                    spec.name, spec.transport
                ));
            }
            let url = spec.url.as_deref().ok_or_else(|| {
                format!(
                    "server {:?}: {:?} transport requires url",
                    spec.name, spec.transport
                )
            })?;
            let host = check_http_url(&spec.name, url)?;
            if profile == StudyProfile::Work && !is_loopback_host(&host) {
                return Err(format!(
                    "server {:?}: non-loopback {:?} URL host {host:?} is refused under work profile",
                    spec.name, spec.transport
                ));
            }
            check_headers(&spec.name, &spec.headers)?;
        }
    }
    Ok(())
}

impl StudyAcpPolicy {
    fn validate_prompt_config(&self, euid: u32) -> Result<(), String> {
        let p = &self.prompt;
        if p.voice_core.is_some() && p.voice_core_file.is_some() {
            return Err("prompt sets both voice_core and voice_core_file".into());
        }
        if let Some(vc) = &p.voice_core
            && vc.len() > MAX_VOICE_CORE_BYTES
        {
            return Err(format!(
                "prompt.voice_core is {} bytes, over the {MAX_VOICE_CORE_BYTES}-byte limit",
                vc.len()
            ));
        }
        if let Some(path) = &p.voice_core_file {
            if !path.is_absolute() {
                return Err("prompt.voice_core_file must be an absolute path".into());
            }
            read_private_text_file(path, euid, MAX_VOICE_CORE_BYTES, "prompt.voice_core_file")?;
        }
        if let Some(charter) = &p.default_charter
            && charter.len() > MAX_CHARTER_BYTES
        {
            return Err(format!(
                "prompt.default_charter is {} bytes, over the {MAX_CHARTER_BYTES}-byte limit",
                charter.len()
            ));
        }
        for (room, charter) in &p.rooms {
            if !is_valid_space_name(room) {
                return Err(format!("invalid room name {room:?} in prompt.rooms"));
            }
            if charter.len() > MAX_CHARTER_BYTES {
                return Err(format!(
                    "prompt.rooms[{room:?}] is {} bytes, over the {MAX_CHARTER_BYTES}-byte limit",
                    charter.len()
                ));
            }
        }
        if p.memory_index.is_some() && p.memory_index_file.is_some() {
            return Err("prompt sets both memory_index and memory_index_file".into());
        }
        if let Some(mi) = &p.memory_index {
            check_memory_bounds(mi, "prompt.memory_index")?;
        }
        if let Some(path) = &p.memory_index_file {
            if !path.is_absolute() {
                return Err("prompt.memory_index_file must be an absolute path".into());
            }
            let text = read_private_text_file(
                path,
                euid,
                MAX_MEMORY_INDEX_BYTES,
                "prompt.memory_index_file",
            )?;
            check_memory_bounds(&text, "prompt.memory_index_file")?;
        }
        for (key, shim) in &p.model_shims {
            if key.is_empty() {
                return Err("prompt.model_shims contains an empty key".into());
            }
            if shim.len() > MAX_MODEL_SHIM_BYTES {
                return Err(format!(
                    "prompt.model_shims[{key:?}] is {} bytes, over the {MAX_MODEL_SHIM_BYTES}-byte limit",
                    shim.len()
                ));
            }
        }
        Ok(())
    }

    /// Validates every server definition and prompt configuration constraint under `profile`.
    pub fn validate_for_profile(&self, euid: u32, profile: StudyProfile) -> Result<(), String> {
        let mut seen = HashSet::new();
        for server in &self.mcp_servers {
            validate_server(server, euid, profile)?;
            if !seen.insert(server.name.as_str()) {
                return Err(format!("duplicate MCP server name {:?}", server.name));
            }
        }
        let mut seen_builtins = HashSet::new();
        for role in self.effective_builtin_connectors() {
            if !seen_builtins.insert(*role) {
                return Err(format!(
                    "duplicate builtin_connectors role {:?}",
                    role.role_arg()
                ));
            }
            if seen.contains(role.server_name()) {
                return Err(format!(
                    "builtin connector {:?} collides with mcp_servers entry of the same name",
                    role.server_name()
                ));
            }
        }
        self.validate_prompt_config(euid)
    }

    /// Validates every server definition and prompt configuration constraint under the active
    /// [`StudyProfile`].
    pub fn validate(&self, euid: u32) -> Result<(), String> {
        self.validate_for_profile(euid, StudyProfile::from_env_or_compiled())
    }

    /// Returns the ACP v1 `mcpServers` entries allowed for `space`.
    ///
    /// A `privileged` server (or any server declaring `allowed_spaces`) is included strictly
    /// when `space` is `Some(s)` and appears in `allowed_spaces`.
    pub fn mcp_servers_for_session(&self, space: Option<&str>) -> Vec<Value> {
        self.mcp_servers_for_session_with_builtins(space, None, None)
    }

    /// Same as [`Self::mcp_servers_for_session`], additionally injecting configured
    /// `builtin_connectors` backed by `ctl_bin` (`astrolabe-ctl mcp --role <role>`) when
    /// `ctl_bin` is supplied, forwarding the active [`StudyProfile`] in `env`.
    pub fn mcp_servers_for_session_with_builtins(
        &self,
        space: Option<&str>,
        ctl_bin: Option<&Path>,
        state_dir: Option<&Path>,
    ) -> Vec<Value> {
        self.mcp_servers_for_session_with_builtins_for_profile(
            space,
            ctl_bin,
            state_dir,
            StudyProfile::from_env_or_compiled(),
        )
    }

    /// Same as [`Self::mcp_servers_for_session_with_builtins`], with an explicit
    /// [`StudyProfile`] forwarded to built-in connectors so scrubbed agent environments still
    /// enforce `Work`.
    pub fn mcp_servers_for_session_with_builtins_for_profile(
        &self,
        space: Option<&str>,
        ctl_bin: Option<&Path>,
        state_dir: Option<&Path>,
        profile: StudyProfile,
    ) -> Vec<Value> {
        let mut out = Vec::new();
        if let Some(ctl) = ctl_bin {
            let cmd = ctl.to_string_lossy().into_owned();
            let mut env: Vec<Value> = Vec::new();
            if let Some(dir) = state_dir {
                env.push(json!({
                    "name": "ASTROLABE_STATE_DIR",
                    "value": dir.to_string_lossy(),
                }));
            }
            let profile_val = match profile {
                StudyProfile::Home => "home",
                StudyProfile::Work => "work",
            };
            env.push(json!({
                "name": "ASTROLABE_PROFILE",
                "value": profile_val,
            }));
            if profile == StudyProfile::Work {
                env.push(json!({
                    "name": "ASTROLABE_WORK_BUILD",
                    "value": "1",
                }));
            }
            for role in self.effective_builtin_connectors() {
                out.push(json!({
                    "name": role.server_name(),
                    "command": cmd,
                    "args": ["mcp", "--role", role.role_arg()],
                    "env": env,
                }));
            }
        }
        for server in &self.mcp_servers {
            let allowed = match (&server.tier, &server.allowed_spaces) {
                (McpTier::Privileged, Some(spaces)) => {
                    space.is_some_and(|s| spaces.iter().any(|a| a == s))
                }
                (McpTier::Privileged, None) => false,
                (McpTier::Standard, Some(spaces)) => {
                    space.is_some_and(|s| spaces.iter().any(|a| a == s))
                }
                (McpTier::Standard, None) => true,
            };
            if !allowed {
                continue;
            }
            let entry = match server.transport {
                McpTransport::Stdio => {
                    let env: Vec<Value> = server
                        .env
                        .iter()
                        .map(|(name, value)| json!({ "name": name, "value": value }))
                        .collect();
                    json!({
                        "name": server.name,
                        "command": server.command.as_deref().unwrap_or_default(),
                        "args": server.args,
                        "env": env,
                    })
                }
                McpTransport::Http | McpTransport::Sse => {
                    let kind = match server.transport {
                        McpTransport::Http => "http",
                        McpTransport::Sse => "sse",
                        McpTransport::Stdio => unreachable!(),
                    };
                    let headers: Vec<Value> = server
                        .headers
                        .iter()
                        .map(|(name, value)| json!({ "name": name, "value": value }))
                        .collect();
                    json!({
                        "type": kind,
                        "name": server.name,
                        "url": server.url.as_deref().unwrap_or_default(),
                        "headers": headers,
                    })
                }
            };
            out.push(entry);
        }
        out
    }

    fn resolve_model_shim(&self, model: Option<&str>, preset: Option<&str>) -> Option<&str> {
        for candidate in [model, preset].into_iter().flatten() {
            if let Some(exact) = self
                .prompt
                .model_shims
                .get(candidate)
                .map(String::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                return Some(exact);
            }
            let mut best: Option<(&str, &str)> = None;
            for (prefix, shim) in &self.prompt.model_shims {
                let trimmed = shim.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if candidate.starts_with(prefix.as_str())
                    && best.is_none_or(|(bp, _)| prefix.len() > bp.len())
                {
                    best = Some((prefix.as_str(), trimmed));
                }
            }
            if let Some((_, shim)) = best {
                return Some(shim);
            }
        }
        None
    }

    /// Deterministically compiles the optional four-block `<study-context>` preamble in strict
    /// order: (1) Voice Core, (2) Room Charter, (3) Bounded Memory Index, (4) Model Calibration.
    /// Returns `Ok(None)` when no block has content.
    pub fn compile_preamble(
        &self,
        space: Option<&str>,
        model: Option<&str>,
        preset: Option<&str>,
        euid: u32,
    ) -> Result<Option<String>, String> {
        self.validate_prompt_config(euid)?;
        let mut sections: Vec<String> = Vec::new();

        // Block 1 — Voice Core
        let voice_core = if let Some(path) = &self.prompt.voice_core_file {
            Some(read_private_text_file(
                path,
                euid,
                MAX_VOICE_CORE_BYTES,
                "voice_core_file",
            )?)
        } else {
            self.prompt.voice_core.clone()
        };
        if let Some(text) = voice_core.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            sections.push(format!("## Voice Core\n{text}"));
        }

        // Block 2 — Room Charter
        let charter = space
            .and_then(|s| self.prompt.rooms.get(s))
            .or(self.prompt.default_charter.as_ref());
        if let Some(text) = charter.map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
            sections.push(format!("## Room Charter\n{text}"));
        }

        // Block 3 — Bounded Memory Index
        let memory_index = if let Some(path) = &self.prompt.memory_index_file {
            let loaded =
                read_private_text_file(path, euid, MAX_MEMORY_INDEX_BYTES, "memory_index_file")?;
            check_memory_bounds(&loaded, "memory_index_file")?;
            Some(loaded)
        } else {
            if let Some(ref text) = self.prompt.memory_index {
                check_memory_bounds(text, "prompt.memory_index")?;
            }
            self.prompt.memory_index.clone()
        };
        if let Some(text) = memory_index
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            sections.push(format!("## Memory Index\n{text}"));
        }

        // Block 4 — Model Calibration Shim
        if let Some(text) = self.resolve_model_shim(model, preset) {
            sections.push(format!("## Model Calibration\n{text}"));
        }

        if sections.is_empty() {
            return Ok(None);
        }
        Ok(Some(format!(
            "<study-context>\n{}\n</study-context>",
            sections.join("\n\n")
        )))
    }
}

fn read_private_text_file(
    path: &Path,
    euid: u32,
    max_bytes: usize,
    label: &str,
) -> Result<String, String> {
    let bytes = read_private_file_strict(path, euid, max_bytes)
        .map_err(|e| format!("{label} {}: {e}", path.display()))?;
    match bytes {
        None => Err(format!("{label} {}: file not found", path.display())),
        Some(raw) => String::from_utf8(raw)
            .map_err(|e| format!("{label} {} is not valid UTF-8: {e}", path.display())),
    }
}

/// Loads and validates `<path>` (typically `<state dir>/acp-study.json`) under `profile`.
/// Missing file returns [`StudyAcpPolicy::default`] (default built-in connectors enabled) with
/// no warning. Any refusal fails closed to [`StudyAcpPolicy::refused_closed`] (all built-in and
/// external connectors disabled) and returns the warning reason.
pub fn load_study_policy_for_profile(
    path: &Path,
    euid: u32,
    profile: StudyProfile,
) -> (StudyAcpPolicy, Option<String>) {
    let refuse = |why: String| {
        (
            StudyAcpPolicy::refused_closed(),
            Some(format!("{}: {why}", path.display())),
        )
    };
    let bytes = match read_private_file_strict(path, euid, MAX_POLICY_BYTES) {
        Ok(Some(b)) => b,
        Ok(None) => return (StudyAcpPolicy::default(), None),
        Err(e) => return refuse(e),
    };
    let policy: StudyAcpPolicy = match serde_json::from_slice(&bytes) {
        Ok(p) => p,
        Err(e) => return refuse(format!("invalid JSON: {e}")),
    };
    if let Err(e) = policy.validate_for_profile(euid, profile) {
        return refuse(e);
    }
    (policy, None)
}

/// Loads and validates `<path>` under the active [`StudyProfile`].
pub fn load_study_policy(path: &Path, euid: u32) -> (StudyAcpPolicy, Option<String>) {
    load_study_policy_for_profile(path, euid, StudyProfile::from_env_or_compiled())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::start_policy::test_base;
    use std::os::unix::fs::PermissionsExt;

    fn euid() -> u32 {
        // SAFETY: geteuid has no preconditions and cannot fail.
        unsafe { libc::geteuid() }
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = test_base().join(format!(
            "study-acp-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn missing_policy_enables_default_builtins_without_warning() {
        let dir = temp_dir("missing");
        let ctl = dir.join("astrolabe-ctl");
        std::fs::write(&ctl, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&ctl, std::fs::Permissions::from_mode(0o755)).unwrap();

        let (policy, err) = load_study_policy(&dir.join(POLICY_FILE_NAME), euid());
        assert!(err.is_none());
        assert_eq!(policy.effective_builtin_connectors(), DEFAULT_BUILTIN_CONNECTORS);
        assert!(policy.mcp_servers_for_session(Some("ops-room")).is_empty());
        let injected = policy.mcp_servers_for_session_with_builtins(
            Some("ops-room"),
            Some(&ctl),
            Some(&dir),
        );
        let names: Vec<&str> = injected
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(names, vec!["study-folio", "study-panes", "study-desk"]);
        assert_eq!(
            policy
                .compile_preamble(Some("ops-room"), None, None, euid())
                .unwrap(),
            None
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn symlinked_group_writable_and_oversized_policy_files_fail_closed() {
        let dir = temp_dir("files");
        let ctl = dir.join("astrolabe-ctl");
        std::fs::write(&ctl, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&ctl, std::fs::Permissions::from_mode(0o755)).unwrap();
        let real = dir.join("real.json");
        std::fs::write(&real, r#"{"mcp_servers":[]}"#).unwrap();
        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();

        let link = dir.join("link.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let (policy, err) = load_study_policy(&link, euid());
        assert!(err.is_some(), "symlink must be refused");
        assert!(policy.effective_builtin_connectors().is_empty());
        assert!(
            policy
                .mcp_servers_for_session_with_builtins(Some("desk"), Some(&ctl), Some(&dir))
                .is_empty()
        );

        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o664)).unwrap();
        let (policy, err) = load_study_policy(&real, euid());
        assert!(err.is_some(), "group-writable file must be refused");
        assert!(policy.effective_builtin_connectors().is_empty());

        std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o600)).unwrap();
        std::fs::write(&real, vec![b' '; MAX_POLICY_BYTES + 1]).unwrap();
        let (policy, err) = load_study_policy(&real, euid());
        assert!(err.is_some(), "oversized file must be refused");
        assert!(policy.effective_builtin_connectors().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_env_urls_and_privileged_space_gating() {
        let dir = temp_dir("validate");
        let path = dir.join(POLICY_FILE_NAME);

        // Forbidden env key rejected
        std::fs::write(
            &path,
            r#"{"mcp_servers":[{"name":"bad-env","command":"my-mcp","env":{"LD_PRELOAD":"/tmp/x.so"}}]}"#,
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(load_study_policy(&path, euid()).1.is_some());

        // Non-loopback plaintext HTTP rejected
        std::fs::write(
            &path,
            r#"{"mcp_servers":[{"name":"bad-url","transport":"http","url":"http://example.com/mcp"}]}"#,
        )
        .unwrap();
        assert!(load_study_policy(&path, euid()).1.is_some());

        // Embedded URL credentials rejected
        std::fs::write(
            &path,
            r#"{"mcp_servers":[{"name":"bad-cred","transport":"http","url":"https://user:pass@example.com/mcp"}]}"#,
        )
        .unwrap();
        assert!(load_study_policy(&path, euid()).1.is_some());

        // Privileged tier without allowed_spaces rejected
        std::fs::write(
            &path,
            r#"{"mcp_servers":[{"name":"ops","command":"ops-mcp","tier":"privileged"}]}"#,
        )
        .unwrap();
        assert!(load_study_policy(&path, euid()).1.is_some());

        // Valid mixed policy gates privileged connector to ops-room only
        let valid = r#"{
            "mcp_servers": [
                {"name": "desk", "command": "study-desk", "args": ["--stdio"], "env": {"STUDY_ROLE": "desk"}},
                {"name": "folio", "transport": "http", "url": "http://127.0.0.1:8123/mcp", "headers": {"X-Study": "1"}},
                {"name": "ops", "transport": "sse", "url": "https://ops.example.invalid/sse", "tier": "privileged", "allowed_spaces": ["ops-room"]}
            ]
        }"#;
        std::fs::write(&path, valid).unwrap();
        let (policy, err) = load_study_policy(&path, euid());
        assert!(err.is_none(), "unexpected error: {err:?}");

        let docs_servers = policy.mcp_servers_for_session(Some("docs-room"));
        let docs_names: Vec<&str> = docs_servers
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(docs_names, vec!["desk", "folio"]);

        let unspaced_servers = policy.mcp_servers_for_session(None);
        let unspaced_names: Vec<&str> = unspaced_servers
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(unspaced_names, vec!["desk", "folio"]);

        let ops_servers = policy.mcp_servers_for_session(Some("ops-room"));
        let ops_names: Vec<&str> = ops_servers
            .iter()
            .filter_map(|v| v.get("name").and_then(Value::as_str))
            .collect();
        assert_eq!(ops_names, vec!["desk", "folio", "ops"]);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_symlinked_or_group_writable_stdio_executable_paths() {
        let dir = temp_dir("exe");
        let bin = dir.join("my-mcp");
        std::fs::write(&bin, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let policy_path = dir.join(POLICY_FILE_NAME);
        let cfg = json!({
            "mcp_servers": [{ "name": "ok-bin", "command": bin.to_string_lossy() }]
        });
        std::fs::write(&policy_path, cfg.to_string()).unwrap();
        std::fs::set_permissions(&policy_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(load_study_policy(&policy_path, euid()).1.is_none());

        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o775)).unwrap();
        assert!(load_study_policy(&policy_path, euid()).1.is_some());

        let link = dir.join("link-mcp");
        std::os::unix::fs::symlink(&bin, &link).unwrap();
        let cfg_link = json!({
            "mcp_servers": [{ "name": "link-bin", "command": link.to_string_lossy() }]
        });
        std::fs::write(&policy_path, cfg_link.to_string()).unwrap();
        assert!(load_study_policy(&policy_path, euid()).1.is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn compiles_four_blocks_deterministically_and_enforces_caps() {
        let dir = temp_dir("prompt");
        let voice_path = dir.join("voice.md");
        std::fs::write(&voice_path, "Be warm, literal, and concise.").unwrap();
        std::fs::set_permissions(&voice_path, std::fs::Permissions::from_mode(0o600)).unwrap();

        let mut policy = StudyAcpPolicy::default();
        policy.prompt.voice_core_file = Some(voice_path);
        policy.prompt.default_charter = Some("Default room charter.".into());
        policy
            .prompt
            .rooms
            .insert("ops-room".into(), "Ops room charter.".into());
        policy
            .prompt
            .memory_index
            .replace("- project-a: active notes".into());
        policy
            .prompt
            .model_shims
            .insert("model-".into(), "Prefer short sentences.".into());
        policy
            .prompt
            .model_shims
            .insert("model-pro".into(), "Use contractions on design riffs.".into());

        let out = policy
            .compile_preamble(Some("ops-room"), Some("model-pro"), Some("agy"), euid())
            .unwrap()
            .unwrap();
        let expected = "<study-context>\n## Voice Core\nBe warm, literal, and concise.\n\n## Room Charter\nOps room charter.\n\n## Memory Index\n- project-a: active notes\n\n## Model Calibration\nUse contractions on design riffs.\n</study-context>";
        assert_eq!(out, expected);

        // Enforce memory index line cap (>120 lines) and byte cap (>8192 bytes)
        policy.prompt.memory_index = Some((0..121).map(|_| "line").collect::<Vec<_>>().join("\n"));
        assert!(policy.validate(euid()).is_err());

        policy.prompt.memory_index = Some("x".repeat(MAX_MEMORY_INDEX_BYTES + 1));
        assert!(policy.validate(euid()).is_err());

        // Enforce model shim byte cap (>512 bytes)
        policy.prompt.memory_index = None;
        policy
            .prompt
            .model_shims
            .insert("too-long".into(), "s".repeat(MAX_MODEL_SHIM_BYTES + 1));
        assert!(policy.validate(euid()).is_err());

        // Missing or group-writable voice_core_file fails closed on load
        let policy_path = dir.join(POLICY_FILE_NAME);
        let missing_cfg = json!({
            "prompt": { "voice_core_file": dir.join("missing-voice.md") }
        });
        std::fs::write(&policy_path, missing_cfg.to_string()).unwrap();
        std::fs::set_permissions(&policy_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let (_, missing_err) = load_study_policy(&policy_path, euid());
        assert!(
            missing_err.as_deref().is_some_and(|e| e.contains("file not found")),
            "expected missing voice_core_file refusal, got {missing_err:?}"
        );

        let bad_voice = dir.join("voice.md");
        std::fs::set_permissions(&bad_voice, std::fs::Permissions::from_mode(0o664)).unwrap();
        let bad_cfg = json!({
            "prompt": { "voice_core_file": bad_voice }
        });
        std::fs::write(&policy_path, bad_cfg.to_string()).unwrap();
        let mode_err = load_study_policy(&policy_path, euid()).1;
        assert!(
            mode_err.as_deref().is_some_and(|e| e.contains("writable by another user")),
            "expected group-writable voice_core_file refusal, got {mode_err:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn enforces_hardened_env_url_header_executable_and_prompt_edge_cases() {
        let dir = temp_dir("hardened");
        let path = dir.join(POLICY_FILE_NAME);
        let write_and_load = |raw: &str| {
            std::fs::write(&path, raw).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600)).unwrap();
            load_study_policy(&path, euid())
        };

        // Extended loader and interpreter-startup env hijack keys refused
        for key in [
            "LD_AUDIT",
            "DYLD_FALLBACK_LIBRARY_PATH",
            "dyld_image_suffix",
            "NODE_OPTIONS",
            "PYTHONPATH",
            "BASHOPTS",
            "OPENSSL_CONF",
        ] {
            let cfg = json!({
                "mcp_servers": [{ "name": "s", "command": "mcp", "env": { key: "bad" } }]
            });
            assert!(write_and_load(&cfg.to_string()).1.is_some(), "expected {key} refused");
        }

        // URL parser edge cases and secret-free malformed URL error
        for bad_url in [
            r"https://example.com\evil.com/mcp",
            "http://127.0.0.1:+8080/mcp",
            "https://[not-ipv6]/mcp",
            "http://[127.0.0.1]/mcp",
            "https://foo:80:80/mcp",
        ] {
            let cfg = json!({
                "mcp_servers": [{ "name": "s", "transport": "http", "url": bad_url }]
            });
            assert!(write_and_load(&cfg.to_string()).1.is_some(), "expected {bad_url} refused");
        }
        let secret_url = json!({
            "mcp_servers": [{ "name": "s", "transport": "http", "url": "https://example.com/mcp?token=topsecret\n" }]
        });
        let err = write_and_load(&secret_url.to_string()).1.unwrap();
        assert!(!err.contains("topsecret"), "error leaked raw URL: {err}");

        // Valid IPv6 loopback HTTP and SSE with standard allowed_spaces
        let ok_cfg = json!({
            "mcp_servers": [
                { "name": "v6", "transport": "http", "url": "http://[::1]:8123/mcp" },
                { "name": "ev", "transport": "sse", "url": "https://ops.example.invalid/sse", "allowed_spaces": ["ops"] }
            ]
        });
        let (policy, err) = write_and_load(&ok_cfg.to_string());
        assert!(err.is_none(), "unexpected error: {err:?}");
        assert_eq!(policy.mcp_servers_for_session(Some("other")).len(), 1);
        assert_eq!(policy.mcp_servers_for_session(Some("ops")).len(), 2);

        // Header control chars, bare "."/"..", duplicate names, and cross-transport fields
        for bad in [
            json!({ "mcp_servers": [{ "name": "h", "transport": "http", "url": "https://a.invalid/mcp", "headers": { "X-T": "a\x1bb" } }] }),
            json!({ "mcp_servers": [{ "name": "d", "command": "." }] }),
            json!({ "mcp_servers": [{ "name": "d", "command": ".." }] }),
            json!({ "mcp_servers": [{ "name": "dup", "command": "a" }, { "name": "dup", "command": "b" }] }),
            json!({ "mcp_servers": [{ "name": "x", "transport": "stdio", "command": "a", "url": "https://a.invalid" }] }),
            json!({ "mcp_servers": [{ "name": "x", "transport": "http", "url": "https://a.invalid", "args": ["--bad"] }] }),
        ] {
            assert!(write_and_load(&bad.to_string()).1.is_some(), "expected refusal for {bad}");
        }

        // Symlinked parent dir rejected for both voice_core_file and check_private_executable
        let real_sub = dir.join("real-sub");
        std::fs::create_dir(&real_sub).unwrap();
        std::fs::set_permissions(&real_sub, std::fs::Permissions::from_mode(0o700)).unwrap();
        let sym_sub = dir.join("sym-sub");
        std::os::unix::fs::symlink(&real_sub, &sym_sub).unwrap();
        let real_voice = real_sub.join("voice.md");
        std::fs::write(&real_voice, "ok").unwrap();
        std::fs::set_permissions(&real_voice, std::fs::Permissions::from_mode(0o600)).unwrap();
        let sym_voice_cfg = json!({ "prompt": { "voice_core_file": sym_sub.join("voice.md") } });
        assert!(write_and_load(&sym_voice_cfg.to_string()).1.is_some());

        let real_bin = real_sub.join("mcp-bin");
        std::fs::write(&real_bin, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&real_bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(check_private_executable(&real_bin, euid()).is_ok());
        assert!(check_private_executable(&sym_sub.join("mcp-bin"), euid()).is_err());

        // Non-executable 0644 refused
        let nonexec = real_sub.join("noexec");
        std::fs::write(&nonexec, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&nonexec, std::fs::Permissions::from_mode(0o644)).unwrap();
        assert!(check_private_executable(&nonexec, euid()).is_err());

        // compile_preamble validates directly even without prior validate()
        let mut bad_prompt = StudyAcpPolicy::default();
        bad_prompt.prompt.voice_core = Some("inline".into());
        bad_prompt.prompt.voice_core_file = Some(real_voice);
        assert!(bad_prompt.compile_preamble(None, None, None, euid()).is_err());

        let mut big_vc = StudyAcpPolicy::default();
        big_vc.prompt.voice_core = Some("v".repeat(MAX_VOICE_CORE_BYTES + 1));
        assert!(big_vc.compile_preamble(None, None, None, euid()).is_err());

        let mut rel_mi = StudyAcpPolicy::default();
        rel_mi.prompt.memory_index_file = Some(PathBuf::from("rel/mem.md"));
        assert!(rel_mi.compile_preamble(None, None, None, euid()).is_err());

        // Whitespace-only model shim falls back to preset shim
        let mut shim_policy = StudyAcpPolicy::default();
        shim_policy.prompt.model_shims.insert("m-ws".into(), "   ".into());
        shim_policy.prompt.model_shims.insert("agy".into(), "Use crisp bullet lists.".into());
        let compiled = shim_policy
            .compile_preamble(None, Some("m-ws"), Some("agy"), euid())
            .unwrap()
            .unwrap();
        assert!(compiled.contains("Use crisp bullet lists."));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn builtin_connectors_default_on_support_opt_out_and_reject_collisions() {
        let dir = temp_dir("builtins");
        let ctl = dir.join("astrolabe-ctl");
        std::fs::write(&ctl, "#!/bin/sh\nexit 0\n").unwrap();
        std::fs::set_permissions(&ctl, std::fs::Permissions::from_mode(0o755)).unwrap();

        let policy_path = dir.join(POLICY_FILE_NAME);
        // Omitting builtin_connectors enables the default trio.
        std::fs::write(&policy_path, r#"{"prompt":{"default_charter":"Desk."}}"#).unwrap();
        std::fs::set_permissions(&policy_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        let (omitted, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_none(), "{err:?}");
        assert_eq!(
            omitted.effective_builtin_connectors(),
            DEFAULT_BUILTIN_CONNECTORS
        );
        let default_injected =
            omitted.mcp_servers_for_session_with_builtins(Some("desk"), Some(&ctl), Some(&dir));
        assert_eq!(default_injected.len(), 3);

        // Explicit empty list opts out.
        std::fs::write(&policy_path, r#"{"builtin_connectors":[]}"#).unwrap();
        let (opted_out, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_none(), "{err:?}");
        assert!(opted_out.effective_builtin_connectors().is_empty());
        assert!(
            opted_out
                .mcp_servers_for_session_with_builtins(Some("desk"), Some(&ctl), Some(&dir))
                .is_empty()
        );

        let raw = json!({
            "builtin_connectors": ["folio", "panes"]
        });
        std::fs::write(&policy_path, raw.to_string()).unwrap();
        let (policy, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_none(), "{err:?}");
        assert!(policy.mcp_servers_for_session(Some("desk")).is_empty());

        let injected = policy.mcp_servers_for_session_with_builtins(Some("desk"), Some(&ctl), Some(&dir));
        assert_eq!(injected.len(), 2);
        assert_eq!(injected[0]["name"], "study-folio");
        assert_eq!(injected[0]["args"], json!(["mcp", "--role", "folio"]));
        assert_eq!(injected[0]["env"][0]["name"], "ASTROLABE_STATE_DIR");
        assert_eq!(injected[1]["name"], "study-panes");
        assert_eq!(injected[1]["args"], json!(["mcp", "--role", "panes"]));

        // Duplicate role fails closed to all connectors disabled.
        let dup = json!({ "builtin_connectors": ["folio", "folio"] });
        std::fs::write(&policy_path, dup.to_string()).unwrap();
        let (refused, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_some());
        assert!(refused.effective_builtin_connectors().is_empty());

        // Collision with mcp_servers entry fails closed (explicit and defaulted).
        let col = json!({
            "builtin_connectors": ["folio"],
            "mcp_servers": [{ "name": "study-folio", "command": "other" }]
        });
        std::fs::write(&policy_path, col.to_string()).unwrap();
        let (refused, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_some());
        assert!(refused.effective_builtin_connectors().is_empty());

        let col_default = json!({
            "mcp_servers": [{ "name": "study-folio", "command": "other" }]
        });
        std::fs::write(&policy_path, col_default.to_string()).unwrap();
        let (refused, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_some());
        assert!(refused.effective_builtin_connectors().is_empty());

        let col_desk = json!({
            "mcp_servers": [{ "name": "study-desk", "command": "other" }]
        });
        std::fs::write(&policy_path, col_desk.to_string()).unwrap();
        let (refused, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_some());
        assert!(refused.effective_builtin_connectors().is_empty());

        // Explicit JSON null fails closed so a broken opt-out never enables tools.
        std::fs::write(&policy_path, r#"{"builtin_connectors":null}"#).unwrap();
        let (refused, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_some());
        assert!(refused.effective_builtin_connectors().is_empty());

        // Malformed JSON fails closed so a broken opt-out never enables tools.
        std::fs::write(&policy_path, r#"{"builtin_connectors": ["broken""#).unwrap();
        let (refused, err) = load_study_policy(&policy_path, euid());
        assert!(err.is_some());
        assert!(refused.effective_builtin_connectors().is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn work_profile_refuses_privileged_and_non_loopback_urls() {
        let dir = temp_dir("work-profile");
        let policy_path = dir.join(POLICY_FILE_NAME);
        let write = |v: Value| {
            std::fs::write(&policy_path, v.to_string()).unwrap();
            std::fs::set_permissions(&policy_path, std::fs::Permissions::from_mode(0o600)).unwrap();
        };

        let privileged = json!({
            "mcp_servers": [{
                "name": "priv",
                "command": "echo",
                "tier": "privileged",
                "allowed_spaces": ["ops"]
            }]
        });
        write(privileged);
        assert!(load_study_policy_for_profile(&policy_path, euid(), StudyProfile::Home).1.is_none());
        let (refused, err) = load_study_policy_for_profile(&policy_path, euid(), StudyProfile::Work);
        assert!(err.unwrap().contains("work profile"));
        assert!(refused.effective_builtin_connectors().is_empty());

        for url in ["https://mcp.example.com/sse", "https://10.0.0.5:8443/mcp"] {
            write(json!({
                "mcp_servers": [{
                    "name": "remote",
                    "transport": "http",
                    "url": url
                }]
            }));
            assert!(load_study_policy_for_profile(&policy_path, euid(), StudyProfile::Home).1.is_none());
            let (refused, err) =
                load_study_policy_for_profile(&policy_path, euid(), StudyProfile::Work);
            assert!(err.unwrap().contains("work profile"), "{url}");
            assert!(refused.effective_builtin_connectors().is_empty());
        }

        for url in [
            "http://127.0.0.1:8080/mcp",
            "https://localhost/mcp",
            "http://[::1]:9000/sse",
        ] {
            write(json!({
                "mcp_servers": [{
                    "name": "local",
                    "transport": "http",
                    "url": url
                }]
            }));
            assert!(
                load_study_policy_for_profile(&policy_path, euid(), StudyProfile::Work)
                    .1
                    .is_none(),
                "{url}"
            );
        }

        let work_injected = StudyAcpPolicy::default().mcp_servers_for_session_with_builtins_for_profile(
            Some("desk"),
            Some(Path::new("/usr/local/bin/astrolabe-ctl")),
            Some(&dir),
            StudyProfile::Work,
        );
        let env = work_injected[0]["env"].as_array().unwrap();
        assert!(env.iter().any(|e| e["name"] == "ASTROLABE_PROFILE" && e["value"] == "work"));
        assert!(env.iter().any(|e| e["name"] == "ASTROLABE_WORK_BUILD" && e["value"] == "1"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

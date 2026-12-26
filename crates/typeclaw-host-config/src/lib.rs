#![cfg_attr(test, allow(clippy::expect_used, clippy::panic, clippy::unwrap_used))]

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use typeclaw_core::EngineConfig;
use typeclaw_core::data::LanguageBundle;

const TERMINAL_BUNDLE_IDS: &[&str] = &[
    "co.zeit.hyper",
    "com.apple.Terminal",
    "com.github.wez.wezterm",
    "com.googlecode.iterm2",
    "com.mitchellh.ghostty",
    "dev.warp.Warp",
    "dev.warp.Warp-Preview",
    "dev.warp.Warp-Stable",
    "io.alacritty",
    "net.kovidgoyal.kitty",
    "org.alacritty",
    "org.wezfurlong.wezterm",
];

const TERMINAL_SURFACE_MARKERS: &[&str] = &[
    "alacritty",
    "console",
    "ghostty",
    "iterm",
    "kitty",
    "pty",
    "terminal",
    "tty",
    "vt100",
    "warp",
    "wezterm",
    "xterm",
];

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub engine: EngineSection,
    pub language: LanguageSection,
    pub packs: PacksSection,
    pub apps: AppsSection,
    pub macos: MacOSSection,
    pub data: DataSection,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct EngineSection {
    pub min_token_len: usize,
    pub max_token_len: usize,
    pub confidence_margin: f32,
    pub dict_exact_weight: f32,
    pub dict_prefix_weight: f32,
    pub ngram_only_confidence_margin: f32,
    pub bigram_weight: f32,
    pub trigram_weight: f32,
    pub length_normalize: bool,
    pub disable_on_internal_caps: bool,
}

impl Default for EngineSection {
    fn default() -> Self {
        let defaults = EngineConfig::default();
        Self {
            min_token_len: defaults.min_token_len,
            max_token_len: defaults.max_token_len,
            confidence_margin: defaults.confidence_margin,
            dict_exact_weight: defaults.dict_exact_weight,
            dict_prefix_weight: defaults.dict_prefix_weight,
            ngram_only_confidence_margin: defaults.ngram_only_confidence_margin,
            bigram_weight: defaults.bigram_weight,
            trigram_weight: defaults.trigram_weight,
            length_normalize: defaults.length_normalize,
            disable_on_internal_caps: defaults.disable_on_internal_caps,
        }
    }
}

impl From<EngineSection> for EngineConfig {
    fn from(value: EngineSection) -> Self {
        Self {
            min_token_len: value.min_token_len,
            max_token_len: value.max_token_len,
            confidence_margin: value.confidence_margin,
            dict_exact_weight: value.dict_exact_weight,
            dict_prefix_weight: value.dict_prefix_weight,
            ngram_only_confidence_margin: value.ngram_only_confidence_margin,
            bigram_weight: value.bigram_weight,
            trigram_weight: value.trigram_weight,
            length_normalize: value.length_normalize,
            disable_on_internal_caps: value.disable_on_internal_caps,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct LanguageSection {
    pub secondary: String,
}

impl Default for LanguageSection {
    fn default() -> Self {
        Self {
            secondary: "uk".to_owned(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct PacksSection {
    pub directory: Option<PathBuf>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppsSection {
    pub disable_bundle_ids: Vec<String>,
    #[serde(alias = "exclude_bundle_ids")]
    pub disable_auto_bundle_ids: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct MacOSSection {
    pub english_input_source_id: Option<String>,
    pub secondary_input_source_id: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DataSection {
    pub directory: Option<PathBuf>,
}

#[derive(Debug, Default)]
pub struct ConfigSource {
    pub config: Config,
    pub path: Option<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct ResolvedHostConfig {
    pub engine: EngineConfig,
    pub secondary_language: String,
    pub pack_directory: Option<PathBuf>,
    pub data_directory: Option<PathBuf>,
    pub app_policy: AppDisablePolicy,
    pub macos_input_sources: MacOSInputSourceConfig,
    pub source_path: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct HostEnvironment {
    pub config_path: Option<PathBuf>,
    pub data_directory: Option<PathBuf>,
    pub pack_directory: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

#[derive(Clone, Debug, Default)]
pub struct AppDisablePolicy {
    disable_bundle_ids: HashSet<String>,
    disable_auto_bundle_ids: HashSet<String>,
}

#[derive(Clone, Debug, Default)]
pub struct MacOSInputSourceConfig {
    pub english_input_source_id: Option<String>,
    pub secondary_input_source_id: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct HostSurfaceFacts {
    pub secure_input: bool,
    pub bundle_id: Option<String>,
    pub application_name: Option<String>,
    pub input_client_class: Option<String>,
    pub focused_element_role: Option<String>,
    pub focused_element_subrole: Option<String>,
    pub focused_element_role_description: Option<String>,
    pub focused_element_identifier: Option<String>,
    pub focused_element_description: Option<String>,
    pub focused_element_context: Option<String>,
    pub focused_window_title: Option<String>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct HostSurfaceFactsView<'a> {
    pub secure_input: bool,
    pub bundle_id: Option<&'a str>,
    pub application_name: Option<&'a str>,
    pub input_client_class: Option<&'a str>,
    pub focused_element_role: Option<&'a str>,
    pub focused_element_subrole: Option<&'a str>,
    pub focused_element_role_description: Option<&'a str>,
    pub focused_element_identifier: Option<&'a str>,
    pub focused_element_description: Option<&'a str>,
    pub focused_element_context: Option<&'a str>,
    pub focused_window_title: Option<&'a str>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HostInputPolicyReason {
    Normal,
    SecureInput,
    TerminalBundle,
    TerminalSurface,
    DisabledBundle,
    AutomaticProcessingDisabledBundle,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HostInputPolicy {
    pub disable_automatic_processing: bool,
    pub disable_manual_switch: bool,
    pub terminal_surface: bool,
    pub reason: HostInputPolicyReason,
}

impl Default for HostInputPolicy {
    fn default() -> Self {
        Self {
            disable_automatic_processing: false,
            disable_manual_switch: false,
            terminal_surface: false,
            reason: HostInputPolicyReason::Normal,
        }
    }
}

impl Config {
    /// Resolves the config in precedence order:
    /// 1. explicit path if supplied,
    /// 2. `$TYPECLAW_CONFIG` if set,
    /// 3. `~/.config/typeclaw/config.toml` if it exists,
    /// 4. compile-time defaults.
    pub fn load(explicit: Option<&Path>) -> Result<ConfigSource, String> {
        Self::load_with_environment(explicit, &HostEnvironment::from_process())
    }

    pub fn load_with_environment(
        explicit: Option<&Path>,
        environment: &HostEnvironment,
    ) -> Result<ConfigSource, String> {
        if let Some(path) = explicit {
            return read_path(path).map(|config| ConfigSource {
                config,
                path: Some(path.to_path_buf()),
            });
        }
        if let Some(path) = environment.config_path.as_deref() {
            return read_path(path).map(|config| ConfigSource {
                config,
                path: Some(path.to_path_buf()),
            });
        }
        if let Some(home_path) = home_default_with_environment(environment)
            && home_path.is_file()
        {
            return read_path(&home_path).map(|config| ConfigSource {
                config,
                path: Some(home_path),
            });
        }
        Ok(ConfigSource {
            config: Config::default(),
            path: None,
        })
    }
}

impl ResolvedHostConfig {
    pub fn load(explicit: Option<&Path>) -> Result<Self, String> {
        Self::load_with_environment(explicit, &HostEnvironment::from_process())
    }

    pub fn load_with_environment(
        explicit: Option<&Path>,
        environment: &HostEnvironment,
    ) -> Result<Self, String> {
        let source = Config::load_with_environment(explicit, environment)?;
        Self::from_source(source, environment)
    }

    pub fn from_source(
        source: ConfigSource,
        environment: &HostEnvironment,
    ) -> Result<Self, String> {
        let engine: EngineConfig = source.config.engine.into();
        engine
            .validate()
            .map_err(|e| format!("invalid engine config: {e}"))?;

        let secondary_language = normalized_secondary_id(&source.config);
        typeclaw_core::data::validate_secondary_id(&secondary_language)
            .map_err(|e| format!("invalid language.secondary: {e}"))?;
        let macos_input_sources = MacOSInputSourceConfig::from_config(&source.config);
        let data_directory = configured_data_dir_with_environment(&source.config, environment);
        validate_data_directory_secondary(&secondary_language, data_directory.as_deref())?;
        let pack_directory = configured_pack_dir_with_environment(&source.config, environment);

        Ok(Self {
            engine,
            secondary_language,
            pack_directory,
            data_directory,
            app_policy: AppDisablePolicy::from_bundle_ids(
                source.config.apps.disable_bundle_ids.clone(),
                source.config.apps.disable_auto_bundle_ids.clone(),
            ),
            macos_input_sources,
            source_path: source.path,
        })
    }

    pub fn engine_source_description(&self) -> String {
        if self.data_directory.is_some() {
            "data_dir".to_owned()
        } else if self.secondary_language == "uk" {
            "embedded".to_owned()
        } else {
            format!("pack:{}", self.secondary_language)
        }
    }

    pub fn selected_pack_path(&self) -> Option<PathBuf> {
        let pack_directory = self.pack_directory.as_ref()?;
        Some(pack_directory.join(&self.secondary_language))
    }

    pub fn build_engine(&self) -> Result<typeclaw_core::Engine, String> {
        typeclaw_core::Engine::with_shared_bundle(self.engine, self.load_language_bundle()?)
            .map_err(|error| error.to_string())
    }

    pub fn load_language_bundle(&self) -> Result<Arc<LanguageBundle>, String> {
        if let Some(data_directory) = self.data_directory.as_deref() {
            return LanguageBundle::from_data_dir(data_directory)
                .map(Arc::new)
                .map_err(|error| {
                    format!("load data directory {}: {error}", data_directory.display())
                });
        }
        if self.secondary_language == "uk" {
            return LanguageBundle::embedded_shared()
                .map_err(|error| format!("load embedded data: {error}"));
        }
        let pack_path = self.selected_pack_path().ok_or_else(|| {
            format!(
                "no pack directory resolved for secondary language '{}'",
                self.secondary_language
            )
        })?;
        LanguageBundle::from_secondary_pack_dir(&pack_path)
            .map(Arc::new)
            .map_err(|error| format!("load pack {}: {error}", pack_path.display()))
    }

    pub fn resolve_input_policy(&self, facts: &HostSurfaceFacts) -> HostInputPolicy {
        self.resolve_input_policy_view(&facts.as_view())
    }

    pub fn resolve_input_policy_view(&self, facts: &HostSurfaceFactsView<'_>) -> HostInputPolicy {
        if facts.secure_input {
            return HostInputPolicy {
                disable_automatic_processing: true,
                disable_manual_switch: true,
                terminal_surface: false,
                reason: HostInputPolicyReason::SecureInput,
            };
        }

        if facts.bundle_id.is_some_and(is_terminal_bundle_id) {
            return terminal_policy(HostInputPolicyReason::TerminalBundle);
        }

        if facts.is_terminal_surface() {
            return terminal_policy(HostInputPolicyReason::TerminalSurface);
        }

        if let Some(bundle_id) = facts.bundle_id {
            if self.app_policy.disables_bundle(bundle_id) {
                return HostInputPolicy {
                    disable_automatic_processing: true,
                    disable_manual_switch: true,
                    terminal_surface: false,
                    reason: HostInputPolicyReason::DisabledBundle,
                };
            }
            if self.app_policy.disables_automatic_processing(bundle_id) {
                return HostInputPolicy {
                    disable_automatic_processing: true,
                    disable_manual_switch: false,
                    terminal_surface: false,
                    reason: HostInputPolicyReason::AutomaticProcessingDisabledBundle,
                };
            }
        }

        HostInputPolicy::default()
    }
}

impl HostEnvironment {
    pub fn from_process() -> Self {
        Self {
            config_path: env::var_os("TYPECLAW_CONFIG").map(PathBuf::from),
            data_directory: env::var_os("TYPECLAW_DATA_DIR").map(PathBuf::from),
            pack_directory: env::var_os("TYPECLAW_PACK_DIR").map(PathBuf::from),
            home: env::var_os("HOME").map(PathBuf::from),
        }
    }
}

impl AppDisablePolicy {
    pub fn from_toml(text: &str) -> Result<Self, toml::de::Error> {
        let config: Config = toml::from_str(text)?;
        Ok(Self::from_bundle_ids(
            config.apps.disable_bundle_ids,
            config.apps.disable_auto_bundle_ids,
        ))
    }

    pub fn from_bundle_ids(
        disable_bundle_ids: impl IntoIterator<Item = String>,
        disable_auto_bundle_ids: impl IntoIterator<Item = String>,
    ) -> Self {
        let disable_bundle_ids = normalized_bundle_ids(disable_bundle_ids);
        let mut disable_auto_bundle_ids = normalized_bundle_ids(disable_auto_bundle_ids);
        disable_auto_bundle_ids.retain(|bundle_id| !disable_bundle_ids.contains(bundle_id));

        Self {
            disable_bundle_ids,
            disable_auto_bundle_ids,
        }
    }

    pub fn disables_bundle(&self, bundle_id: &str) -> bool {
        self.disable_bundle_ids
            .contains(normalized_id(bundle_id).as_ref())
    }

    pub fn disables_automatic_processing(&self, bundle_id: &str) -> bool {
        let id = normalized_id(bundle_id);
        self.disable_bundle_ids.contains(id.as_ref())
            || self.disable_auto_bundle_ids.contains(id.as_ref())
    }

    pub fn disable_bundle_count(&self) -> usize {
        self.disable_bundle_ids.len()
    }

    pub fn disable_auto_bundle_count(&self) -> usize {
        self.disable_auto_bundle_ids.len()
    }

    pub fn is_empty(&self) -> bool {
        self.disable_bundle_ids.is_empty() && self.disable_auto_bundle_ids.is_empty()
    }
}

impl MacOSInputSourceConfig {
    fn from_config(config: &Config) -> Self {
        Self {
            english_input_source_id: normalized_optional_string(
                config.macos.english_input_source_id.as_deref(),
            ),
            secondary_input_source_id: normalized_optional_string(
                config.macos.secondary_input_source_id.as_deref(),
            ),
        }
    }
}

impl HostSurfaceFacts {
    fn as_view(&self) -> HostSurfaceFactsView<'_> {
        HostSurfaceFactsView {
            secure_input: self.secure_input,
            bundle_id: self.bundle_id.as_deref(),
            application_name: self.application_name.as_deref(),
            input_client_class: self.input_client_class.as_deref(),
            focused_element_role: self.focused_element_role.as_deref(),
            focused_element_subrole: self.focused_element_subrole.as_deref(),
            focused_element_role_description: self.focused_element_role_description.as_deref(),
            focused_element_identifier: self.focused_element_identifier.as_deref(),
            focused_element_description: self.focused_element_description.as_deref(),
            focused_element_context: self.focused_element_context.as_deref(),
            focused_window_title: self.focused_window_title.as_deref(),
        }
    }
}

impl HostSurfaceFactsView<'_> {
    fn is_terminal_surface(&self) -> bool {
        [
            self.input_client_class,
            self.focused_element_role,
            self.focused_element_subrole,
            self.focused_element_role_description,
            self.focused_element_identifier,
            self.focused_element_description,
        ]
        .into_iter()
        .flatten()
        .any(|value| terminal_surface_marker(value).is_some())
            || self.focused_element_context.is_some_and(|context| {
                terminal_surface_marker(context).is_some_and(|marker| {
                    // AX flattens ancestor roles, IDs and descriptions. Only
                    // explicit container identifiers are safe to discount.
                    !is_editor_container(context, marker, || {
                        matches!(
                            self.focused_element_role,
                            Some("AXTextField" | "AXTextArea")
                        ) && context.split_ascii_whitespace().all(|word| {
                            terminal_surface_marker(word).is_none()
                                || word.eq_ignore_ascii_case("app-shell")
                                || word.eq_ignore_ascii_case("document-shell")
                        })
                    })
                })
            })
    }
}

fn terminal_policy(reason: HostInputPolicyReason) -> HostInputPolicy {
    HostInputPolicy {
        disable_automatic_processing: true,
        disable_manual_switch: true,
        terminal_surface: true,
        reason,
    }
}

fn is_terminal_bundle_id(bundle_id: &str) -> bool {
    TERMINAL_BUNDLE_IDS
        .iter()
        .any(|terminal_bundle_id| bundle_id.eq_ignore_ascii_case(terminal_bundle_id))
}

/// Return only a known policy marker, never the input string. A stronger
/// signal must win even if a layout class contains "shell" first.
pub fn terminal_surface_marker(value: &str) -> Option<&'static str> {
    let lower = value.to_ascii_lowercase();
    if lower.contains("pseudo terminal") {
        return Some("terminal");
    }
    let mut shell = None;
    for token in lower.split(|ch: char| !ch.is_ascii_alphanumeric()) {
        if token == "shell" {
            shell = Some("shell");
        } else if !token.is_empty()
            && let Some(&marker) = TERMINAL_SURFACE_MARKERS.iter().find(|&&m| m == token)
        {
            return Some(marker);
        }
    }
    shell
}

/// A weak shell class only qualifies on an ancestor of a text control.
/// A prompt, session or other terminal signal always wins.
pub fn is_editor_container(class: &str, marker: &str, ancestor: impl FnOnce() -> bool) -> bool {
    marker == "shell" && !shell_prompt(class) && ancestor()
}

fn shell_prompt(class: &str) -> bool {
    class
        .split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|token| {
            [
                "prompt",
                "command",
                "session",
                "interactive",
                "input",
                "repl",
                "powershell",
                "bash",
                "zsh",
            ]
            .iter()
            .any(|part| token.eq_ignore_ascii_case(part))
        })
}

fn normalized_id(id: &str) -> std::borrow::Cow<'_, str> {
    if id.bytes().any(|c| c.is_ascii_uppercase()) {
        id.to_ascii_lowercase().into()
    } else {
        id.into()
    }
}

fn normalized_bundle_ids(bundle_ids: impl IntoIterator<Item = String>) -> HashSet<String> {
    bundle_ids
        .into_iter()
        .filter_map(|bundle_id| {
            let trimmed = bundle_id.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_ascii_lowercase())
        })
        .collect()
}

fn normalized_optional_string(value: Option<&str>) -> Option<String> {
    let trimmed = value?.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub fn read_path(path: &Path) -> Result<Config, String> {
    let bytes =
        fs::read_to_string(path).map_err(|e| format!("read config {}: {e}", path.display()))?;
    toml::from_str::<Config>(&bytes).map_err(|e| format!("parse config {}: {e}", path.display()))
}

pub fn home_default() -> Option<PathBuf> {
    home_default_with_environment(&HostEnvironment::from_process())
}

pub fn home_default_with_environment(environment: &HostEnvironment) -> Option<PathBuf> {
    Some(
        environment
            .home
            .as_ref()?
            .join(".config/typeclaw/config.toml"),
    )
}

pub fn default_pack_dir() -> Option<PathBuf> {
    default_pack_dir_with_environment(&HostEnvironment::from_process())
}

pub fn default_pack_dir_with_environment(environment: &HostEnvironment) -> Option<PathBuf> {
    let home = environment.home.as_ref()?;

    #[cfg(target_os = "macos")]
    {
        Some(
            home.join("Library")
                .join("Application Support")
                .join("TypeClaw")
                .join("packs"),
        )
    }

    #[cfg(not(target_os = "macos"))]
    {
        Some(home.join(".local/share/typeclaw/packs"))
    }
}

pub fn configured_data_dir(config: &Config) -> Option<PathBuf> {
    configured_data_dir_with_environment(config, &HostEnvironment::from_process())
}

pub fn configured_data_dir_with_environment(
    config: &Config,
    environment: &HostEnvironment,
) -> Option<PathBuf> {
    environment
        .data_directory
        .clone()
        .or_else(|| config.data.directory.clone())
}

pub fn configured_pack_dir(config: &Config) -> Option<PathBuf> {
    configured_pack_dir_with_environment(config, &HostEnvironment::from_process())
}

pub fn configured_pack_dir_with_environment(
    config: &Config,
    environment: &HostEnvironment,
) -> Option<PathBuf> {
    environment
        .pack_directory
        .clone()
        .or_else(|| config.packs.directory.clone())
        .or_else(|| default_pack_dir_with_environment(environment))
}

pub fn normalized_secondary_id(config: &Config) -> String {
    let id = config.language.secondary.trim();
    if id.is_empty() {
        "uk".to_owned()
    } else {
        id.to_owned()
    }
}

fn validate_data_directory_secondary(
    secondary_language: &str,
    data_directory: Option<&Path>,
) -> Result<(), String> {
    if data_directory.is_some() && secondary_language != "uk" {
        return Err(format!(
            "data.directory/TYPECLAW_DATA_DIR currently loads only embedded-format English + Ukrainian artifacts; language.secondary must be 'uk', got '{secondary_language}'"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        AppDisablePolicy, Config, ConfigSource, HostEnvironment, HostInputPolicyReason,
        HostSurfaceFacts, ResolvedHostConfig, configured_data_dir_with_environment,
        configured_pack_dir_with_environment, default_pack_dir_with_environment,
        home_default_with_environment, normalized_secondary_id,
    };

    #[test]
    fn parses_app_disable_policy_from_full_config() {
        let policy = AppDisablePolicy::from_toml(
            r#"
[engine]
min_token_len = 4

[apps]
disable_bundle_ids = [
    "com.example.Editor",
    " com.apple.Terminal ",
    "",
]

disable_auto_bundle_ids = [
    "com.tinyspeck.slackmacgap",
    "com.example.Editor",
]

"#,
        )
        .unwrap();

        assert_eq!(policy.disable_bundle_count(), 2);
        assert_eq!(policy.disable_auto_bundle_count(), 1);
        assert!(policy.disables_bundle("com.example.Editor"));
        assert!(policy.disables_bundle("com.apple.Terminal"));
        assert!(policy.disables_automatic_processing("com.example.Editor"));
        assert!(policy.disables_automatic_processing("com.tinyspeck.slackmacgap"));
        assert!(!policy.disables_bundle("com.tinyspeck.slackmacgap"));
        assert!(!policy.disables_automatic_processing("com.apple.TextEdit"));
    }

    #[test]
    fn legacy_app_disable_alias_maps_to_auto_disable() {
        let policy = AppDisablePolicy::from_toml(
            r#"
[apps]
exclude_bundle_ids = ["com.example.Editor"]
"#,
        )
        .unwrap();

        assert!(!policy.disables_bundle("com.example.Editor"));
        assert!(policy.disables_automatic_processing("com.example.Editor"));
    }

    #[test]
    fn config_rejects_unknown_root_and_section_fields() {
        let root_error = toml::from_str::<Config>("unknown = true").unwrap_err();
        assert!(root_error.to_string().contains("unknown field"));

        let section_error = toml::from_str::<Config>(
            r#"
[apps]
disable_bundle_id = ["com.example.Editor"]
"#,
        )
        .unwrap_err();
        assert!(section_error.to_string().contains("disable_bundle_id"));
    }

    #[test]
    fn missing_apps_section_means_no_app_policy() {
        let policy = AppDisablePolicy::from_toml("[language]\nsecondary = \"uk\"\n").unwrap();

        assert!(policy.is_empty());
    }

    #[test]
    fn terminal_bundle_policy_disables_auto_and_manual() {
        let resolved = ResolvedHostConfig::from_source(
            ConfigSource {
                config: Config::default(),
                path: None,
            },
            &HostEnvironment::default(),
        )
        .unwrap();
        let policy = resolved.resolve_input_policy(&HostSurfaceFacts {
            bundle_id: Some("com.googlecode.iterm2".to_owned()),
            ..HostSurfaceFacts::default()
        });

        assert_eq!(policy.reason, HostInputPolicyReason::TerminalBundle);
        assert!(policy.disable_automatic_processing);
        assert!(policy.disable_manual_switch);
        assert!(policy.terminal_surface);
    }

    #[test]
    fn terminal_surface_policy_disables_auto_and_manual_inside_other_apps() {
        let resolved = ResolvedHostConfig::from_source(
            ConfigSource {
                config: Config::default(),
                path: None,
            },
            &HostEnvironment::default(),
        )
        .unwrap();
        let policy = resolved.resolve_input_policy(&HostSurfaceFacts {
            bundle_id: Some("com.example.Editor".to_owned()),
            focused_element_identifier: Some("workspace-terminal-panel".to_owned()),
            ..HostSurfaceFacts::default()
        });

        assert_eq!(policy.reason, HostInputPolicyReason::TerminalSurface);
        assert!(policy.disable_automatic_processing);
        assert!(policy.disable_manual_switch);
        assert!(policy.terminal_surface);
    }

    #[test]
    fn terminal_surface_policy_uses_focused_element_context() {
        let resolved = ResolvedHostConfig::from_source(
            ConfigSource {
                config: Config::default(),
                path: None,
            },
            &HostEnvironment::default(),
        )
        .unwrap();
        let policy = resolved.resolve_input_policy(&HostSurfaceFacts {
            bundle_id: Some("com.example.Editor".to_owned()),
            focused_element_role: Some("AXTextArea".to_owned()),
            focused_element_context: Some("AXGroup workspace-terminal-panel".to_owned()),
            ..HostSurfaceFacts::default()
        });

        assert_eq!(policy.reason, HostInputPolicyReason::TerminalSurface);
        assert!(policy.disable_automatic_processing);
        assert!(policy.disable_manual_switch);
        assert!(policy.terminal_surface);
    }

    #[test]
    fn only_weak_ancestor_markers_can_describe_editor_containers() {
        for (context, blocked) in [
            ("AXGroup app-shell", false),
            ("AXGroup document-shell grid", false),
            ("app-shell terminal", true),
            ("document-shell prompt", true),
            ("app-shell shell", true),
            ("shell", true),
        ] {
            let facts = super::HostSurfaceFactsView {
                focused_element_role: Some("AXTextArea"),
                focused_element_context: Some(context),
                ..Default::default()
            };
            assert_eq!(facts.is_terminal_surface(), blocked, "{context}");
        }
    }

    #[test]
    fn shell_token_in_a_focused_class_still_blocks_both_modes() {
        let config =
            ResolvedHostConfig::load_with_environment(None, &HostEnvironment::default()).unwrap();
        for class in ["document-shell grid", "SHELL__container", "shell"] {
            let policy = config.resolve_input_policy_view(&super::HostSurfaceFactsView {
                input_client_class: Some(class),
                ..Default::default()
            });
            assert_eq!(policy.reason, HostInputPolicyReason::TerminalSurface);
            assert_eq!(super::terminal_surface_marker(class), Some("shell"));
            assert!(policy.disable_manual_switch && policy.disable_automatic_processing);
        }
        for class in ["document grid", "container", "shellfish"] {
            assert_eq!(super::terminal_surface_marker(class), None);
        }
    }

    #[test]
    fn terminal_surface_policy_ignores_low_signal_titles() {
        let resolved = ResolvedHostConfig::from_source(
            ConfigSource {
                config: Config::default(),
                path: None,
            },
            &HostEnvironment::default(),
        )
        .unwrap();
        let policy = resolved.resolve_input_policy(&HostSurfaceFacts {
            bundle_id: Some("com.apple.TextEdit".to_owned()),
            focused_window_title: Some("terminal notes".to_owned()),
            focused_element_description: Some("shellfish recipe".to_owned()),
            focused_element_context: Some("document editor group".to_owned()),
            ..HostSurfaceFacts::default()
        });

        assert_eq!(policy.reason, HostInputPolicyReason::Normal);
        assert!(!policy.disable_automatic_processing);
    }

    #[test]
    fn auto_disabled_bundle_still_allows_manual_switch() {
        let config = toml::from_str::<Config>(
            r#"
[apps]
disable_auto_bundle_ids = ["com.microsoft.VSCode"]

[macos]
english_input_source_id = " com.apple.keylayout.ABC "
secondary_input_source_id = " com.apple.keylayout.Ukrainian "
"#,
        )
        .unwrap();
        let resolved = ResolvedHostConfig::from_source(
            ConfigSource { config, path: None },
            &HostEnvironment::default(),
        )
        .unwrap();
        let policy = resolved.resolve_input_policy(&HostSurfaceFacts {
            bundle_id: Some("com.microsoft.VSCode".to_owned()),
            ..HostSurfaceFacts::default()
        });

        assert_eq!(
            policy.reason,
            HostInputPolicyReason::AutomaticProcessingDisabledBundle
        );
        assert!(policy.disable_automatic_processing);
        assert!(!policy.disable_manual_switch);
        assert!(!policy.terminal_surface);
    }

    #[test]
    fn secure_input_precedes_every_other_policy() {
        let resolved = ResolvedHostConfig::from_source(
            ConfigSource {
                config: Config::default(),
                path: None,
            },
            &HostEnvironment::default(),
        )
        .unwrap();
        let policy = resolved.resolve_input_policy(&HostSurfaceFacts {
            secure_input: true,
            bundle_id: Some("com.googlecode.iterm2".to_owned()),
            ..HostSurfaceFacts::default()
        });

        assert_eq!(policy.reason, HostInputPolicyReason::SecureInput);
        assert!(policy.disable_automatic_processing);
        assert!(policy.disable_manual_switch);
        assert!(!policy.terminal_surface);
    }

    #[test]
    fn config_defaults_match_embedded_secondary() {
        let config = Config::default();

        assert_eq!(normalized_secondary_id(&config), "uk");
        assert_eq!(config.engine.min_token_len, 4);
    }

    #[test]
    fn environment_overrides_data_and_pack_dirs() {
        let config = toml::from_str::<Config>(
            r#"
[packs]
directory = "/from/config/packs"

[data]
directory = "/from/config/data"
"#,
        )
        .unwrap();
        let environment = HostEnvironment {
            data_directory: Some("/from/env/data".into()),
            pack_directory: Some("/from/env/packs".into()),
            ..HostEnvironment::default()
        };

        assert_eq!(
            configured_data_dir_with_environment(&config, &environment),
            Some("/from/env/data".into())
        );
        assert_eq!(
            configured_pack_dir_with_environment(&config, &environment),
            Some("/from/env/packs".into())
        );
    }

    #[test]
    fn resolved_host_config_trims_language_and_builds_app_policy() {
        let config = toml::from_str::<Config>(
            r#"
[language]
secondary = " uk "

[apps]
disable_auto_bundle_ids = ["com.microsoft.VSCode"]

[macos]
english_input_source_id = " com.apple.keylayout.ABC "
secondary_input_source_id = " com.apple.keylayout.Ukrainian "
"#,
        )
        .unwrap();
        let resolved = ResolvedHostConfig::from_source(
            ConfigSource {
                config,
                path: Some("/tmp/typeclaw.toml".into()),
            },
            &HostEnvironment::default(),
        )
        .unwrap();

        assert_eq!(resolved.secondary_language, "uk");
        assert_eq!(resolved.source_path, Some("/tmp/typeclaw.toml".into()));
        assert!(
            resolved
                .app_policy
                .disables_automatic_processing("com.microsoft.VSCode")
        );
        assert_eq!(
            resolved.macos_input_sources.english_input_source_id,
            Some("com.apple.keylayout.ABC".to_owned())
        );
        assert_eq!(
            resolved.macos_input_sources.secondary_input_source_id,
            Some("com.apple.keylayout.Ukrainian".to_owned())
        );
        assert_eq!(resolved.engine_source_description(), "embedded");
    }

    #[test]
    fn resolved_host_config_rejects_invalid_secondary_language_ids() {
        for secondary in ["../uk", "uk/../en", "en"] {
            let config = toml::from_str::<Config>(&format!(
                r#"
[language]
secondary = "{secondary}"
"#
            ))
            .unwrap();

            let error = ResolvedHostConfig::from_source(
                ConfigSource { config, path: None },
                &HostEnvironment::default(),
            )
            .unwrap_err();
            assert!(error.contains("language.secondary"));
        }
    }

    #[test]
    fn explicit_source_ids_are_opaque_until_keyboard_probe() {
        let mut config = Config::default();
        config.macos.secondary_input_source_id = Some("com.user.keylayout.uk-typographic".into());
        let resolved = ResolvedHostConfig::from_source(
            ConfigSource { config, path: None },
            &HostEnvironment::default(),
        )
        .unwrap();
        assert!(resolved.build_engine().is_ok());
    }

    #[test]
    fn exclusions_ignore_ascii_case_for_both_hosts() {
        let policy = AppDisablePolicy::from_bundle_ids(
            ["com.microsoft.VSCode".into(), "com.microsoft.vscode".into()],
            ["com.Example.Test".into()],
        );
        assert_eq!(policy.disable_bundle_count(), 1);
        assert!(policy.disables_bundle("COM.MICROSOFT.VSCODE"));
        assert!(policy.disables_automatic_processing("com.microsoft.vscode"));
        assert!(policy.disables_automatic_processing("COM.example.test"));
        assert!(!policy.disables_bundle("com.example.test"));
    }

    #[test]
    fn resolved_host_config_rejects_data_directory_with_non_uk_secondary() {
        let config = toml::from_str::<Config>(
            r#"
[language]
secondary = "pl"

[data]
directory = "/tmp/typeclaw-data"
"#,
        )
        .unwrap();

        let error = ResolvedHostConfig::from_source(
            ConfigSource { config, path: None },
            &HostEnvironment::default(),
        )
        .unwrap_err();

        assert!(error.contains("data.directory"));
        assert!(error.contains("language.secondary must be 'uk'"));
    }

    #[test]
    fn resolved_host_config_accepts_embedded_ukrainian_macos_source_match() {
        let config = toml::from_str::<Config>(
            r#"
[language]
secondary = "uk"

[macos]
secondary_input_source_id = "com.apple.keylayout.Ukrainian"
"#,
        )
        .unwrap();

        let resolved = ResolvedHostConfig::from_source(
            ConfigSource { config, path: None },
            &HostEnvironment::default(),
        )
        .unwrap();

        assert_eq!(resolved.secondary_language, "uk");
        assert_eq!(
            resolved.macos_input_sources.secondary_input_source_id,
            Some("com.apple.keylayout.Ukrainian".to_owned())
        );
    }

    #[test]
    fn default_paths_derive_from_home() {
        let environment = HostEnvironment {
            home: Some("/Users/example".into()),
            ..HostEnvironment::default()
        };

        assert_eq!(
            home_default_with_environment(&environment),
            Some("/Users/example/.config/typeclaw/config.toml".into())
        );
        let pack_dir = default_pack_dir_with_environment(&environment).unwrap();

        #[cfg(target_os = "macos")]
        assert_eq!(
            pack_dir,
            std::path::PathBuf::from("/Users/example/Library/Application Support/TypeClaw/packs")
        );

        #[cfg(not(target_os = "macos"))]
        assert_eq!(
            pack_dir,
            std::path::PathBuf::from("/Users/example/.local/share/typeclaw/packs")
        );
    }
}

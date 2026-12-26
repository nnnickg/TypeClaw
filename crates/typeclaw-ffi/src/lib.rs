#![cfg_attr(test, allow(clippy::expect_used, clippy::panic, clippy::unwrap_used))]

mod transaction;
pub use transaction::*;

use std::cell::RefCell;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::Arc;

use typeclaw_core::data::LanguageBundle;
use typeclaw_core::edit::Snapshot;
use typeclaw_core::sources::{MAP_LEN, Source, Sources};
use typeclaw_core::typing::{Action, Check, Replacement, Typing};
use typeclaw_core::{
    Engine, EngineConfig, InputEvent, Layout, LetterEvent, ObservationAction, PhysicalKey,
};
use typeclaw_host_config::{
    Config, ConfigSource, HostEnvironment, HostInputPolicy, HostInputPolicyReason,
    HostSurfaceFactsView, ResolvedHostConfig,
};

#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_readback_timeout_ms() -> u32 {
    ffi_guard(0, || typeclaw_core::edit::READBACK_TIMEOUT_MS)
}

#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_correction_delay_ms(manual: u8, interval_us: u64) -> u32 {
    ffi_guard(0, || {
        typeclaw_core::edit::correction_delay_ms(manual != 0, interval_us)
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_readback_delay_ms(attempt: u32) -> u32 {
    ffi_guard(0, || typeclaw_core::edit::readback_delay_ms(attempt))
}

pub const TC_EVENT_LETTER: u8 = 0;
pub const TC_EVENT_BACKSPACE: u8 = 1;
pub const TC_EVENT_END_TOKEN: u8 = 2;
pub const TC_EVENT_LITERAL: u8 = 3;
pub const TC_EVENT_DELETE: u8 = 4;
pub const TC_EVENT_LEFT: u8 = 5;
pub const TC_EVENT_RIGHT: u8 = 6;
pub const TC_EVENT_SPACE: u8 = 7;

pub const TC_MOD_CAPS: u8 = 0x10;
pub const TC_MOD_SHIFT: u8 = 0x01;
pub const TC_MOD_CONTROL: u8 = 0x02;
pub const TC_MOD_OPTION: u8 = 0x04;
pub const TC_MOD_COMMAND: u8 = 0x08;

pub const TC_CONTEXT_SECURE_INPUT: u32 = 0x01;
pub const TC_CONTEXT_AUTOMATIC_PROCESSING_DISABLED: u32 = 0x02;
pub const TC_CONTEXT_AUTOMATIC_SWITCHING_DISABLED: u32 = 0x04;

pub const TC_HOST_POLICY_SECURE_INPUT: u32 = 0x01;
pub const TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED: u32 = 0x02;
pub const TC_HOST_POLICY_MANUAL_SWITCH_DISABLED: u32 = 0x04;
pub const TC_HOST_POLICY_TERMINAL_SURFACE: u32 = 0x08;

pub const TC_HOST_POLICY_REASON_NORMAL: u8 = 0;
pub const TC_HOST_POLICY_REASON_SECURE_INPUT: u8 = 1;
pub const TC_HOST_POLICY_REASON_TERMINAL_BUNDLE: u8 = 2;
pub const TC_HOST_POLICY_REASON_TERMINAL_SURFACE: u8 = 3;
pub const TC_HOST_POLICY_REASON_DISABLED_BUNDLE: u8 = 4;
pub const TC_HOST_POLICY_REASON_AUTOMATIC_PROCESSING_DISABLED_BUNDLE: u8 = 5;
pub const TC_HOST_POLICY_REASON_UNAVAILABLE_HOST_CONFIG: u8 = 255;

pub const TC_OBSERVATION_NONE: u8 = 0;
pub const TC_OBSERVATION_SWITCH_FUTURE_LAYOUT: u8 = 1;
pub const TC_OBSERVATION_RESET_TOKEN: u8 = 2;

pub const TC_LAYOUT_ENGLISH: u8 = 0;
pub const TC_LAYOUT_SECONDARY: u8 = 1;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TcEvent {
    pub tag: u8,
    pub physical: u8,
    pub modifiers: u8,
    pub codepoint: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TcEngineConfig {
    pub min_token_len: usize,
    pub max_token_len: usize,
    pub confidence_margin: f32,
    pub dict_exact_weight: f32,
    pub dict_prefix_weight: f32,
    pub ngram_only_confidence_margin: f32,
    pub bigram_weight: f32,
    pub trigram_weight: f32,
    pub length_normalize: u8,
    pub disable_on_internal_caps: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TcObservation {
    pub tag: u8,
    pub layout: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TcHostSurfaceFacts {
    pub secure_input: u8,
    pub bundle_id_utf8: *const c_char,
    pub application_name_utf8: *const c_char,
    pub input_client_class_utf8: *const c_char,
    pub focused_element_role_utf8: *const c_char,
    pub focused_element_subrole_utf8: *const c_char,
    pub focused_element_role_description_utf8: *const c_char,
    pub focused_element_identifier_utf8: *const c_char,
    pub focused_element_description_utf8: *const c_char,
    pub focused_element_context_utf8: *const c_char,
    pub focused_window_title_utf8: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct TcHostInputPolicy {
    pub flags: u32,
    pub reason: u8,
}

pub struct TcEngine {
    sources: Sources,
    typing: Typing,
    native: bool,
    engine: Engine,
    legacy_pending: Option<Replacement>,
}

pub struct TcHostConfig {
    config: ResolvedHostConfig,
    source_path: Option<CString>,
    secondary_language: CString,
    pack_directory: Option<CString>,
    data_directory: Option<CString>,
    engine_source: CString,
    macos_english_input_source_id: Option<CString>,
    macos_secondary_input_source_id: Option<CString>,
}

thread_local! {
    static LAST_ERROR: RefCell<Option<CString>> = const { RefCell::new(None) };
}

fn set_last_error(message: impl Into<String>) {
    let message = message.into().replace('\0', "\\0");
    let error = CString::new(message).ok().or_else(|| {
        CString::from_vec_with_nul(b"typeclaw error contained invalid bytes\0".to_vec()).ok()
    });
    if let Some(error) = error {
        LAST_ERROR.with(|last_error| {
            *last_error.borrow_mut() = Some(error);
        });
    }
}

fn clear_last_error() {
    LAST_ERROR.with(|last_error| {
        *last_error.borrow_mut() = None;
    });
}

fn ffi_guard<T>(fallback: T, call: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(call)) {
        Ok(value) => value,
        Err(payload) => {
            set_last_error(panic_message(payload.as_ref()));
            fallback
        }
    }
}

fn ffi_guard_void(call: impl FnOnce()) {
    ffi_guard((), call);
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        format!("panic crossed TypeClaw FFI boundary: {message}")
    } else if let Some(message) = payload.downcast_ref::<String>() {
        format!("panic crossed TypeClaw FFI boundary: {message}")
    } else {
        "panic crossed TypeClaw FFI boundary".to_owned()
    }
}

fn embedded_bundle() -> Result<Arc<LanguageBundle>, String> {
    LanguageBundle::embedded_shared().map_err(|error| format!("load embedded data: {error}"))
}

fn data_dir_bundle(path: &Path) -> Result<Arc<LanguageBundle>, String> {
    LanguageBundle::from_data_dir(path)
        .map(Arc::new)
        .map_err(|error| format!("load data directory {}: {error}", path.display()))
}

fn pack_dir_bundle(path: &Path) -> Result<Arc<LanguageBundle>, String> {
    LanguageBundle::from_secondary_pack_dir(path)
        .map(Arc::new)
        .map_err(|error| format!("load pack {}: {error}", path.display()))
}

#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_last_error_message() -> *const c_char {
    ffi_guard(std::ptr::null(), || {
        LAST_ERROR.with(|last_error| {
            last_error
                .borrow()
                .as_ref()
                .map(|error| error.as_ptr())
                .unwrap_or(std::ptr::null())
        })
    })
}

impl TcObservation {
    fn write(&mut self, action: ObservationAction) {
        self.tag = TC_OBSERVATION_NONE;
        self.layout = TC_LAYOUT_ENGLISH;

        match action {
            ObservationAction::None => {}
            ObservationAction::SwitchFutureLayout(layout) => {
                self.tag = TC_OBSERVATION_SWITCH_FUTURE_LAYOUT;
                self.layout = layout_to_u8(layout);
            }
            ObservationAction::ResetToken => {
                self.tag = TC_OBSERVATION_RESET_TOKEN;
            }
        }
    }
}

fn layout_to_u8(layout: Layout) -> u8 {
    match layout {
        Layout::English => TC_LAYOUT_ENGLISH,
        Layout::Secondary => TC_LAYOUT_SECONDARY,
    }
}

fn opposite_layout(layout: Layout) -> Layout {
    match layout {
        Layout::English => Layout::Secondary,
        Layout::Secondary => Layout::English,
    }
}

/// Start replacing the enabled set. Keep return history across list changes.
///
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_sources_clear(engine: *mut TcEngine) {
    ffi_guard_void(|| {
        if let Some(e) = unsafe { engine.as_mut() } {
            e.native = true;
            e.sources.installed.clear();
            e.typing.bind(&mut e.engine, 0, None);
            e.legacy_pending = None;
        }
    });
}

/// Register four native rows in physical position order.
///
/// # Safety
/// The engine must be live and exclusively borrowed. Values must point to len readable scalars.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_sources_add(
    engine: *mut TcEngine,
    id: u64,
    values: *const u32,
    len: usize,
) {
    ffi_guard_void(|| {
        if values.is_null() || len != MAP_LEN {
            return;
        }
        if let Some(e) = unsafe { engine.as_mut() } {
            let map = unsafe { values.cast::<[u32; MAP_LEN]>().read() };
            if let Some(source) = Source::probe(id, map, e.engine.bundle()) {
                e.sources.installed.push(source);
            }
        }
    });
}

/// Bind a focused source and return its safe destination, or zero.
///
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_sources_bind(
    engine: *mut TcEngine,
    context: u64,
    active: u64,
    english: u64,
    secondary: u64,
) -> u64 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return 0;
        };
        let pair = e.sources.resolve(context, active, [english, secondary]);
        e.typing.bind(&mut e.engine, context, pair)
    })
}

/// Copy the active, unedited prefix for one same-field focus check.
/// # Safety
/// The engine must be live and out writable for capacity UTF-16 units.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_copy_active_prefix(
    engine: *const TcEngine,
    out: *mut u16,
    capacity: usize,
) -> usize {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_ref() }) else {
            return 0;
        };
        if !e.native || out.is_null() || capacity != e.engine.token_len() {
            return 0;
        }
        let Some(prefix) = e.typing.active_prefix(&e.engine) else {
            return 0;
        };
        let output = unsafe { std::slice::from_raw_parts_mut(out, capacity) };
        for (slot, unit) in output.iter_mut().zip(prefix.encode_utf16()) {
            *slot = unit;
        }
        capacity
    })
}

/// Seed a verified partial word without authorizing an edit.
/// # Safety
/// The engine must be live and exclusively borrowed. The sample must contain
/// count readable UTF-16 units from the currently bound field.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_recover_prefix(
    engine: *mut TcEngine,
    sample: *const u16,
    count: usize,
    caret: usize,
    missed: usize,
) -> u8 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return 0;
        };
        let radius = e.typing.sample_radius(&e.engine);
        if !e.native
            || sample.is_null()
            || caret > count
            || caret > radius
            || count - caret > radius
        {
            return 0;
        }
        let units = unsafe { std::slice::from_raw_parts(sample, count) };
        let Some(snapshot) = Snapshot::from_utf16(units, caret) else {
            return 0;
        };
        u8::from(e.typing.recover_prefix(&mut e.engine, &snapshot, missed))
    })
}

/// # Safety
/// The engine must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_queued_automatic(engine: *const TcEngine) -> u8 {
    ffi_guard(0, || {
        u8::from(unsafe { engine.as_ref() }.is_some_and(|e| e.typing.queued_automatic()))
    })
}

/// # Safety
/// The engine must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_delay_ms(
    engine: *const TcEngine,
    interval_us: u64,
) -> u32 {
    ffi_guard(0, || {
        unsafe { engine.as_ref() }.map_or(0, |e| e.typing.delay_ms(interval_us))
    })
}

#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct TcEditCheck {
    pub ready: u8,
    pub retry_ms: u32,
    pub trailing: usize,
}

impl TcEditCheck {
    fn from_result(result: Result<usize, Check>) -> Self {
        match result {
            Ok(trailing) => Self {
                ready: 1,
                trailing,
                retry_ms: 0,
            },
            Err(Check::Wait(retry_ms)) => Self {
                retry_ms,
                ..Self::default()
            },
            Err(Check::Reject) => Self::default(),
        }
    }
}

/// # Safety
/// The engine must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_sample_radius(engine: *const TcEngine) -> usize {
    ffi_guard(0, || {
        unsafe { engine.as_ref() }.map_or(0, |e| e.typing.sample_radius(&e.engine))
    })
}

/// Verify the bounded editor sample before taking a native replacement.
/// # Safety
/// The engine must be exclusively borrowed and sample readable for count UTF-16 units.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_prepare_edit(
    engine: *mut TcEngine,
    sample: *const u16,
    count: usize,
    caret: usize,
    retry: u8,
) -> TcEditCheck {
    ffi_guard(TcEditCheck::default(), || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return TcEditCheck::default();
        };
        let radius = e.typing.sample_radius(&e.engine);
        if !e.native
            || caret > count
            || caret > radius
            || count - caret > radius
            || (count != 0 && sample.is_null())
        {
            return TcEditCheck::default();
        }
        let units = if count == 0 {
            &[]
        } else {
            unsafe { std::slice::from_raw_parts(sample, count) }
        };
        let Some(snapshot) = Snapshot::from_utf16(units, caret) else {
            return TcEditCheck::default();
        };
        TcEditCheck::from_result(
            e.typing
                .prepare(&e.engine, &snapshot, retry != 0)
                .map(|word| word.trailing),
        )
    })
}

/// Exact source for the prepared edit, or zero without a pending or submitted edit.
/// # Safety
/// The engine must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_edit_destination(engine: *const TcEngine) -> u64 {
    ffi_guard(0, || {
        unsafe { engine.as_ref() }
            .and_then(|e| e.typing.destination())
            .unwrap_or(0)
    })
}

/// # Safety
/// The engine must be live and exclusively borrowed. Pass the observed OS source.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_check_source(
    engine: *mut TcEngine,
    active: u64,
    elapsed_ms: u64,
) -> TcEditCheck {
    ffi_guard(TcEditCheck::default(), || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return TcEditCheck::default();
        };
        TcEditCheck::from_result(
            e.typing
                .check_source(&mut e.engine, active, elapsed_ms)
                .map(|()| 0),
        )
    })
}

/// Record an unmodified space while waiting for OS confirmation.
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_defer_space(engine: *mut TcEngine) -> u8 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return 0;
        };
        u8::from(e.typing.defer_space(&e.engine))
    })
}

/// Record a letter during OS confirmation. No text is dispatched.
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_defer_letter(
    engine: *mut TcEngine,
    physical: u8,
    modifiers: u8,
) -> u8 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return 0;
        };
        if modifiers & !(TC_MOD_SHIFT | TC_MOD_CAPS) != 0 {
            return 0;
        }
        let action = Action::from_position(
            physical,
            modifiers & TC_MOD_SHIFT != 0,
            modifiers & TC_MOD_CAPS != 0,
        );
        u8::from(e.typing.defer_letter(&e.engine, action))
    })
}

/// Discard an interrupted automatic submission. Only a longer word with
/// the expected converted prefix can qualify for a new correction.
///
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_interrupt_automatic(engine: *mut TcEngine) -> u8 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return 0;
        };
        u8::from(e.typing.interrupt_automatic(&mut e.engine))
    })
}

/// Start a native manual gesture. Only the host can verify its release.
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_arm_manual(engine: *mut TcEngine) {
    ffi_guard_void(|| {
        if let Some(e) = unsafe { engine.as_mut() }
            && e.native
        {
            e.typing.observe(&mut e.engine, Action::Arm);
        }
    })
}

/// Continue a pending native token only before the host has started editing.
///
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_resume_uncommitted_token(engine: *mut TcEngine) -> u8 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return 0;
        };
        u8::from(e.typing.resume(&mut e.engine))
    })
}

/// Convert a scalar from an edited word with the bound maps. Zero means unsafe.
///
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_convert_edited_char(
    engine: *mut TcEngine,
    value: u32,
) -> u32 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_ref() }) else {
            return 0;
        };
        if e.engine.host_context().bypasses_engine() {
            return 0;
        }
        let Some(pair) = e.typing.pair() else {
            return 0;
        };
        char::from_u32(value)
            .and_then(|ch| pair.convert_edited_char(ch))
            .map_or(0, u32::from)
    })
}

/// Whether the host must read both sides of the caret for this manual edit.
///
/// # Safety
/// The engine must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_needs_word(engine: *const TcEngine) -> u8 {
    ffi_guard(0, || {
        u8::from(unsafe { engine.as_ref() }.is_some_and(|e| e.typing.needs_word()))
    })
}

/// Validate or reconstruct the pending manual replacement against a whole word.
///
/// # Safety
/// The engine must be live and exclusively borrowed. Text must be NUL-terminated UTF-8.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_verify_manual_word(
    engine: *mut TcEngine,
    text: *const c_char,
    trailing: usize,
) -> u8 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return 0;
        };
        if text.is_null() {
            return 0;
        }
        let Ok(word) = unsafe { CStr::from_ptr(text) }.to_str() else {
            return 0;
        };
        u8::from(e.typing.verify_word(&e.engine, word, trailing, true))
    })
}

/// Accept a delivered replacement only after the OS confirms the requested source.
///
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_confirm_source(engine: *mut TcEngine, source: u64) -> u8 {
    ffi_guard(0, || {
        let Some(e) = (unsafe { engine.as_mut() }) else {
            return 0;
        };
        u8::from(e.typing.confirm(&mut e.engine, source))
    })
}

/// Invalidate a confirmed manual toggle on shortcut or focus cancellation.
///
/// # Safety
/// The engine must be live and exclusively borrowed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_forget_toggle(engine: *mut TcEngine) {
    ffi_guard_void(|| {
        if let Some(e) = unsafe { engine.as_mut() } {
            e.typing.forget_toggle();
        }
    })
}

impl TcEngine {
    fn pending(&self) -> Option<&Replacement> {
        if self.native {
            self.typing.pending()
        } else {
            self.legacy_pending.as_ref()
        }
    }
    fn reset(&mut self) {
        self.legacy_pending = None;
        self.typing.reset(&mut self.engine);
    }
}

fn decode_event(event: TcEvent) -> Option<InputEvent> {
    if event.modifiers & (TC_MOD_CONTROL | TC_MOD_OPTION | TC_MOD_COMMAND) != 0 {
        return Some(InputEvent::HostBypass);
    }

    match event.tag {
        TC_EVENT_BACKSPACE => Some(InputEvent::Backspace),
        TC_EVENT_END_TOKEN => Some(InputEvent::EndToken),
        TC_EVENT_LITERAL => char::from_u32(event.codepoint).map(InputEvent::Literal),
        TC_EVENT_LETTER => {
            let physical = PhysicalKey::from_index(event.physical)?;
            Some(InputEvent::Letter(LetterEvent {
                physical_key: physical,
                shift: event.modifiers & TC_MOD_SHIFT != 0,
            }))
        }
        _ => None,
    }
}

fn default_ffi_config() -> TcEngineConfig {
    engine_config_to_ffi(EngineConfig::default())
}

fn engine_config_to_ffi(config: EngineConfig) -> TcEngineConfig {
    TcEngineConfig {
        min_token_len: config.min_token_len,
        max_token_len: config.max_token_len,
        confidence_margin: config.confidence_margin,
        dict_exact_weight: config.dict_exact_weight,
        dict_prefix_weight: config.dict_prefix_weight,
        ngram_only_confidence_margin: config.ngram_only_confidence_margin,
        bigram_weight: config.bigram_weight,
        trigram_weight: config.trigram_weight,
        length_normalize: u8::from(config.length_normalize),
        disable_on_internal_caps: u8::from(config.disable_on_internal_caps),
    }
}

fn engine_config_from_ffi(config: TcEngineConfig) -> Option<EngineConfig> {
    let engine_config = EngineConfig {
        min_token_len: config.min_token_len,
        max_token_len: config.max_token_len,
        confidence_margin: config.confidence_margin,
        dict_exact_weight: config.dict_exact_weight,
        dict_prefix_weight: config.dict_prefix_weight,
        ngram_only_confidence_margin: config.ngram_only_confidence_margin,
        bigram_weight: config.bigram_weight,
        trigram_weight: config.trigram_weight,
        length_normalize: config.length_normalize != 0,
        disable_on_internal_caps: config.disable_on_internal_caps != 0,
    };

    engine_config.validate().ok()?;
    Some(engine_config)
}

fn new_engine(bundle: Arc<LanguageBundle>, config: TcEngineConfig) -> *mut TcEngine {
    let Some(config) = engine_config_from_ffi(config) else {
        return std::ptr::null_mut();
    };
    let Ok(engine) = Engine::with_shared_bundle(config, bundle) else {
        return std::ptr::null_mut();
    };
    Box::into_raw(Box::new(TcEngine {
        sources: Sources::default(),
        typing: Typing::default(),
        native: false,
        engine,
        legacy_pending: None,
    }))
}

fn new_engine_or_error(bundle: Arc<LanguageBundle>, config: TcEngineConfig) -> *mut TcEngine {
    let engine = new_engine(bundle, config);
    if engine.is_null() {
        set_last_error("invalid engine config");
    } else {
        clear_last_error();
    }
    engine
}

fn host_config_to_ffi(config: ResolvedHostConfig) -> Option<TcHostConfig> {
    let source_path = optional_path_cstring(config.source_path.as_deref())?;
    let pack_directory = optional_path_cstring(config.pack_directory.as_deref())?;
    let data_directory = optional_path_cstring(config.data_directory.as_deref())?;
    let secondary_language = CString::new(config.secondary_language.as_str()).ok()?;
    let engine_source = CString::new(config.engine_source_description()).ok()?;
    let macos_english_input_source_id = optional_string_cstring(
        config
            .macos_input_sources
            .english_input_source_id
            .as_deref(),
    )?;
    let macos_secondary_input_source_id = optional_string_cstring(
        config
            .macos_input_sources
            .secondary_input_source_id
            .as_deref(),
    )?;

    Some(TcHostConfig {
        config,
        source_path,
        secondary_language,
        pack_directory,
        data_directory,
        engine_source,
        macos_english_input_source_id,
        macos_secondary_input_source_id,
    })
}

fn optional_path_cstring(path: Option<&Path>) -> Option<Option<CString>> {
    match path {
        Some(path) => path_cstring(path).map(Some),
        None => Some(None),
    }
}

fn path_cstring(path: &Path) -> Option<CString> {
    CString::new(path.to_string_lossy().as_bytes()).ok()
}

fn optional_string_cstring(value: Option<&str>) -> Option<Option<CString>> {
    match value {
        Some(value) => CString::new(value).ok().map(Some),
        None => Some(None),
    }
}

fn host_context_from_flags(flags: u32) -> typeclaw_core::HostContext {
    typeclaw_core::HostContext {
        secure_input: flags & TC_CONTEXT_SECURE_INPUT != 0,
        automatic_processing_disabled: flags & TC_CONTEXT_AUTOMATIC_PROCESSING_DISABLED != 0,
        automatic_switching_disabled: flags & TC_CONTEXT_AUTOMATIC_SWITCHING_DISABLED != 0,
    }
}

unsafe fn host_surface_facts_from_ffi<'a>(facts: TcHostSurfaceFacts) -> HostSurfaceFactsView<'a> {
    HostSurfaceFactsView {
        secure_input: facts.secure_input != 0,
        bundle_id: unsafe { borrowed_c_string(facts.bundle_id_utf8) },
        application_name: unsafe { borrowed_c_string(facts.application_name_utf8) },
        input_client_class: unsafe { borrowed_c_string(facts.input_client_class_utf8) },
        focused_element_role: unsafe { borrowed_c_string(facts.focused_element_role_utf8) },
        focused_element_subrole: unsafe { borrowed_c_string(facts.focused_element_subrole_utf8) },
        focused_element_role_description: unsafe {
            borrowed_c_string(facts.focused_element_role_description_utf8)
        },
        focused_element_identifier: unsafe {
            borrowed_c_string(facts.focused_element_identifier_utf8)
        },
        focused_element_description: unsafe {
            borrowed_c_string(facts.focused_element_description_utf8)
        },
        focused_element_context: unsafe { borrowed_c_string(facts.focused_element_context_utf8) },
        focused_window_title: unsafe { borrowed_c_string(facts.focused_window_title_utf8) },
    }
}

unsafe fn borrowed_c_string<'a>(value_utf8: *const c_char) -> Option<&'a str> {
    let value = unsafe { c_str(value_utf8) }?;
    let trimmed = value.trim();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn host_input_policy_to_ffi(policy: HostInputPolicy) -> TcHostInputPolicy {
    let mut flags = 0;
    if policy.reason == HostInputPolicyReason::SecureInput {
        flags |= TC_HOST_POLICY_SECURE_INPUT;
    }
    if policy.disable_automatic_processing {
        flags |= TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED;
    }
    if policy.disable_manual_switch {
        flags |= TC_HOST_POLICY_MANUAL_SWITCH_DISABLED;
    }
    if policy.terminal_surface {
        flags |= TC_HOST_POLICY_TERMINAL_SURFACE;
    }

    TcHostInputPolicy {
        flags,
        reason: host_input_policy_reason_to_u8(policy.reason),
    }
}

fn unavailable_host_config_policy() -> TcHostInputPolicy {
    TcHostInputPolicy {
        flags: TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED | TC_HOST_POLICY_MANUAL_SWITCH_DISABLED,
        reason: TC_HOST_POLICY_REASON_UNAVAILABLE_HOST_CONFIG,
    }
}

fn host_input_policy_reason_to_u8(reason: HostInputPolicyReason) -> u8 {
    match reason {
        HostInputPolicyReason::Normal => TC_HOST_POLICY_REASON_NORMAL,
        HostInputPolicyReason::SecureInput => TC_HOST_POLICY_REASON_SECURE_INPUT,
        HostInputPolicyReason::TerminalBundle => TC_HOST_POLICY_REASON_TERMINAL_BUNDLE,
        HostInputPolicyReason::TerminalSurface => TC_HOST_POLICY_REASON_TERMINAL_SURFACE,
        HostInputPolicyReason::DisabledBundle => TC_HOST_POLICY_REASON_DISABLED_BUNDLE,
        HostInputPolicyReason::AutomaticProcessingDisabledBundle => {
            TC_HOST_POLICY_REASON_AUTOMATIC_PROCESSING_DISABLED_BUNDLE
        }
    }
}

fn layout_from_u8(value: u8) -> Option<Layout> {
    match value {
        TC_LAYOUT_ENGLISH => Some(Layout::English),
        TC_LAYOUT_SECONDARY => Some(Layout::Secondary),
        _ => None,
    }
}

/// Allocates a new engine using the language bundle embedded into the library.
///
/// This is the normal constructor for release builds and the macOS observer agent.
/// Returns null if the embedded bundle fails to deserialize.
#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_engine_new_embedded() -> *mut TcEngine {
    ffi_guard(std::ptr::null_mut(), || {
        typeclaw_engine_new_embedded_with_config(default_ffi_config())
    })
}

/// Allocates a new embedded engine with explicit runtime tuning.
///
/// Returns null if the embedded bundle fails to deserialize or the config contains
/// invalid numeric values.
#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_engine_new_embedded_with_config(
    config: TcEngineConfig,
) -> *mut TcEngine {
    ffi_guard(std::ptr::null_mut(), || match embedded_bundle() {
        Ok(bundle) => new_engine_or_error(bundle, config),
        Err(error) => {
            set_last_error(error);
            std::ptr::null_mut()
        }
    })
}

/// Allocates a new engine, loading the language bundle from the directory at `data_dir_utf8`.
/// `data_dir_utf8` must point to a NUL-terminated UTF-8 path. Returns null on failure.
///
/// # Safety
///
/// `data_dir_utf8` must be either null or a valid pointer to a NUL-terminated UTF-8 C string
/// that remains alive for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_new_from_data_dir(
    data_dir_utf8: *const c_char,
) -> *mut TcEngine {
    ffi_guard(std::ptr::null_mut(), || unsafe {
        typeclaw_engine_new_from_data_dir_with_config(data_dir_utf8, default_ffi_config())
    })
}

/// Allocates a new engine from `data_dir_utf8` with explicit runtime tuning.
///
/// Returns null if path decoding, data loading, or config validation fails.
///
/// # Safety
///
/// `data_dir_utf8` must be either null or a valid pointer to a NUL-terminated UTF-8 C string
/// that remains alive for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_new_from_data_dir_with_config(
    data_dir_utf8: *const c_char,
    config: TcEngineConfig,
) -> *mut TcEngine {
    ffi_guard(std::ptr::null_mut(), || {
        let Some(path) = (unsafe { c_path(data_dir_utf8) }) else {
            return std::ptr::null_mut();
        };
        match data_dir_bundle(&path) {
            Ok(bundle) => new_engine_or_error(bundle, config),
            Err(error) => {
                set_last_error(error);
                std::ptr::null_mut()
            }
        }
    })
}

/// Allocates a new engine using embedded English plus the secondary pack in `pack_dir_utf8`.
/// The pack directory must contain `pack.toml`, `ngrams.bin`, and `dict.fst`.
///
/// # Safety
///
/// `pack_dir_utf8` must be either null or a valid pointer to a NUL-terminated UTF-8 C string
/// that remains alive for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_new_from_pack_dir(
    pack_dir_utf8: *const c_char,
) -> *mut TcEngine {
    ffi_guard(std::ptr::null_mut(), || unsafe {
        typeclaw_engine_new_from_pack_dir_with_config(pack_dir_utf8, default_ffi_config())
    })
}

/// Allocates a new engine from `pack_dir_utf8` with explicit runtime tuning.
///
/// Returns null if path decoding, pack loading, or config validation fails.
///
/// # Safety
///
/// `pack_dir_utf8` must be either null or a valid pointer to a NUL-terminated UTF-8 C string
/// that remains alive for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_new_from_pack_dir_with_config(
    pack_dir_utf8: *const c_char,
    config: TcEngineConfig,
) -> *mut TcEngine {
    ffi_guard(std::ptr::null_mut(), || {
        let Some(path) = (unsafe { c_path(pack_dir_utf8) }) else {
            return std::ptr::null_mut();
        };
        match pack_dir_bundle(&path) {
            Ok(bundle) => new_engine_or_error(bundle, config),
            Err(error) => {
                set_last_error(error);
                std::ptr::null_mut()
            }
        }
    })
}

/// Allocates a new engine from a resolved host config.
///
/// Rust owns the engine-source decision: data directory wins, embedded
/// Ukrainian is used for `secondary = "uk"`, otherwise the selected external
/// pack is loaded from the resolved pack directory.
///
/// # Safety
///
/// `config` must be a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_new_from_host_config(
    config: *const TcHostConfig,
) -> *mut TcEngine {
    ffi_guard(std::ptr::null_mut(), || {
        let Some(config) = (unsafe { config.as_ref() }) else {
            set_last_error("typeclaw_engine_new_from_host_config received a null config pointer");
            return std::ptr::null_mut();
        };
        let bundle = match config.config.load_language_bundle() {
            Ok(bundle) => bundle,
            Err(error) => {
                set_last_error(format!(
                    "failed to load language data for {}: {}",
                    config.config.engine_source_description(),
                    error
                ));
                return std::ptr::null_mut();
            }
        };
        let engine = new_engine(bundle, engine_config_to_ffi(config.config.engine));
        if engine.is_null() {
            set_last_error("invalid engine config in resolved host config");
        } else {
            clear_last_error();
        }
        engine
    })
}

unsafe fn c_path(path_utf8: *const c_char) -> Option<PathBuf> {
    unsafe { c_str(path_utf8) }.map(PathBuf::from)
}

unsafe fn c_str<'a>(value_utf8: *const c_char) -> Option<&'a str> {
    if value_utf8.is_null() {
        return None;
    }
    let cstr = unsafe { CStr::from_ptr(value_utf8) };
    cstr.to_str().ok()
}

#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_host_config_load() -> *mut TcHostConfig {
    ffi_guard(std::ptr::null_mut(), || {
        let config = match ResolvedHostConfig::load(None) {
            Ok(config) => config,
            Err(error) => {
                set_last_error(error);
                return std::ptr::null_mut();
            }
        };
        let Some(config) = host_config_to_ffi(config) else {
            set_last_error("host config contains a path or language id with an embedded NUL byte");
            return std::ptr::null_mut();
        };
        clear_last_error();
        Box::into_raw(Box::new(config))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn typeclaw_host_config_load_defaults() -> *mut TcHostConfig {
    ffi_guard(std::ptr::null_mut(), || {
        let environment = HostEnvironment::from_process();
        let source = ConfigSource {
            config: Config::default(),
            path: None,
        };
        let config = match ResolvedHostConfig::from_source(source, &environment) {
            Ok(config) => config,
            Err(error) => {
                set_last_error(error);
                return std::ptr::null_mut();
            }
        };
        let Some(config) = host_config_to_ffi(config) else {
            set_last_error(
                "default host config contains a path or language id with an embedded NUL byte",
            );
            return std::ptr::null_mut();
        };
        clear_last_error();
        Box::into_raw(Box::new(config))
    })
}

/// Loads host config from caller-supplied environment values.
///
/// Null pointers mean "unset". This exists so hosts/tests can validate config
/// precedence without reimplementing config parsing outside Rust.
///
/// # Safety
///
/// Each non-null pointer must be a valid NUL-terminated UTF-8 C string that
/// remains alive for the duration of this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_load_with_environment(
    config_path_utf8: *const c_char,
    home_utf8: *const c_char,
    data_dir_utf8: *const c_char,
    pack_dir_utf8: *const c_char,
) -> *mut TcHostConfig {
    ffi_guard(std::ptr::null_mut(), || {
        let explicit = unsafe { c_path(config_path_utf8) };
        let environment = HostEnvironment {
            config_path: None,
            data_directory: unsafe { c_path(data_dir_utf8) },
            pack_directory: unsafe { c_path(pack_dir_utf8) },
            home: unsafe { c_path(home_utf8) },
        };

        let config =
            match ResolvedHostConfig::load_with_environment(explicit.as_deref(), &environment) {
                Ok(config) => config,
                Err(error) => {
                    set_last_error(error);
                    return std::ptr::null_mut();
                }
            };
        let Some(config) = host_config_to_ffi(config) else {
            set_last_error("host config contains a path or language id with an embedded NUL byte");
            return std::ptr::null_mut();
        };
        clear_last_error();
        Box::into_raw(Box::new(config))
    })
}

/// Frees host config allocated by TypeClaw.
///
/// # Safety
///
/// `config` must be null or a pointer returned by a TypeClaw host-config
/// constructor that has not already been freed.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_free(config: *mut TcHostConfig) {
    ffi_guard_void(|| {
        if !config.is_null() {
            unsafe {
                drop(Box::from_raw(config));
            }
        }
    });
}

/// Writes the resolved engine config into `out_config`.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
/// `out_config` must be null or point to writable memory for one `TcEngineConfig`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_engine_config(
    config: *const TcHostConfig,
    out_config: *mut TcEngineConfig,
) {
    ffi_guard_void(|| {
        let Some(out) = (unsafe { out_config.as_mut() }) else {
            return;
        };
        *out = unsafe { config.as_ref() }
            .map(|config| engine_config_to_ffi(config.config.engine))
            .unwrap_or_else(default_ffi_config);
    });
}

/// Returns the config file path, or null when defaults were used.
///
/// The returned pointer is owned by `config` and remains valid until `config`
/// is freed.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_source_path(
    config: *const TcHostConfig,
) -> *const c_char {
    ffi_guard(std::ptr::null(), || {
        unsafe { config.as_ref() }
            .and_then(|config| config.source_path.as_ref())
            .map(|value| value.as_ptr())
            .unwrap_or(std::ptr::null())
    })
}

/// Returns the normalized secondary language id.
///
/// The returned pointer is owned by `config` and remains valid until `config`
/// is freed.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_secondary_language(
    config: *const TcHostConfig,
) -> *const c_char {
    ffi_guard(std::ptr::null(), || {
        unsafe { config.as_ref() }
            .map(|config| config.secondary_language.as_ptr())
            .unwrap_or(std::ptr::null())
    })
}

/// Returns the resolved pack directory, or null when none could be resolved.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_pack_directory(
    config: *const TcHostConfig,
) -> *const c_char {
    ffi_guard(std::ptr::null(), || {
        unsafe { config.as_ref() }
            .and_then(|config| config.pack_directory.as_ref())
            .map(|value| value.as_ptr())
            .unwrap_or(std::ptr::null())
    })
}

/// Returns the resolved data directory, or null when none is configured.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_data_directory(
    config: *const TcHostConfig,
) -> *const c_char {
    ffi_guard(std::ptr::null(), || {
        unsafe { config.as_ref() }
            .and_then(|config| config.data_directory.as_ref())
            .map(|value| value.as_ptr())
            .unwrap_or(std::ptr::null())
    })
}

/// Returns `embedded`, `data_dir`, or `pack:<id>`.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_engine_source(
    config: *const TcHostConfig,
) -> *const c_char {
    ffi_guard(std::ptr::null(), || {
        unsafe { config.as_ref() }
            .map(|config| config.engine_source.as_ptr())
            .unwrap_or(std::ptr::null())
    })
}

/// Returns the configured macOS English input-source id, or null when unset.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_macos_english_input_source_id(
    config: *const TcHostConfig,
) -> *const c_char {
    ffi_guard(std::ptr::null(), || {
        unsafe { config.as_ref() }
            .and_then(|config| config.macos_english_input_source_id.as_ref())
            .map(|value| value.as_ptr())
            .unwrap_or(std::ptr::null())
    })
}

/// Returns the configured macOS secondary input-source id, or null when unset.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_macos_secondary_input_source_id(
    config: *const TcHostConfig,
) -> *const c_char {
    ffi_guard(std::ptr::null(), || {
        unsafe { config.as_ref() }
            .and_then(|config| config.macos_secondary_input_source_id.as_ref())
            .map(|value| value.as_ptr())
            .unwrap_or(std::ptr::null())
    })
}

/// Returns 1 when `bundle_id_utf8` is fully disabled.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
/// `bundle_id_utf8` must be null or a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_is_bundle_disabled(
    config: *const TcHostConfig,
    bundle_id_utf8: *const c_char,
) -> u8 {
    ffi_guard(0, || {
        let Some(config) = (unsafe { config.as_ref() }) else {
            return 0;
        };
        let Some(bundle_id) = (unsafe { c_str(bundle_id_utf8) }) else {
            return 0;
        };
        u8::from(config.config.app_policy.disables_bundle(bundle_id))
    })
}

/// Returns 1 when automatic processing is disabled for `bundle_id_utf8`.
///
/// Fully disabled bundles also disable automatic processing.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
/// `bundle_id_utf8` must be null or a valid NUL-terminated UTF-8 string.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_is_automatic_processing_disabled(
    config: *const TcHostConfig,
    bundle_id_utf8: *const c_char,
) -> u8 {
    ffi_guard(0, || {
        let Some(config) = (unsafe { config.as_ref() }) else {
            return 0;
        };
        let Some(bundle_id) = (unsafe { c_str(bundle_id_utf8) }) else {
            return 0;
        };
        u8::from(
            config
                .config
                .app_policy
                .disables_automatic_processing(bundle_id),
        )
    })
}

/// Returns the number of fully disabled bundle IDs.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_disabled_bundle_count(
    config: *const TcHostConfig,
) -> usize {
    ffi_guard(0, || {
        unsafe { config.as_ref() }
            .map(|config| config.config.app_policy.disable_bundle_count())
            .unwrap_or(0)
    })
}

/// Returns the number of bundle IDs with automatic processing disabled.
///
/// This count does not include fully disabled bundle IDs; use
/// `typeclaw_host_config_disabled_bundle_count` for that list.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_auto_disabled_bundle_count(
    config: *const TcHostConfig,
) -> usize {
    ffi_guard(0, || {
        unsafe { config.as_ref() }
            .map(|config| config.config.app_policy.disable_auto_bundle_count())
            .unwrap_or(0)
    })
}

/// Resolves host-surface facts into TypeClaw input policy.
///
/// Rust owns the policy decision; hosts only provide facts about the current
/// macOS surface.
///
/// # Safety
///
/// `config` must be null or a valid live TypeClaw host-config pointer. Every
/// non-null pointer inside `facts` must point to a valid NUL-terminated UTF-8
/// string that remains alive for this call. `out_policy` must be null or point
/// to writable memory for one `TcHostInputPolicy`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_host_config_resolve_input_policy(
    config: *const TcHostConfig,
    facts: TcHostSurfaceFacts,
    out_policy: *mut TcHostInputPolicy,
) {
    ffi_guard_void(|| {
        let Some(out) = (unsafe { out_policy.as_mut() }) else {
            return;
        };
        *out = unavailable_host_config_policy();
        let Some(config) = (unsafe { config.as_ref() }) else {
            return;
        };

        let facts = unsafe { host_surface_facts_from_ffi(facts) };
        *out = host_input_policy_to_ffi(config.config.resolve_input_policy_view(&facts));
    });
}

/// Frees an engine pointer created by `typeclaw_engine_new_embedded` or
/// `typeclaw_engine_new_from_data_dir` / `typeclaw_engine_new_from_pack_dir`.
///
/// Passing any other pointer is undefined behavior.
///
/// # Safety
///
/// `engine` must be null or a pointer returned by any TypeClaw constructor
/// (`typeclaw_engine_new_embedded`, `typeclaw_engine_new_from_data_dir`,
/// `typeclaw_engine_new_from_pack_dir`) that has not already been freed.
/// After this call, the pointer must not be used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_free(engine: *mut TcEngine) {
    ffi_guard_void(|| {
        if !engine.is_null() {
            unsafe {
                drop(Box::from_raw(engine));
            }
        }
    });
}

/// Clears the current token buffer without changing the active layout.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by any TypeClaw constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_reset_token(engine: *mut TcEngine) {
    ffi_guard_void(|| {
        if let Some(engine) = unsafe { engine.as_mut() } {
            engine.reset();
        }
    });
}

/// Resets both the active layout and the current token. Use when the host
/// detects an out-of-band layout change (Cmd+Space, manual switch, etc.) and
/// needs to re-sync the engine state.
///
/// `layout` must be one of `TC_LAYOUT_ENGLISH` or `TC_LAYOUT_SECONDARY`;
/// any other value is ignored.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by a TypeClaw constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_reset_layout(engine: *mut TcEngine, layout: u8) {
    ffi_guard_void(|| {
        let Some(engine) = (unsafe { engine.as_mut() }) else {
            return;
        };
        let Some(layout) = layout_from_u8(layout) else {
            return;
        };
        engine.reset();
        engine.engine.reset_layout(layout);
    });
}

/// Sets host-level bypass context.
///
/// `TC_CONTEXT_SECURE_INPUT` means a password/secure field is active.
/// `TC_CONTEXT_AUTOMATIC_PROCESSING_DISABLED` means automatic processing is
/// disabled for the foreground app.
/// `TC_CONTEXT_AUTOMATIC_SWITCHING_DISABLED` means automatic layout switches
/// are disabled, but the engine still observes the current token.
/// Secure input and full automatic-processing disable return Keep/Bypass and
/// clear the token; automatic-switching disable keeps normal observation.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by a TypeClaw constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_set_host_context(engine: *mut TcEngine, flags: u32) {
    ffi_guard_void(|| {
        if let Some(engine) = unsafe { engine.as_mut() } {
            let context = host_context_from_flags(flags);
            if engine.engine.host_context() != context || context.bypasses_engine() {
                engine.reset();
            }
            engine.engine.set_host_context(context);
        }
    });
}

/// Forces the current token to the opposite side of the active language pair.
///
/// When a token is active, this captures a pending replacement snapshot before
/// resetting the token. The host can consume that snapshot with
/// `typeclaw_engine_take_pending_replacement_utf8`.
///
/// # Safety
///
/// `engine` must be a valid live pointer returned by `typeclaw_engine_new_embedded` or
/// any other TypeClaw constructor. `out_observation` must point to writable memory for one
/// `TcObservation`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_force_switch_layout(
    engine: *mut TcEngine,
    out_observation: *mut TcObservation,
) {
    ffi_guard_void(|| {
        let Some(engine) = (unsafe { engine.as_mut() }) else {
            return;
        };
        let Some(out) = (unsafe { out_observation.as_mut() }) else {
            return;
        };
        out.write(ObservationAction::None);

        if engine.native {
            out.write(engine.typing.observe(&mut engine.engine, Action::Manual));
            return;
        }
        let target = opposite_layout(engine.engine.current_layout());
        let plan = Replacement::capture(&engine.engine, target);
        let action = engine.engine.force_switch_layout().action.clone();
        engine.legacy_pending = (plan.delete != 0
            && matches!(action, ObservationAction::SwitchFutureLayout(_)))
        .then_some(plan);
        out.write(action);
    });
}

/// Returns the engine's current inferred layout.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by any TypeClaw constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_current_layout(engine: *mut TcEngine) -> u8 {
    ffi_guard(TC_LAYOUT_ENGLISH, || match unsafe { engine.as_ref() } {
        Some(engine) => layout_to_u8(engine.engine.current_layout()),
        None => TC_LAYOUT_ENGLISH,
    })
}

/// Returns the engine's current tracked token length.
///
/// This is the number of logical token characters currently tracked by the
/// engine, not a byte count.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by any TypeClaw constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_token_len(engine: *mut TcEngine) -> usize {
    ffi_guard(0, || match unsafe { engine.as_ref() } {
        Some(engine) => engine.engine.token_len(),
        None => 0,
    })
}

/// Returns the character count to delete for the pending replacement captured
/// by the last `TC_OBSERVATION_SWITCH_FUTURE_LAYOUT` action.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by any TypeClaw constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_pending_replacement_delete_count(
    engine: *mut TcEngine,
) -> usize {
    ffi_guard(0, || {
        unsafe { engine.as_ref() }
            .and_then(TcEngine::pending)
            .map(|replacement| replacement.delete)
            .unwrap_or(0)
    })
}

/// Returns the UTF-8 byte length of the pending replacement text, excluding a
/// trailing NUL.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by any TypeClaw constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_pending_replacement_utf8_len(
    engine: *mut TcEngine,
) -> usize {
    ffi_guard(0, || {
        unsafe { engine.as_ref() }
            .and_then(TcEngine::pending)
            .map(|replacement| replacement.text.len())
            .unwrap_or(0)
    })
}

/// Returns the UTF-8 byte length of the inverse pending replacement text,
/// excluding a trailing NUL.
///
/// This is the text currently represented by the active token before the
/// pending replacement is applied. Hosts can keep it to toggle a manual
/// replacement back without reading text from the foreground app.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by any TypeClaw constructor.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_pending_replacement_inverse_utf8_len(
    engine: *mut TcEngine,
) -> usize {
    ffi_guard(0, || {
        unsafe { engine.as_ref() }
            .and_then(TcEngine::pending)
            .map(|replacement| replacement.inverse_text.len())
            .unwrap_or(0)
    })
}

fn copy_utf8_to_c_buffer(bytes: &[u8], out_utf8: *mut c_char, out_utf8_capacity: usize) {
    if !out_utf8.is_null() && out_utf8_capacity > 0 {
        let mut copy_len = bytes.len().min(out_utf8_capacity.saturating_sub(1));
        while copy_len > 0
            && bytes
                .get(copy_len)
                .is_some_and(|byte| byte & 0b1100_0000 == 0b1000_0000)
        {
            copy_len -= 1;
        }
        unsafe {
            ptr::copy_nonoverlapping(bytes.as_ptr(), out_utf8.cast::<u8>(), copy_len);
            *out_utf8.add(copy_len) = 0;
        }
    }
}

/// Previews the replacement without marking it as submitted to the editor.
/// Returns the required byte length, excluding the trailing NUL.
///
/// # Safety
///
/// `engine` must be null or a live engine. `out_utf8` must be null or
/// writable for `out_utf8_capacity` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_copy_pending_replacement_utf8(
    engine: *const TcEngine,
    out_utf8: *mut c_char,
    out_utf8_capacity: usize,
) -> usize {
    ffi_guard(0, || {
        let bytes = (unsafe { engine.as_ref() })
            .and_then(TcEngine::pending)
            .map_or(&[][..], |plan| plan.text.as_bytes());
        copy_utf8_to_c_buffer(bytes, out_utf8, out_utf8_capacity);
        bytes.len()
    })
}

/// Copies the inverse pending replacement text as a NUL-terminated UTF-8 string.
///
/// Returns the full required byte length, excluding the trailing NUL. If
/// `out_utf8_capacity` is too small, the written string is truncated but still
/// NUL-terminated when capacity is non-zero. Copying does not clear the pending
/// replacement.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by any TypeClaw
/// constructor. `out_utf8` must be null or point to writable memory for
/// `out_utf8_capacity` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_copy_pending_replacement_inverse_utf8(
    engine: *mut TcEngine,
    out_utf8: *mut c_char,
    out_utf8_capacity: usize,
) -> usize {
    ffi_guard(0, || {
        let Some(replacement) = (unsafe { engine.as_ref() }).and_then(TcEngine::pending) else {
            copy_utf8_to_c_buffer(&[], out_utf8, out_utf8_capacity);
            return 0;
        };

        let bytes = replacement.inverse_text.as_bytes();
        copy_utf8_to_c_buffer(bytes, out_utf8, out_utf8_capacity);
        bytes.len()
    })
}

/// Takes the pending replacement text as a NUL-terminated UTF-8 string.
///
/// Returns the full required byte length, excluding the trailing NUL. If
/// `out_utf8_capacity` is too small, the written string is truncated but still
/// NUL-terminated when capacity is non-zero. Taking the replacement clears it.
///
/// # Safety
///
/// `engine` must be null or a valid live pointer returned by any TypeClaw
/// constructor. `out_utf8` must be null or point to writable memory for
/// `out_utf8_capacity` bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_take_pending_replacement_utf8(
    engine: *mut TcEngine,
    out_utf8: *mut c_char,
    out_utf8_capacity: usize,
) -> usize {
    ffi_guard(0, || {
        let Some(engine) = (unsafe { engine.as_mut() }) else {
            copy_utf8_to_c_buffer(&[], out_utf8, out_utf8_capacity);
            return 0;
        };

        let legacy = engine.legacy_pending.take();
        let Some(replacement) = (if engine.native {
            engine.typing.submit()
        } else {
            legacy.as_ref()
        }) else {
            copy_utf8_to_c_buffer(&[], out_utf8, out_utf8_capacity);
            return 0;
        };

        let bytes = replacement.text.as_bytes();
        copy_utf8_to_c_buffer(bytes, out_utf8, out_utf8_capacity);
        bytes.len()
    })
}

/// Observes a single input event and writes the resulting state notification.
///
/// `engine` and `out_observation` must be non-null and valid. `out_observation`
/// is fully overwritten.
///
/// # Safety
///
/// `engine` must be a valid live pointer returned by any TypeClaw constructor.
/// `out_observation` must point to writable memory for one `TcObservation`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_observe(
    engine: *mut TcEngine,
    event: TcEvent,
    out_observation: *mut TcObservation,
) {
    ffi_guard_void(|| {
        let Some(engine) = (unsafe { engine.as_mut() }) else {
            return;
        };
        let Some(out) = (unsafe { out_observation.as_mut() }) else {
            return;
        };
        out.write(ObservationAction::None);
        if engine.native {
            let action = if event.modifiers & (TC_MOD_CONTROL | TC_MOD_OPTION | TC_MOD_COMMAND) != 0
            {
                Action::Bypass
            } else {
                match event.tag {
                    TC_EVENT_DELETE => Action::Delete,
                    TC_EVENT_LEFT => Action::Left,
                    TC_EVENT_RIGHT => Action::Right,
                    TC_EVENT_SPACE if event.modifiers & TC_MOD_SHIFT == 0 => Action::Space,
                    TC_EVENT_SPACE => Action::Boundary,
                    TC_EVENT_LETTER => Action::from_position(
                        event.physical,
                        event.modifiers & TC_MOD_SHIFT != 0,
                        event.modifiers & TC_MOD_CAPS != 0,
                    ),
                    TC_EVENT_BACKSPACE => Action::Backspace,
                    TC_EVENT_END_TOKEN => Action::Boundary,
                    _ => Action::Bypass,
                }
            };
            out.write(engine.typing.observe(&mut engine.engine, action));
            return;
        }
        engine.legacy_pending = None;
        if let Some(input) = decode_event(event) {
            let action = engine.engine.observe(input).action.clone();
            if let ObservationAction::SwitchFutureLayout(layout) = action {
                engine.legacy_pending = Some(Replacement::capture(&engine.engine, layout));
            }
            out.write(action);
        }
    });
}

/// Writes the default runtime config into `out_config`.
///
/// # Safety
///
/// `out_config` must be null or point to writable memory for one `TcEngineConfig`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn typeclaw_engine_default_config(out_config: *mut TcEngineConfig) {
    ffi_guard_void(|| {
        if let Some(out) = unsafe { out_config.as_mut() } {
            *out = default_ffi_config();
        }
    });
}

#[cfg(test)]
mod tests {
    use std::ffi::{CStr, CString};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use super::{
        TC_CONTEXT_AUTOMATIC_PROCESSING_DISABLED, TC_CONTEXT_AUTOMATIC_SWITCHING_DISABLED,
        TC_CONTEXT_SECURE_INPUT, TC_EVENT_BACKSPACE, TC_EVENT_END_TOKEN, TC_EVENT_LETTER,
        TC_EVENT_LITERAL, TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED,
        TC_HOST_POLICY_MANUAL_SWITCH_DISABLED,
        TC_HOST_POLICY_REASON_AUTOMATIC_PROCESSING_DISABLED_BUNDLE,
        TC_HOST_POLICY_REASON_TERMINAL_BUNDLE, TC_HOST_POLICY_REASON_TERMINAL_SURFACE,
        TC_HOST_POLICY_SECURE_INPUT, TC_HOST_POLICY_TERMINAL_SURFACE, TC_LAYOUT_ENGLISH,
        TC_LAYOUT_SECONDARY, TC_MOD_COMMAND, TC_MOD_CONTROL, TC_MOD_OPTION, TC_MOD_SHIFT,
        TC_OBSERVATION_NONE, TC_OBSERVATION_RESET_TOKEN, TC_OBSERVATION_SWITCH_FUTURE_LAYOUT,
        TcEngineConfig, TcEvent, TcHostInputPolicy, TcHostSurfaceFacts, TcObservation,
        copy_utf8_to_c_buffer, decode_event, default_ffi_config, engine_config_from_ffi,
        typeclaw_engine_copy_pending_replacement_inverse_utf8, typeclaw_engine_current_layout,
        typeclaw_engine_default_config, typeclaw_engine_force_switch_layout, typeclaw_engine_free,
        typeclaw_engine_new_embedded_with_config, typeclaw_engine_new_from_host_config,
        typeclaw_engine_observe, typeclaw_engine_pending_replacement_delete_count,
        typeclaw_engine_pending_replacement_inverse_utf8_len,
        typeclaw_engine_pending_replacement_utf8_len, typeclaw_engine_set_host_context,
        typeclaw_engine_take_pending_replacement_utf8,
        typeclaw_host_config_auto_disabled_bundle_count, typeclaw_host_config_data_directory,
        typeclaw_host_config_disabled_bundle_count, typeclaw_host_config_engine_config,
        typeclaw_host_config_engine_source, typeclaw_host_config_free,
        typeclaw_host_config_is_automatic_processing_disabled,
        typeclaw_host_config_is_bundle_disabled, typeclaw_host_config_load_with_environment,
        typeclaw_host_config_macos_english_input_source_id,
        typeclaw_host_config_macos_secondary_input_source_id, typeclaw_host_config_pack_directory,
        typeclaw_host_config_resolve_input_policy, typeclaw_host_config_secondary_language,
        typeclaw_host_config_source_path, typeclaw_last_error_message,
    };
    use typeclaw_core::InputEvent;

    #[test]
    fn literal_event_decodes_to_literal_input() {
        let input = decode_event(TcEvent {
            tag: TC_EVENT_LITERAL,
            physical: 0,
            modifiers: 0,
            codepoint: '1' as u32,
        });

        assert_eq!(input, Some(InputEvent::Literal('1')));
    }

    #[test]
    fn invalid_literal_codepoint_is_rejected() {
        let input = decode_event(TcEvent {
            tag: TC_EVENT_LITERAL,
            physical: 0,
            modifiers: 0,
            codepoint: 0xD800,
        });

        assert_eq!(input, None);
    }

    #[test]
    fn truncated_c_buffer_text_stays_valid_utf8() {
        let mut split_buffer = [0i8; 2];
        copy_utf8_to_c_buffer(
            "éx".as_bytes(),
            split_buffer.as_mut_ptr(),
            split_buffer.len(),
        );
        assert_eq!(
            unsafe { CStr::from_ptr(split_buffer.as_ptr()) }.to_bytes(),
            b""
        );

        let mut boundary_buffer = [0i8; 3];
        copy_utf8_to_c_buffer(
            "éx".as_bytes(),
            boundary_buffer.as_mut_ptr(),
            boundary_buffer.len(),
        );
        assert_eq!(
            unsafe { CStr::from_ptr(boundary_buffer.as_ptr()) }.to_str(),
            Ok("é")
        );
    }

    #[test]
    fn config_rejects_invalid_numbers() {
        let config = TcEngineConfig {
            min_token_len: 4,
            max_token_len: 128,
            confidence_margin: f32::NAN,
            dict_exact_weight: 5.0,
            dict_prefix_weight: 2.0,
            ngram_only_confidence_margin: 3.0,
            bigram_weight: 1.0,
            trigram_weight: 1.0,
            length_normalize: 1,
            disable_on_internal_caps: 1,
        };

        assert!(engine_config_from_ffi(config).is_none());
    }

    #[test]
    fn constructor_rejects_invalid_config() {
        let config = TcEngineConfig {
            min_token_len: 0,
            max_token_len: 128,
            confidence_margin: 1.0,
            dict_exact_weight: 5.0,
            dict_prefix_weight: 2.0,
            ngram_only_confidence_margin: 3.0,
            bigram_weight: 1.0,
            trigram_weight: 1.0,
            length_normalize: 1,
            disable_on_internal_caps: 1,
        };

        let engine = typeclaw_engine_new_embedded_with_config(config);

        assert!(engine.is_null());
    }

    #[test]
    fn config_rejects_max_token_len_above_supported_limit() {
        let mut config = default_ffi_config();
        config.max_token_len = typeclaw_core::MAX_CONFIG_TOKEN_LEN + 1;

        assert!(engine_config_from_ffi(config).is_none());

        let engine = typeclaw_engine_new_embedded_with_config(config);
        assert!(engine.is_null());
    }

    #[test]
    fn config_rejects_min_token_len_above_max_token_len() {
        let mut config = default_ffi_config();
        config.min_token_len = 9;
        config.max_token_len = 8;

        assert!(engine_config_from_ffi(config).is_none());

        let engine = typeclaw_engine_new_embedded_with_config(config);
        assert!(engine.is_null());
    }

    #[test]
    fn observe_with_null_engine_leaves_observation_unchanged() {
        let mut observation = TcObservation {
            tag: TC_OBSERVATION_RESET_TOKEN,
            layout: TC_LAYOUT_SECONDARY,
        };

        unsafe {
            typeclaw_engine_observe(
                std::ptr::null_mut(),
                TcEvent {
                    tag: TC_EVENT_LETTER,
                    physical: 0,
                    modifiers: 0,
                    codepoint: 0,
                },
                &mut observation,
            );
        }

        assert_eq!(observation.tag, TC_OBSERVATION_RESET_TOKEN);
        assert_eq!(observation.layout, TC_LAYOUT_SECONDARY);
    }

    #[test]
    fn default_config_accepts_null_output_pointer() {
        unsafe {
            typeclaw_engine_default_config(std::ptr::null_mut());
        }
    }

    #[test]
    fn ffi_guard_catches_panic_and_sets_last_error() {
        let old_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(|_| {}));
        let value = super::ffi_guard(7, || -> i32 {
            panic!("ffi boundary test");
        });
        std::panic::set_hook(old_hook);

        assert_eq!(value, 7);
        let error = unsafe { c_string(typeclaw_last_error_message()) };
        assert!(error.contains("panic crossed TypeClaw FFI boundary: ffi boundary test"));
        super::clear_last_error();
    }

    #[test]
    fn none_observation_clears_previous_payload_metadata() {
        let mut observation = TcObservation {
            tag: TC_OBSERVATION_SWITCH_FUTURE_LAYOUT,
            layout: TC_LAYOUT_SECONDARY,
        };

        observation.write(typeclaw_core::ObservationAction::None);

        assert_eq!(observation.tag, TC_OBSERVATION_NONE);
        assert_eq!(observation.layout, TC_LAYOUT_ENGLISH);
    }

    #[test]
    fn observe_returns_state_notifications_only() {
        let engine = typeclaw_engine_new_embedded_with_config(default_ffi_config());
        assert!(!engine.is_null());

        let mut observation = empty_observation();
        let mut saw_secondary_switch = false;
        for (index, physical) in [6, 7, 18, 3, 1, 13].into_iter().enumerate() {
            unsafe {
                typeclaw_engine_observe(
                    engine,
                    TcEvent {
                        tag: TC_EVENT_LETTER,
                        physical,
                        modifiers: 0,
                        codepoint: 0,
                    },
                    &mut observation,
                );
            }
            saw_secondary_switch |= observation.tag == TC_OBSERVATION_SWITCH_FUTURE_LAYOUT
                && observation.layout == TC_LAYOUT_SECONDARY;
            if saw_secondary_switch {
                assert_eq!(
                    unsafe { typeclaw_engine_pending_replacement_delete_count(engine) },
                    index + 1
                );
                assert!(pending_replacement_text(engine).is_some());
                break;
            }
        }

        assert!(saw_secondary_switch);

        unsafe {
            typeclaw_engine_observe(engine, end_token(), &mut observation);
        }
        assert_eq!(observation.tag, TC_OBSERVATION_RESET_TOKEN);

        unsafe {
            typeclaw_engine_free(engine);
        }
    }

    #[test]
    fn force_switch_changes_future_layout_and_resets_token() {
        let engine = typeclaw_engine_new_embedded_with_config(default_ffi_config());
        assert!(!engine.is_null());

        let mut observation = empty_observation();
        for physical in [19, 24, 15, 4] {
            unsafe {
                typeclaw_engine_observe(
                    engine,
                    TcEvent {
                        tag: TC_EVENT_LETTER,
                        physical,
                        modifiers: 0,
                        codepoint: 0,
                    },
                    &mut observation,
                );
            }
        }

        unsafe {
            typeclaw_engine_force_switch_layout(engine, &mut observation);
        }
        assert_eq!(observation.tag, TC_OBSERVATION_SWITCH_FUTURE_LAYOUT);
        assert_eq!(observation.layout, TC_LAYOUT_SECONDARY);
        assert_eq!(
            unsafe { typeclaw_engine_pending_replacement_delete_count(engine) },
            4
        );
        assert_eq!(
            pending_replacement_inverse_text(engine).as_deref(),
            Some("type")
        );
        assert_eq!(pending_replacement_text(engine).as_deref(), Some("ензу"));
        assert_eq!(
            unsafe { typeclaw_engine_pending_replacement_delete_count(engine) },
            0
        );

        unsafe {
            typeclaw_engine_free(engine);
        }
    }

    #[test]
    fn force_switch_does_not_switch_or_keep_replacement_when_secure_input_is_active() {
        let engine = typeclaw_engine_new_embedded_with_config(default_ffi_config());
        assert!(!engine.is_null());

        let mut observation = empty_observation();
        unsafe {
            typeclaw_engine_set_host_context(engine, TC_CONTEXT_SECURE_INPUT);
            typeclaw_engine_force_switch_layout(engine, &mut observation);
        }

        assert_eq!(observation.tag, TC_OBSERVATION_NONE);
        assert_eq!(
            unsafe { typeclaw_engine_current_layout(engine) },
            TC_LAYOUT_ENGLISH
        );
        assert_eq!(
            unsafe { typeclaw_engine_pending_replacement_delete_count(engine) },
            0
        );

        unsafe {
            typeclaw_engine_free(engine);
        }
    }

    #[test]
    fn host_config_loads_resolved_values_and_builds_engine() {
        let dir = temp_dir("host-config");
        let config_path = dir.join("config.toml");
        fs::write(
            &config_path,
            r#"
[engine]
min_token_len = 5

[language]
secondary = " uk "

[packs]
directory = "/config/packs"

[data]
directory = "/config/data"

[apps]
disable_bundle_ids = ["com.example.Editor", "com.tinyspeck.slackmacgap"]
disable_auto_bundle_ids = ["com.tinyspeck.slackmacgap", "com.apple.TextEdit"]

[macos]
english_input_source_id = " com.apple.keylayout.ABC "
secondary_input_source_id = " com.apple.keylayout.Ukrainian "
"#,
        )
        .unwrap();

        let path = CString::new(config_path.to_string_lossy().as_bytes()).unwrap();
        let home = CString::new(dir.to_string_lossy().as_bytes()).unwrap();
        let data = CString::new("/env/data").unwrap();
        let packs = CString::new("/env/packs").unwrap();
        let config = unsafe {
            typeclaw_host_config_load_with_environment(
                path.as_ptr(),
                home.as_ptr(),
                data.as_ptr(),
                packs.as_ptr(),
            )
        };
        assert!(!config.is_null());

        let mut engine_config = default_ffi_config();
        unsafe {
            typeclaw_host_config_engine_config(config, &mut engine_config);
        }
        assert_eq!(engine_config.min_token_len, 5);

        assert_eq!(
            unsafe { c_string(typeclaw_host_config_source_path(config)) },
            config_path.to_string_lossy()
        );
        assert_eq!(
            unsafe { c_string(typeclaw_host_config_secondary_language(config)) },
            "uk"
        );
        assert_eq!(
            unsafe { c_string(typeclaw_host_config_pack_directory(config)) },
            "/env/packs"
        );
        assert_eq!(
            unsafe { c_string(typeclaw_host_config_data_directory(config)) },
            "/env/data"
        );
        assert_eq!(
            unsafe { c_string(typeclaw_host_config_engine_source(config)) },
            "data_dir"
        );
        assert_eq!(
            unsafe { c_string(typeclaw_host_config_macos_english_input_source_id(config)) },
            "com.apple.keylayout.ABC"
        );
        assert_eq!(
            unsafe { c_string(typeclaw_host_config_macos_secondary_input_source_id(config)) },
            "com.apple.keylayout.Ukrainian"
        );
        assert_eq!(
            unsafe { typeclaw_host_config_disabled_bundle_count(config) },
            2
        );
        assert_eq!(
            unsafe { typeclaw_host_config_auto_disabled_bundle_count(config) },
            1
        );

        let editor = CString::new("com.example.Editor").unwrap();
        let slack = CString::new("com.tinyspeck.slackmacgap").unwrap();
        assert_eq!(
            unsafe { typeclaw_host_config_is_bundle_disabled(config, editor.as_ptr()) },
            1
        );
        assert_eq!(
            unsafe {
                typeclaw_host_config_is_automatic_processing_disabled(config, editor.as_ptr())
            },
            1
        );
        assert_eq!(
            unsafe { typeclaw_host_config_is_bundle_disabled(config, slack.as_ptr()) },
            1
        );
        assert_eq!(
            unsafe {
                typeclaw_host_config_is_automatic_processing_disabled(config, slack.as_ptr())
            },
            1
        );
        let textedit = CString::new("com.apple.TextEdit").unwrap();
        assert_eq!(
            unsafe { typeclaw_host_config_is_bundle_disabled(config, textedit.as_ptr()) },
            0
        );
        assert_eq!(
            unsafe {
                typeclaw_host_config_is_automatic_processing_disabled(config, textedit.as_ptr())
            },
            1
        );
        let mut facts = empty_host_surface_facts();
        facts.bundle_id_utf8 = textedit.as_ptr();
        let mut policy = TcHostInputPolicy {
            flags: 0,
            reason: 0,
        };
        unsafe {
            typeclaw_host_config_resolve_input_policy(config, facts, &mut policy);
        }
        assert_eq!(
            policy.reason,
            TC_HOST_POLICY_REASON_AUTOMATIC_PROCESSING_DISABLED_BUNDLE
        );

        // Engine construction fails here because /env/data is intentionally not
        // a language data directory. The constructor decision still lives in Rust.
        assert!(unsafe { typeclaw_engine_new_from_host_config(config) }.is_null());
        let error = unsafe { c_string(typeclaw_last_error_message()) };
        assert!(error.contains("failed to load language data"), "{error}");

        unsafe {
            typeclaw_host_config_free(config);
        }
    }

    #[test]
    fn host_config_defaults_create_embedded_engine() {
        let config = unsafe {
            typeclaw_host_config_load_with_environment(
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert!(!config.is_null());
        assert_eq!(
            unsafe { c_string(typeclaw_host_config_secondary_language(config)) },
            "uk"
        );
        assert_eq!(
            unsafe { c_string(typeclaw_host_config_engine_source(config)) },
            "embedded"
        );

        let engine = unsafe { typeclaw_engine_new_from_host_config(config) };
        assert!(!engine.is_null());

        unsafe {
            typeclaw_engine_free(engine);
            typeclaw_host_config_free(config);
        }
    }

    #[test]
    fn host_input_policy_blocks_terminal_bundles_and_surfaces() {
        let config = unsafe {
            typeclaw_host_config_load_with_environment(
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert!(!config.is_null());

        let bundle = CString::new("com.googlecode.iterm2").unwrap();
        let mut facts = empty_host_surface_facts();
        facts.bundle_id_utf8 = bundle.as_ptr();
        let mut policy = TcHostInputPolicy {
            flags: 0,
            reason: 0,
        };
        unsafe {
            typeclaw_host_config_resolve_input_policy(config, facts, &mut policy);
        }
        assert_eq!(policy.reason, TC_HOST_POLICY_REASON_TERMINAL_BUNDLE);
        assert_ne!(
            policy.flags & TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED,
            0
        );
        assert_ne!(policy.flags & TC_HOST_POLICY_MANUAL_SWITCH_DISABLED, 0);
        assert_ne!(policy.flags & TC_HOST_POLICY_TERMINAL_SURFACE, 0);

        let editor = CString::new("com.example.Editor").unwrap();
        let terminal_identifier = CString::new("workspace-terminal-panel").unwrap();
        let mut facts = empty_host_surface_facts();
        facts.bundle_id_utf8 = editor.as_ptr();
        facts.focused_element_identifier_utf8 = terminal_identifier.as_ptr();
        unsafe {
            typeclaw_host_config_resolve_input_policy(config, facts, &mut policy);
        }
        assert_eq!(policy.reason, TC_HOST_POLICY_REASON_TERMINAL_SURFACE);
        assert_ne!(
            policy.flags & TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED,
            0
        );
        assert_ne!(policy.flags & TC_HOST_POLICY_MANUAL_SWITCH_DISABLED, 0);
        assert_ne!(policy.flags & TC_HOST_POLICY_TERMINAL_SURFACE, 0);

        let terminal_context = CString::new("AXGroup workspace-terminal-panel").unwrap();
        let mut facts = empty_host_surface_facts();
        facts.bundle_id_utf8 = editor.as_ptr();
        facts.focused_element_context_utf8 = terminal_context.as_ptr();
        unsafe {
            typeclaw_host_config_resolve_input_policy(config, facts, &mut policy);
        }
        assert_eq!(policy.reason, TC_HOST_POLICY_REASON_TERMINAL_SURFACE);
        assert_ne!(
            policy.flags & TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED,
            0
        );
        assert_ne!(policy.flags & TC_HOST_POLICY_MANUAL_SWITCH_DISABLED, 0);
        assert_ne!(policy.flags & TC_HOST_POLICY_TERMINAL_SURFACE, 0);

        unsafe {
            typeclaw_host_config_free(config);
        }
    }

    #[test]
    fn host_input_policy_marks_secure_input() {
        let config = unsafe {
            typeclaw_host_config_load_with_environment(
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert!(!config.is_null());

        let mut facts = empty_host_surface_facts();
        facts.secure_input = 1;
        let mut policy = TcHostInputPolicy {
            flags: 0,
            reason: 0,
        };
        unsafe {
            typeclaw_host_config_resolve_input_policy(config, facts, &mut policy);
        }
        assert_ne!(policy.flags & TC_HOST_POLICY_SECURE_INPUT, 0);
        assert_ne!(
            policy.flags & TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED,
            0
        );
        assert_ne!(policy.flags & TC_HOST_POLICY_MANUAL_SWITCH_DISABLED, 0);

        unsafe {
            typeclaw_host_config_free(config);
        }
    }

    #[test]
    fn invalid_host_config_sets_last_error() {
        let dir = temp_dir("invalid-host-config");
        let config_path = dir.join("config.toml");
        fs::write(
            &config_path,
            r#"
[apps]
disable_bundle_ids = [
    "com.example.Editor",
"#,
        )
        .unwrap();

        let path = CString::new(config_path.to_string_lossy().as_bytes()).unwrap();
        let config = unsafe {
            typeclaw_host_config_load_with_environment(
                path.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        assert!(config.is_null());

        let error = unsafe { c_string(typeclaw_last_error_message()) };
        assert!(error.contains("parse config"), "{error}");
        assert!(error.contains("unclosed array"), "{error}");

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn public_header_constants_match_rust_abi() {
        let header = include_str!("../include/typeclaw.h");
        for (name, value) in [
            ("TC_EVENT_LETTER", TC_EVENT_LETTER as usize),
            ("TC_EVENT_BACKSPACE", TC_EVENT_BACKSPACE as usize),
            ("TC_EVENT_END_TOKEN", TC_EVENT_END_TOKEN as usize),
            ("TC_EVENT_LITERAL", TC_EVENT_LITERAL as usize),
            ("TC_MOD_SHIFT", TC_MOD_SHIFT as usize),
            ("TC_MOD_CONTROL", TC_MOD_CONTROL as usize),
            ("TC_MOD_OPTION", TC_MOD_OPTION as usize),
            ("TC_MOD_COMMAND", TC_MOD_COMMAND as usize),
            ("TC_CONTEXT_SECURE_INPUT", TC_CONTEXT_SECURE_INPUT as usize),
            (
                "TC_CONTEXT_AUTOMATIC_PROCESSING_DISABLED",
                TC_CONTEXT_AUTOMATIC_PROCESSING_DISABLED as usize,
            ),
            (
                "TC_CONTEXT_AUTOMATIC_SWITCHING_DISABLED",
                TC_CONTEXT_AUTOMATIC_SWITCHING_DISABLED as usize,
            ),
            (
                "TC_HOST_POLICY_SECURE_INPUT",
                TC_HOST_POLICY_SECURE_INPUT as usize,
            ),
            (
                "TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED",
                TC_HOST_POLICY_AUTOMATIC_PROCESSING_DISABLED as usize,
            ),
            (
                "TC_HOST_POLICY_MANUAL_SWITCH_DISABLED",
                TC_HOST_POLICY_MANUAL_SWITCH_DISABLED as usize,
            ),
            (
                "TC_HOST_POLICY_TERMINAL_SURFACE",
                TC_HOST_POLICY_TERMINAL_SURFACE as usize,
            ),
            ("TC_OBSERVATION_NONE", TC_OBSERVATION_NONE as usize),
            (
                "TC_OBSERVATION_SWITCH_FUTURE_LAYOUT",
                TC_OBSERVATION_SWITCH_FUTURE_LAYOUT as usize,
            ),
            (
                "TC_OBSERVATION_RESET_TOKEN",
                TC_OBSERVATION_RESET_TOKEN as usize,
            ),
            ("TC_LAYOUT_ENGLISH", TC_LAYOUT_ENGLISH as usize),
            ("TC_LAYOUT_SECONDARY", TC_LAYOUT_SECONDARY as usize),
        ] {
            assert_eq!(header_define(header, name), value, "{name}");
        }
    }

    fn empty_observation() -> TcObservation {
        TcObservation {
            tag: TC_OBSERVATION_NONE,
            layout: TC_LAYOUT_ENGLISH,
        }
    }

    fn end_token() -> TcEvent {
        TcEvent {
            tag: TC_EVENT_END_TOKEN,
            physical: 0,
            modifiers: 0,
            codepoint: 0,
        }
    }

    fn pending_replacement_text(engine: *mut super::TcEngine) -> Option<String> {
        let len = unsafe { typeclaw_engine_pending_replacement_utf8_len(engine) };
        if len == 0 {
            return None;
        }

        let mut buffer = vec![0i8; len + 1];
        let written = unsafe {
            typeclaw_engine_take_pending_replacement_utf8(engine, buffer.as_mut_ptr(), buffer.len())
        };
        assert_eq!(written, len);
        Some(
            unsafe { CStr::from_ptr(buffer.as_ptr()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    fn pending_replacement_inverse_text(engine: *mut super::TcEngine) -> Option<String> {
        let len = unsafe { typeclaw_engine_pending_replacement_inverse_utf8_len(engine) };
        if len == 0 {
            return None;
        }

        let mut buffer = vec![0i8; len + 1];
        let written = unsafe {
            typeclaw_engine_copy_pending_replacement_inverse_utf8(
                engine,
                buffer.as_mut_ptr(),
                buffer.len(),
            )
        };
        assert_eq!(written, len);
        Some(
            unsafe { CStr::from_ptr(buffer.as_ptr()) }
                .to_string_lossy()
                .into_owned(),
        )
    }

    unsafe fn c_string(pointer: *const std::os::raw::c_char) -> String {
        assert!(!pointer.is_null());
        unsafe { CStr::from_ptr(pointer) }
            .to_string_lossy()
            .into_owned()
    }

    fn empty_host_surface_facts() -> TcHostSurfaceFacts {
        TcHostSurfaceFacts {
            secure_input: 0,
            bundle_id_utf8: std::ptr::null(),
            application_name_utf8: std::ptr::null(),
            input_client_class_utf8: std::ptr::null(),
            focused_element_role_utf8: std::ptr::null(),
            focused_element_subrole_utf8: std::ptr::null(),
            focused_element_role_description_utf8: std::ptr::null(),
            focused_element_identifier_utf8: std::ptr::null(),
            focused_element_description_utf8: std::ptr::null(),
            focused_element_context_utf8: std::ptr::null(),
            focused_window_title_utf8: std::ptr::null(),
        }
    }

    fn header_define(header: &str, name: &str) -> usize {
        let prefix = format!("#define {name}");
        let line = header
            .lines()
            .find(|line| line.starts_with(&prefix))
            .unwrap_or_else(|| panic!("missing header define {name}"));
        let value = line[prefix.len()..]
            .trim()
            .trim_end_matches('u')
            .trim_end_matches('U');
        value
            .strip_prefix("0x")
            .map(|hex| usize::from_str_radix(hex, 16))
            .unwrap_or_else(|| value.parse())
            .unwrap_or_else(|error| panic!("invalid header define {name}={value}: {error}"))
    }

    #[test]
    fn recreated_engine_reads_the_current_artifacts() {
        let dir = temp_dir("fresh-artifacts");
        let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../typeclaw-core/data");
        for entry in fs::read_dir(source).unwrap() {
            let entry = entry.unwrap();
            if entry.path().is_file() {
                fs::copy(entry.path(), dir.join(entry.file_name())).unwrap();
            }
        }
        let first = super::data_dir_bundle(&dir).unwrap();
        fs::write(dir.join("uk.ngrams.bin"), b"invalid").unwrap();
        assert!(super::data_dir_bundle(&dir).is_err());
        drop(first);
        fs::remove_dir_all(dir).unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        let suffix = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "typeclaw-ffi-{name}-{}-{suffix}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }
}

use std::{
    collections::HashSet,
    io::{self, Write},
    sync::{OnceLock, mpsc},
};

// Only these codes and numeric OS data can cross into the log writer.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum Reason {
    UnsupportedHkl(usize),
    FocusChanged,
    WindowChanged,
    FocusUnavailable,
    ElementChanged,
    ElementUnavailable,
    KeyboardFocusMissing,
    KeyboardFocusUnknown,
    SelectedRange,
    StaleRequest,
    EditorRejected,
    Protected,
    Composition,
    Excluded,
    NoRange,
    RangeEditUnavailable,
    SelectionTimeout,
    AltUnverified,
    NoCorrectionPlan(usize),
    EditFailed(u32),
    LayoutRequestFailed(usize, u32),
    AltReleaseFailed(u32),
}

impl Reason {
    pub fn parts(self) -> (&'static str, Option<usize>, u32) {
        match self {
            Reason::UnsupportedHkl(id) => ("unsupported_active_hkl", Some(id), 0),
            Reason::FocusChanged => ("focus_changed", None, 0),
            Reason::WindowChanged => ("focus_hwnd_changed", None, 0),
            Reason::FocusUnavailable => ("win32_focus_unavailable", None, 0),
            Reason::ElementChanged => ("uia_element_changed", None, 0),
            Reason::ElementUnavailable => ("uia_identity_unavailable", None, 0),
            Reason::KeyboardFocusMissing => ("same_element_keyboard_focus_missing", None, 0),
            Reason::KeyboardFocusUnknown => ("keyboard_focus_unknown", None, 0),
            Reason::SelectedRange => ("noncollapsed_selection", None, 0),
            Reason::StaleRequest => ("stale_request", None, 0),
            Reason::Protected => ("protected_or_read_only", None, 0),
            Reason::Composition => ("ime_or_composition", None, 0),
            Reason::Excluded => ("excluded_surface", None, 0),
            Reason::RangeEditUnavailable => ("range_edit_unavailable", None, 0),
            Reason::NoRange => ("unverified_text_range", None, 0),
            Reason::SelectionTimeout => ("selection_timeout", None, 0),
            Reason::AltUnverified => ("alt_not_verified", None, 0),
            Reason::EditorRejected => ("editor_rejected", None, 0),
            Reason::NoCorrectionPlan(id) => ("no_correction_plan", Some(id), 0),
            Reason::EditFailed(error) => ("edit_failed", None, error),
            Reason::LayoutRequestFailed(id, error) => ("layout_request_failed", Some(id), error),
            Reason::AltReleaseFailed(error) => ("alt_release_failed", None, error),
        }
    }
}

fn write_reasons(
    out: &mut impl Write,
    reasons: impl IntoIterator<Item = Reason>,
) -> io::Result<()> {
    let mut seen = HashSet::new();
    for reason in reasons {
        // Keep the first occurrence only, without timestamps or event counts.
        if !seen.insert(reason) {
            continue;
        }
        let (code, hkl, error) = reason.parts();
        write!(out, "{code}")?;
        if let Some(id) = hkl {
            write!(out, " hkl=0x{id:08X}")?;
        }
        if error != 0 {
            write!(out, " error=0x{error:08X}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}

static LOG: OnceLock<mpsc::SyncSender<Reason>> = OnceLock::new();

#[cfg(windows)]
pub fn init() -> io::Result<()> {
    let Some(path) = std::env::var_os("TYPECLAW_DIAGNOSTICS").filter(|p| !p.is_empty()) else {
        return Ok(());
    };
    let mut file = std::fs::File::create_new(path)?;
    let (tx, rx) = mpsc::sync_channel(32);
    std::thread::Builder::new().spawn(move || write_reasons(&mut file, rx))?;
    let _ = LOG.set(tx);
    Ok(())
}

pub fn record(reason: Reason) {
    if let Some(tx) = LOG.get() {
        let _ = tx.try_send(reason);
    }
}

#[cfg(test)]
mod tests {
    use super::{Reason::*, *};

    #[test]
    fn only_unique_codes_ids_and_os_errors() -> io::Result<()> {
        let mut out = Vec::new();
        write_reasons(
            &mut out,
            [
                EditorRejected,
                EditorRejected,
                UnsupportedHkl(42),
                FocusChanged,
                WindowChanged,
                FocusUnavailable,
                ElementChanged,
                ElementUnavailable,
                KeyboardFocusMissing,
                KeyboardFocusUnknown,
                SelectedRange,
                StaleRequest,
                NoCorrectionPlan(42),
                StaleRequest,
                NoCorrectionPlan(42),
                EditFailed(0),
                EditFailed(5),
                LayoutRequestFailed(33, 5),
                AltReleaseFailed(0),
                Protected,
                Composition,
                Excluded,
                NoRange,
                RangeEditUnavailable,
                SelectionTimeout,
                AltUnverified,
            ],
        )?;
        assert_eq!(
            String::from_utf8_lossy(&out),
            concat!(
                "editor_rejected\n",
                "unsupported_active_hkl hkl=0x0000002A\n",
                "focus_changed\n",
                "focus_hwnd_changed\n",
                "win32_focus_unavailable\n",
                "uia_element_changed\n",
                "uia_identity_unavailable\n",
                "same_element_keyboard_focus_missing\n",
                "keyboard_focus_unknown\n",
                "noncollapsed_selection\n",
                "stale_request\n",
                "no_correction_plan hkl=0x0000002A\n",
                "edit_failed\nedit_failed error=0x00000005\n",
                "layout_request_failed hkl=0x00000021 error=0x00000005\n",
                "alt_release_failed\n",
                "protected_or_read_only\nime_or_composition\nexcluded_surface\n",
                "unverified_text_range\nrange_edit_unavailable\nselection_timeout\nalt_not_verified\n",
            )
        );
        Ok(())
    }
}

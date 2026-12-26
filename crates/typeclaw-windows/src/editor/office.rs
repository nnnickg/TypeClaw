// Word exposes its Window through OBJID_NATIVEOM on the document pane.
// Access only the focused pane. Never attach to the global active document.
use super::*;
use windows::{
    Win32::System::{
        Com::*,
        Ole::DISPID_PROPERTYPUT,
        Variant::{VARIANT, VT_BSTR, VT_I4},
    },
    core::{GUID, Interface, PCWSTR, w},
};

pub(super) struct Window(IDispatch);

impl Window {
    pub fn open(hwnd: HWND) -> Result<Option<Self>, Reason> {
        let mut class = [0; 64];
        unsafe {
            let n = GetClassNameW(hwnd, &mut class);
            if n == 0 {
                return Err(Reason::FocusChanged);
            }
            if !class[..n as usize]
                .iter()
                .copied()
                .eq("_WwG".encode_utf16())
            {
                return Ok(None);
            }
            let mut raw = std::ptr::null_mut();
            AccessibleObjectFromWindow(hwnd, OBJID_NATIVEOM.0 as u32, &IDispatch::IID, &mut raw)
                .map_err(|_| Reason::NoRange)?;
            if raw.is_null() {
                return Err(Reason::NoRange);
            }
            let window = Self(IDispatch::from_raw(raw));
            window.writable()?;
            Ok(Some(window))
        }
    }

    fn writable(&self) -> Result<(), Reason> {
        let doc = object(&self.0, w!("Document"))?;
        let protection = get(&doc, w!("ProtectionType"))?;
        let readonly = get(&doc, w!("ReadOnly"))?;
        if unsafe { protection.Anonymous.Anonymous.vt } != VT_I4
            || i32::try_from(&protection).ok() != Some(-1) // wdNoProtection
            || field::boolean(readonly) != Some(false)
        {
            return Err(Reason::Protected);
        }
        Ok(())
    }

    pub fn replace(
        &self,
        old: &str,
        new: &str,
        flow: &mut flow::Flow,
        current: impl FnOnce(&mut flow::Flow) -> Result<(), Reason>,
        validate: impl Fn() -> Result<(), Reason>,
    ) -> Result<(), Reason> {
        self.writable()?;
        let selection = object(&self.0, w!("Selection"))?;
        let range = object(&selection, w!("Range"))?;
        let contents = || -> Result<String, Reason> {
            let text = get(&range, w!("Text"))?;
            let value = unsafe { &text.Anonymous.Anonymous };
            if value.vt != VT_BSTR {
                return Err(Reason::NoRange);
            }
            String::from_utf16(unsafe { &value.Anonymous.bstrVal }).map_err(|_| Reason::NoRange)
        };
        if contents()? != old {
            return Err(Reason::StaleRequest);
        }
        let id = member(&range, w!("Text"))?;
        let mut value = VARIANT::from(new);
        let mut arg = DISPID_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: &mut value,
            rgdispidNamedArgs: &mut arg,
            cArgs: 1,
            cNamedArgs: 1,
        };
        current(flow)?;
        unsafe {
            range
                .Invoke(
                    id,
                    &GUID::zeroed(),
                    0,
                    DISPATCH_PROPERTYPUT,
                    &params,
                    None,
                    None,
                    None,
                )
                .map_err(|e| Reason::EditFailed(e.code().0 as u32))?;
        }
        flow.poll(
            Reason::EditFailed(0),
            |_| {
                validate()?;
                match contents()?.as_str() {
                    value if value == new => Ok(Some(())),
                    value if value == old => Ok(None),
                    _ => Err(Reason::EditFailed(0)),
                }
            },
            std::thread::sleep,
        )
    }
}

fn member(object: &IDispatch, name: PCWSTR) -> Result<i32, Reason> {
    let mut id = 0;
    unsafe {
        object
            .GetIDsOfNames(&GUID::zeroed(), &name, 1, 0, &mut id)
            .map_err(|_| Reason::NoRange)?;
    }
    Ok(id)
}

fn get(object: &IDispatch, name: PCWSTR) -> Result<VARIANT, Reason> {
    let mut result = VARIANT::default();
    unsafe {
        object
            .Invoke(
                member(object, name)?,
                &GUID::zeroed(),
                0,
                DISPATCH_PROPERTYGET,
                &DISPPARAMS::default(),
                Some(&mut result),
                None,
                None,
            )
            .map_err(|_| Reason::NoRange)?;
    }
    Ok(result)
}

fn object(parent: &IDispatch, name: PCWSTR) -> Result<IDispatch, Reason> {
    IDispatch::try_from(&get(parent, name)?).map_err(|_| Reason::NoRange)
}
